//! Noncompliant WHIP publisher for the release `mjolnir-edge` process.
//!
//! Same feed the vendor test uses: fixed Opus payloads through the public
//! moq-mux importer, then `moq_webrtc::Client::publish`, which packetizes
//! with str0m. The product client does not send `Authorization` or
//! `x-mjolnir-root`, so a loopback proxy adds those two headers and forwards
//! the SDP. RTP then goes to the edge, not through the proxy.
//!
//! The meter charges assembled media payload (`MediaData.data.len()`), not
//! RTP, SRTP, or UDP overhead. Default burst is 1s, so the product cap of
//! 2_500_000 bit/s starts with 312_500 bytes. One frame larger than that
//! burst is credited for its own assembly and is not a proof. This hog sends
//! 20_000-byte frames every 20 ms (8_000_000 bit/s) for 4s, which empties
//! that bucket and stays past it. The control sends 200-byte frames on the
//! same clock (80_000 bit/s) and must still be running after the hog's
//! publish returns.
//!
//! Pass condition is the edge log line
//! `ingest exceeded its cap plus burst; closing` with `cap=2500000` for the
//! hog, and no such line for the control. `b=TIAS` and REMB are recorded
//! and are not the result. This binary does not change the cap or the edge.

use std::env;
use std::process::Command;
use std::time::Duration;

use bytes::Bytes;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const EXPECTED_EDGE: &str = "ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf";
const FRAME: Duration = Duration::from_millis(20);
const RUN: Duration = Duration::from_secs(4);
const HOG_BYTES: usize = 20_000;
const CONTROL_BYTES: usize = 200;

#[tokio::main]
async fn main() {
    let edge_bin = env::var("EDGE_BIN").expect("EDGE_BIN");
    let edge = env::var("EDGE").expect("EDGE");
    let root = env::var("ROOT").expect("ROOT");
    let hog_token = std::fs::read_to_string(env::var("HOG_TOKEN_FILE").expect("HOG_TOKEN_FILE")).expect("hog token");
    let control_token =
        std::fs::read_to_string(env::var("CONTROL_TOKEN_FILE").expect("CONTROL_TOKEN_FILE")).expect("control token");
    let hog_token = hog_token.trim().to_string();
    let control_token = control_token.trim().to_string();

    let sum = Command::new("sha256sum")
        .arg(&edge_bin)
        .output()
        .expect("sha256sum");
    let got = String::from_utf8_lossy(&sum.stdout);
    let got = got.split_whitespace().next().unwrap_or("");
    assert_eq!(got, EXPECTED_EDGE, "refusing to dial a different edge binary");

    let proxy = TcpListener::bind("127.0.0.1:0").await.expect("proxy");
    let proxy_addr = proxy.local_addr().expect("proxy addr");
    tokio::spawn(serve_proxy(proxy, edge, root, hog_token, control_token));

    let hog = spawn_publisher(
        format!("http://{proxy_addr}/whip/cam/hog"),
        HOG_BYTES,
    );
    let control = spawn_publisher(
        format!("http://{proxy_addr}/whip/cam/control"),
        CONTROL_BYTES,
    );

    let hog_ended = hog.await.expect("hog task");
    eprintln!("hog publish returned: {hog_ended:?}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!control.is_finished(), "control closed with the hog");
    eprintln!("control still running after the hog ended");
    control.abort();
}

fn spawn_publisher(url: String, frame_len: usize) -> tokio::task::JoinHandle<moq_webrtc::Result<()>> {
    tokio::spawn(async move {
        let origin = moq_tokio::origin::spawn();
        let route = origin
            .route("source", moq_net::origin::RouteOptions::default())
            .expect("route");
        let catalog = moq_mux::catalog::Producer::new(&mut route.broadcast().clone(), Default::default())
            .expect("catalog");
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
        let published = tokio::spawn(async move { client.publish(url, source).await });
        let payload = Bytes::from(vec![0xfc; frame_len]);
        let start = tokio::time::Instant::now();
        let mut pts = 20_000u64;
        while start.elapsed() < RUN {
            import.decode(payload.clone(), moq_net::Timestamp::from_micros(pts).ok()).expect("decode");
            import.cut(None).expect("cut");
            pts += 20_000;
            tokio::time::sleep(FRAME).await;
        }
        published.await.expect("join publish")
    })
}

async fn serve_proxy(
    listener: TcpListener,
    edge: String,
    root: String,
    hog_token: String,
    control_token: String,
) {
    loop {
        let Ok((mut sock, _)) = listener.accept().await else {
            return;
        };
        let edge = edge.clone();
        let root = root.clone();
        let hog_token = hog_token.clone();
        let control_token = control_token.clone();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 64 * 1024];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req.split_whitespace().nth(1).unwrap_or("/");
            let token = if path.contains("/hog") { &hog_token } else { &control_token };
            let body = req.split("\r\n\r\n").nth(1).unwrap_or("");
            let client = reqwest_post(&edge, path, token, &root, body).await;
            let _ = sock.write_all(client.as_bytes()).await;
        });
    }
}

async fn reqwest_post(edge: &str, path: &str, token: &str, root: &str, body: &str) -> String {
    // reqwest is not a direct dependency. The WHIP POST is small enough for
    // one HTTP/1.1 client write through tokio.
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
