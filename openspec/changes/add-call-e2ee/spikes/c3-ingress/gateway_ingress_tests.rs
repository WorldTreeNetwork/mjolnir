//! Gateway half of accepted C3 P1 (d29b586e). These drive the production
//! `handle_connection` path. A byte recorder is not the terminal Bandit plug;
//! that integration waits on the controller listener.
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::*;
use mjolnir_gateway::config::Route;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn unix_route(path: std::path::PathBuf) -> Route {
    Route {
        apex: "example.org".into(),
        subdomain: "call".into(),
        backend: LocalBackend::Unix(path),
        fallback_node: None,
        fallback_port: None,
    }
}

async fn ctx_for(route: Route, connect_timeout: Duration) -> Arc<AppCtx> {
    let cfg = mjolnir_gateway::config::LoadedConfig {
        source: mjolnir_gateway::config::ConfigSource::Toml,
        listen: None,
        listen_tls: None,
        quic: None,
        vm_default_port: 80,
        connect_timeout_secs: connect_timeout.as_secs().max(1),
        response_timeout_secs: 0,
        pool_ttl_secs: 300,
        pool_max: 256,
        pool_probe_timeout_secs: 10,
        tls_expiry_fail_secs: 86400,
        tls_session_cache: 128,
        tls_cert_path: None,
        tls_key_path: None,
        acme: mjolnir_gateway::config::AcmeSettings {
            enabled: false,
            email: String::new(),
            directory: String::new(),
            renew_before_secs: 0,
            cloudflare_api_token_file: None,
            explicit_domains: None,
        },
        apexes: vec![Apex {
            suffix: "example.org".into(),
            fallthrough: Fallthrough::Iroh,
            wildcard: true,
        }],
        routes: vec![route],
        aliases: Vec::new(),
        extra_certs: Vec::new(),
        sites_resolver: None,
        names: Vec::new(),
        hosts: Vec::new(),
        digest: String::new(),
    };
    let table = Arc::new(ArcSwap::from_pointee(RouteTable::from_config(&cfg)));
    let ep = iroh::endpoint::Endpoint::builder(iroh::endpoint::presets::N0)
        .bind()
        .await
        .expect("iroh endpoint");
    Arc::new(AppCtx {
        ep: Arc::new(ep),
        pool: Arc::new(ConnectionPool::new(Duration::from_secs(300), 256)),
        routes: table,
        iroh_cfg: Arc::new(IrohConfig {
            connect_timeout,
            response_timeout: Duration::from_secs(1),
            pool_probe_timeout: Duration::from_secs(1),
            default_port: 80,
        }),
        sites_resolver: None,
        park_cache: Arc::new(sites_mod::ParkSnapshotCache::default()),
    })
}

struct UnixRecorder {
    accepts: Arc<AtomicUsize>,
    bytes: Arc<tokio::sync::Mutex<Vec<u8>>>,
    task: tokio::task::JoinHandle<()>,
}

impl UnixRecorder {
    async fn bind(path: &std::path::Path) -> Self {
        let listener = tokio::net::UnixListener::bind(path).expect("bind unix");
        let accepts = Arc::new(AtomicUsize::new(0));
        let bytes = Arc::new(tokio::sync::Mutex::new(Vec::new()));
        let accepts_task = accepts.clone();
        let bytes_task = bytes.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                accepts_task.fetch_add(1, Ordering::SeqCst);
                let mut got = Vec::new();
                let _ = tokio::time::timeout(Duration::from_secs(2), async {
                    let mut tmp = [0u8; 2048];
                    loop {
                        match sock.read(&mut tmp).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => got.extend_from_slice(&tmp[..n]),
                        }
                    }
                })
                .await;
                bytes_task.lock().await.extend_from_slice(&got);
                let _ = sock.shutdown().await;
            }
        });
        Self {
            accepts,
            bytes,
            task,
        }
    }
}

impl Drop for UnixRecorder {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn drive_plain(ctx: Arc<AppCtx>, request: &'static [u8]) -> String {
    let (client_end, proxy_side) = tokio::io::duplex(8192);
    let mut client_end = client_end;
    let server = handle_connection(
        proxy_side,
        "127.0.0.1:9".parse().unwrap(),
        ctx,
        ListenerProvenance::Plain,
    );
    let client = async move {
        client_end.write_all(request).await.unwrap();
        let _ = client_end.shutdown().await;
        let mut buf = Vec::new();
        let _ = client_end.read_to_end(&mut buf).await;
        buf
    };
    let (_server, body) = tokio::join!(server, client);
    String::from_utf8(body).unwrap()
}

fn assert_plain_deny(resp: &str) {
    assert!(resp.starts_with("HTTP/1.1 404 Not Found"), "{resp}");
    assert!(
        resp.to_ascii_lowercase().contains("connection: close"),
        "{resp}"
    );
    assert!(!resp.to_ascii_lowercase().contains("location:"), "{resp}");
    assert!(!resp.contains("308"), "{resp}");
    assert!(resp.contains("not found"), "{resp}");
    assert!(resp.contains("default-src 'none'"), "{resp}");
}

#[tokio::test]
async fn plain_unix_route_never_dials_even_with_pipelined_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ingress.sock");
    let rec = UnixRecorder::bind(&path).await;
    let ctx = ctx_for(unix_route(path), Duration::from_millis(200)).await;
    let req = b"\
GET /call HTTP/1.1\r\n\
Host: call.example.org\r\n\
X-Forwarded-Proto: https\r\n\
\r\n\
GET /call HTTP/1.1\r\n\
Host: call.example.org\r\n\
X-Forwarded-Proto: https\r\n\
\r\n";
    let resp = drive_plain(ctx, req).await;
    assert_plain_deny(&resp);
    assert_eq!(rec.accepts.load(Ordering::SeqCst), 0);
    assert!(rec.bytes.lock().await.is_empty());
}

#[tokio::test]
async fn acme_on_call_host_does_not_dial_or_redirect() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ingress.sock");
    let rec = UnixRecorder::bind(&path).await;
    let ctx = ctx_for(unix_route(path), Duration::from_millis(200)).await;
    let req = b"\
GET /.well-known/acme-challenge/token HTTP/1.1\r\n\
Host: call.example.org\r\n\
\r\n";
    let resp = drive_plain(ctx, req).await;
    assert!(resp.starts_with("HTTP/1.1 404"), "{resp}");
    assert!(!resp.to_ascii_lowercase().contains("location:"), "{resp}");
    assert_eq!(rec.accepts.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn unix_dial_failures_are_fixed_502_without_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.sock");
    let missing_s = missing.display().to_string();
    let mut route = unix_route(missing);
    route.fallback_node = Some("ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u".into());
    let ctx = ctx_for(route, Duration::from_millis(200)).await;
    let started = std::time::Instant::now();
    let resp = drive_tls_or_direct_missing(ctx).await;
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "dial exceeded bound"
    );
    assert!(resp.starts_with("HTTP/1.1 502 Bad Gateway"), "{resp}");
    assert!(!resp.contains(&missing_s), "{resp}");
    assert!(!resp.contains("Could not reach VM"), "{resp}");
    assert!(!resp.contains("Invalid VM"), "{resp}");
    assert!(
        resp.to_ascii_lowercase().contains("connection: close"),
        "{resp}"
    );

    let refused_path = dir.path().join("refused.sock");
    let listener = std::os::unix::net::UnixListener::bind(&refused_path).unwrap();
    drop(listener);
    let ctx = ctx_for(unix_route(refused_path.clone()), Duration::from_millis(300)).await;
    let resp = tls_round_trip(&ctx, "call.example.org", CALL, false).await;
    assert!(resp.starts_with("HTTP/1.1 502"), "{resp}");
    assert!(
        !resp.contains(&refused_path.display().to_string()),
        "{resp}"
    );

    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    let sock = locked.join("ingress.sock");
    let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    drop(listener);
    let _reset = ModeReset(locked.clone());
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let ctx = ctx_for(unix_route(sock.clone()), Duration::from_millis(300)).await;
    let resp = tls_round_trip(&ctx, "call.example.org", CALL, false).await;
    assert!(resp.starts_with("HTTP/1.1 502"), "{resp}");
    assert!(!resp.contains(&sock.display().to_string()), "{resp}");
}

struct ModeReset(std::path::PathBuf);
impl Drop for ModeReset {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

#[tokio::test]
async fn unix_connect_timeout_is_the_configured_bound() {
    let started = std::time::Instant::now();
    let err = dial_unix_inner(
        std::future::pending(),
        Duration::from_millis(80),
        std::path::Path::new("/run/mjolnir/call-ingress.sock"),
    )
    .await
    .unwrap_err();
    assert!(started.elapsed() < Duration::from_millis(500));
    assert!(matches!(err, ProxyError::LocalBackendUnreachable(_)));
    let body = String::from_utf8(error_to_http_response(&err)).unwrap();
    assert!(body.starts_with("HTTP/1.1 502"));
    assert!(!body.contains("/run/mjolnir"));
}

const CALL: &[u8] = b"\
GET /call HTTP/1.1\r\n\
Host: call.example.org\r\n\
\r\n\
GET /call HTTP/1.1\r\n\
Host: api.example.org\r\n\
X-Forwarded-Proto: http\r\n\
\r\n";

async fn drive_tls_or_direct_missing(ctx: Arc<AppCtx>) -> String {
    tls_round_trip(&ctx, "call.example.org", CALL, false).await
}

#[tokio::test]
async fn tls_match_copies_pipelined_bytes_on_one_unix_connection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ingress.sock");
    let rec = UnixRecorder::bind(&path).await;
    let ctx = ctx_for(unix_route(path), Duration::from_millis(500)).await;
    let resp = tls_round_trip(&ctx, "call.example.org", CALL, true).await;
    let got = rec.bytes.lock().await.clone();
    let text = String::from_utf8_lossy(&got);
    assert_eq!(
        rec.accepts.load(Ordering::SeqCst),
        1,
        "resp={resp} bytes={text}"
    );
    assert!(text.contains("Host: call.example.org"), "{text}");
    assert!(text.contains("Host: api.example.org"), "{text}");
    assert!(text.contains("X-Forwarded-Proto: http"), "{text}");
    // The recorder closes without a Bandit response. That is not controller evidence.
    let _ = resp;
}

#[tokio::test]
async fn tls_sni_mismatch_and_missing_sni_do_not_dial() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ingress.sock");
    let rec = UnixRecorder::bind(&path).await;
    let ctx = ctx_for(unix_route(path), Duration::from_millis(200)).await;
    let mismatch = tls_round_trip(&ctx, "other.example.org", CALL, false).await;
    assert!(mismatch.starts_with("HTTP/1.1 421"), "{mismatch}");
    let missing = tls_round_trip(&ctx, "", CALL, false).await;
    assert!(missing.starts_with("HTTP/1.1 421"), "{missing}");
    assert_eq!(rec.accepts.load(Ordering::SeqCst), 0);
}

fn test_cert(dir: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    use rcgen::{CertificateParams, DistinguishedName, DnType, KeyPair, SanType};
    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, "call.example.org");
    params.distinguished_name = dn;
    params.subject_alt_names = vec![SanType::DnsName(
        "call.example.org".try_into().expect("dns"),
    )];
    params.not_before = rcgen::date_time_ymd(2024, 1, 1);
    params.not_after = rcgen::date_time_ymd(2099, 1, 1);
    let kp = KeyPair::generate().unwrap();
    let cert = params.self_signed(&kp).unwrap();
    let cert_path = dir.join("cert.pem");
    let key_path = dir.join("key.pem");
    std::fs::write(&cert_path, cert.pem()).unwrap();
    std::fs::write(&key_path, kp.serialize_pem()).unwrap();
    (cert_path, key_path)
}

#[derive(Debug)]
struct NoVerify;

impl rustls::client::danger::ServerCertVerifier for NoVerify {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Real loopback TLS. `sni` empty omits the server name (IP connect, no SNI).
/// `expect_backend` is unused by the client; the caller checks the recorder.
async fn tls_round_trip(
    ctx: &Arc<AppCtx>,
    sni: &str,
    request: &[u8],
    _expect_backend: bool,
) -> String {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let dir = tempfile::tempdir().unwrap();
    let (cert_path, key_path) = test_cert(dir.path());
    let tls = TlsState::load(cert_path, key_path, 128, Duration::from_secs(60)).expect("tls");
    let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = tcp.local_addr().unwrap();
    let ctx = Arc::clone(ctx);
    let server = tokio::spawn(async move {
        let (sock, peer) = tcp.accept().await.unwrap();
        let tls_stream = match tls.acceptor().accept(sock).await {
            Ok(s) => s,
            Err(_) => return,
        };
        let sni = tls_stream
            .get_ref()
            .1
            .server_name()
            .map(|s| s.to_ascii_lowercase());
        handle_connection(tls_stream, peer, ctx, ListenerProvenance::Tls { sni }).await;
    });

    let client_cfg = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(NoVerify))
        .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(client_cfg));
    let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let name = if sni.is_empty() {
        rustls::pki_types::ServerName::IpAddress(
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST).into(),
        )
    } else {
        rustls::pki_types::ServerName::try_from(sni.to_owned()).unwrap()
    };
    let mut tls = connector
        .connect(name, tcp)
        .await
        .expect("client handshake");
    tls.write_all(request).await.unwrap();
    let _ = tls.shutdown().await;
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), tls.read_to_end(&mut buf)).await;
    server.abort();
    String::from_utf8_lossy(&buf).into_owned()
}
