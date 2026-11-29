//! Noncompliant WHIP publisher for one release `mjolnir-edge` process.
//!
//! The vendor cap test pushes a fixed `0xfc` Opus payload through the public
//! importer and `Client::publish`, which packetizes with str0m. This does
//! that against the product edge. A loopback proxy adds `Authorization` and
//! `x-mjolnir-root`. RTP goes to the edge, not through the proxy.
//!
//! The meter charges assembled media payload. The product cap is 2_500_000
//! bit/s with a 1s burst (312_500 bytes). A 20_000-byte frame does not fit
//! one RTP packet, so str0m would reject it before the meter. Each hog frame
//! is 1000 bytes, the size the vendor test already delivered to the meter,
//! every 2 ms: 4_000_000 bit/s. The control sends 200 bytes every 20 ms
//! (80_000 bit/s).
//!
//! Pass: the edge log shows `ingest exceeded its cap plus burst` with
//! `cap=2500000` and `session ended` for that leg, the edge pid is still
//! alive, and after that close the edge UDP port still receives the smaller
//! control packets. TIAS and REMB are not the result.

use std::env;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const EXPECTED_EDGE: &str = "ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf";
const HOG_BYTES: usize = 1000;
const CONTROL_BYTES: usize = 200;
const HOG_STEP: Duration = Duration::from_millis(2);
const CONTROL_STEP: Duration = Duration::from_millis(20);

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_env_filter("warn").init();
    let edge_bin = env::var("EDGE_BIN").expect("EDGE_BIN");
    let edge = env::var("EDGE").expect("EDGE");
    let root = env::var("ROOT").expect("ROOT");
    let edge_log = env::var("EDGE_LOG").expect("EDGE_LOG");
    let edge_pid: i32 = std::fs::read_to_string(env::var("EDGE_PID").expect("EDGE_PID"))
        .expect("pid")
        .trim()
        .parse()
        .expect("pid number");
    let media_port: u16 = env::var("MEDIA_PORT").expect("MEDIA_PORT").parse().expect("port");
    let hog_token = read_token("HOG_TOKEN_FILE");
    let control_token = read_token("CONTROL_TOKEN_FILE");
    assert_eq!(sha256(&edge_bin), EXPECTED_EDGE, "refusing a different edge binary");

    let proxy = TcpListener::bind("127.0.0.1:0").await.expect("proxy");
    let proxy_addr = proxy.local_addr().expect("proxy addr");
    tokio::spawn(serve_proxy(proxy, edge, root, hog_token, control_token));

    let hog_frames = Arc::new(AtomicU64::new(0));
    let control_frames = Arc::new(AtomicU64::new(0));
    let hog = spawn_publisher(
        format!("http://{proxy_addr}/whip/cam/hog/cam"),
        HOG_BYTES,
        HOG_STEP,
        true,
        hog_frames.clone(),
    );
    let control = spawn_publisher(
        format!("http://{proxy_addr}/whip/cam/control/cam"),
        CONTROL_BYTES,
        CONTROL_STEP,
        false,
        control_frames.clone(),
    );

    let hog_ended = hog.await.expect("hog task");
    let hog_n = hog_frames.load(Ordering::SeqCst);
    let control_at_close = control_frames.load(Ordering::SeqCst);
    let log_at_close = std::fs::read_to_string(&edge_log).unwrap_or_default();
    let cap_lines = log_at_close.matches("ingest exceeded its cap plus burst").count();
    let rate_limited = log_at_close.matches("RateLimited").count();
    let edge_alive = kill_alive(edge_pid);
    tokio::time::sleep(Duration::from_millis(250)).await;
    let (small, large, sample) = sniff(media_port);
    tokio::time::sleep(Duration::from_millis(400)).await;
    let (small2, large2, sample2) = sniff(media_port);
    let control_after = control_frames.load(Ordering::SeqCst);
    let edge_alive_after = kill_alive(edge_pid);
    let log_after = std::fs::read_to_string(&edge_log).unwrap_or_default();
    let cap_after = log_after.matches("ingest exceeded its cap plus burst").count();

    println!(
        "hog_result={hog_ended:?} hog_frames={hog_n} hog_payload_bytes={} control_frames_at_close={control_at_close} control_frames_after={} control_delta={} cap_lines={cap_lines} cap_lines_after={cap_after} rate_limited_mentions={rate_limited} edge_alive={edge_alive} edge_alive_after={edge_alive_after} udp_small={small} udp_large={large} udp_sample={sample} udp_small_later={small2} udp_large_later={large2} udp_sample_later={sample2}",
        hog_n * HOG_BYTES as u64,
        control_after,
        control_after.saturating_sub(control_at_close),
    );
    control.abort();
    assert!(edge_alive && edge_alive_after, "edge process died");
    assert_eq!(cap_lines, 1, "expected one ingest close, log tail:\n{}", tail(&log_at_close));
    assert_eq!(cap_after, 1, "control was also closed");
    assert!(hog_n * HOG_BYTES as u64 > 312_500, "hog never sent a burst");
    assert!(control_after > control_at_close + 20, "control made no further progress");
    assert!(small >= 15 && small2 >= 10, "edge UDP port stopped receiving control-sized packets");
    assert_eq!(large2, 0, "hog-sized packets still arrived after the close");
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

fn tail(text: &str) -> String {
    text.lines().rev().take(30).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")
}

fn sniff(port: u16) -> (u32, u32, String) {
    let out = Command::new("sudo")
        .args(["-n", "timeout", "--foreground", "2", "tcpdump", "-n", "-l", "-i", "lo", "-c", "80", "udp", "and", "port", &port.to_string()])
        .output();
    let Ok(out) = out else { return (0, 0, "tcpdump-spawn-failed".into()) };
    let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    let mut small = 0;
    let mut large = 0;
    let mut samples = Vec::new();
    for line in text.lines() {
        if !line.contains("UDP") { continue; }
        let Some(len) = line.split("length ").nth(1).and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next()) else {
            continue;
        };
        let Ok(n) = len.parse::<u32>() else { continue };
        if samples.len() < 6 {
            samples.push(n.to_string());
        }
        if (120..700).contains(&n) {
            small += 1;
        } else if n >= 900 {
            large += 1;
        }
    }
    let sample = if samples.is_empty() {
        let head: String = text.lines().take(4).collect::<Vec<_>>().join(" | ");
        format!("none:{head}")
    } else {
        samples.join(",")
    };
    (small, large, sample)
}

fn spawn_publisher(
    url: String,
    frame_len: usize,
    step: Duration,
    stop_when_publish_ends: bool,
    frames: Arc<AtomicU64>,
) -> tokio::task::JoinHandle<String> {
    tokio::spawn(async move {
        let origin = moq_tokio::origin::spawn();
        let route = origin.route("source", moq_net::origin::RouteOptions::default()).expect("route");
        let catalog = moq_mux::catalog::Producer::new(&mut route.broadcast().clone(), Default::default()).expect("catalog");
        let track = route
            .broadcast()
            .unique_track(".opus", catalog.track_info(hang::catalog::PRIORITY.audio))
            .expect("track");
        let config = moq_mux::codec::opus::Config::new(48_000, 2);
        let mut import = moq_mux::codec::opus::Import::new(track, catalog.reserve(), config.into()).expect("import");
        let consumer = origin.consume();
        let broadcast = consumer.request("source", None).await.expect("request");
        let source = moq_mux::Source::new(consumer, broadcast);
        let client = moq_webrtc::client::Client::new(Default::default()).expect("client");
        let url = url.parse().expect("url");
        let mut published = tokio::spawn(async move { client.publish(url, source).await });
        let payload = Bytes::from(vec![0xfc; frame_len]);
        let mut pts = 20_000u64;
        loop {
            tokio::select! {
                res = &mut published => {
                    return format!("{res:?}");
                }
                _ = tokio::time::sleep(step) => {
                    if import.decode(payload.clone(), moq_net::Timestamp::from_micros(pts).ok()).is_err() {
                        return "import decode failed".into();
                    }
                    if import.cut(None).is_err() {
                        return "import cut failed".into();
                    }
                    frames.fetch_add(1, Ordering::SeqCst);
                    pts = pts.saturating_add(step.as_micros() as u64);
                    if !stop_when_publish_ends && frames.load(Ordering::SeqCst) > 10_000 {
                        return "control cap".into();
                    }
                }
            }
        }
    })
}

async fn serve_proxy(listener: TcpListener, edge: String, root: String, hog_token: String, control_token: String) {
    loop {
        let Ok((mut sock, _)) = listener.accept().await else { return };
        let edge = edge.clone();
        let root = root.clone();
        let hog_token = hog_token.clone();
        let control_token = control_token.clone();
        tokio::spawn(async move {
            let req = read_http(&mut sock).await;
            let path = req.split_whitespace().nth(1).unwrap_or("/");
            let token = if path.contains("/hog/") { &hog_token } else { &control_token };
            let body = req.split("\r\n\r\n").nth(1).unwrap_or("");
            let upstream = forward(&edge, path, token, &root, body).await;
            let status = upstream.lines().next().unwrap_or("").to_string();
            eprintln!("proxy {path} body_bytes={} upstream={status}", body.len());
            let _ = sock.write_all(upstream.as_bytes()).await;
        });
    }
}

async fn read_http(sock: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = sock.read(&mut tmp).await.unwrap_or(0);
        if n == 0 { break; }
        buf.extend_from_slice(&tmp[..n]);
        let text = String::from_utf8_lossy(&buf);
        if let Some(header) = text.split("\r\n\r\n").next() {
            let len = header.lines().find_map(|l| {
                let (name, value) = l.split_once(':')?;
                if name.eq_ignore_ascii_case("content-length") { value.trim().parse::<usize>().ok() } else { None }
            });
            if let Some(len) = len {
                let body = text.split("\r\n\r\n").nth(1).map(|s| s.len()).unwrap_or(0);
                if body >= len { break; }
            } else if text.contains("\r\n\r\n") {
                break;
            }
        }
        if buf.len() > 1024 * 1024 { break; }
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
