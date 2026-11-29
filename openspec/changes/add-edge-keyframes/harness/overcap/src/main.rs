//! One bounded over-cap run against release edge `ce5ec678`. Not started here.
//!
//! A loopback proxy adds `Authorization` and `x-mjolnir-root`. The hog WHIP
//! publisher sends 1000-byte `0xfc` frames every 2 ms. The control publisher
//! sends 200-byte frames every 20 ms whose first bytes are `OC` plus a `u64`
//! sequence. A WHEP pull of `control/cam` is the receiver: a new sequence
//! read back from track `0.opus` is delivery. Local import counts, a live
//! task, and UDP writes are not.
//!
//! The run refuses tokens with under 180 s left at start. It has one deadline
//! (`DEADLINE_SECS`, default 40) and stops once the control receiver has made
//! at least 2 s of fresh sequence progress after the cap line, still before
//! either token exp. It does not estimate how far the hog went past the cap.
//!
//! Do not run this until the Framework slot is granted. Do not replace the
//! `ce5ec678` edge binary.

use std::env;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const EXPECTED_EDGE: &str = "ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf";
const HOG_BYTES: usize = 1000;
const CONTROL_BYTES: usize = 200;
const HOG_STEP: Duration = Duration::from_millis(2);
const CONTROL_STEP: Duration = Duration::from_millis(20);
const MIN_TTL: u64 = 180;
const POST_CLOSE: Duration = Duration::from_secs(2);

struct Sessions(Mutex<Vec<String>>);

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_env_filter("warn").init();
    let started = Instant::now();
    let edge_bin = env::var("EDGE_BIN").expect("EDGE_BIN");
    let edge = env::var("EDGE").expect("EDGE");
    let root = env::var("ROOT").expect("ROOT");
    let edge_log = env::var("EDGE_LOG").expect("EDGE_LOG");
    let edge_pid: i32 = std::fs::read_to_string(env::var("EDGE_PID").expect("EDGE_PID"))
        .expect("pid")
        .trim()
        .parse()
        .expect("pid number");
    let hog_token = read_token("HOG_TOKEN_FILE");
    let control_token = read_token("CONTROL_TOKEN_FILE");
    let hog_exp: u64 = env::var("HOG_EXP").expect("HOG_EXP").parse().expect("hog exp");
    let control_exp: u64 = env::var("CONTROL_EXP").expect("CONTROL_EXP").parse().expect("control exp");
    let deadline = Duration::from_secs(env::var("DEADLINE_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(40));
    assert_eq!(sha256(&edge_bin), EXPECTED_EDGE, "refusing a different edge binary");

    let now = unix_now();
    let hog_left = hog_exp.saturating_sub(now);
    let control_left = control_exp.saturating_sub(now);
    println!(
        "t_ms=0 unix={now} hog_exp={hog_exp} hog_ttl_left={hog_left} control_exp={control_exp} control_ttl_left={control_left} deadline_ms={}",
        deadline.as_millis()
    );
    assert!(hog_left >= MIN_TTL && control_left >= MIN_TTL, "token ttl under {MIN_TTL}s at start");
    assert!(deadline.as_secs() + 30 < hog_left.min(control_left), "deadline is not well before exp");

    let sessions = Arc::new(Sessions(Mutex::new(Vec::new())));
    let proxy = TcpListener::bind("127.0.0.1:0").await.expect("proxy");
    let proxy_addr = proxy.local_addr().expect("proxy addr");
    tokio::spawn(serve_proxy(proxy, edge.clone(), root, hog_token.clone(), control_token.clone(), sessions.clone(), started));

    let delivered = Arc::new(AtomicU64::new(0));
    let receiver_log = Arc::new(Mutex::new(String::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let receiver = spawn_receiver(
        format!("http://{proxy_addr}/whep/cam/control/cam"),
        delivered.clone(),
        receiver_log.clone(),
        stop.clone(),
        started,
        deadline,
    );
    let hog = spawn_publisher(format!("http://{proxy_addr}/whip/cam/hog/cam"), HOG_BYTES, HOG_STEP, true);
    let control = spawn_publisher(format!("http://{proxy_addr}/whip/cam/control/cam"), CONTROL_BYTES, CONTROL_STEP, false);

    let cap_at = wait_cap(&edge_log, started, deadline).await;
    let edge_alive = kill_alive(edge_pid);
    let seq_at_cap = delivered.load(Ordering::SeqCst);
    let fresh = wait_fresh(delivered.clone(), seq_at_cap, started, deadline).await;
    while !hog.is_finished() && started.elapsed() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let seq_before_delete = delivered.load(Ordering::SeqCst);
    let control_running = !control.is_finished();
    let hog_ended = hog.is_finished();
    let (hog_id, control_id, whep_id) = session_ids(&sessions);
    let hog_by_control = delete_status(&edge, &hog_id, &control_token).await;
    let hog_by_hog = delete_status(&edge, &hog_id, &hog_token).await;
    let control_by_control = delete_status(&edge, &control_id, &control_token).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let seq_after_delete = delivered.load(Ordering::SeqCst);
    stop.store(true, Ordering::SeqCst);
    let _ = tokio::time::timeout(Duration::from_secs(2), receiver).await;
    let _ = tokio::time::timeout(Duration::from_secs(2), control).await;
    let log = std::fs::read_to_string(&edge_log).unwrap_or_default();
    let cap_lines = log.matches("ingest exceeded its cap plus burst").count();
    println!(
        "t_ms={} cap_at_ms={} seq_at_cap={seq_at_cap} fresh={fresh:?} seq_before_delete={seq_before_delete} seq_after_delete={seq_after_delete} hog_whip={hog_id} control_whip={control_id} control_whep={whep_id} delete_hog_as_control={hog_by_control} delete_hog_as_hog={hog_by_hog} delete_control_as_control={control_by_control} hog_client_finished={hog_ended} control_client_running_before_delete={control_running} cap_lines={cap_lines} edge_alive={edge_alive} edge_alive_after={}",
        started.elapsed().as_millis(),
        cap_at.map(|t| t.as_millis().to_string()).unwrap_or_else(|| "none".into()),
        kill_alive(edge_pid),
    );
    eprintln!("RECEIVER\n{}", receiver_log.lock().expect("log"));
    assert!(cap_at.is_some() && cap_lines == 1, "expected one cap close");
    assert!(edge_alive && kill_alive(edge_pid), "edge process died");
    assert!(hog_ended, "hog publish had not ended");
    assert!(control_running, "control publish was already finished");
    assert_eq!(hog_by_control, 403, "hog session id was not distinct from the control token");
    assert_eq!(hog_by_hog, 204, "hog session id did not belong to the hog token");
    assert_eq!(control_by_control, 204, "control session id did not belong to the control token");
    assert!(fresh.is_some(), "no 2s of fresh control delivery after the cap");
    assert_eq!(seq_after_delete, seq_before_delete, "control sequence still advanced after its session DELETE");
    assert!(started.elapsed() < deadline, "ran past the deadline");
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).expect("clock").as_secs()
}

fn read_token(var: &str) -> String {
    std::fs::read_to_string(env::var(var).unwrap_or_else(|_| panic!("{var}"))).expect("token").trim().to_string()
}

fn sha256(path: &str) -> String {
    let out = Command::new("sha256sum").arg(path).output().expect("sha256sum");
    String::from_utf8_lossy(&out.stdout).split_whitespace().next().unwrap_or("").to_string()
}

fn kill_alive(pid: i32) -> bool {
    Command::new("kill").args(["-0", &pid.to_string()]).status().map(|s| s.success()).unwrap_or(false)
}

async fn wait_cap(path: &str, started: Instant, deadline: Duration) -> Option<Duration> {
    loop {
        if started.elapsed() >= deadline {
            return None;
        }
        let text = std::fs::read_to_string(path).unwrap_or_default();
        if text.matches("ingest exceeded its cap plus burst").count() == 1 {
            return Some(started.elapsed());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_fresh(delivered: Arc<AtomicU64>, seq_at_cap: u64, started: Instant, deadline: Duration) -> Option<(u64, u64)> {
    let mark = Instant::now();
    let mut last_seq = seq_at_cap;
    let mut last_change = Instant::now();
    loop {
        if started.elapsed() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let seq = delivered.load(Ordering::SeqCst);
        if seq != last_seq {
            last_seq = seq;
            last_change = Instant::now();
        }
        if mark.elapsed() >= POST_CLOSE && seq > seq_at_cap && last_change.elapsed() < Duration::from_millis(500) {
            return Some((seq_at_cap, seq));
        }
    }
}

fn session_ids(sessions: &Sessions) -> (String, String, String) {
    let lines = sessions.0.lock().expect("sessions").clone();
    let find = |needle: &str| {
        lines.iter().rev().find(|line| line.contains(needle)).and_then(|line| line.split(" location=/session/").nth(1)).unwrap_or("").to_string()
    };
    (find("whip /whip/cam/hog/cam"), find("whip /whip/cam/control/cam"), find("whep /whep/cam/control/cam"))
}

async fn delete_status(edge: &str, id: &str, token: &str) -> u16 {
    if id.is_empty() {
        return 0;
    }
    let host = edge.trim_start_matches("http://").trim_end_matches('/');
    let mut stream = match tokio::net::TcpStream::connect(host).await {
        Ok(stream) => stream,
        Err(_) => return 0,
    };
    let req = format!("DELETE /session/{id} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n");
    if stream.write_all(req.as_bytes()).await.is_err() {
        return 0;
    }
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out).await;
    let text = String::from_utf8_lossy(&out);
    text.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0)
}

fn spawn_publisher(url: String, frame_len: usize, step: Duration, stop_when_publish_ends: bool) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let origin = moq_tokio::origin::spawn();
        let route = origin.route("source", moq_net::origin::RouteOptions::default()).expect("route");
        let catalog = moq_mux::catalog::Producer::new(&mut route.broadcast().clone(), Default::default()).expect("catalog");
        let track = route.broadcast().unique_track(".opus", catalog.track_info(hang::catalog::PRIORITY.audio)).expect("track");
        let config = moq_mux::codec::opus::Config::new(48_000, 2);
        let mut import = moq_mux::codec::opus::Import::new(track, catalog.reserve(), config.into()).expect("import");
        let consumer = origin.consume();
        let broadcast = consumer.request("source", None).await.expect("request");
        let source = moq_mux::Source::new(consumer, broadcast);
        let client = moq_webrtc::client::Client::new(Default::default()).expect("client");
        let url = url.parse().expect("url");
        let mut published = tokio::spawn(async move { client.publish(url, source).await });
        let mut seq = 0u64;
        let mut pts = 20_000u64;
        loop {
            tokio::select! {
                _ = &mut published => return,
                _ = tokio::time::sleep(step) => {
                    let payload = if stop_when_publish_ends {
                        Bytes::from(vec![0xfc; frame_len])
                    } else {
                        let mut body = vec![0x11; frame_len];
                        body[0] = b'O';
                        body[1] = b'C';
                        body[2..10].copy_from_slice(&seq.to_be_bytes());
                        seq = seq.saturating_add(1);
                        Bytes::from(body)
                    };
                    if import.decode(payload, moq_net::Timestamp::from_micros(pts).ok()).is_err() {
                        return;
                    }
                    if import.cut(None).is_err() {
                        return;
                    }
                    pts = pts.saturating_add(step.as_micros() as u64);
                    if !stop_when_publish_ends && seq > 10_000 {
                        return;
                    }
                }
            }
        }
    })
}

fn spawn_receiver(
    url: String,
    delivered: Arc<AtomicU64>,
    log: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
    started: Instant,
    deadline: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut broadcast = moq_net::broadcast::Info::new().produce();
        let catalog = moq_mux::catalog::Producer::new(&mut broadcast, Default::default()).expect("catalog");
        let consumer = broadcast.consume();
        let client = moq_webrtc::client::Client::new(Default::default()).expect("client");
        let url = url.parse().expect("url");
        let mut pull = tokio::spawn(async move { client.pull(url, &broadcast, &catalog).await });
        let mut track = None;
        let mut highest: Option<u64> = None;
        loop {
            if stop.load(Ordering::SeqCst) || started.elapsed() >= deadline {
                return;
            }
            if track.is_none() {
                if let Ok(found) = consumer.track("0.opus") {
                    track = found.subscribe(None).await.ok();
                }
            }
            tokio::select! {
                _ = &mut pull => return,
                _ = tokio::time::sleep(Duration::from_millis(20)) => {
                    let Some(sub) = track.as_mut() else { continue };
                    let Ok(Some(mut group)) = tokio::time::timeout(Duration::from_millis(20), sub.recv_group()).await.unwrap_or(Ok(None)) else {
                        continue;
                    };
                    while let Ok(Some(frame)) = group.read_frame().await {
                        if let Some(seq) = sequence(&frame.payload) {
                            if highest.map(|seen| seq > seen).unwrap_or(true) {
                                highest = Some(seq);
                                delivered.store(seq, Ordering::SeqCst);
                                let line = format!("t_ms={} seq={seq}\n", started.elapsed().as_millis());
                                log.lock().expect("log").push_str(&line);
                                eprintln!("recv {line}");
                            }
                        }
                    }
                }
            }
        }
    })
}

fn sequence(payload: &[u8]) -> Option<u64> {
    let start = payload.windows(2).position(|w| w == b"OC")?;
    let bytes = payload.get(start + 2..start + 10)?;
    Some(u64::from_be_bytes(bytes.try_into().ok()?))
}

async fn serve_proxy(listener: TcpListener, edge: String, root: String, hog_token: String, control_token: String, sessions: Arc<Sessions>, started: Instant) {
    loop {
        let Ok((mut sock, _)) = listener.accept().await else { return };
        let edge = edge.clone();
        let root = root.clone();
        let hog_token = hog_token.clone();
        let control_token = control_token.clone();
        let sessions = sessions.clone();
        tokio::spawn(async move {
            let req = read_http(&mut sock).await;
            let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
            let kind = if path.starts_with("/whep/") { "whep" } else { "whip" };
            let token = if path.contains("/hog/") { &hog_token } else { &control_token };
            let body = req.split("\r\n\r\n").nth(1).unwrap_or("");
            let upstream = forward(&edge, &path, token, &root, body).await;
            let status = upstream.lines().next().unwrap_or("").to_string();
            let location = header(&upstream, "location").unwrap_or("");
            let location = location.split('?').next().unwrap_or("").trim();
            if location.starts_with("/session/") && !location.contains("eyJ") {
                let line = format!("t_ms={} {kind} {path} status={status} location={location}", started.elapsed().as_millis());
                eprintln!("{line}");
                sessions.0.lock().expect("sessions").push(line);
            } else {
                eprintln!("t_ms={} {kind} {path} status={status} location=absent", started.elapsed().as_millis());
            }
            let _ = sock.write_all(upstream.as_bytes()).await;
        });
    }
}

fn header<'a>(response: &'a str, name: &str) -> Option<&'a str> {
    let headers = response.split("\r\n\r\n").next()?;
    for (key, value) in headers.lines().skip(1).filter_map(|line| line.split_once(':')) {
        if key.eq_ignore_ascii_case(name) {
            return Some(value.trim());
        }
    }
    None
}

#[test]
fn response_location_follows_status_line() {
    assert_eq!(header("HTTP/1.1 201 Created\r\ncontent-length: 0\r\nLocation: /session/test\r\n\r\n", "location"), Some("/session/test"));
    assert_eq!(header("HTTP/1.1 409 Conflict\r\ncontent-length: 0\r\n\r\n", "location"), None);
}

async fn read_http(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = sock.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
        let text = String::from_utf8_lossy(&buf);
        if let Some(header) = text.split("\r\n\r\n").next() {
            let len = header.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                if name.eq_ignore_ascii_case("content-length") { value.trim().parse::<usize>().ok() } else { None }
            });
            if let Some(len) = len {
                let body = text.split("\r\n\r\n").nth(1).map(|s| s.len()).unwrap_or(0);
                if body >= len {
                    break;
                }
            } else if text.contains("\r\n\r\n") {
                break;
            }
        }
        if buf.len() > 1024 * 1024 {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

async fn forward(edge: &str, path: &str, token: &str, root: &str, body: &str) -> String {
    let host = edge.trim_start_matches("http://").trim_end_matches('/');
    let mut stream = tokio::net::TcpStream::connect(host).await.expect("edge");
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/sdp\r\nAccept: application/sdp\r\nAuthorization: Bearer {token}\r\nx-mjolnir-root: {root}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).await.expect("write");
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out).await;
    String::from_utf8_lossy(&out).into_owned()
}
