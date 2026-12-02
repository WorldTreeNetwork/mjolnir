//! Shared harness: a real moq-relay with the Mjolnir WebTransport decider, and tokens
//! shaped exactly as `Mjolnir.Relay.Mint` signs them (root `t/<owner>/<room>`,
//! publish `[<participant>/**]`, subscribe `[**]`).
#![allow(dead_code)]
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moq_auth::{Algorithm, Claims, Key, KeySet};
use moq_relay::{Config, Relay};

pub struct Running {
    pub quic: std::net::SocketAddr,
    pub trigger: moq_relay::shutdown::Trigger,
    pub join: tokio::task::JoinHandle<anyhow::Result<()>>,
    pub key: Key,
    pub cluster: moq_relay::cluster::Cluster,
    _dir: tempfile::TempDir,
}

fn cert_pair(dir: &Path) -> (PathBuf, PathBuf) {
    let key = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(vec!["localhost".into()]).unwrap();
    params.not_before = time::OffsetDateTime::now_utc() - time::Duration::hours(1);
    params.not_after = time::OffsetDateTime::now_utc() + time::Duration::days(7);
    let cert = params.self_signed(&key).unwrap();
    let cert_path = dir.join("cert.pem");
    let key_path = dir.join("key.pem");
    std::fs::write(&cert_path, cert.pem()).unwrap();
    std::fs::write(&key_path, key.serialize_pem()).unwrap();
    (cert_path, key_path)
}

pub fn lite07() -> bool {
    std::env::var("SPIKE_LITE07").as_deref() == Ok("1")
}

fn versions() -> Vec<moq_net::Version> {
    let mut v: Vec<moq_net::Version> = moq_net::Versions::all().iter().copied().collect();
    v.insert(0, "moq-lite-07-wip".parse().unwrap());
    v
}

pub async fn start() -> Running {
    let dir = tempfile::tempdir().unwrap();
    let (cert, tls_key) = cert_pair(dir.path());
    let _ = moq_tokio::crypto::install_default();
    let mut config = Config::default();
    config.listen.bind = Some("127.0.0.1:0".parse().unwrap());
    config.listen.tls.cert = vec![cert];
    config.listen.tls.key = vec![tls_key];
    config.web.ws = false;
    if let Ok(dir) = std::env::var("E2EE_PRIVATE") {
        config.quic.keylog = Some(PathBuf::from(&dir).join("relay.keys"));
        // The browser pins THIS cert: a failed copy must not leave an older relay.pem in place.
        let pem = PathBuf::from(&dir).join("relay.pem");
        let partial = PathBuf::from(&dir).join("relay.pem.partial");
        std::fs::copy(&config.listen.tls.cert[0], &partial).expect("copy relay cert for the browser");
        std::fs::rename(&partial, &pem).expect("publish relay cert for the browser");
    }
    if lite07() {
        config.listen.version = versions();
    }
    let mut relay = Relay::load(config).await.unwrap().with_signals(false);
    let quic = relay.quic_addr().unwrap();
    let trigger = relay.shutdown_trigger().clone();
    let admissions = relay.admissions().unwrap();
    let cluster = relay.cluster().clone();
    let ready = relay.ready();
    let join = tokio::spawn(relay.run());
    ready.wait().await.unwrap();
    let key = Key::generate(Algorithm::EdDSA, None).unwrap();
    let keys = Arc::new(Mutex::new(KeySet {
        keys: vec![Arc::new(key.public().unwrap())],
    }));
    mjolnir_relay::spawn_web_decider(
        admissions,
        keys,
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(true)),
        Duration::from_secs(3600),
    );
    Running {
        quic,
        trigger,
        join,
        key,
        cluster,
        _dir: dir,
    }
}

pub fn owner() -> String {
    bs58::encode([9u8; 32]).into_string()
}

/// The claims `Mjolnir.Relay.Mint.sign/7` puts in a room token.
pub fn room_token(key: &Key, room: &str, participant: &str, seconds: u64) -> String {
    let now = kio::clock::wall();
    let claims = Claims::default()
        .with_root(format!("t/{}/{room}", owner()))
        .with_publish([format!("{participant}/**").parse().unwrap()])
        .with_subscribe(["**".parse().unwrap()])
        .with_issued(now)
        .with_expires(now + Duration::from_secs(seconds));
    key.sign(&claims).unwrap()
}

pub fn url(running: &Running, token: &str) -> url::Url {
    format!("https://{}/?jwt={token}", running.quic).parse().unwrap()
}

pub fn client() -> moq_tokio::Client {
    let mut config = moq_tokio::connect::Config::default();
    config.tls.insecure = Some(true);
    config.bind = Some("127.0.0.1:0".parse().unwrap());
    if lite07() {
        config.version = versions();
    }
    config.init(Default::default()).unwrap().with_reconnect(false)
}

pub fn timed() -> moq_net::track::Info {
    moq_net::track::Info::default().with_timescale(moq_net::Timescale::MILLI)
}

pub fn now() -> moq_net::Timestamp {
    moq_net::Timestamp::from(moq_net::time::Instant::now())
}

pub fn credential(secret: [u8; 32], kid: u64) -> moq_e2ee::Credential {
    moq_e2ee::Credential::new(moq_e2ee::credential::Config {
        // The room identity both ends agree on. Not the relay path, which a relay may remount.
        context: format!("mjolnir-call/v1/{}/r1", owner()).into(),
        kid,
        secret,
    })
    .unwrap()
}

pub fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Mount the Mjolnir Iroh session handler on the same relay cluster.
pub async fn iroh_relay(running: &Running) -> (iroh::protocol::Router, iroh::EndpointId) {
    let policy = mjolnir_relay::TokenPolicy {
        keys: Arc::new(Mutex::new(KeySet {
            keys: vec![Arc::new(running.key.public().unwrap())],
        })),
        draining: Arc::new(AtomicBool::new(false)),
        keys_ok: Arc::new(AtomicBool::new(true)),
        max_ttl: Duration::from_secs(3600),
    };
    let alpns = moq_transport_iroh::alpns()
        .into_iter()
        .map(<[u8]>::to_vec)
        .collect();
    let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::N0)
        .secret_key(iroh::SecretKey::generate())
        .alpns(alpns)
        .bind()
        .await
        .unwrap();
    let id = endpoint.id();
    let router = mjolnir_relay::IrohSessions::new(running.cluster.clone())
        .with_policy(policy)
        .mount(iroh::protocol::Router::builder(endpoint))
        .spawn();
    (router, id)
}

/// The in-process relay endpoint's own loopback address (its bound ports; unspecified -> loopback).
/// Lets a same-host client dial it directly instead of resolving the endpoint id through the
/// public n0 discovery and relay servers, which depend on the host's current internet path.
pub fn relay_local_addr(router: &iroh::protocol::Router) -> iroh::EndpointAddr {
    let endpoint = router.endpoint();
    let addrs = endpoint
        .bound_sockets()
        .into_iter()
        .map(|a| {
            let ip = match a.ip() {
                std::net::IpAddr::V4(v4) if v4.is_unspecified() => std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                std::net::IpAddr::V6(v6) if v6.is_unspecified() => std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
                ip => ip,
            };
            iroh::TransportAddr::Ip(std::net::SocketAddr::new(ip, a.port()))
        })
        .collect();
    iroh::EndpointAddr { id: endpoint.id(), addrs }
}

/// Attach an iroh-live node to the relay. An `EndpointAddr` with direct addresses is added to the
/// client's address lookup (memory lookup); a bare `EndpointId` keeps the previous behaviour.
pub async fn iroh_node(relay: impl Into<iroh::EndpointAddr>, token: &str) -> (iroh_live::Node, iroh_live::RelayLink) {
    use iroh::Watcher;
    let relay: iroh::EndpointAddr = relay.into();
    let mut builder = iroh::Endpoint::builder(iroh::endpoint::presets::N0);
    if !relay.addrs.is_empty() {
        let lookup = iroh::address_lookup::MemoryLookup::new();
        lookup.add_endpoint_info(relay.clone());
        builder = builder.address_lookup(lookup);
    }
    let client = builder.bind().await.unwrap();
    let relay = relay.id;
    let node = iroh_live::Node::new(client, iroh_live::NodeConfig::default());
    let config = iroh_live::RelayConfig::iroh(relay)
        .with_consume(false)
        .with_token(token.parse().unwrap());
    let link = node.attach_relay(config).unwrap();
    let mut status = link.status();
    tokio::time::timeout(Duration::from_secs(10), async {
        while status.get() != iroh_live::RelayStatus::Connected {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("iroh link connected");
    (node, link)
}

/// Review B1 layout: the label is in the credential context; the opaque segment is `path("call")`.
pub fn label_credential(secret: [u8; 32], kid: u64, label: &str) -> moq_e2ee::Credential {
    moq_e2ee::Credential::new(moq_e2ee::credential::Config {
        context: format!("mjolnir-call/v1/{}/r1/{label}", owner()).into(),
        kid,
        secret,
    })
    .unwrap()
}

/// One `bridge.tracks` manifest entry in the format the browser bridge writes and reads
/// (`{"timescale": units/s | null, "maxAgeMs": null, "priority": i8}`).
pub fn manifest_entry(info: &moq_net::track::Info) -> serde_json::Value {
    serde_json::json!({"timescale": info.timescale.map(u64::from), "maxAgeMs": null, "priority": info.priority})
}
