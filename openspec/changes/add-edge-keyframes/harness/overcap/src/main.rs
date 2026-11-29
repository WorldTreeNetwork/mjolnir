//! One bounded over-cap run against release edge `ce5ec678`. Not started here.
//!
//! A loopback proxy adds `Authorization` and `x-mjolnir-root`. The control
//! publisher starts first and sends 200-byte Opus frames every 20 ms. Byte 0
//! stays the TOC `0xfc` (fullband, 20 ms, stereo, one frame). Bytes 1..11 are
//! `OC` plus a big-endian `u64` sequence. A WHEP pull of `control/cam` is the
//! receiver. It starts only after the control session id exists. A body
//! containing `"not_started"` or `"codec_unavailable"` is kept (`status=` and
//! `body=`) and retried at most four times inside the deadline. The hog
//! starts only after that receiver has read a sequence. A new sequence on
//! track `0.opus` is delivery. Local import counts, a live task, and UDP
//! writes are not. The pinned client may not surface the hog RTP close inside
//! the deadline, so the hog task ending is recorded and not required.
//!
//! The run refuses tokens with under 180 s left at start. It has one deadline
//! (`DEADLINE_SECS`, default 40). `CONTROL_ONLY` defaults on: prove the control
//! receiver's delivered counter, then return. The hog starts only when
//! `CONTROL_ONLY=0`, after that counter has already moved.
//!
//! `Client::publish` reads the local catalog. The edge builds a new catalog
//! from RTP. A VP8 rendition is not in that catalog until a real keyframe
//! arrives, so a hint with no frame leaves WHEP waiting. `whep::resolve`
//! bounds that wait at 5 s and the edge returns `{"error":"not_started"}`.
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
const PRE_HOG: Duration = Duration::from_secs(12);
const OPUS_TOC: u8 = 0xfc;
/// Vendor `keyframe_publishes_catalog_dimensions` payload: 320×240 keyframe.
const VP8_KEYFRAME: &[u8] = &[0x10, 0x00, 0x00, 0x9d, 0x01, 0x2a, 0x40, 0x01, 0xf0, 0x00];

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
    let control_only = env::var("CONTROL_ONLY").ok().as_deref() != Some("0");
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

    if env::var("HANG_CONTROL").ok().as_deref() == Some("1") {
        hang_hog(started, deadline, edge, edge_log, edge_pid, root, hog_token, control_token).await;
        return;
    }

    let sessions = Arc::new(Sessions(Mutex::new(Vec::new())));
    let proxy = TcpListener::bind("127.0.0.1:0").await.expect("proxy");
    let proxy_addr = proxy.local_addr().expect("proxy addr");
    tokio::spawn(serve_proxy(proxy, edge.clone(), root, hog_token.clone(), control_token.clone(), sessions.clone(), started));

    let delivered = Arc::new(AtomicU64::new(0));
    let saw = Arc::new(AtomicBool::new(false));
    let receiver_log = Arc::new(Mutex::new(String::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let control = spawn_publisher(format!("http://{proxy_addr}/whip/cam/control/cam"), CONTROL_BYTES, CONTROL_STEP, false);
    let control_ready = wait_pred(started, deadline, PRE_HOG, || session_ids(&sessions).1.is_empty()).await;
    let receiver = spawn_receiver(
        format!("http://{proxy_addr}/whep/cam/control/cam"),
        delivered.clone(),
        saw.clone(),
        receiver_log.clone(),
        stop.clone(),
        sessions.clone(),
        started,
        deadline,
    );
    let delivered_ready = wait_pred(started, deadline, PRE_HOG, || !saw.load(Ordering::SeqCst)).await;
    let seq_before_hog = delivered.load(Ordering::SeqCst);
    let whep_before_hog = last_whep_error(&sessions);
    if control_only || !delivered_ready {
        let (hog_id, control_id, whep_id) = session_ids(&sessions);
        println!(
            "t_ms={} control_only={control_only} control_session={control_ready} delivered={delivered_ready} seq={seq_before_hog} control_whip={control_id} control_whep={whep_id} hog_whip={hog_id} whep={whep_before_hog}",
            started.elapsed().as_millis()
        );
        eprintln!("RECEIVER\n{}", receiver_log.lock().expect("log"));
        stop.store(true, Ordering::SeqCst);
        assert!(control_ready, "control session id missing");
        assert!(delivered_ready, "no control delivery ({whep_before_hog})");
        return;
    }
    let hog = spawn_publisher(format!("http://{proxy_addr}/whip/cam/hog/cam"), HOG_BYTES, HOG_STEP, true);

    let cap_at = wait_cap(&edge_log, started, deadline).await;
    let edge_alive = kill_alive(edge_pid);
    let seq_at_cap = delivered.load(Ordering::SeqCst);
    let fresh = wait_fresh(delivered.clone(), saw.clone(), seq_at_cap, started, deadline).await;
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
        "t_ms={} cap_at_ms={} seq_before_hog={seq_before_hog} seq_at_cap={seq_at_cap} fresh={fresh:?} seq_before_delete={seq_before_delete} seq_after_delete={seq_after_delete} hog_whip={hog_id} control_whip={control_id} control_whep={whep_id} whep_error={whep_before_hog} delete_hog_as_control={hog_by_control} delete_hog_as_hog={hog_by_hog} delete_control_as_control={control_by_control} hog_client_finished={hog_ended} control_client_running_before_delete={control_running} cap_lines={cap_lines} edge_alive={edge_alive} edge_alive_after={}",
        started.elapsed().as_millis(),
        cap_at.map(|t| t.as_millis().to_string()).unwrap_or_else(|| "none".into()),
        kill_alive(edge_pid),
    );
    eprintln!("RECEIVER\n{}", receiver_log.lock().expect("log"));
    assert!(cap_at.is_some() && cap_lines == 1, "expected one cap close");
    assert!(edge_alive && kill_alive(edge_pid), "edge process died");
    assert!(control_running, "control publish was already finished");
    assert_eq!(hog_by_control, 403, "hog session id was not distinct from the control token");
    assert_eq!(hog_by_hog, 204, "hog session id did not belong to the hog token");
    assert_eq!(control_by_control, 204, "control session id did not belong to the control token");
    assert!(fresh.is_some(), "no 2s of fresh control delivery after the cap");
    assert_eq!(seq_after_delete, seq_before_delete, "control sequence still advanced after its session DELETE");
    assert!(started.elapsed() < deadline, "ran past the deadline");
}

fn postcap_verdict(text: &str) -> &'static str {
    match text.trim() {
        "ok" => "ok",
        "fail" => "fail",
        _ => "none",
    }
}

async fn hang_hog(
    started: Instant,
    deadline: Duration,
    edge: String,
    edge_log: String,
    edge_pid: i32,
    root: String,
    hog_token: String,
    control_token: String,
) {
    let control_id = env::var("CONTROL_SESSION").expect("CONTROL_SESSION");
    let postcap_path = env::var("POSTCAP_FILE").expect("POSTCAP_FILE");
    let sessions = Arc::new(Sessions(Mutex::new(Vec::new())));
    let proxy = TcpListener::bind("127.0.0.1:0").await.expect("proxy");
    let proxy_addr = proxy.local_addr().expect("proxy addr");
    tokio::spawn(serve_proxy(
        proxy,
        edge.clone(),
        root,
        hog_token.clone(),
        control_token.clone(),
        sessions.clone(),
        started,
    ));
    let hog = spawn_publisher(format!("http://{proxy_addr}/whip/cam/hog/cam"), HOG_BYTES, HOG_STEP, true);
    let mut hog_id = String::new();
    let mut cap_at = None;
    let mut verdict = "none";
    loop {
        if started.elapsed() >= deadline {
            break;
        }
        if hog_id.is_empty() {
            hog_id = session_ids(&sessions).0;
            if !hog_id.is_empty() {
                println!("t_ms={} hog_session={hog_id}", started.elapsed().as_millis());
            }
        }
        if cap_at.is_none() {
            let text = std::fs::read_to_string(&edge_log).unwrap_or_default();
            if text.matches("ingest exceeded its cap plus burst").count() == 1 {
                cap_at = Some(started.elapsed());
                println!("t_ms={} cap_lines=1", started.elapsed().as_millis());
            }
        }
        if cap_at.is_some() {
            if let Ok(text) = std::fs::read_to_string(&postcap_path) {
                let next = postcap_verdict(&text);
                if next != "none" {
                    verdict = next;
                    break;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let edge_alive = kill_alive(edge_pid);
    let hog_ended = hog.is_finished();
    let hog_by_control = delete_status(&edge, &hog_id, &control_token).await;
    let hog_by_hog = delete_status(&edge, &hog_id, &hog_token).await;
    let control_by_control = delete_status(&edge, &control_id, &control_token).await;
    let control_by_hog = delete_status(&edge, &control_id, &hog_token).await;
    let log = std::fs::read_to_string(&edge_log).unwrap_or_default();
    let cap_lines = log.matches("ingest exceeded its cap plus burst").count();
    println!(
        "t_ms={} cap_at_ms={} cap_lines={cap_lines} postcap={verdict} hog_whip={hog_id} control_whip={control_id} delete_hog_as_control={hog_by_control} delete_hog_as_hog={hog_by_hog} delete_control_as_control={control_by_control} delete_control_as_hog={control_by_hog} hog_client_finished={hog_ended} edge_alive={edge_alive} limit=cap_line_names_no_broadcast_and_delete_204_matches_a_tombstone",
        started.elapsed().as_millis(),
        cap_at.map(|t| t.as_millis().to_string()).unwrap_or_else(|| "none".into()),
    );
    assert!(cap_at.is_some() && cap_lines == 1, "expected one cap close");
    assert_eq!(verdict, "ok", "control frames did not advance after the cap line");
    assert!(edge_alive, "edge process died");
    assert_eq!(hog_by_control, 403, "hog session id was not distinct from the control token");
    assert_eq!(hog_by_hog, 204, "hog session id did not belong to the hog token");
    assert_eq!(control_by_control, 204, "control session id did not belong to the publisher token");
    assert_eq!(control_by_hog, 403, "control session id was not distinct from the hog token");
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

async fn wait_pred(started: Instant, deadline: Duration, limit: Duration, mut waiting: impl FnMut() -> bool) -> bool {
    loop {
        if !waiting() {
            return true;
        }
        if started.elapsed() >= deadline || started.elapsed() >= limit {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_fresh(delivered: Arc<AtomicU64>, saw: Arc<AtomicBool>, seq_at_cap: u64, started: Instant, deadline: Duration) -> Option<(u64, u64)> {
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
        if mark.elapsed() >= POST_CLOSE && saw.load(Ordering::SeqCst) && seq > seq_at_cap && last_change.elapsed() < Duration::from_millis(500) {
            return Some((seq_at_cap, seq));
        }
    }
}

fn last_whep_error(sessions: &Sessions) -> String {
    sessions
        .0
        .lock()
        .expect("sessions")
        .iter()
        .rev()
        .find(|line| line.contains(" body="))
        .cloned()
        .unwrap_or_else(|| "none".into())
}

fn retained_error(status_line: &str, body: &str) -> Option<String> {
    let code = status_line.split_whitespace().nth(1)?;
    if code.starts_with('2') {
        return None;
    }
    let mut body = body.replace(['\n', '\r'], " ");
    if body.contains("eyJ") {
        body = "[redacted]".to_string();
    }
    if body.len() > 300 {
        body.truncate(300);
    }
    Some(format!("status={status_line} body={body}"))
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
        // A catalog hint is local. The edge's ingest catalog is built from RTP,
        // and a VP8 rendition appears only after a keyframe. Decode one before
        // publish so the offer and the first RTP group carry the same frame.
        let mut video = if !stop_when_publish_ends {
            let name = route.broadcast().unique_name(".vp8");
            let request = route.broadcast().reserve_track(name).expect("vp8 track");
            let init = moq_mux::import::VideoInit::new(moq_mux::import::VideoFormat::Vp8, Bytes::new());
            let mut track = moq_mux::import::Track::video(request, catalog.reserve(), init).expect("vp8 track");
            track.decode(Bytes::from_static(VP8_KEYFRAME), moq_net::Timestamp::from_micros(0).ok()).expect("vp8 keyframe");
            Some(track)
        } else {
            None
        };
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
        let mut video_pts = 0u64;
        loop {
            tokio::select! {
                _ = &mut published => return,
                _ = tokio::time::sleep(step) => {
                    let payload = if stop_when_publish_ends {
                        Bytes::from(vec![0xfc; frame_len])
                    } else {
                        let payload = control_payload(frame_len, seq);
                        seq = seq.saturating_add(1);
                        Bytes::from(payload)
                    };
                    if import.decode(payload, moq_net::Timestamp::from_micros(pts).ok()).is_err() {
                        return;
                    }
                    if import.cut(None).is_err() {
                        return;
                    }
                    pts = pts.saturating_add(step.as_micros() as u64);
                    if let Some(video) = video.as_mut() {
                        if seq % 50 == 0 {
                            video_pts = video_pts.saturating_add(1_000_000);
                            if video.decode(Bytes::from_static(VP8_KEYFRAME), moq_net::Timestamp::from_micros(video_pts).ok()).is_err() {
                                return;
                            }
                        }
                    }
                    if !stop_when_publish_ends && seq > 10_000 {
                        return;
                    }
                }
            }
        }
    })
}

fn control_payload(frame_len: usize, seq: u64) -> Vec<u8> {
    let mut body = vec![0x11; frame_len];
    body[0] = OPUS_TOC;
    body[1] = b'O';
    body[2] = b'C';
    body[3..11].copy_from_slice(&seq.to_be_bytes());
    body
}

fn opus_toc_ok(byte: u8) -> bool {
    (byte >> 3) == 31 && (byte & 0b11) == 0
}

fn spawn_receiver(
    url: String,
    delivered: Arc<AtomicU64>,
    saw: Arc<AtomicBool>,
    log: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
    sessions: Arc<Sessions>,
    started: Instant,
    deadline: Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut broadcast = moq_net::broadcast::Info::new().produce();
        let catalog = moq_mux::catalog::Producer::new(&mut broadcast, Default::default()).expect("catalog");
        let consumer = broadcast.consume();
        let mut attempts = 0u32;
        let mut pull = tokio::spawn({
            let url = url.clone();
            let broadcast = broadcast.clone();
            let catalog = catalog.clone();
            async move {
                let client = moq_webrtc::client::Client::new(Default::default()).expect("client");
                client.pull(url.parse().expect("url"), &broadcast, &catalog).await
            }
        });
        attempts += 1;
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
                _ = &mut pull => {
                    let err = last_whep_error(&sessions);
                    if attempts < 4 && started.elapsed() < deadline && (err.contains("\"not_started\"") || err.contains("\"codec_unavailable\"")) {
                        attempts += 1;
                        let url = url.clone();
                        let broadcast = broadcast.clone();
                        let catalog = catalog.clone();
                        pull = tokio::spawn(async move {
                            let client = moq_webrtc::client::Client::new(Default::default()).expect("client");
                            client.pull(url.parse().expect("url"), &broadcast, &catalog).await
                        });
                        continue;
                    }
                    return;
                }
                _ = tokio::time::sleep(Duration::from_millis(20)) => {
                    let Some(sub) = track.as_mut() else { continue };
                    let Ok(Some(mut group)) = tokio::time::timeout(Duration::from_millis(20), sub.recv_group()).await.unwrap_or(Ok(None)) else {
                        continue;
                    };
                    while let Ok(Some(frame)) = group.read_frame().await {
                        if let Some(seq) = sequence(&frame.payload) {
                            if highest.map(|seen| seq > seen).unwrap_or(true) {
                                highest = Some(seq);
                                saw.store(true, Ordering::SeqCst);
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
            let response_body = upstream.split("\r\n\r\n").nth(1).unwrap_or("");
            if let Some(kept) = retained_error(&status, response_body) {
                let line = format!("t_ms={} {kind} {path} {kept}", started.elapsed().as_millis());
                eprintln!("{line}");
                sessions.0.lock().expect("sessions").push(line);
            }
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

#[test]
fn control_sequence_keeps_the_opus_toc() {
    let frame = control_payload(CONTROL_BYTES, 0);
    assert_eq!(frame.len(), CONTROL_BYTES);
    assert!(opus_toc_ok(frame[0]));
    assert_eq!(&frame[1..3], b"OC");
    assert_eq!(sequence(&frame), Some(0));
    let later = control_payload(CONTROL_BYTES, 42);
    assert!(opus_toc_ok(later[0]));
    assert_eq!(sequence(&later), Some(42));
}

#[test]
fn postcap_file_is_ok_or_fail_only() {
    assert_eq!(postcap_verdict("ok\n"), "ok");
    assert_eq!(postcap_verdict("fail"), "fail");
    assert_eq!(postcap_verdict(""), "none");
}

#[test]
fn error_bodies_are_kept_whole() {
    let kept = retained_error("HTTP/1.1 409 Conflict", "{\"error\":\"not_started\"}\n").expect("409");
    assert!(kept.contains("body={\"error\":\"not_started\"}"));
    assert!(retained_error("HTTP/1.1 409 Conflict", "{\"error\":\"codec_unavailable\"}").unwrap().contains("codec_unavailable"));
    assert!(retained_error("HTTP/1.1 201 Created", "{\"error\":\"not_started\"}").is_none());
    assert!(retained_error("HTTP/1.1 409 Conflict", "eyJhbGci").unwrap().contains("body=[redacted]"));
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
