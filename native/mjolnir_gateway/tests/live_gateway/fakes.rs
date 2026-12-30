//! Stand-in ACME directory and Cloudflare API on loopback.
//!
//! Both are strict. An account, an order or a TXT delete the test did not
//! allow is recorded as a violation and fails the test in `World::finish`.
//! The CA signs the CSR it is sent, so the leaf it returns belongs to the key
//! the gateway made, and the test compares the exact bytes it sees served.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use time::OffsetDateTime;

// ── A small HTTP/1.1 server ──────────────────────────────────────────────────

pub struct Request {
    pub method: String,
    /// Path and query.
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or("/")
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn json(status: u16, body: serde_json::Value) -> Reply {
        Reply::Send(Response {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: body.to_string().into_bytes(),
        })
    }

    pub fn text(status: u16, body: &str) -> Reply {
        Reply::Send(Response {
            status,
            headers: Vec::new(),
            body: body.as_bytes().to_vec(),
        })
    }
}

pub enum Reply {
    Send(Response),
    /// Keep the connection open and never answer.
    Hang,
    /// Send the status and the headers, and never the body.
    Stall(Response),
}

impl Reply {
    fn with_header(mut self, name: &str, value: &str) -> Self {
        if let Reply::Send(response) | Reply::Stall(response) = &mut self {
            response.headers.push((name.to_owned(), value.to_owned()));
        }
        self
    }
}

fn read_request(conn: &mut TcpStream) -> Option<Request> {
    conn.set_read_timeout(Some(Duration::from_secs(30))).ok()?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = conn.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 4 * 1024 * 1024 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split_whitespace();
    let method = first.next()?.to_owned();
    let target = first.next()?.to_owned();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(0);
    while buf.len() < head_end + length {
        let n = conn.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Some(Request {
        method,
        target,
        headers,
        body: buf[head_end..head_end + length].to_vec(),
    })
}

/// Serve `handler` on a loopback port. One thread per connection, one request
/// per connection. The first connection after `stopped` is set closes the port:
/// a run of all tests would hold more open files than a user is allowed.
pub fn serve<F>(stopped: &Arc<AtomicBool>, handler: F) -> SocketAddr
where
    F: Fn(Request) -> Reply + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
    let addr = listener.local_addr().expect("local address");
    let handler = Arc::new(handler);
    let stopped = Arc::clone(stopped);
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            if stopped.load(Ordering::SeqCst) {
                return;
            }
            let Ok(mut conn) = conn else { continue };
            let handler = Arc::clone(&handler);
            std::thread::spawn(move || {
                let Some(request) = read_request(&mut conn) else {
                    return;
                };
                let head_only = request.method == "HEAD";
                // Hold the socket until the client gives up.
                let hold = |conn: &mut TcpStream| {
                    let _ = conn.set_read_timeout(Some(Duration::from_secs(600)));
                    let mut sink = [0u8; 64];
                    while matches!(conn.read(&mut sink), Ok(n) if n > 0) {}
                };
                let reply = handler(request);
                let stalls = matches!(reply, Reply::Stall(_));
                match reply {
                    Reply::Hang => hold(&mut conn),
                    Reply::Send(response) | Reply::Stall(response) => {
                        let mut out = format!(
                            "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                            response.status,
                            response.body.len()
                        );
                        for (name, value) in &response.headers {
                            out.push_str(&format!("{name}: {value}\r\n"));
                        }
                        out.push_str("\r\n");
                        let _ = conn.write_all(out.as_bytes());
                        if stalls {
                            let _ = conn.flush();
                            hold(&mut conn);
                            return;
                        }
                        if !head_only {
                            let _ = conn.write_all(&response.body);
                        }
                        let _ = conn.flush();
                    }
                }
            });
        }
    });
    addr
}

// ── base64url, as ACME uses it ───────────────────────────────────────────────

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub fn b64url_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(B64[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(B64[n as usize & 63] as char);
        }
    }
    out
}

pub fn b64url_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut acc = 0u32;
    let mut bits = 0u32;
    for byte in text.bytes() {
        if byte == b'=' {
            break;
        }
        let value = B64.iter().position(|c| *c == byte)? as u32;
        acc = (acc << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn jws_payload(body: &[u8]) -> serde_json::Value {
    let Ok(doc) = serde_json::from_slice::<serde_json::Value>(body) else {
        return serde_json::Value::Null;
    };
    let payload = doc["payload"].as_str().unwrap_or("");
    b64url_decode(payload)
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or(serde_json::Value::Null)
}

// ── What the test sees and scripts ───────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ev {
    Directory,
    NewAccount,
    NewOrder(String),
    ChallengeReady(String),
    Finalize(String),
    CertFetch(String),
    /// The CA asked the name's own server for the HTTP-01 answer.
    Fetched {
        name: String,
        status: u16,
        body: String,
    },
    Zone {
        name: String,
        token: String,
    },
    TxtCreate {
        id: String,
        fqdn: String,
    },
    TxtDelete {
        id: String,
    },
}

/// A point in an order where the CA can be told to stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    NewOrder,
    ChallengeReady,
    Finalize,
    CertFetch,
    /// The registration. Its name is empty.
    Account,
    /// The Cloudflare zone lookup, by the zone asked for.
    Zone,
}

/// What the CA puts in the leaf for one name.
#[derive(Clone)]
pub struct Leaf {
    pub not_before: OffsetDateTime,
    pub not_after: OffsetDateTime,
    /// Issue for this name instead of the one ordered.
    pub name: Option<String>,
    /// Pad the chain past this many bytes with copies of the CA certificate.
    pub pad_to: usize,
}

impl Default for Leaf {
    fn default() -> Self {
        let now = OffsetDateTime::now_utc();
        Self {
            not_before: now - time::Duration::hours(1),
            not_after: now + time::Duration::days(90),
            name: None,
            pad_to: 0,
        }
    }
}

struct Order {
    name: String,
    /// `pending`, `ready`, `valid` or `invalid`.
    status: &'static str,
    chain: Option<String>,
    /// Why the order turned `invalid`: the last part of the type, the detail.
    error: Option<(String, String)>,
}

#[derive(Default)]
struct Inner {
    events: Vec<(Instant, Ev)>,
    violations: Vec<String>,
    shutdown: bool,

    // The CA.
    directory_down: bool,
    /// An error answer stops after its headers.
    stall_errors: bool,
    /// Status and `Retry-After` for every registration.
    account_error: Option<(u16, Option<String>)>,
    /// Error type and detail of a refused registration.
    account_problem: Option<(String, String)>,
    /// RFC 7638 thumbprints of the keys that were registered.
    thumbprints: Vec<String>,
    accounts_allowed: u32,
    /// Where the CA looks for HTTP-01 answers: the gateway's plain listener.
    validate_at: Option<u16>,
    trusting: bool,
    /// The body the name's server gives in place of the gateway's answer.
    own_answer: HashMap<String, String>,
    /// Error type for a refused validation of this name.
    refuse_validation: HashMap<String, String>,
    /// The authorization is valid from the start.
    authorized: HashSet<String>,
    wildcard_authz: HashSet<String>,
    http_tokens: HashMap<String, String>,
    /// Every order may be placed.
    any_order: bool,
    zone_errors: HashSet<String>,
    orders_allowed: HashMap<String, u32>,
    /// Status and `Retry-After` for a new order of this name.
    order_error: HashMap<String, (u16, Option<String>)>,
    /// The order never leaves `pending`.
    never_ready: HashSet<String>,
    /// Names whose challenge-ready answer carries an empty token.
    empty_ready_token: HashSet<String>,
    /// The order turns `invalid` once the challenge is answered.
    invalid: HashSet<String>,
    leaves: HashMap<String, Leaf>,
    holds: HashSet<(Stage, String)>,
    held: HashSet<(Stage, String)>,
    /// The request at this point is never answered.
    hangs: HashSet<(Stage, String)>,
    orders: Vec<Order>,
    /// DER of every leaf issued, per ordered name, oldest first.
    issued: HashMap<String, Vec<Vec<u8>>>,

    // Cloudflare.
    grants: HashMap<String, Vec<String>>,
    records: HashMap<String, (String, bool)>,
    next_record: u32,
    hang_deletes: bool,
    /// Deleting these records fails with a 500.
    stuck_deletes: HashSet<String>,
}

impl Inner {
    fn http_token(&self, id: usize, name: &str) -> String {
        self.http_tokens
            .get(name)
            .cloned()
            .unwrap_or_else(|| format!("token-http-{id}"))
    }
}

/// RFC 7638, for the P-256 key in the protected header.
fn thumbprint(body: &[u8]) -> Option<String> {
    use sha2::{Digest, Sha256};
    let doc: serde_json::Value = serde_json::from_slice(body).ok()?;
    let header: serde_json::Value =
        serde_json::from_slice(&b64url_decode(doc["protected"].as_str()?)?).ok()?;
    let key = &header["jwk"];
    let canonical = format!(
        r#"{{"crv":{},"kty":{},"x":{},"y":{}}}"#,
        key["crv"], key["kty"], key["x"], key["y"]
    );
    Some(b64url_encode(&Sha256::digest(canonical.as_bytes())))
}

pub struct World {
    inner: Mutex<Inner>,
    changed: Condvar,
    ca_key: rcgen::KeyPair,
    ca_cert: rcgen::Certificate,
    pub ca: SocketAddr,
    pub cf: SocketAddr,
    /// The two ports are closed, or about to be.
    stopped: Arc<AtomicBool>,
}

impl World {
    pub fn new() -> Arc<Self> {
        let ca_key = rcgen::KeyPair::generate().expect("CA key");
        let mut params = rcgen::CertificateParams::new(Vec::<String>::new()).expect("CA params");
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, "Stand-in CA");
        params.not_before = OffsetDateTime::now_utc() - time::Duration::days(1);
        params.not_after = OffsetDateTime::now_utc() + time::Duration::days(3650);
        let ca_cert = params.self_signed(&ca_key).expect("CA certificate");
        let ca_listener = Arc::new(Mutex::new(None::<Arc<World>>));
        let for_ca = Arc::clone(&ca_listener);
        let stopped = Arc::new(AtomicBool::new(false));
        let ca = serve(&stopped, move |request| {
            let world = for_ca.lock().unwrap().clone().expect("world is set");
            world.acme(request)
        });
        let for_cf = Arc::clone(&ca_listener);
        let cf = serve(&stopped, move |request| {
            let world = for_cf.lock().unwrap().clone().expect("world is set");
            world.cloudflare(request)
        });
        let world = Arc::new(Self {
            inner: Mutex::new(Inner {
                accounts_allowed: 1,
                ..Inner::default()
            }),
            changed: Condvar::new(),
            ca_key,
            ca_cert,
            ca,
            cf,
            stopped,
        });
        *ca_listener.lock().unwrap() = Some(Arc::clone(&world));
        world
    }

    pub fn directory_url(&self) -> String {
        format!("http://{}/directory", self.ca)
    }

    pub fn cloudflare_url(&self) -> String {
        format!("http://{}/client/v4", self.cf)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn record(&self, inner: &mut Inner, event: Ev) {
        inner.events.push((Instant::now(), event));
        self.changed.notify_all();
    }

    // ── Scripting ────────────────────────────────────────────────────────────

    /// Let `name` be ordered up to `count` times. Any other order is a violation.
    pub fn allow_orders(&self, name: &str, count: u32) {
        self.lock().orders_allowed.insert(name.to_owned(), count);
    }

    pub fn allow_accounts(&self, count: u32) {
        self.lock().accounts_allowed = count;
    }

    pub fn set_directory_down(&self, down: bool) {
        self.lock().directory_down = down;
    }

    pub fn set_account_error(&self, error: Option<(u16, Option<&str>)>) {
        self.lock().account_error = error.map(|(status, retry)| (status, retry.map(str::to_owned)));
    }

    pub fn set_order_error(&self, name: &str, status: u16, retry_after: Option<&str>) {
        self.lock()
            .order_error
            .insert(name.to_owned(), (status, retry_after.map(str::to_owned)));
    }

    /// The error answers to registrations and orders stop after the headers.
    pub fn stall_errors(&self, stall: bool) {
        self.lock().stall_errors = stall;
    }

    pub fn set_account_problem(&self, kind: &str, detail: &str) {
        self.lock().account_problem = Some((kind.to_owned(), detail.to_owned()));
    }

    pub fn validate_at(&self, port: Option<u16>) {
        self.lock().validate_at = port;
        self.changed.notify_all();
    }

    /// Accept a challenge when there is no gateway to ask for its answer.
    pub fn trust_answers_without_a_gateway(&self) {
        self.lock().trusting = true;
    }

    pub fn set_own_answer(&self, name: &str, body: &str) {
        self.lock()
            .own_answer
            .insert(name.to_owned(), body.to_owned());
    }

    pub fn refuse_validation(&self, name: &str, kind: &str) {
        self.lock()
            .refuse_validation
            .insert(name.to_owned(), kind.to_owned());
    }

    pub fn set_authorized(&self, name: &str) {
        self.lock().authorized.insert(name.to_owned());
    }

    /// The authorization of an order for this exact name says it is a
    /// wildcard's.
    pub fn answer_with_wildcard(&self, name: &str) {
        self.lock().wildcard_authz.insert(name.to_owned());
    }

    pub fn set_http_token(&self, name: &str, token: &str) {
        self.lock()
            .http_tokens
            .insert(name.to_owned(), token.to_owned());
    }

    pub fn allow_any_order(&self) {
        self.lock().any_order = true;
    }

    pub fn set_zone_error(&self, zone: &str, fails: bool) {
        let mut inner = self.lock();
        if fails {
            inner.zone_errors.insert(zone.to_owned());
        } else {
            inner.zone_errors.remove(zone);
        }
    }

    pub fn clear_order_error(&self, name: &str) {
        self.lock().order_error.remove(name);
    }

    pub fn set_empty_ready_token(&self, name: &str) {
        self.lock().empty_ready_token.insert(name.to_owned());
    }

    pub fn set_never_ready(&self, name: &str) {
        self.lock().never_ready.insert(name.to_owned());
    }

    pub fn set_invalid(&self, name: &str) {
        self.lock().invalid.insert(name.to_owned());
    }

    pub fn set_leaf(&self, name: &str, leaf: Leaf) {
        self.lock().leaves.insert(name.to_owned(), leaf);
    }

    /// Stop the order for `name` at `stage` until `release`.
    pub fn hold(&self, stage: Stage, name: &str) {
        self.lock().holds.insert((stage, name.to_owned()));
    }

    pub fn release(&self, stage: Stage, name: &str) {
        self.lock().holds.remove(&(stage, name.to_owned()));
        self.changed.notify_all();
    }

    /// Never answer the request for `name` at `stage`.
    pub fn hang(&self, stage: Stage, name: &str) {
        self.lock().hangs.insert((stage, name.to_owned()));
    }

    pub fn set_hang_deletes(&self, hang: bool) {
        self.lock().hang_deletes = hang;
    }

    /// Deleting exactly these records fails until this is called again.
    pub fn set_stuck_deletes(&self, ids: &[String]) {
        self.lock().stuck_deletes = ids.iter().cloned().collect();
    }

    /// The zones a Cloudflare token can see.
    pub fn grant(&self, token: &str, zones: &[&str]) {
        self.lock().grants.insert(
            token.to_owned(),
            zones.iter().map(|zone| (*zone).to_owned()).collect(),
        );
    }

    /// A TXT record left behind by an earlier process. Returns its id.
    pub fn seed_record(&self, zone: &str, fqdn: &str) -> (String, String) {
        let mut inner = self.lock();
        inner.next_record += 1;
        let id = format!("rec{}", inner.next_record);
        inner.records.insert(id.clone(), (fqdn.to_owned(), false));
        (format!("zone-{zone}"), id)
    }

    // ── Observation ──────────────────────────────────────────────────────────

    pub fn events(&self) -> Vec<Ev> {
        self.lock()
            .events
            .iter()
            .map(|(_, ev)| ev.clone())
            .collect()
    }

    pub fn timed_events(&self) -> Vec<(Instant, Ev)> {
        self.lock().events.clone()
    }

    pub fn count(&self, matches: impl Fn(&Ev) -> bool) -> usize {
        self.lock()
            .events
            .iter()
            .filter(|(_, ev)| matches(ev))
            .count()
    }

    pub fn orders_for(&self, name: &str) -> usize {
        self.count(|ev| matches!(ev, Ev::NewOrder(ordered) if ordered == name))
    }

    /// Wait until `matches` has been seen `count` times.
    pub fn wait_count(&self, what: &str, count: usize, matches: impl Fn(&Ev) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut inner = self.lock();
        loop {
            let seen = inner.events.iter().filter(|(_, ev)| matches(ev)).count();
            if seen >= count {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let events: Vec<Ev> = inner.events.iter().map(|(_, ev)| ev.clone()).collect();
                panic!("timed out waiting for {what} x{count}; saw {seen}. Events: {events:?}");
            }
            inner = self
                .changed
                .wait_timeout(inner, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// Wait until the order for `name` is stopped at `stage`.
    pub fn wait_held(&self, stage: Stage, name: &str) {
        let key = (stage, name.to_owned());
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut inner = self.lock();
        while !inner.held.contains(&key) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let events: Vec<Ev> = inner.events.iter().map(|(_, ev)| ev.clone()).collect();
                panic!("the order for {name} never reached {stage:?}. Events: {events:?}");
            }
            inner = self
                .changed
                .wait_timeout(inner, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// DER of each leaf issued for `name`, oldest first.
    pub fn issued(&self, name: &str) -> Vec<Vec<u8>> {
        self.lock().issued.get(name).cloned().unwrap_or_default()
    }

    /// TXT records that exist and were not deleted.
    pub fn live_records(&self) -> Vec<String> {
        let inner = self.lock();
        let mut ids: Vec<String> = inner
            .records
            .iter()
            .filter(|(_, (_, deleted))| !deleted)
            .map(|(id, _)| id.clone())
            .collect();
        ids.sort();
        ids
    }

    pub fn violations(&self) -> Vec<String> {
        self.lock().violations.clone()
    }

    /// Let every stopped request go, so no thread outlives the test waiting.
    pub fn shutdown(&self) {
        self.lock().shutdown = true;
        self.changed.notify_all();
        self.stopped.store(true, Ordering::SeqCst);
        for port in [self.ca, self.cf] {
            let _ = TcpStream::connect(port);
        }
    }

    // ── The CA ───────────────────────────────────────────────────────────────

    /// Returns `None` when the request must never be answered.
    fn pause(&self, stage: Stage, name: &str) -> Option<()> {
        let key = (stage, name.to_owned());
        let mut inner = self.lock();
        if inner.hangs.contains(&key) {
            return None;
        }
        if inner.holds.contains(&key) {
            inner.held.insert(key.clone());
            self.changed.notify_all();
            while inner.holds.contains(&key) && !inner.shutdown {
                inner = self.changed.wait(inner).unwrap_or_else(|e| e.into_inner());
            }
            inner.held.remove(&key);
        }
        Some(())
    }

    fn acme(&self, request: Request) -> Reply {
        let nonce = format!("nonce{}", self.lock().events.len());
        self.acme_reply(request).with_header("Replay-Nonce", &nonce)
    }

    fn problem(status: u16, kind: &str, retry_after: Option<&str>) -> Reply {
        Self::problem_of(
            status,
            kind,
            "the stand-in CA refused this request",
            retry_after,
        )
    }

    fn cut(reply: Reply, stall: bool) -> Reply {
        match reply {
            Reply::Send(response) if stall => Reply::Stall(response),
            reply => reply,
        }
    }

    fn problem_of(status: u16, kind: &str, detail: &str, retry_after: Option<&str>) -> Reply {
        let reply = Response::json(
            status,
            serde_json::json!({
                "type": format!("urn:ietf:params:acme:error:{kind}"),
                "detail": detail,
                "status": status,
            }),
        );
        match retry_after {
            Some(value) => reply.with_header("Retry-After", value),
            None => reply,
        }
    }

    fn order_json(&self, id: usize, status: &str, with_certificate: bool) -> serde_json::Value {
        let base = format!("http://{}", self.ca);
        let mut doc = serde_json::json!({
            "status": status,
            "authorizations": [format!("{base}/authz/{id}")],
            "finalize": format!("{base}/finalize/{id}"),
        });
        if with_certificate {
            doc["certificate"] = serde_json::json!(format!("{base}/cert/{id}"));
        }
        doc
    }

    fn acme_reply(&self, request: Request) -> Reply {
        let base = format!("http://{}", self.ca);
        let path = request.path().to_owned();
        if path == "/directory" {
            let mut inner = self.lock();
            self.record(&mut inner, Ev::Directory);
            if inner.directory_down {
                return Response::text(503, "the directory is down");
            }
            return Response::json(
                200,
                serde_json::json!({
                    "newNonce": format!("{base}/new-nonce"),
                    "newAccount": format!("{base}/new-account"),
                    "newOrder": format!("{base}/new-order"),
                    "revokeCert": format!("{base}/revoke"),
                }),
            );
        }
        if path == "/new-nonce" {
            return Response::text(200, "");
        }
        if path == "/new-account" {
            {
                let mut inner = self.lock();
                self.record(&mut inner, Ev::NewAccount);
            }
            if self.pause(Stage::Account, "").is_none() {
                return Reply::Hang;
            }
            let mut inner = self.lock();
            inner.thumbprints.extend(thumbprint(&request.body));
            let seen = inner
                .events
                .iter()
                .filter(|(_, ev)| *ev == Ev::NewAccount)
                .count() as u32;
            if seen > inner.accounts_allowed {
                let allowed = inner.accounts_allowed;
                inner.violations.push(format!(
                    "registration {seen} at the CA; the test allows {allowed}"
                ));
            }
            if let Some((status, retry)) = inner.account_error.clone() {
                if let Some((kind, detail)) = &inner.account_problem {
                    return Self::problem_of(status, kind, detail, retry.as_deref());
                }
                let reply = Self::problem(status, "rateLimited", retry.as_deref());
                return Self::cut(reply, inner.stall_errors);
            }
            return Response::json(201, serde_json::json!({"status": "valid"}))
                .with_header("Location", &format!("{base}/acct/1"));
        }
        if path == "/new-order" {
            let name = jws_payload(&request.body)["identifiers"][0]["value"]
                .as_str()
                .unwrap_or("?")
                .to_owned();
            let id = {
                let mut inner = self.lock();
                self.record(&mut inner, Ev::NewOrder(name.clone()));
                let seen = inner
                    .events
                    .iter()
                    .filter(|(_, ev)| *ev == Ev::NewOrder(name.clone()))
                    .count() as u32;
                let allowed = inner.orders_allowed.get(&name).copied().unwrap_or(0);
                if seen > allowed && !inner.any_order {
                    inner.violations.push(format!(
                        "order {seen} for {name}; the test allows {allowed}"
                    ));
                    return Self::problem(403, "rejectedIdentifier", None);
                }
                if let Some((status, retry)) = inner.order_error.get(&name).cloned() {
                    let kind = match status {
                        500 => "serverInternal",
                        _ => "rateLimited",
                    };
                    let reply = Self::problem(status, kind, retry.as_deref());
                    let stall = inner.stall_errors;
                    drop(inner);
                    // Held here, not even its headers were sent.
                    if self.pause(Stage::NewOrder, &name).is_none() {
                        return Reply::Hang;
                    }
                    return Self::cut(reply, stall);
                }
                let order = Order {
                    name: name.clone(),
                    status: if inner.authorized.contains(&name) {
                        "ready"
                    } else {
                        "pending"
                    },
                    chain: None,
                    error: None,
                };
                inner.orders.push(order);
                inner.orders.len() - 1
            };
            if self.pause(Stage::NewOrder, &name).is_none() {
                return Reply::Hang;
            }
            return Response::json(201, self.order_json(id, "pending", false))
                .with_header("Location", &format!("{base}/order/{id}"));
        }
        let Some((kind, id)) = path
            .trim_start_matches('/')
            .split_once('/')
            .and_then(|(kind, id)| Some((kind, id.parse::<usize>().ok()?)))
        else {
            return Response::text(404, "no such resource");
        };
        let Some(name) = self.lock().orders.get(id).map(|order| order.name.clone()) else {
            return Response::text(404, "no such order");
        };
        match kind {
            "authz" => {
                // A wildcard is authorized through its base name.
                let (value, wildcard) = match name.strip_prefix("*.") {
                    Some(rest) => (rest.to_owned(), true),
                    None => (name.clone(), self.lock().wildcard_authz.contains(&name)),
                };
                let (authorized, token) = {
                    let inner = self.lock();
                    (
                        inner.authorized.contains(&name),
                        inner.http_token(id, &name),
                    )
                };
                if authorized {
                    let mut authz = serde_json::json!({
                        "status": "valid",
                        "identifier": {"type": "dns", "value": value},
                        "challenges": [],
                    });
                    // RFC 8555: present and true for a wildcard, else absent.
                    if wildcard {
                        authz["wildcard"] = true.into();
                    }
                    return Response::json(200, authz);
                }
                Response::json(
                    200,
                    serde_json::json!({
                        "status": "pending",
                        "identifier": {"type": "dns", "value": value},
                        "wildcard": wildcard,
                        "challenges": [
                            {"type": "dns-01", "status": "pending", "token": "token-dns",
                             "url": format!("{base}/chal/{id}")},
                            {"type": "http-01", "status": "pending", "token": token,
                             "url": format!("{base}/http/{id}")},
                            {"type": "dns-persist-01", "status": "pending",
                             "url": format!("{base}/chal/{id}/persist"),
                             "issuer-domain-names": [value]},
                        ],
                    }),
                )
            }
            "chal" => {
                {
                    let mut inner = self.lock();
                    self.record(&mut inner, Ev::ChallengeReady(name.clone()));
                }
                if self.pause(Stage::ChallengeReady, &name).is_none() {
                    return Reply::Hang;
                }
                let mut inner = self.lock();
                let never = inner.never_ready.contains(&name);
                let invalid = inner.invalid.contains(&name);
                let token = if inner.empty_ready_token.contains(&name) {
                    ""
                } else {
                    "token-dns"
                };
                if let Some(order) = inner.orders.get_mut(id) {
                    if invalid {
                        order.status = "invalid";
                    } else if !never {
                        order.status = "ready";
                    }
                }
                Response::json(
                    200,
                    serde_json::json!({
                        "type": "dns-01", "status": "processing", "token": token,
                        "url": format!("{base}/chal/{id}"),
                    }),
                )
            }
            "http" => {
                {
                    let mut inner = self.lock();
                    self.record(&mut inner, Ev::ChallengeReady(name.clone()));
                }
                if self.pause(Stage::ChallengeReady, &name).is_none() {
                    return Reply::Hang;
                }
                let token = self.lock().http_token(id, &name);
                let error = self.validate(&name, &token);
                let mut inner = self.lock();
                let never = inner.never_ready.contains(&name);
                let invalid = inner.invalid.contains(&name);
                let shown = if inner.empty_ready_token.contains(&name) {
                    String::new()
                } else {
                    token
                };
                if let Some(order) = inner.orders.get_mut(id) {
                    if invalid || error.is_some() {
                        order.status = "invalid";
                        order.error = error;
                    } else if !never {
                        order.status = "ready";
                    }
                }
                Response::json(
                    200,
                    serde_json::json!({
                        "type": "http-01", "status": "processing", "token": shown,
                        "url": format!("{base}/http/{id}"),
                    }),
                )
            }
            "order" => {
                let inner = self.lock();
                let order = &inner.orders[id];
                let mut doc = self.order_json(id, order.status, order.chain.is_some());
                if order.status == "invalid" {
                    let (kind, detail) = order.error.clone().unwrap_or_else(|| {
                        (
                            "unauthorized".into(),
                            "the stand-in CA could not validate this name".into(),
                        )
                    });
                    doc["error"] = serde_json::json!({
                        "type": format!("urn:ietf:params:acme:error:{kind}"),
                        "detail": detail,
                    });
                }
                Response::json(200, doc)
            }
            "finalize" => {
                {
                    let mut inner = self.lock();
                    self.record(&mut inner, Ev::Finalize(name.clone()));
                }
                if self.pause(Stage::Finalize, &name).is_none() {
                    return Reply::Hang;
                }
                let csr = jws_payload(&request.body)["csr"]
                    .as_str()
                    .and_then(b64url_decode)
                    .unwrap_or_default();
                let leaf = self.lock().leaves.get(&name).cloned().unwrap_or_default();
                let (der, chain) = match self.sign(&csr, &name, &leaf) {
                    Ok(signed) => signed,
                    Err(reason) => {
                        self.lock()
                            .violations
                            .push(format!("the CSR for {name} could not be signed: {reason}"));
                        return Self::problem(400, "badCSR", None);
                    }
                };
                let mut inner = self.lock();
                inner.issued.entry(name.clone()).or_default().push(der);
                if let Some(order) = inner.orders.get_mut(id) {
                    order.status = "valid";
                    order.chain = Some(chain);
                }
                Response::json(200, self.order_json(id, "valid", true))
            }
            "cert" => {
                {
                    let mut inner = self.lock();
                    self.record(&mut inner, Ev::CertFetch(name.clone()));
                }
                if self.pause(Stage::CertFetch, &name).is_none() {
                    return Reply::Hang;
                }
                let chain = self.lock().orders[id].chain.clone().unwrap_or_default();
                Reply::Send(Response {
                    status: 200,
                    headers: vec![(
                        "Content-Type".into(),
                        "application/pem-certificate-chain".into(),
                    )],
                    body: chain.into_bytes(),
                })
            }
            _ => Response::text(404, "no such resource"),
        }
    }

    /// Ask the name's server for the answer to its challenge, as a CA does.
    /// `None` when it is the right one.
    fn validate(&self, name: &str, token: &str) -> Option<(String, String)> {
        let (refuse, own, want) = {
            let inner = self.lock();
            let keys = inner.thumbprints.iter();
            (
                inner.refuse_validation.get(name).cloned(),
                inner.own_answer.get(name).cloned(),
                keys.map(|key| format!("{token}.{key}")).collect::<Vec<_>>(),
            )
        };
        if let Some(kind) = refuse {
            return Some((kind, "the stand-in CA was told to refuse".into()));
        }
        let port = {
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut inner = self.lock();
            loop {
                if let Some(port) = inner.validate_at {
                    break port;
                }
                if inner.trusting {
                    return None;
                }
                if Instant::now() >= deadline || inner.shutdown {
                    return Some(("connection".into(), "no server".into()));
                }
                inner = self
                    .changed
                    .wait_timeout(inner, Duration::from_millis(100))
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
        };
        let path = format!("/.well-known/acme-challenge/{token}");
        let (status, body) = match own {
            Some(body) => (200, body),
            None => crate::harness::http_path(port, "GET", name, &path)
                .map(|(status, _, body)| (status, body))
                .unwrap_or((0, String::new())),
        };
        let mut inner = self.lock();
        self.record(
            &mut inner,
            Ev::Fetched {
                name: name.to_owned(),
                status,
                body: body.clone(),
            },
        );
        // An account the test seeded was never registered here.
        let right = if want.is_empty() {
            body.strip_prefix(token)
                .and_then(|rest| rest.strip_prefix('.'))
                .is_some_and(|key| key.len() == 43)
        } else {
            want.contains(&body)
        };
        if status == 200 && right {
            return None;
        }
        Some((
            "unauthorized".into(),
            format!("the server of {name} answered {status} {body:?}"),
        ))
    }

    /// Sign the submitted CSR. The leaf carries the CSR's public key.
    fn sign(&self, csr_der: &[u8], name: &str, leaf: &Leaf) -> Result<(Vec<u8>, String), String> {
        let csr = rustls::pki_types::CertificateSigningRequestDer::from(csr_der.to_vec());
        let mut request =
            rcgen::CertificateSigningRequestParams::from_der(&csr).map_err(|e| e.to_string())?;
        let requested: Vec<String> = request
            .params
            .subject_alt_names
            .iter()
            .filter_map(|san| match san {
                rcgen::SanType::DnsName(dns) => Some(dns.as_str().to_owned()),
                _ => None,
            })
            .collect();
        if requested != [name.to_owned()] {
            return Err(format!(
                "the CSR names {requested:?}, the order names {name}"
            ));
        }
        if let Some(other) = &leaf.name {
            request.params.subject_alt_names = vec![rcgen::SanType::DnsName(
                other
                    .clone()
                    .try_into()
                    .map_err(|_| "bad name".to_owned())?,
            )];
        }
        request.params.not_before = leaf.not_before;
        request.params.not_after = leaf.not_after;
        let cert = request
            .signed_by(&self.ca_cert, &self.ca_key)
            .map_err(|e| e.to_string())?;
        let mut chain = format!("{}{}", cert.pem(), self.ca_cert.pem());
        while chain.len() < leaf.pad_to {
            chain.push_str(&self.ca_cert.pem());
        }
        Ok((cert.der().to_vec(), chain))
    }

    // ── Cloudflare ───────────────────────────────────────────────────────────

    fn cloudflare(&self, request: Request) -> Reply {
        let token = request
            .header("Authorization")
            .and_then(|value| value.strip_prefix("Bearer "))
            .unwrap_or("")
            .to_owned();
        let path = request.path().to_owned();
        let ok = |result: serde_json::Value| {
            Response::json(
                200,
                serde_json::json!({"success": true, "errors": [], "result": result}),
            )
        };
        if request.method == "GET" && path == "/client/v4/zones" {
            let name = request
                .target
                .split_once('?')
                .map(|(_, query)| query)
                .unwrap_or("")
                .split('&')
                .find_map(|pair| pair.strip_prefix("name="))
                .unwrap_or("")
                .to_owned();
            let mut inner = self.lock();
            self.record(
                &mut inner,
                Ev::Zone {
                    name: name.clone(),
                    token: token.clone(),
                },
            );
            if inner.zone_errors.contains(&name) {
                return Response::json(
                    500,
                    serde_json::json!({"success": false, "errors": [{"message": "zone lookup"}], "result": null}),
                );
            }
            drop(inner);
            if self.pause(Stage::Zone, &name).is_none() {
                return Reply::Hang;
            }
            let inner = self.lock();
            let visible = inner
                .grants
                .get(&token)
                .is_some_and(|zones| zones.contains(&name));
            return if visible {
                ok(serde_json::json!([{"id": format!("zone-{name}"), "name": name}]))
            } else {
                ok(serde_json::json!([]))
            };
        }
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        // client / v4 / zones / <zone> / dns_records [/ <record>]
        if parts.len() >= 5 && parts[2] == "zones" && parts[4] == "dns_records" {
            let zone = parts[3].trim_start_matches("zone-").to_owned();
            let mut inner = self.lock();
            let visible = inner
                .grants
                .get(&token)
                .is_some_and(|zones| zones.contains(&zone));
            if !visible {
                inner.violations.push(format!(
                    "{} {path} with a token that cannot see {zone}",
                    request.method
                ));
                return Response::json(
                    403,
                    serde_json::json!({"success": false, "errors": [{"message": "forbidden"}], "result": null}),
                );
            }
            if request.method == "POST" && parts.len() == 5 {
                let body: serde_json::Value =
                    serde_json::from_slice(&request.body).unwrap_or_default();
                let fqdn = body["name"].as_str().unwrap_or("").to_owned();
                inner.next_record += 1;
                let id = format!("rec{}", inner.next_record);
                inner.records.insert(id.clone(), (fqdn.clone(), false));
                self.record(
                    &mut inner,
                    Ev::TxtCreate {
                        id: id.clone(),
                        fqdn,
                    },
                );
                return ok(serde_json::json!({"id": id}));
            }
            if request.method == "DELETE" && parts.len() == 6 {
                let id = parts[5].to_owned();
                self.record(&mut inner, Ev::TxtDelete { id: id.clone() });
                if inner.hang_deletes {
                    return Reply::Hang;
                }
                if inner.stuck_deletes.contains(&id) {
                    return Response::json(
                        500,
                        serde_json::json!({"success": false, "errors": [{"message": "stuck"}], "result": null}),
                    );
                }
                match inner.records.get_mut(&id) {
                    Some((_, deleted)) if !*deleted => *deleted = true,
                    Some(_) => inner
                        .violations
                        .push(format!("TXT record {id} was deleted twice")),
                    None => inner
                        .violations
                        .push(format!("delete of {id}, a TXT record nobody created")),
                }
                return ok(serde_json::json!({"id": id}));
            }
        }
        self.lock().violations.push(format!(
            "unexpected Cloudflare call {} {path}",
            request.method
        ));
        Response::text(404, "no such endpoint")
    }
}
