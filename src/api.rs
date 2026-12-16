use std::time::Duration;

use crate::clock::Clock;
use crate::error::Error;
use crate::types::{AuditStatus, StartRequest, StartedAudit};

/// How long the API may answer 502, 503 or 504 (asleep or restarting)
pub const UNAVAILABLE_WINDOW: Duration = Duration::from_secs(120);

/// First wait after an unavailable answer; it doubles up to the cap
const FIRST_RETRY: Duration = Duration::from_secs(2);

const MAX_RETRY: Duration = Duration::from_secs(15);

/// Wait for a 429 without a Retry-After header
const DEFAULT_RETRY_AFTER: Duration = Duration::from_secs(60);

/// Longest a 429's Retry-After is honored for
const MAX_RETRY_AFTER: Duration = Duration::from_secs(300);

const USER_AGENT: &str = concat!("halcyon-cli/", env!("CARGO_PKG_VERSION"));

/// An HTTP method the client sends
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

/// An HTTP answer, reduced to what the client reads
#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    /// Seconds a Retry-After header asks for
    pub retry_after: Option<u64>,
    pub body: String,
}

/// Sends HTTP requests, swappable in tests
pub trait Transport {
    /// Send a request. An `Err` is a failure to connect or read, with its reason
    fn send(&self, method: Method, url: &str, api_key: &str, body: Option<&str>) -> Result<HttpResponse, String>;
}

/// The real transport, over HTTPS
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl UreqTransport {
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .into();

        Self { agent }
    }
}

impl Transport for UreqTransport {
    fn send(&self, method: Method, url: &str, api_key: &str, body: Option<&str>) -> Result<HttpResponse, String> {
        let authorization = format!("Bearer {api_key}");

        let result = match method {
            Method::Get => self
                .agent
                .get(url)
                .header("Authorization", &authorization)
                .header("Accept", "application/json")
                .header("User-Agent", USER_AGENT)
                .call(),
            Method::Post => self
                .agent
                .post(url)
                .header("Authorization", &authorization)
                .header("Accept", "application/json")
                .header("Content-Type", "application/json")
                .header("User-Agent", USER_AGENT)
                .send(body.unwrap_or("{}")),
        };

        let mut response = result.map_err(|err| err.to_string())?;
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse().ok());
        let body = response.body_mut().read_to_string().map_err(|err| err.to_string())?;

        Ok(HttpResponse {
            status,
            retry_after,
            body,
        })
    }
}

/// The `error` message of a refusal body, when it carries one
fn refusal_message(body: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()?
        .get("error")?
        .as_str()
        .map(ToString::to_string)
}

/// Whether a status means the API is asleep, starting or restarting
const fn is_unavailable(status: u16) -> bool {
    matches!(status, 502..=504)
}

/// A client for Halcyon's CI endpoints. A request answered 502, 503 or 504, or
/// one that cannot connect, is retried with backoff for up to two minutes,
/// since the API sleeps when idle. A 429 waits for its Retry-After. Any other
/// refusal is an error carrying the API's message
pub struct Client<'a> {
    pub api_url: String,
    pub api_key: String,
    pub transport: &'a dyn Transport,
    pub clock: &'a dyn Clock,
    /// Time (on the clock) after which no request is retried
    pub deadline: Duration,
    pub log: &'a dyn Fn(&str),
}

impl Client<'_> {
    fn request(&self, method: Method, path: &str, body: Option<&str>) -> Result<String, Error> {
        let url = format!("{}{path}", self.api_url);
        let mut unavailable_since: Option<Duration> = None;
        let mut wait = FIRST_RETRY;

        loop {
            let result = self.transport.send(method, &url, &self.api_key, body);

            let failure = match result {
                Ok(response) if (200..300).contains(&response.status) => return Ok(response.body),
                Ok(response) if response.status == 429 => {
                    unavailable_since = None;
                    wait = FIRST_RETRY;

                    let delay = response
                        .retry_after
                        .map_or(DEFAULT_RETRY_AFTER, Duration::from_secs)
                        .min(MAX_RETRY_AFTER);
                    let message = refusal_message(&response.body).unwrap_or_else(|| "Halcyon is busy".to_string());

                    if self.clock.now() + delay > self.deadline {
                        return Err(Error::Refused(message));
                    }

                    (self.log)(&format!("{message}. Retrying in {}s", delay.as_secs()));
                    self.clock.sleep(delay);
                    continue;
                }
                Ok(response) if is_unavailable(response.status) => Error::Unavailable(response.status),
                Ok(response) => {
                    let message = refusal_message(&response.body);

                    if response.status == 401 {
                        return Err(Error::Refused(format!(
                            "{}. Check that HALCYON_API_KEY holds a current workspace API key",
                            message.as_deref().unwrap_or("The API key was refused")
                        )));
                    }

                    return Err(Error::Refused(
                        message.unwrap_or_else(|| format!("Halcyon answered HTTP {}", response.status)),
                    ));
                }
                Err(reason) => Error::Unreachable {
                    url: self.api_url.clone(),
                    reason,
                },
            };

            let now = self.clock.now();
            let since = *unavailable_since.get_or_insert(now);

            if now.saturating_sub(since) + wait > UNAVAILABLE_WINDOW || now + wait > self.deadline {
                return Err(failure);
            }

            let reason = match &failure {
                Error::Unavailable(status) => format!(" (HTTP {status})"),
                _ => String::new(),
            };
            (self.log)(&format!(
                "Halcyon is starting up{reason}. Retrying in {}s",
                wait.as_secs()
            ));
            self.clock.sleep(wait);
            wait = (wait * 2).min(MAX_RETRY);
        }
    }

    /// Start a CI audit
    pub fn start(&self, request: &StartRequest) -> Result<StartedAudit, Error> {
        let body = serde_json::to_string(request).map_err(|_| Error::Decode)?;
        let answer = self.request(Method::Post, "/v1/audits", Some(&body))?;

        serde_json::from_str(&answer).map_err(|_| Error::Decode)
    }

    /// Read a CI audit's status and verdict, with the raw JSON for `--json`
    pub fn status(&self, id: &str) -> Result<(AuditStatus, serde_json::Value), Error> {
        let answer = self.request(Method::Get, &format!("/v1/audits/{id}"), None)?;
        let raw: serde_json::Value = serde_json::from_str(&answer).map_err(|_| Error::Decode)?;
        let status = serde_json::from_value(raw.clone()).map_err(|_| Error::Decode)?;

        Ok((status, raw))
    }
}

#[cfg(test)]
pub mod testing {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::time::Duration;

    use super::{HttpResponse, Method, Transport};
    use crate::clock::Clock;

    /// A clock whose sleeps advance time at once, recording each wait
    #[derive(Default)]
    pub struct FakeClock {
        pub time: Cell<Duration>,
        pub sleeps: RefCell<Vec<Duration>>,
    }

    impl Clock for FakeClock {
        fn now(&self) -> Duration {
            self.time.get()
        }

        fn sleep(&self, duration: Duration) {
            self.sleeps.borrow_mut().push(duration);
            self.time.set(self.time.get() + duration);
        }
    }

    /// A recorded request
    #[derive(Debug, Clone)]
    pub struct Sent {
        pub method: Method,
        pub url: String,
        pub api_key: String,
        pub body: Option<String>,
    }

    /// A transport answering POSTs and GETs from scripted queues (the last
    /// answer of each repeats)
    #[derive(Default)]
    pub struct FakeTransport {
        pub posts: RefCell<VecDeque<Result<HttpResponse, String>>>,
        pub gets: RefCell<VecDeque<Result<HttpResponse, String>>>,
        pub sent: RefCell<Vec<Sent>>,
    }

    #[allow(clippy::unnecessary_wraps)]
    pub fn json(status: u16, body: &serde_json::Value) -> Result<HttpResponse, String> {
        Ok(HttpResponse {
            status,
            retry_after: None,
            body: body.to_string(),
        })
    }

    #[allow(clippy::unnecessary_wraps)]
    pub fn empty(status: u16) -> Result<HttpResponse, String> {
        Ok(HttpResponse {
            status,
            retry_after: None,
            body: String::new(),
        })
    }

    fn next(queue: &RefCell<VecDeque<Result<HttpResponse, String>>>) -> Result<HttpResponse, String> {
        let mut queue = queue.borrow_mut();
        if queue.len() > 1 {
            queue.pop_front().expect("queue is not empty")
        } else {
            queue.front().cloned().expect("a scripted answer")
        }
    }

    impl Transport for FakeTransport {
        fn send(&self, method: Method, url: &str, api_key: &str, body: Option<&str>) -> Result<HttpResponse, String> {
            self.sent.borrow_mut().push(Sent {
                method,
                url: url.to_string(),
                api_key: api_key.to_string(),
                body: body.map(ToString::to_string),
            });

            match method {
                Method::Post => next(&self.posts),
                Method::Get => next(&self.gets),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::testing::{FakeClock, FakeTransport, empty, json as answer};
    use super::{Client, HttpResponse, Method, UNAVAILABLE_WINDOW};
    use crate::error::Error;
    use crate::types::{FailOn, StartRequest};

    fn started() -> serde_json::Value {
        json!({
            "id": "a1",
            "status": "queued",
            "statusUrl": "/v1/audits/a1",
            "appUrl": "https://halcyon.omni.dev/audits/a1"
        })
    }

    fn client<'a>(transport: &'a FakeTransport, clock: &'a FakeClock, deadline: Duration) -> Client<'a> {
        Client {
            api_url: "https://api.halcyon.test".to_string(),
            api_key: "hcy_secret".to_string(),
            transport,
            clock,
            deadline,
            log: &|_| {},
        }
    }

    const LONG: Duration = Duration::from_secs(20 * 60);

    #[test]
    fn sends_the_key_as_a_bearer_and_the_request_as_json() {
        let transport = FakeTransport::default();
        transport.posts.borrow_mut().push_back(answer(202, &started()));
        let clock = FakeClock::default();

        let audit = client(&transport, &clock, LONG)
            .start(&StartRequest {
                url: Some("https://preview.example.com".to_string()),
                site: Some("docs".to_string()),
                fail_on: Some(FailOn::AnySerious),
                max_pages: Some(15),
            })
            .unwrap();

        assert_eq!(audit.id, "a1");
        let sent = transport.sent.borrow();
        assert_eq!(sent[0].method, Method::Post);
        assert_eq!(sent[0].url, "https://api.halcyon.test/v1/audits");
        assert_eq!(sent[0].api_key, "hcy_secret");
        let body: serde_json::Value = serde_json::from_str(sent[0].body.as_deref().unwrap()).unwrap();
        assert_eq!(
            body,
            json!({
                "url": "https://preview.example.com",
                "site": "docs",
                "failOn": "any-serious",
                "maxPages": 15
            })
        );
    }

    #[test]
    fn omits_unset_fields() {
        let transport = FakeTransport::default();
        transport.posts.borrow_mut().push_back(answer(202, &started()));
        let clock = FakeClock::default();

        client(&transport, &clock, LONG)
            .start(&StartRequest {
                site: Some("docs".to_string()),
                ..StartRequest::default()
            })
            .unwrap();

        assert_eq!(transport.sent.borrow()[0].body.as_deref(), Some(r#"{"site":"docs"}"#));
    }

    #[test]
    fn retries_while_the_api_wakes_up() {
        let transport = FakeTransport::default();
        transport.posts.borrow_mut().extend([
            empty(503),
            Err("connection refused".to_string()),
            empty(502),
            answer(202, &started()),
        ]);
        let clock = FakeClock::default();

        let audit = client(&transport, &clock, LONG)
            .start(&StartRequest::default())
            .unwrap();

        assert_eq!(audit.id, "a1");
        assert_eq!(*clock.sleeps.borrow(), [2, 4, 8].map(Duration::from_secs).to_vec());
    }

    #[test]
    fn gives_up_after_two_minutes_unavailable() {
        let transport = FakeTransport::default();
        transport.posts.borrow_mut().push_back(empty(503));
        let clock = FakeClock::default();

        let err = client(&transport, &clock, LONG)
            .start(&StartRequest::default())
            .unwrap_err();

        assert!(matches!(err, Error::Unavailable(503)));
        assert!(clock.time.get() <= UNAVAILABLE_WINDOW);
        assert!(clock.time.get() > UNAVAILABLE_WINDOW / 2);
    }

    #[test]
    fn waits_for_retry_after_on_429() {
        let transport = FakeTransport::default();
        transport.posts.borrow_mut().extend([
            Ok(HttpResponse {
                status: 429,
                retry_after: Some(60),
                body: json!({ "error": "A workspace can run 2 CI audits at once", "code": "RATE_LIMITED" }).to_string(),
            }),
            answer(202, &started()),
        ]);
        let clock = FakeClock::default();

        client(&transport, &clock, LONG)
            .start(&StartRequest::default())
            .unwrap();

        assert_eq!(*clock.sleeps.borrow(), vec![Duration::from_secs(60)]);
    }

    #[test]
    fn a_429_past_the_deadline_is_the_apis_message() {
        let transport = FakeTransport::default();
        transport.posts.borrow_mut().push_back(Ok(HttpResponse {
            status: 429,
            retry_after: Some(60),
            body: json!({ "error": "Audits are busy right now", "code": "RATE_LIMITED" }).to_string(),
        }));
        let clock = FakeClock::default();

        let err = client(&transport, &clock, Duration::from_secs(30))
            .start(&StartRequest::default())
            .unwrap_err();

        assert_eq!(err.to_string(), "Audits are busy right now");
    }

    #[test]
    fn a_refused_key_says_to_check_it() {
        let transport = FakeTransport::default();
        transport.gets.borrow_mut().push_back(answer(
            401,
            &json!({ "error": "Invalid or revoked API key", "code": "UNAUTHENTICATED" }),
        ));
        let clock = FakeClock::default();

        let err = client(&transport, &clock, LONG).status("a1").unwrap_err();

        assert_eq!(
            err.to_string(),
            "Invalid or revoked API key. Check that HALCYON_API_KEY holds a current workspace API key"
        );
    }

    #[test]
    fn other_refusals_are_not_retried() {
        let transport = FakeTransport::default();
        transport
            .posts
            .borrow_mut()
            .push_back(answer(404, &json!({ "error": "Site not found", "code": "NOT_FOUND" })));
        let clock = FakeClock::default();

        let err = client(&transport, &clock, LONG)
            .start(&StartRequest::default())
            .unwrap_err();

        assert_eq!(err.to_string(), "Site not found");
        assert_eq!(transport.sent.borrow().len(), 1);
    }
}
