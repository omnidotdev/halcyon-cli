use std::time::Duration;

use crate::api::Client;
use crate::outcome::{Outcome, error_outcome, outcome_of};
use crate::types::{AuditStatus, StartRequest, Verdict};

/// First wait between status checks
pub const FIRST_POLL: Duration = Duration::from_secs(10);

/// Longest wait between status checks
pub const MAX_POLL: Duration = Duration::from_secs(30);

/// The end of a check: its outcome and what the API answered
#[derive(Debug)]
pub struct Report {
    pub outcome: Outcome,
    pub audit_id: Option<String>,
    pub app_url: Option<String>,
    pub status: Option<AuditStatus>,
    /// The last status response as the API sent it
    pub raw: Option<serde_json::Value>,
}

/// The last status read, and whether the wait ran out first
pub struct Waited {
    pub status: Option<(AuditStatus, serde_json::Value)>,
    pub is_timed_out: bool,
}

/// Poll an audit until its verdict is no longer pending, starting at every 10
/// seconds and backing off to every 30, or until the client's deadline passes
pub fn wait_for_verdict(client: &Client, id: &str) -> Result<Waited, crate::error::Error> {
    let mut wait = FIRST_POLL;
    let mut last = None;
    let mut last_status = String::new();

    loop {
        let now = client.clock.now();
        if now >= client.deadline {
            return Ok(Waited {
                status: last,
                is_timed_out: true,
            });
        }

        client.clock.sleep(wait.min(client.deadline.saturating_sub(now)));
        wait = wait.mul_f64(1.5).min(MAX_POLL);

        let (status, raw) = client.status(id)?;

        if status.verdict != Verdict::Pending {
            return Ok(Waited {
                status: Some((status, raw)),
                is_timed_out: false,
            });
        }

        if status.status != last_status {
            (client.log)(&format!("Audit {}", status.status));
            last_status.clone_from(&status.status);
        }

        last = Some((status, raw));
    }
}

/// Start a CI audit, wait for its verdict, and report how the check ends
pub fn run_check(client: &Client, request: &StartRequest, timeout_minutes: u64) -> Report {
    let started = match client.start(request) {
        Ok(started) => started,
        Err(err) => {
            return Report {
                outcome: error_outcome(err.to_string()),
                audit_id: None,
                app_url: None,
                status: None,
                raw: None,
            };
        }
    };

    (client.log)(&format!("Started Halcyon audit {}: {}", started.id, started.app_url));

    let (status, raw, outcome) = match wait_for_verdict(client, &started.id) {
        Ok(Waited { status, is_timed_out }) => {
            let (status, raw) = status.map_or((None, None), |(status, raw)| (Some(status), Some(raw)));
            let verdict = if is_timed_out {
                Verdict::Pending
            } else {
                status.as_ref().map_or(Verdict::Pending, |status| status.verdict)
            };
            let outcome = outcome_of(
                verdict,
                status.as_ref().map_or(0, |status| status.new_serious),
                status.as_ref().and_then(|status| status.error.as_deref()),
                timeout_minutes,
            );

            (status, raw, outcome)
        }
        Err(err) => (None, None, error_outcome(err.to_string())),
    };

    Report {
        outcome,
        audit_id: Some(started.id),
        app_url: Some(started.app_url),
        status,
        raw,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::{FIRST_POLL, MAX_POLL, run_check, wait_for_verdict};
    use crate::api::Client;
    use crate::api::testing::{FakeClock, FakeTransport, empty, json as answer};
    use crate::outcome::{EXIT_ERROR, EXIT_FAIL, EXIT_PASS};
    use crate::types::{StartRequest, Verdict};

    const ID: &str = "6f1c2b9e-0000-4000-8000-000000000001";

    fn status(overrides: &Value) -> Value {
        let mut base = json!({
            "id": ID,
            "url": "https://preview.example.com/",
            "status": "completed",
            "error": null,
            "failOn": "new-serious",
            "score": 92,
            "counts": { "pages": 4, "violations": 3, "passes": 40, "new": 0, "resolved": 1 },
            "pagesChecked": 4,
            "failedPages": 0,
            "baseline": { "id": "base", "completedAt": "2026-12-01T10:00:00.000Z" },
            "newSerious": 0,
            "verdict": "pass",
            "findings": [],
            "appUrl": format!("https://halcyon.omni.dev/audits/{ID}"),
            "createdAt": "2026-12-16T10:00:00.000Z",
            "completedAt": "2026-12-16T10:02:00.000Z"
        });
        if let (Some(base), Some(overrides)) = (base.as_object_mut(), overrides.as_object()) {
            for (key, value) in overrides {
                base.insert(key.clone(), value.clone());
            }
        }
        base
    }

    fn pending(state: &str) -> Value {
        status(&json!({ "status": state, "verdict": "pending", "score": null }))
    }

    fn transport_with(statuses: &[Value]) -> FakeTransport {
        let transport = FakeTransport::default();
        transport.posts.borrow_mut().push_back(answer(
            202,
            &json!({
                "id": ID,
                "status": "queued",
                "statusUrl": format!("/v1/audits/{ID}"),
                "appUrl": format!("https://halcyon.omni.dev/audits/{ID}")
            }),
        ));
        transport
            .gets
            .borrow_mut()
            .extend(statuses.iter().map(|body| answer(200, body)));
        transport
    }

    fn client<'a>(
        transport: &'a FakeTransport,
        clock: &'a FakeClock,
        timeout: Duration,
        log: &'a dyn Fn(&str),
    ) -> Client<'a> {
        Client {
            api_url: "https://api.halcyon.test".to_string(),
            api_key: "hcy_secret".to_string(),
            transport,
            clock,
            deadline: timeout,
            log,
        }
    }

    const TWENTY_MINUTES: Duration = Duration::from_secs(20 * 60);

    #[test]
    fn polls_until_the_verdict_is_in() {
        let transport = transport_with(&[
            pending("running"),
            pending("running"),
            status(&json!({ "verdict": "fail", "newSerious": 2 })),
        ]);
        let clock = FakeClock::default();

        let waited = wait_for_verdict(&client(&transport, &clock, TWENTY_MINUTES, &|_| {}), ID).unwrap();

        assert!(!waited.is_timed_out);
        assert_eq!(waited.status.unwrap().0.verdict, Verdict::Fail);
        let sent = transport.sent.borrow();
        assert_eq!(sent.len(), 3);
        assert_eq!(sent[0].url, format!("https://api.halcyon.test/v1/audits/{ID}"));
    }

    #[test]
    fn starts_at_10_seconds_and_backs_off_to_30() {
        let mut statuses = vec![pending("running"); 6];
        statuses.push(status(&json!({})));
        let transport = transport_with(&statuses);
        let clock = FakeClock::default();

        wait_for_verdict(&client(&transport, &clock, TWENTY_MINUTES, &|_| {}), ID).unwrap();

        let sleeps = clock.sleeps.borrow();
        assert_eq!(sleeps[0], FIRST_POLL);
        assert_eq!(sleeps[1], Duration::from_secs(15));
        assert_eq!(sleeps[2], Duration::from_millis(22_500));
        assert!(sleeps[3..].iter().all(|sleep| *sleep == MAX_POLL));
    }

    #[test]
    fn stops_at_the_deadline() {
        let transport = transport_with(&[pending("running")]);
        let clock = FakeClock::default();

        let waited = wait_for_verdict(&client(&transport, &clock, Duration::from_secs(120), &|_| {}), ID).unwrap();

        assert!(waited.is_timed_out);
        assert_eq!(clock.time.get(), Duration::from_secs(120));
    }

    #[test]
    fn logs_each_change_of_status_once() {
        let transport = transport_with(&[
            pending("queued"),
            pending("queued"),
            pending("running"),
            status(&json!({})),
        ]);
        let clock = FakeClock::default();
        let logs = std::cell::RefCell::new(Vec::new());
        let log = |message: &str| logs.borrow_mut().push(message.to_string());

        wait_for_verdict(&client(&transport, &clock, TWENTY_MINUTES, &log), ID).unwrap();

        assert_eq!(*logs.borrow(), ["Audit queued", "Audit running"]);
    }

    #[test]
    fn a_pass_exits_0() {
        let transport = transport_with(&[pending("running"), status(&json!({}))]);
        let clock = FakeClock::default();

        let report = run_check(
            &client(&transport, &clock, TWENTY_MINUTES, &|_| {}),
            &StartRequest::default(),
            20,
        );

        assert_eq!(report.outcome.exit_code, EXIT_PASS);
        assert_eq!(report.audit_id.as_deref(), Some(ID));
        assert_eq!(report.status.unwrap().score, Some(92.0));
    }

    #[test]
    fn a_fail_exits_1_with_its_findings() {
        let transport = transport_with(&[status(&json!({
            "verdict": "fail",
            "newSerious": 1,
            "findings": [{
                "domain": "accessibility",
                "ruleId": "image-alt",
                "severity": "critical",
                "pagePath": "/pricing",
                "summary": "Images need alternative text"
            }]
        }))]);
        let clock = FakeClock::default();

        let report = run_check(
            &client(&transport, &clock, TWENTY_MINUTES, &|_| {}),
            &StartRequest::default(),
            20,
        );

        assert_eq!(report.outcome.exit_code, EXIT_FAIL);
        assert_eq!(report.status.unwrap().findings[0].rule_id, "image-alt");
    }

    #[test]
    fn an_audit_that_could_not_run_exits_2() {
        let transport = transport_with(&[status(&json!({
            "verdict": "error",
            "score": null,
            "error": "The audited URL redirected to another site, such as a sign-in page"
        }))]);
        let clock = FakeClock::default();

        let report = run_check(
            &client(&transport, &clock, TWENTY_MINUTES, &|_| {}),
            &StartRequest::default(),
            20,
        );

        assert_eq!(report.outcome.exit_code, EXIT_ERROR);
        assert!(report.outcome.message.contains("redirected to another site"));
    }

    #[test]
    fn a_timeout_exits_2_and_keeps_the_audit_id() {
        let transport = transport_with(&[pending("running")]);
        let clock = FakeClock::default();

        let report = run_check(
            &client(&transport, &clock, Duration::from_secs(180), &|_| {}),
            &StartRequest::default(),
            3,
        );

        assert_eq!(report.outcome.exit_code, EXIT_ERROR);
        assert_eq!(report.outcome.verdict, Verdict::Error);
        assert!(report.outcome.message.contains("within 3 minutes"));
        assert_eq!(report.audit_id.as_deref(), Some(ID));
    }

    #[test]
    fn a_refused_start_exits_2() {
        let transport = FakeTransport::default();
        transport.posts.borrow_mut().push_back(answer(
            401,
            &json!({ "error": "Invalid or revoked API key", "code": "UNAUTHENTICATED" }),
        ));
        let clock = FakeClock::default();

        let report = run_check(
            &client(&transport, &clock, TWENTY_MINUTES, &|_| {}),
            &StartRequest::default(),
            20,
        );

        assert_eq!(report.outcome.exit_code, EXIT_ERROR);
        assert!(report.outcome.message.starts_with("Invalid or revoked API key"));
        assert!(report.audit_id.is_none());
    }

    #[test]
    fn a_status_unavailable_past_the_window_exits_2() {
        let transport = transport_with(&[]);
        transport.gets.borrow_mut().push_back(empty(503));
        let clock = FakeClock::default();

        let report = run_check(
            &client(&transport, &clock, TWENTY_MINUTES, &|_| {}),
            &StartRequest::default(),
            20,
        );

        assert_eq!(report.outcome.exit_code, EXIT_ERROR);
        assert!(report.outcome.message.contains("unavailable"));
    }
}
