//! End-to-end checks of the `halcyon` binary against a local mock API

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::thread;

/// A request the mock API received
#[derive(Debug, Clone)]
struct Received {
    method: String,
    path: String,
    authorization: Option<String>,
    body: String,
}

/// Serve scripted answers on a local port: `answer` maps a request to a
/// status and JSON body. Returns the base URL and the requests received
fn serve(answer: fn(&Received) -> (u16, String)) -> (String, Arc<Mutex<Vec<Received>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let received = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&received);

    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut reader = BufReader::new(stream.try_clone().unwrap());

            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut parts = request_line.split_whitespace();
            let method = parts.next().unwrap_or_default().to_string();
            let path = parts.next().unwrap_or_default().to_string();

            let mut length = 0;
            let mut authorization = None;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let line = line.trim_end();
                if line.is_empty() {
                    break;
                }
                let (name, value) = line.split_once(':').unwrap();
                match name.to_ascii_lowercase().as_str() {
                    "content-length" => length = value.trim().parse().unwrap(),
                    "authorization" => authorization = Some(value.trim().to_string()),
                    _ => {}
                }
            }

            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();

            let request = Received {
                method,
                path,
                authorization,
                body: String::from_utf8(body).unwrap(),
            };
            let (status, response) = answer(&request);
            log.lock().unwrap().push(request);

            write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                response.len()
            )
            .unwrap();
        }
    });

    (base, received)
}

fn halcyon(args: &[&str], key: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_halcyon"));
    command
        .args(args)
        .env_remove("HALCYON_API_KEY")
        .env_remove("HALCYON_API_URL");
    if let Some(key) = key {
        command.env("HALCYON_API_KEY", key);
    }
    command.output().unwrap()
}

#[test]
fn without_a_key_it_exits_2() {
    let output = halcyon(&["check", "https://example.com"], None);

    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stdout).contains("HALCYON_API_KEY is not set"));
}

#[test]
fn a_bad_argument_exits_2() {
    let output = halcyon(
        &["check", "https://example.com", "--fail-on", "sometimes"],
        Some("hcy_x"),
    );

    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn a_url_or_site_is_required() {
    assert_eq!(halcyon(&["check"], Some("hcy_x")).status.code(), Some(2));
}

#[test]
fn the_key_is_never_sent_over_plain_http_to_a_remote_host() {
    let output = halcyon(
        &[
            "check",
            "https://example.com",
            "--api-url",
            "http://api.example.com",
            "--json",
        ],
        Some("hcy_x"),
    );

    assert_eq!(output.status.code(), Some(2));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["verdict"], "error");
    assert_eq!(json["message"], "--api-url must be an https URL");
}

#[test]
fn a_refused_key_exits_2() {
    let (base, received) = serve(|_| {
        (
            401,
            r#"{"error":"Invalid or revoked API key","code":"UNAUTHENTICATED"}"#.to_string(),
        )
    });

    let output = halcyon(
        &["check", "https://example.com", "--api-url", &base],
        Some("hcy_revoked"),
    );

    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stdout).contains("Invalid or revoked API key"));
    let first = received.lock().unwrap()[0].clone();
    assert_eq!(first.authorization.as_deref(), Some("Bearer hcy_revoked"));
    assert!(!first.path.contains("hcy_"));
}

#[test]
fn a_failed_check_exits_1_with_json() {
    let (base, received) = serve(|request| {
        if request.method == "POST" {
            return (
                202,
                r#"{"id":"a1","status":"queued","statusUrl":"/v1/audits/a1","appUrl":"https://halcyon.omni.dev/audits/a1"}"#
                    .to_string(),
            );
        }
        (
            200,
            r#"{"id":"a1","url":"https://example.com/","status":"completed","error":null,"failOn":"new-serious","score":71,"counts":{"pages":1,"violations":1,"passes":3,"new":null,"resolved":null},"pagesChecked":1,"failedPages":0,"baseline":null,"newSerious":1,"verdict":"fail","findings":[{"domain":"accessibility","ruleId":"image-alt","severity":"critical","pagePath":"/","summary":"Images need alternative text"}],"appUrl":"https://halcyon.omni.dev/audits/a1","createdAt":"2026-12-16T10:00:00.000Z","completedAt":"2026-12-16T10:01:00.000Z"}"#
                .to_string(),
        )
    });

    let output = halcyon(
        &[
            "check",
            "https://example.com",
            "--site",
            "docs",
            "--max-pages",
            "5",
            "--json",
            "--api-url",
            &base,
        ],
        Some("hcy_good"),
    );

    assert_eq!(output.status.code(), Some(1));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["verdict"], "fail");
    assert_eq!(json["newSerious"], 1);
    assert_eq!(json["reportUrl"], "https://halcyon.omni.dev/audits/a1");
    assert_eq!(json["audit"]["findings"][0]["ruleId"], "image-alt");

    let received = received.lock().unwrap();
    let start: serde_json::Value = serde_json::from_str(&received[0].body).unwrap();
    assert_eq!(
        start,
        serde_json::json!({ "url": "https://example.com", "site": "docs", "failOn": "new-serious", "maxPages": 5 })
    );
    assert_eq!(received[1].path, "/v1/audits/a1");
}
