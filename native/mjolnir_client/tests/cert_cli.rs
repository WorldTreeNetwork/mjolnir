//! `mj cert issue`, `mj domain set` and the list of domains against a server that
//! gives one answer.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::time::Duration;

/// Run `mj args --api <server>` against a server that answers once.
fn mj(args: &[&str], status: &str, body: &'static str) -> Output {
    mj_after(Duration::ZERO, args, status, body)
}

/// The same, with a server that takes `wait` to answer.
fn mj_after(wait: Duration, args: &[&str], status: &str, body: &'static str) -> Output {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let api = format!("http://{}", listener.local_addr().unwrap());
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    // Not joined: when the command does not ask, its own output says why.
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let line = line.trim().to_ascii_lowercase();
            if let Some(value) = line.strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            if line.is_empty() {
                break;
            }
        }
        reader.read_exact(&mut vec![0; length]).unwrap();
        std::thread::sleep(wait);
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body.as_bytes()).unwrap();
    });

    let home = tempfile::tempdir().unwrap();
    Command::new(env!("CARGO_BIN_EXE_mjolnir"))
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path())
        .env_remove("MJOLNIR_PROFILE")
        .env_remove("MJOLNIR_API")
        .env("MJOLNIR_TOKEN", "synthetic")
        .env("NO_PROXY", "127.0.0.1")
        .args(args)
        .args(["--api", &api])
        .output()
        .unwrap()
}

fn out(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn err(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

const ISSUE: [&str; 3] = ["cert", "issue", "shop.example.com"];

#[test]
fn a_pending_certificate_is_no_failure() {
    let body = include_str!("fixtures/cert_issue_pending.json");
    let output = mj(&ISSUE, "202 Accepted", body);
    assert!(output.status.success(), "{}", err(&output));
    let text = out(&output);
    assert!(text.contains("Status:    pending"), "{text}");
    assert!(text.contains("Not after: -"), "{text}");
    assert!(
        text.contains("Run `mj cert issue shop.example.com` again"),
        "{text}"
    );
    // The answer is the same for a gateway that said nothing at all.
    assert!(text.contains("Not confirmed"), "{text}");
    assert!(!text.contains("has the request"), "{text}");
}

/// The host answers after its own wait of 120 seconds. Two minutes long:
/// `cargo test -p mjolnir-client --test cert_cli -- --ignored`
#[test]
#[ignore = "waits two minutes"]
fn the_client_waits_as_long_as_the_host() {
    let body = include_str!("fixtures/cert_issue_pending.json");
    let output = mj_after(Duration::from_secs(122), &ISSUE, "202 Accepted", body);
    assert!(output.status.success(), "{}", err(&output));
    assert!(out(&output).contains("Status:    pending"));
}

#[test]
fn a_list_that_is_not_complete_says_so() {
    let list = |body| mj(&["cert", "ls"], "200 OK", body);
    let empty = list(r#"{"certs":[],"partial":true}"#);
    assert!(empty.status.success(), "{}", err(&empty));
    assert!(err(&empty).contains("not complete"), "{}", err(&empty));
    assert!(!err(&empty).contains("No custom-domain"), "{}", err(&empty));

    let one = r#"{"certs":[{"host":"a.example.com","not_after":null,"issuer":null,"sans":null}],"partial":true}"#;
    let one = list(one);
    assert!(err(&one).contains("not complete"), "{}", err(&one));
    assert!(out(&one).contains("a.example.com"), "{}", out(&one));

    let whole = list(r#"{"certs":[]}"#);
    assert!(err(&whole).contains("No custom-domain"), "{}", err(&whole));
    assert!(!err(&whole).contains("not complete"), "{}", err(&whole));
}

#[test]
fn an_installed_certificate_has_no_hint() {
    let body = include_str!("fixtures/cert_issue.json");
    let output = mj(&ISSUE, "200 OK", body);
    assert!(output.status.success(), "{}", err(&output));
    let text = out(&output);
    assert!(text.contains("Not after: 2027-03-20T12:00:00Z"), "{text}");
    assert!(!text.contains("again"), "{text}");
}

#[test]
fn a_refusal_fails_with_the_body() {
    for (status, body) in [
        ("409 Conflict", r#"{"error":"name_managed_by_gateway"}"#),
        (
            "503 Service Unavailable",
            r#"{"error":"certificate_requests_full"}"#,
        ),
    ] {
        let output = mj(&ISSUE, status, body);
        assert!(!output.status.success());
        assert!(err(&output).contains(body), "{}", err(&output));
    }
}

#[test]
fn an_unknown_state_is_printed_as_unknown() {
    let body = include_str!("fixtures/cert_domain_unknown.json");
    let output = mj(
        &["domain", "set", "oldpath-app", "shop.example.com"],
        "200 OK",
        body,
    );
    assert!(output.status.success(), "{}", err(&output));
    assert!(
        out(&output).contains("Cert:     unknown"),
        "{}",
        out(&output)
    );
    assert!(
        !err(&output).contains("no TLS certificate"),
        "{}",
        err(&output)
    );

    let body = include_str!("fixtures/cert_apps_unknown.json");
    let output = mj(&["domain", "ls"], "200 OK", body);
    assert!(output.status.success(), "{}", err(&output));
    let text = out(&output);
    let row = text
        .lines()
        .find(|l| l.contains("shop.example.com"))
        .unwrap();
    assert!(row.contains(" unknown "), "{text}");
    assert!(!err(&output).contains("no cert for"), "{}", err(&output));
}

/// An answer of a controller that knows no `cert_state`.
#[test]
fn an_answer_without_a_state_is_printed_as_before() {
    let body = r#"{"app":"shop","fqdn":"shop.example.com","backend":null,"apex_registered":true,"cert_present":false}"#;
    let output = mj(
        &["domain", "set", "shop", "shop.example.com"],
        "200 OK",
        body,
    );
    assert!(output.status.success(), "{}", err(&output));
    assert!(out(&output).contains("missing"), "{}", out(&output));
    assert!(
        err(&output).contains("no TLS certificate"),
        "{}",
        err(&output)
    );
}
