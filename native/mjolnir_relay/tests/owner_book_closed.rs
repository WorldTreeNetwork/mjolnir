//! Phase `owner_book` named with a configuration it cannot run: both transports
//! refuse every new session. No book, observer, or synthetic owner is created.
//! A separate binary from `owner_book_enforce`, so no observer is installed here.
use std::net::SocketAddr;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moq_auth::{Algorithm, Claims, Key, KeySet};
use mjolnir_relay::Enforcement;

fn sign(key: &Key) -> String {
    let now = kio::clock::wall();
    let root = format!("t/{}", bs58::encode([0x71u8; 32]).into_string());
    let claims = Claims::default()
        .with_root(&root)
        .with_publish(["**".parse().unwrap()])
        .with_subscribe(["**".parse().unwrap()])
        .with_issued(now)
        .with_expires(now + Duration::from_secs(120));
    key.sign(&claims).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn invalid_owner_book_refuses_both_transports() {
    // Room breakout 63 is not the book's 64 slots: the whole phase is refused.
    let limits = mjolnir_relay::Limits::owner_book_from(&[
        ("MJOLNIR_RELAY_MINT_PER_MIN", "120"),
        ("MJOLNIR_RELAY_MINT_FAIL_PER_MIN", "60"),
        ("MJOLNIR_RELAY_MINT_FAIL_BURST", "10"),
        ("MJOLNIR_RELAY_MINT_INFLIGHT", "4"),
        ("MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL", "32"),
        ("MJOLNIR_RELAY_MAX_OWNERS", "4096"),
        ("MJOLNIR_RELAY_MAX_SESSIONS", "64"),
        ("MJOLNIR_RELAY_MAX_PULLS", "48"),
        ("MJOLNIR_RELAY_INGRESS_BPS", "32000000"),
        ("MJOLNIR_RELAY_EGRESS_BPS", "64000000"),
        ("MJOLNIR_RELAY_BURST_MS", "2000"),
        ("MJOLNIR_RELAY_ROOM_BREAKOUT", "63"),
    ]);
    assert!(limits.owner_book_closed);
    assert!(matches!(Enforcement::from_limits(&limits), Enforcement::Closed));

    let dir = tempfile::tempdir().unwrap();
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["localhost".into()]).unwrap().self_signed(&key).unwrap();
    std::fs::write(dir.path().join("cert.pem"), cert.pem()).unwrap();
    std::fs::write(dir.path().join("key.pem"), key.serialize_pem()).unwrap();
    moq_tokio::crypto::install_default().unwrap();
    let mut config = moq_relay::Config::default();
    config.listen.bind = Some("127.0.0.1:0".parse().unwrap());
    config.listen.tls.cert = vec![dir.path().join("cert.pem")];
    config.listen.tls.key = vec![dir.path().join("key.pem")];
    config.web.ws = false;
    let mut relay = moq_relay::Relay::load(config).await.unwrap().with_signals(false);
    relay.cluster().set_setup_admit(Enforcement::refuse_all());
    let quic = relay.quic_addr().unwrap();
    let admissions = relay.admissions().unwrap();
    let cluster = relay.cluster().clone();
    let trigger = relay.shutdown_trigger().clone();
    let ready = relay.ready();
    tokio::spawn(relay.run());
    ready.wait().await.unwrap();

    let signing = Key::generate(Algorithm::EdDSA, None).unwrap();
    let keys = Arc::new(Mutex::new(KeySet { keys: vec![Arc::new(signing.public().unwrap())] }));
    mjolnir_relay::spawn_web_decider(
        admissions,
        keys.clone(),
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(true)),
        Duration::from_secs(3600),
    );
    let policy = mjolnir_relay::TokenPolicy {
        keys,
        draining: Arc::new(AtomicBool::new(false)),
        keys_ok: Arc::new(AtomicBool::new(true)),
        max_ttl: Duration::from_secs(3600),
    };
    let alpns = moq_transport_iroh::alpns().into_iter().map(<[u8]>::to_vec).collect();
    let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::N0)
        .secret_key(iroh::SecretKey::generate())
        .alpns(alpns)
        .relay_mode(iroh::RelayMode::Disabled)
        .bind_addr("127.0.0.1:0".parse::<SocketAddr>().unwrap())
        .unwrap()
        .bind()
        .await
        .unwrap();
    let relay_addr = endpoint.addr();
    // Same branch as `main`: `Closed` keeps the fail-closed limits on the Iroh map.
    let router = mjolnir_relay::IrohSessions::new(cluster)
        .with_policy(policy)
        .with_limits(limits)
        .mount(iroh::protocol::Router::builder(endpoint))
        .spawn();

    let mut web = moq_tokio::connect::Config::default();
    web.version = vec!["moq-lite-06".parse().unwrap()];
    web.tls.insecure = Some(true);
    web.bind = Some("127.0.0.1:0".parse().unwrap());
    web.websocket.enabled = Some(false);
    let web = web.init(Default::default()).unwrap().with_reconnect(false);
    let url: url::Url = format!("https://{quic}/?jwt={}", sign(&signing)).parse().unwrap();
    let refused = tokio::time::timeout(Duration::from_secs(8), web.connect(url).established()).await;
    assert!(matches!(refused, Ok(Err(_))), "webtransport was not refused");

    let lookup = iroh::address_lookup::MemoryLookup::new();
    lookup.add_endpoint_info(relay_addr.clone());
    let client = iroh::Endpoint::builder(iroh::endpoint::presets::N0)
        .relay_mode(iroh::RelayMode::Disabled)
        .clear_address_lookup()
        .address_lookup(lookup)
        .bind_addr("127.0.0.1:0".parse::<SocketAddr>().unwrap())
        .unwrap()
        .bind()
        .await
        .unwrap();
    let connection = client.connect(relay_addr, b"moq-lite-06").await.expect("dial");
    let transport = moq_transport_iroh::Transport::new(connection).expect("transport");
    let url: url::Url = format!("https://127.0.0.1/?jwt={}", sign(&signing)).parse().unwrap();
    let outcome = tokio::time::timeout(
        Duration::from_secs(8),
        moq_net::Client::new()
            .with_versions(moq_net::Versions::from(vec!["moq-lite-06".parse::<moq_net::Version>().unwrap()]))
            .with_url(url)
            .connect(moq_net::time::Instant::now(), transport),
    )
    .await
    .expect("iroh bound");
    match outcome {
        Err(_) => {}
        Ok((session, driver)) => {
            tokio::spawn(async move {
                let _ = moq_net::time::run(driver).await;
            });
            let closed = tokio::time::timeout(Duration::from_secs(3), session.closed()).await;
            assert!(closed.is_ok(), "iroh session stayed open under a closed phase");
        }
    }
    let _ = router.shutdown().await;
    trigger.start();
}
