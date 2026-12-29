#![allow(dead_code)]
//! The real `mjolnir-gateway` binary, on loopback, against stand-in ACME and
//! Cloudflare servers. These tests fail when a bad name, a stuck order, a
//! wrong certificate, or a bad file stops another host or the accept loop.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Fakes {
    orders: u32,
    /// When true, the directory resource fails so account setup is retried.
    directory_down: bool,
    /// Certificate names that should be issued for a different DNS name.
    wrong: Vec<String>,
    /// Names the directory refuses with an order problem.
    reject: Vec<String>,
    /// Challenge responses that sleep before answering.
    slow: Vec<String>,
    orders_by_url: Vec<(String, String, u8)>,
    next_id: u32,
    issued: std::collections::HashMap<String, String>,
}

fn b64url_decode(input: &str) -> Option<Vec<u8>> {
    let mut s = input.replace('-', "+").replace('_', "/");
    while !s.len().is_multiple_of(4) {
        s.push('=');
    }
    // Minimal base64. Tests only decode ACME JSON payloads.
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            b'=' => Some(0),
            _ => None,
        }
    }
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    for chunk in bytes.chunks(4) {
        if chunk.len() < 4 {
            break;
        }
        let n = (u32::from(val(chunk[0])?) << 18)
            | (u32::from(val(chunk[1])?) << 12)
            | (u32::from(val(chunk[2])?) << 6)
            | u32::from(val(chunk[3])?);
        out.push((n >> 16) as u8);
        if chunk[2] != b'=' {
            out.push((n >> 8) as u8);
        }
        if chunk[3] != b'=' {
            out.push(n as u8);
        }
    }
    Some(out)
}

fn jws_json(body: &str) -> Option<serde_json::Value> {
    let doc: serde_json::Value = serde_json::from_str(body).ok()?;
    let payload = doc.get("payload")?.as_str()?;
    if payload.is_empty() {
        return Some(serde_json::json!({}));
    }
    let raw = b64url_decode(payload)?;
    serde_json::from_slice(&raw).ok()
}

fn chain_for_finalize(body: &str, fallback: &str) -> String {
    let der = jws_json(body)
        .and_then(|value| {
            value
                .get("csr")
                .and_then(|item| item.as_str())
                .map(str::to_owned)
        })
        .and_then(|csr| b64url_decode(&csr));
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let mut ca_params = rcgen::CertificateParams::new(vec!["Fake CA".into()]).unwrap();
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    ca_params.not_before = rcgen::date_time_ymd(2024, 1, 1);
    ca_params.not_after = rcgen::date_time_ymd(2035, 1, 1);
    let ca = ca_params.self_signed(&ca_key).unwrap();
    if let Some(der) = der {
        let csr = rustls::pki_types::CertificateSigningRequestDer::from(der.as_slice());
        if let Ok(params) = rcgen::CertificateSigningRequestParams::from_der(&csr) {
            if let Ok(cert) = params.signed_by(&ca, &ca_key) {
                return format!("{}{}", cert.pem(), ca.pem());
            }
        }
    }
    let _ = (ca, ca_key);
    pem_for(fallback)
}

fn pem_for(name: &str) -> String {
    let mut params = rcgen::CertificateParams::new(vec![name.to_owned()]).unwrap();
    params.not_before = rcgen::date_time_ymd(2024, 1, 1);
    params.not_after = rcgen::date_time_ymd(2035, 1, 1);
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = params.self_signed(&key).unwrap();
    format!("{}{}", key.serialize_pem(), cert.pem())
}

fn spawn_http(state: Arc<Mutex<Fakes>>, acme: bool) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let state = Arc::clone(&state);
            let _ = handle_conn(&mut conn, &state, acme, addr);
        }
    });
    addr
}

fn handle_conn(
    conn: &mut TcpStream,
    state: &Mutex<Fakes>,
    acme: bool,
    addr: SocketAddr,
) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 2048];
    let header_end;
    loop {
        let n = conn.read(&mut tmp)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 1024 * 1024 {
            return Ok(());
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut len = 0usize;
    for line in head.lines() {
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            len = v.trim().parse().unwrap_or(0);
        }
    }
    while buf.len() < header_end + len {
        let n = conn.read(&mut tmp)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body =
        String::from_utf8_lossy(&buf[header_end..header_end + len.min(buf.len() - header_end)])
            .to_string();
    let line = head.lines().next().unwrap_or("");
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    let path = target.split('?').next().unwrap_or("/");
    let (status, extra, payload) = if acme {
        acme_response(state, method, path, &body, addr)
    } else {
        cf_response(method, target)
    };
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nReplay-Nonce: n{}\r\nConnection: close\r\n{extra}\r\n{payload}",
        payload.len(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    conn.write_all(resp.as_bytes())?;
    Ok(())
}

fn acme_response(
    state: &Mutex<Fakes>,
    method: &str,
    path: &str,
    body: &str,
    addr: SocketAddr,
) -> (u16, String, String) {
    let base = format!("http://{addr}");
    if path == "/directory" {
        let down = state.lock().unwrap().directory_down;
        if down {
            return (503, String::new(), "down".into());
        }
        let doc = serde_json::json!({
            "newNonce": format!("{base}/new-nonce"),
            "newAccount": format!("{base}/new-account"),
            "newOrder": format!("{base}/new-order"),
            "revokeCert": format!("{base}/revoke"),
        });
        return (200, String::new(), doc.to_string());
    }
    if path == "/new-nonce" {
        return (200, String::new(), String::new());
    }
    if path == "/new-account" {
        return (
            201,
            format!("Location: {base}/acct/1\r\n"),
            r#"{"status":"valid"}"#.into(),
        );
    }
    if path == "/new-order" && method == "POST" {
        let name = jws_json(body)
            .and_then(|v| v["identifiers"][0]["value"].as_str().map(str::to_owned))
            .unwrap_or_else(|| "unknown.example".into());
        let mut g = state.lock().unwrap();
        g.orders += 1;
        if g.reject.iter().any(|item| item == &name) {
            return (
                400,
                String::new(),
                r#"{"type":"urn:ietf:params:acme:error:rejectedIdentifier","detail":"bad name"}"#
                    .into(),
            );
        }
        g.next_id += 1;
        let id = g.next_id;
        let url = format!("{base}/order/{id}");
        g.orders_by_url.push((url.clone(), name.clone(), 0));
        drop(g);
        let doc = serde_json::json!({
            "status": "pending",
            "identifiers": [{"type": "dns", "value": name}],
            "authorizations": [format!("{base}/authz/{id}")],
            "finalize": format!("{base}/finalize/{id}"),
        });
        return (201, format!("Location: {url}\r\n"), doc.to_string());
    }
    if let Some(id) = path.strip_prefix("/authz/") {
        let name = {
            let g = state.lock().unwrap();
            g.orders_by_url
                .iter()
                .find(|(url, _, _)| url.ends_with(&format!("/order/{id}")))
                .map(|(_, name, _)| name.clone())
                .unwrap_or_else(|| "unknown.example".into())
        };
        let doc = serde_json::json!({
            "status": "pending",
            "identifier": {"type": "dns", "value": name},
            "challenges": [{
                "type": "dns-01",
                "status": "pending",
                "token": "token",
                "url": format!("{base}/chal/{id}"),
            }],
        });
        return (200, String::new(), doc.to_string());
    }
    if let Some(id) = path.strip_prefix("/chal/") {
        let slow = {
            let g = state.lock().unwrap();
            let name = g
                .orders_by_url
                .iter()
                .find(|(url, _, _)| url.ends_with(&format!("/order/{id}")))
                .map(|(_, name, _)| name.clone())
                .unwrap_or_default();
            g.slow.iter().any(|item| item == &name)
        };
        if slow {
            std::thread::sleep(Duration::from_secs(2));
        }
        return (
            200,
            String::new(),
            r#"{"type":"dns-01","status":"valid","token":"token","url":"x"}"#.into(),
        );
    }
    if let Some(id) = path.strip_prefix("/order/") {
        let (status, cert) = {
            let mut g = state.lock().unwrap();
            if let Some(item) = g
                .orders_by_url
                .iter_mut()
                .find(|(url, _, _)| url.ends_with(&format!("/order/{id}")))
            {
                if item.2 == 0 {
                    item.2 = 1;
                }
                let status = if item.2 == 1 { "ready" } else { "valid" };
                (status, item.2 >= 2)
            } else {
                ("pending", false)
            }
        };
        let mut doc = serde_json::json!({
            "status": status,
            "authorizations": [format!("{base}/authz/{id}")],
            "finalize": format!("{base}/finalize/{id}"),
        });
        if cert {
            doc["certificate"] = serde_json::json!(format!("{base}/cert/{id}"));
        }
        return (200, String::new(), doc.to_string());
    }
    if let Some(id) = path.strip_prefix("/finalize/") {
        let mut g = state.lock().unwrap();
        if let Some(item) = g
            .orders_by_url
            .iter_mut()
            .find(|(url, _, _)| url.ends_with(&format!("/order/{id}")))
        {
            item.2 = 2;
        }
        let name = g
            .orders_by_url
            .iter()
            .find(|(url, _, _)| url.ends_with(&format!("/order/{id}")))
            .map(|(_, name, _)| name.clone())
            .unwrap_or_default();
        let doc = serde_json::json!({
            "status": "valid",
            "authorizations": [format!("{base}/authz/{id}")],
            "certificate": format!("{base}/cert/{id}"),
            "finalize": format!("{base}/finalize/{id}"),
        });
        g.issued
            .insert(id.to_owned(), chain_for_finalize(body, &name));
        return (200, String::new(), doc.to_string());
    }
    if let Some(id) = path.strip_prefix("/cert/") {
        let (name, wrong) = {
            let g = state.lock().unwrap();
            let name = g
                .orders_by_url
                .iter()
                .find(|(url, _, _)| url.ends_with(&format!("/order/{id}")))
                .map(|(_, name, _)| name.clone())
                .unwrap_or_else(|| "unknown.example".into());
            let wrong = g.wrong.iter().any(|item| item == &name);
            (name, wrong)
        };
        let stored = {
            let g = state.lock().unwrap();
            g.issued.get(id).cloned()
        };
        if let Some(chain) = stored {
            if !wrong {
                return (200, String::new(), chain);
            }
        }
        let issued = if wrong {
            "other.example".to_owned()
        } else {
            name
        };
        return (200, String::new(), pem_for(&issued));
    }
    (404, String::new(), "missing".into())
}

fn cf_response(method: &str, path: &str) -> (u16, String, String) {
    if path.split('?').next() == Some("/client/v4/zones") && method == "GET" {
        if path.contains("name=_acme-challenge") || path.contains("name=example.com") {
            return (
                200,
                String::new(),
                r#"{"success":true,"errors":[],"result":[{"id":"zone1","name":"example.com"}]}"#
                    .into(),
            );
        }
        return (
            200,
            String::new(),
            r#"{"success":true,"errors":[],"result":[]}"#.into(),
        );
    }
    if method == "POST" && path.contains("/dns_records") {
        return (
            200,
            String::new(),
            r#"{"success":true,"errors":[],"result":{"id":"rec1"}}"#.into(),
        );
    }
    if method == "DELETE" {
        return (
            200,
            String::new(),
            r#"{"success":true,"errors":[],"result":{"id":"rec1"}}"#.into(),
        );
    }
    (404, String::new(), "missing".into())
}

#[allow(dead_code)]
struct Gateway {
    child: Child,
    plain: u16,
    tls: u16,
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn write_config(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("gateway.toml");
    std::fs::write(&path, body).unwrap();
    path
}

fn start_gateway(config: &Path, state: &Path) -> Gateway {
    let plain = TcpListener::bind("127.0.0.1:0").unwrap();
    let tls = TcpListener::bind("127.0.0.1:0").unwrap();
    let plain_port = plain.local_addr().unwrap().port();
    let tls_port = tls.local_addr().unwrap().port();
    drop(plain);
    drop(tls);
    let mut command = Command::new(env!("CARGO_BIN_EXE_mjolnir-gateway"));
    command
        .env("STATE_DIRECTORY", state)
        .env("GATEWAY_CONFIG", config)
        .env("MJOLNIR_GATEWAY_RELAY", "off")
        .env("MJOLNIR_TEST_ATTEMPT_BUDGET_SECS", "20")
        .env("MJOLNIR_TEST_PROPAGATION_SECS", "0")
        .env("MJOLNIR_TEST_HTTP_TIMEOUT_MS", "2000")
        .env("MJOLNIR_TEST_ORDER_POLL_MS", "40")
        .env("MJOLNIR_TEST_PASS_INTERVAL_SECS", "1")
        .env_remove("GATEWAY_ACME");
    if let Some(parent) = config.parent() {
        if let Ok(base) = std::fs::read_to_string(parent.join("cf-base")) {
            command.env("MJOLNIR_TEST_CLOUDFLARE_API", base.trim().to_owned());
        }
    }
    let child = command
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(state.join("gw.err")).unwrap())
        .spawn()
        .expect("spawn gateway");
    Gateway {
        child,
        plain: plain_port,
        tls: tls_port,
    }
}

fn wait_plain(port: u16) -> bool {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], port)),
            Duration::from_millis(200),
        )
        .is_ok()
        {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn acme_config(acme: SocketAddr, cf: SocketAddr, dir: &Path, extra: &str) -> String {
    let body = format!(
        r#"
listen = "127.0.0.1:{{plain}}"
listen_tls = "127.0.0.1:{{tls}}"

[[domain]]
suffix = "example.com"
fallthrough = "none"
wildcard = false

[[route]]
apex = "example.com"
subdomain = "a"
backend = "127.0.0.1:9"

[[route]]
apex = "example.com"
subdomain = "fast"
backend = "127.0.0.1:9"

[[route]]
apex = "example.com"
subdomain = "slow"
backend = "127.0.0.1:9"

[acme]
enabled = true
email = "certs@example.com"
directory = "http://{acme}/directory"
cloudflare_api_token_file = "{token}"
{extra}
"#,
        token = dir.join("token").display(),
    );
    std::fs::write(dir.join("cf-base"), format!("http://{cf}/client/v4")).unwrap();
    body
}

#[test]
fn config_check_and_classify_exit_codes() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = write_config(
        dir.path(),
        r#"
listen = "127.0.0.1:1"

[[domain]]
suffix = "example.com"
fallthrough = "iroh"
wildcard = false

[[route]]
apex = "example.com"
subdomain = "a"
backend = "127.0.0.1:9"
"#,
    );
    let bin = env!("CARGO_BIN_EXE_mjolnir-gateway");
    let ok = Command::new(bin)
        .args(["config", "check", "--json", "--config"])
        .arg(&cfg)
        .output()
        .unwrap();
    assert_eq!(
        ok.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let doc: serde_json::Value = serde_json::from_slice(&ok.stdout).unwrap();
    assert_eq!(doc["version"], 1);
    assert!(doc["digest"].as_str().unwrap().len() == 64);
    assert!(doc["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["fqdn"] == "a.example.com"));
    let missing = Command::new(bin)
        .args([
            "config",
            "check",
            "--json",
            "--config",
            "/no/such/gateway.toml",
        ])
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(1));
    assert!(missing.stdout.is_empty());
    assert!(!missing.stderr.is_empty());
    let word = Command::new(bin)
        .args(["config", "classify", "--config"])
        .arg(&cfg)
        .arg("a.example.com")
        .output()
        .unwrap();
    assert_eq!(word.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&word.stdout).trim(), "local");
    let gone = Command::new(bin)
        .args([
            "config",
            "classify",
            "--config",
            "/no/such/gateway.toml",
            "a.example.com",
        ])
        .output()
        .unwrap();
    assert_eq!(gone.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&gone.stdout).trim(), "reject");
}

#[test]
fn fifo_cert_and_unreadable_dropin_do_not_stall() {
    let dir = tempfile::tempdir().unwrap();
    let fifo = dir.path().join("cert.fifo");
    let key = dir.path().join("key.pem");
    std::fs::write(&key, b"not a key").unwrap();
    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let cfg = write_config(
        dir.path(),
        &format!(
            r#"
listen = "127.0.0.1:0"

[[domain]]
suffix = "example.com"
fallthrough = "none"

[[cert]]
host = "a.example.com"
cert = "{}"
key = "{}"
"#,
            fifo.display(),
            key.display()
        ),
    );
    // Port 0 is not a stable advertised address. Use a real port.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let text = std::fs::read_to_string(&cfg)
        .unwrap()
        .replace("127.0.0.1:0", &format!("127.0.0.1:{port}"));
    std::fs::write(&cfg, text).unwrap();
    let state = dir.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mut gw = start_gateway(&cfg, &state);
    assert!(wait_plain(port), "fifo certificate path stalled startup");
    drop(gw.child.kill());

    let dropin = dir.path().join("gateway.d");
    std::fs::create_dir(&dropin).unwrap();
    let bad = dropin.join("bad.toml");
    std::fs::write(&bad, "listen = \"nope\"\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&bad).unwrap().permissions();
        perms.set_mode(0o0);
        std::fs::set_permissions(&bad, perms).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_mjolnir-gateway"))
        .env("STATE_DIRECTORY", &state)
        .env("GATEWAY_CONFIG", &cfg)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output();
    // The process should fail the load. A hang would hit the wait below via spawn.
    let mut child = Command::new(env!("CARGO_BIN_EXE_mjolnir-gateway"))
        .env("STATE_DIRECTORY", &state)
        .env("GATEWAY_CONFIG", &cfg)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let code = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status.code();
        }
        if start.elapsed() > Duration::from_secs(8) {
            let _ = child.kill();
            panic!("unreadable gateway.d did not stop the process");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_ne!(code, Some(0));
    let _ = out;
}

fn orders_of(state: &Mutex<Fakes>) -> u32 {
    state.lock().unwrap().orders
}

fn fill_ports(template: &str, plain: u16, tls: u16) -> String {
    template
        .replace("127.0.0.1:{plain}", &format!("127.0.0.1:{plain}"))
        .replace("127.0.0.1:{tls}", &format!("127.0.0.1:{tls}"))
}

#[cfg(feature = "issuance-test-hooks")]
#[test]
fn one_hanging_order_does_not_stop_the_next_name_or_plain_requests() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("token"), b"token").unwrap();
    let state_dir = dir.path().join("state");
    std::fs::create_dir(&state_dir).unwrap();
    let fakes = Arc::new(Mutex::new(Fakes {
        orders: 0,
        directory_down: false,
        wrong: Vec::new(),
        reject: Vec::new(),
        slow: vec!["slow.example.com".into()],
        orders_by_url: Vec::new(),
        next_id: 0,
        issued: std::collections::HashMap::new(),
    }));
    let acme = spawn_http(Arc::clone(&fakes), true);
    let cf = spawn_http(Arc::clone(&fakes), false);
    let plain = TcpListener::bind("127.0.0.1:0").unwrap();
    let tls = TcpListener::bind("127.0.0.1:0").unwrap();
    let plain_port = plain.local_addr().unwrap().port();
    let tls_port = tls.local_addr().unwrap().port();
    drop(plain);
    drop(tls);
    let body = fill_ports(
        &acme_config(
            acme,
            cf,
            dir.path(),
            "domains = [\"slow.example.com\", \"fast.example.com\"]\n",
        ),
        plain_port,
        tls_port,
    );
    let cfg = write_config(dir.path(), &body);
    let gw = start_gateway(&cfg, &state_dir);
    assert!(
        wait_plain(plain_port),
        "gateway did not accept while an order was slow"
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline && orders_of(&fakes) < 2 {
        assert!(
            TcpStream::connect_timeout(
                &SocketAddr::from(([127, 0, 0, 1], plain_port)),
                Duration::from_millis(200),
            )
            .is_ok(),
            "accept loop stopped during the slow order"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        orders_of(&fakes) >= 2,
        "the name after the slow order was not issued"
    );
    let _ = gw;
}

#[cfg(feature = "issuance-test-hooks")]
#[test]
fn ca_down_at_boot_recovers_without_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("token"), b"token").unwrap();
    let state_dir = dir.path().join("state");
    std::fs::create_dir(&state_dir).unwrap();
    let fakes = Arc::new(Mutex::new(Fakes {
        orders: 0,
        directory_down: true,
        wrong: Vec::new(),
        reject: Vec::new(),
        slow: Vec::new(),
        orders_by_url: Vec::new(),
        next_id: 0,
        issued: std::collections::HashMap::new(),
    }));
    let acme = spawn_http(Arc::clone(&fakes), true);
    let cf = spawn_http(Arc::clone(&fakes), false);
    let plain = TcpListener::bind("127.0.0.1:0").unwrap();
    let tls = TcpListener::bind("127.0.0.1:0").unwrap();
    let plain_port = plain.local_addr().unwrap().port();
    let tls_port = tls.local_addr().unwrap().port();
    drop(plain);
    drop(tls);
    let body = fill_ports(
        &acme_config(acme, cf, dir.path(), "domains = [\"a.example.com\"]\n"),
        plain_port,
        tls_port,
    );
    let cfg = write_config(dir.path(), &body);
    let mut gw = start_gateway(&cfg, &state_dir);
    assert!(wait_plain(plain_port));
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(
        orders_of(&fakes),
        0,
        "a down directory must not place an order"
    );
    fakes.lock().unwrap().directory_down = false;
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && orders_of(&fakes) == 0 {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        orders_of(&fakes) >= 1,
        "issuance did not recover after the CA returned\n{}",
        std::fs::read_to_string(state_dir.join("gw.err")).unwrap_or_default()
    );
    assert!(gw.child.try_wait().unwrap().is_none(), "gateway exited");
}

#[cfg(feature = "issuance-test-hooks")]
#[test]
fn two_sighups_during_an_order_place_one_order() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("token"), b"token").unwrap();
    let state_dir = dir.path().join("state");
    std::fs::create_dir(&state_dir).unwrap();
    let fakes = Arc::new(Mutex::new(Fakes {
        orders: 0,
        directory_down: false,
        wrong: Vec::new(),
        reject: Vec::new(),
        slow: Vec::new(),
        orders_by_url: Vec::new(),
        next_id: 0,
        issued: std::collections::HashMap::new(),
    }));
    let acme = spawn_http(Arc::clone(&fakes), true);
    let cf = spawn_http(Arc::clone(&fakes), false);
    let plain = TcpListener::bind("127.0.0.1:0").unwrap();
    let tls = TcpListener::bind("127.0.0.1:0").unwrap();
    let plain_port = plain.local_addr().unwrap().port();
    let tls_port = tls.local_addr().unwrap().port();
    drop(plain);
    drop(tls);
    let body = fill_ports(
        &acme_config(acme, cf, dir.path(), "domains = [\"a.example.com\"]\n"),
        plain_port,
        tls_port,
    )
    .replace("propagation_secs = 0", "propagation_secs = 3");
    let cfg = write_config(dir.path(), &body);
    let mut gw = start_gateway(&cfg, &state_dir);
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && orders_of(&fakes) == 0 {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(orders_of(&fakes), 1);
    let _ = Command::new("kill")
        .args(["-HUP", &gw.child.id().to_string()])
        .status();
    let _ = Command::new("kill")
        .args(["-HUP", &gw.child.id().to_string()])
        .status();
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!(orders_of(&fakes), 1, "two reloads opened a second order");
    assert!(gw.child.try_wait().unwrap().is_none());
}

#[cfg(feature = "issuance-test-hooks")]
#[test]
fn a_wrong_name_from_the_ca_is_not_stored() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("token"), b"token").unwrap();
    let state_dir = dir.path().join("state");
    std::fs::create_dir(&state_dir).unwrap();
    let fakes = Arc::new(Mutex::new(Fakes {
        orders: 0,
        directory_down: false,
        wrong: vec!["a.example.com".into()],
        reject: Vec::new(),
        slow: Vec::new(),
        orders_by_url: Vec::new(),
        next_id: 0,
        issued: std::collections::HashMap::new(),
    }));
    let acme = spawn_http(Arc::clone(&fakes), true);
    let cf = spawn_http(Arc::clone(&fakes), false);
    let plain = TcpListener::bind("127.0.0.1:0").unwrap();
    let tls = TcpListener::bind("127.0.0.1:0").unwrap();
    let plain_port = plain.local_addr().unwrap().port();
    let tls_port = tls.local_addr().unwrap().port();
    drop(plain);
    drop(tls);
    let body = fill_ports(
        &acme_config(acme, cf, dir.path(), "domains = [\"a.example.com\"]\n"),
        plain_port,
        tls_port,
    );
    let cfg = write_config(dir.path(), &body);
    let mut gw = start_gateway(&cfg, &state_dir);
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline && orders_of(&fakes) == 0 {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_secs(2));
    let bundle = state_dir
        .join("acme")
        .join("names")
        .join("a.example.com")
        .join("bundle.pem");
    assert!(
        !bundle.exists(),
        "a certificate for the wrong name was stored"
    );
    assert!(gw.child.try_wait().ok().flatten().is_none());
}

#[cfg(feature = "issuance-test-hooks")]
#[test]
fn restart_with_a_bad_name_keeps_serving_the_stored_certificate() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("token"), b"token").unwrap();
    let state_dir = dir.path().join("state");
    let mut params = rcgen::CertificateParams::new(vec!["fast.example.com".into()]).unwrap();
    params.not_before = rcgen::date_time_ymd(2024, 1, 1);
    params.not_after = rcgen::date_time_ymd(2035, 1, 1);
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = params.self_signed(&key).unwrap();
    let name_dir = state_dir
        .join("acme")
        .join("names")
        .join("fast.example.com");
    std::fs::create_dir_all(&name_dir).unwrap();
    std::fs::write(
        name_dir.join("bundle.pem"),
        format!("{}{}", key.serialize_pem(), cert.pem()),
    )
    .unwrap();
    let fakes = Arc::new(Mutex::new(Fakes {
        orders: 0,
        directory_down: false,
        wrong: Vec::new(),
        reject: vec!["slow.example.com".into()],
        slow: Vec::new(),
        orders_by_url: Vec::new(),
        next_id: 0,
        issued: std::collections::HashMap::new(),
    }));
    let acme = spawn_http(Arc::clone(&fakes), true);
    let cf = spawn_http(Arc::clone(&fakes), false);
    let plain = TcpListener::bind("127.0.0.1:0").unwrap();
    let tls = TcpListener::bind("127.0.0.1:0").unwrap();
    let plain_port = plain.local_addr().unwrap().port();
    let tls_port = tls.local_addr().unwrap().port();
    drop(plain);
    drop(tls);
    let body = fill_ports(
        &acme_config(
            acme,
            cf,
            dir.path(),
            "domains = [\"slow.example.com\", \"fast.example.com\"]\n",
        ),
        plain_port,
        tls_port,
    );
    let cfg = write_config(dir.path(), &body);
    let mut gw = start_gateway(&cfg, &state_dir);
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut failed = false;
    while Instant::now() < deadline {
        let err = std::fs::read_to_string(state_dir.join("gw.err")).unwrap_or_default();
        failed = err.contains("slow.example.com") && err.contains("failed");
        if failed && orders_of(&fakes) >= 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        failed,
        "bad name was not reported\n{}",
        std::fs::read_to_string(state_dir.join("gw.err")).unwrap_or_default()
    );
    assert!(
        handshake(tls_port, "fast.example.com", cert.der().as_ref()),
        "stored certificate was not served beside the failed name"
    );
    gw.child.kill().unwrap();
    gw.child.wait().unwrap();
    let gw = start_gateway(&cfg, &state_dir);
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut served = false;
    while Instant::now() < deadline {
        if handshake(tls_port, "fast.example.com", cert.der().as_ref()) {
            served = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        served,
        "restart dropped the stored certificate after a bad name\n{}",
        std::fs::read_to_string(state_dir.join("gw.err")).unwrap_or_default()
    );
    let acme_dir = state_dir.join("acme");
    assert!(!acme_dir.join("fullchain.pem").exists());
    assert!(!acme_dir.join("privkey.pem").exists());
    assert!(!acme_dir.join("metadata.json").exists());
    drop(gw);
}

fn handshake(port: u16, host: &str, der: &[u8]) -> bool {
    let mut roots = rustls::RootCertStore::empty();
    if roots
        .add(rustls::pki_types::CertificateDer::from(der.to_vec()))
        .is_err()
    {
        return false;
    }
    let config = std::sync::Arc::new(
        rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    );
    let Ok(mut sock) = TcpStream::connect_timeout(
        &SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(2),
    ) else {
        return false;
    };
    let Ok(name) = rustls::pki_types::ServerName::try_from(host.to_owned()) else {
        return false;
    };
    let Ok(mut conn) = rustls::ClientConnection::new(config, name) else {
        return false;
    };
    let mut stream = rustls::Stream::new(&mut conn, &mut sock);
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: fast.example.com\r\n\r\n")
        .is_ok()
}

#[cfg(feature = "issuance-test-hooks")]
#[test]
fn wildcard_turns_on_when_the_config_is_reloaded() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("token"), b"token").unwrap();
    let state_dir = dir.path().join("state");
    std::fs::create_dir(&state_dir).unwrap();
    let fakes = Arc::new(Mutex::new(Fakes {
        orders: 0,
        directory_down: false,
        wrong: Vec::new(),
        reject: Vec::new(),
        slow: Vec::new(),
        orders_by_url: Vec::new(),
        next_id: 0,
        issued: std::collections::HashMap::new(),
    }));
    let acme = spawn_http(Arc::clone(&fakes), true);
    let cf = spawn_http(Arc::clone(&fakes), false);
    let plain = TcpListener::bind("127.0.0.1:0").unwrap();
    let tls = TcpListener::bind("127.0.0.1:0").unwrap();
    let plain_port = plain.local_addr().unwrap().port();
    let tls_port = tls.local_addr().unwrap().port();
    drop(plain);
    drop(tls);
    let off = fill_ports(&acme_config(acme, cf, dir.path(), ""), plain_port, tls_port);
    let cfg = write_config(dir.path(), &off);
    let gw = start_gateway(&cfg, &state_dir);
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline && orders_of(&fakes) == 0 {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(orders_of(&fakes) >= 1);
    assert!(!fakes
        .lock()
        .unwrap()
        .orders_by_url
        .iter()
        .any(|(_, name, _)| name.starts_with("*.")));
    let on = off.replace("wildcard = false", "wildcard = true");
    std::fs::write(&cfg, on).unwrap();
    let _ = Command::new("kill")
        .args(["-HUP", &gw.child.id().to_string()])
        .status();
    let deadline = Instant::now() + Duration::from_secs(12);
    let mut saw = false;
    while Instant::now() < deadline {
        saw = fakes
            .lock()
            .unwrap()
            .orders_by_url
            .iter()
            .any(|(_, name, _)| name.starts_with("*."));
        if saw {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(saw, "reload did not order the wildcard");
}

#[test]
fn an_expired_1969_certificate_does_not_stop_startup() {
    let dir = tempfile::tempdir().unwrap();
    let mut params = rcgen::CertificateParams::new(vec!["a.example.com".into()]).unwrap();
    params.not_before = rcgen::date_time_ymd(1969, 1, 1);
    params.not_after = rcgen::date_time_ymd(1969, 6, 1);
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = params.self_signed(&key).unwrap();
    let cert_path = dir.path().join("cert.pem");
    let key_path = dir.path().join("key.pem");
    std::fs::write(&cert_path, cert.pem()).unwrap();
    std::fs::write(&key_path, key.serialize_pem()).unwrap();
    let plain = TcpListener::bind("127.0.0.1:0").unwrap();
    let tls_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = plain.local_addr().unwrap().port();
    let tls = tls_listener.local_addr().unwrap().port();
    drop(plain);
    drop(tls_listener);
    let cfg = write_config(
        dir.path(),
        &format!(
            r#"
listen = "127.0.0.1:{port}"
listen_tls = "127.0.0.1:{tls}"

[[domain]]
suffix = "example.com"
fallthrough = "none"

[tls]
cert = "{cert}"
key = "{key}"
"#,
            tls = tls,
            cert = cert_path.display(),
            key = key_path.display(),
        ),
    );
    let state = dir.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let gw = start_gateway(&cfg, &state);
    assert!(
        wait_plain(port),
        "1969 certificate panicked startup\n{}",
        std::fs::read_to_string(state.join("gw.err")).unwrap_or_default()
    );
    drop(gw);
}

#[cfg(feature = "issuance-test-hooks")]
#[test]
fn upgrade_from_a_combined_certificate_completes_a_tls_handshake() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("token"), b"").unwrap();
    let mut params = rcgen::CertificateParams::new(vec!["a.example.com".into()]).unwrap();
    params.not_before = rcgen::date_time_ymd(2024, 1, 1);
    params.not_after = rcgen::date_time_ymd(2035, 1, 1);
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = params.self_signed(&key).unwrap();
    let state = dir.path().join("state");
    let acme = state.join("acme");
    std::fs::create_dir_all(&acme).unwrap();
    std::fs::write(acme.join("fullchain.pem"), cert.pem()).unwrap();
    std::fs::write(acme.join("privkey.pem"), key.serialize_pem()).unwrap();
    let plain = TcpListener::bind("127.0.0.1:0").unwrap();
    let tls = TcpListener::bind("127.0.0.1:0").unwrap();
    let plain_port = plain.local_addr().unwrap().port();
    let tls_port = tls.local_addr().unwrap().port();
    drop(plain);
    drop(tls);
    let cfg = write_config(
        dir.path(),
        &format!(
            r#"
listen = "127.0.0.1:{plain_port}"
listen_tls = "127.0.0.1:{tls_port}"

[[domain]]
suffix = "example.com"
fallthrough = "none"

[[route]]
apex = "example.com"
subdomain = "a"
backend = "127.0.0.1:9"

[acme]
enabled = true
email = "certs@example.com"
cloudflare_api_token_file = "{token}"
"#,
            token = dir.path().join("token").display(),
        ),
    );
    let gw = start_gateway(&cfg, &state);
    assert!(wait_plain(plain_port));
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(rustls::pki_types::CertificateDer::from(cert.der().to_vec()))
        .unwrap();
    let config = std::sync::Arc::new(
        rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    );
    let mut sock = TcpStream::connect(SocketAddr::from(([127, 0, 0, 1], tls_port))).unwrap();
    let name = rustls::pki_types::ServerName::try_from("a.example.com").unwrap();
    let mut conn = rustls::ClientConnection::new(config, name).unwrap();
    let mut stream = rustls::Stream::new(&mut conn, &mut sock);
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: a.example.com\r\n\r\n")
        .expect("combined certificate handshake");
    drop(gw);
}

#[test]
fn cert_issue_refuses_the_daemon_store() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("acme");
    std::fs::create_dir(&out).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_mjolnir-gateway"))
        .args([
            "cert",
            "issue",
            "--email",
            "a@b.example",
            "--domain",
            "a.example.com",
            "--out",
        ])
        .arg(&out)
        .output()
        .unwrap();
    assert_ne!(result.status.code(), Some(0));
    assert!(!out.join("fullchain.pem").exists());
    assert!(!out.join("privkey.pem").exists());
    assert!(!out.join("metadata.json").exists());
}
