//! One Admission for a real WebTransport session and a real Iroh accept.
//!
//! The WebTransport decider is `spawn_shared_web_guard`: product `assess`, then
//! `Admission::decide` on the verified root, and a lease producer held until the
//! session ends. Iroh uses `IrohSessions::with_admission` on that same map.
//! Tokens stay in memory. This file does not print them.
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moq_auth::{Algorithm, Claims, Key, KeySet};

fn owner(byte: u8) -> String {
    bs58::encode([byte; 32]).into_string()
}

fn sign(key: &Key, byte: u8) -> String {
    let now = kio::clock::wall();
    let root = format!("t/{}", owner(byte));
    let claims = Claims::default()
        .with_root(&root)
        .with_publish(["**".parse().unwrap()])
        .with_subscribe(["**".parse().unwrap()])
        .with_issued(now)
        .with_expires(now + Duration::from_secs(60));
    key.sign(&claims).unwrap()
}

async fn wait_sessions(admission: &mjolnir_relay::Admission, owner: &str, sessions: usize) -> bool {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if admission.counts(owner).sessions == sessions {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .is_ok()
}

async fn wait_connected(status: &mut impl iroh::Watcher<Value = iroh_live::RelayStatus>, limit: Duration) -> bool {
    tokio::time::timeout(limit, async {
        loop {
            if status.get() == iroh_live::RelayStatus::Connected {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .is_ok()
}

#[tokio::test]
async fn one_admission_blocks_the_same_owner_across_webtransport_and_iroh() {
    let dir = tempfile::tempdir().unwrap();
    let key = rcgen::KeyPair::generate().unwrap();
    let params = rcgen::CertificateParams::new(vec!["localhost".into()]).unwrap();
    let cert = params.self_signed(&key).unwrap();
    let cert_path = dir.path().join("cert.pem");
    let key_path = dir.path().join("key.pem");
    std::fs::write(&cert_path, cert.pem()).unwrap();
    std::fs::write(&key_path, key.serialize_pem()).unwrap();
    moq_tokio::crypto::install_default().unwrap();

    let mut config = moq_relay::Config::default();
    config.listen.bind = Some("127.0.0.1:0".parse().unwrap());
    config.listen.tls.cert = vec![cert_path];
    config.listen.tls.key = vec![key_path];
    config.web.ws = false;
    let mut relay = moq_relay::Relay::load(config).await.unwrap().with_signals(false);
    let quic = relay.quic_addr().unwrap();
    let admissions = relay.admissions().unwrap();
    let cluster = relay.cluster().clone();
    let trigger = relay.shutdown_trigger().clone();
    let ready = relay.ready();
    let join = tokio::spawn(relay.run());
    ready.wait().await.unwrap();

    let signing = Key::generate(Algorithm::EdDSA, None).unwrap();
    let keys = Arc::new(Mutex::new(KeySet { keys: vec![Arc::new(signing.public().unwrap())] }));
    let admission = mjolnir_relay::Admission::new(mjolnir_relay::Limits {
        mode: mjolnir_relay::Mode::Sessions,
        max_sessions: 1,
        max_owners: 4096,
        owner_book: None,
        owner_book_closed: false,
    });
    mjolnir_relay::spawn_shared_web_guard(
        admissions,
        Arc::clone(&admission),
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
        .bind_addr("127.0.0.1:0".parse::<std::net::SocketAddr>().unwrap())
        .unwrap()
        .bind()
        .await
        .unwrap();
    let relay_addr = endpoint.addr();
    let router = mjolnir_relay::IrohSessions::new(cluster)
        .with_policy(policy)
        .with_admission(Arc::clone(&admission))
        .mount(iroh::protocol::Router::builder(endpoint))
        .spawn();

    let mut web = moq_tokio::connect::Config::default();
    web.tls.insecure = Some(true);
    web.bind = Some("127.0.0.1:0".parse().unwrap());
    let web = web.init(Default::default()).unwrap().with_reconnect(false);
    let web_session = |token: &str| {
        let url: url::Url = format!("https://{quic}/?jwt={token}").parse().unwrap();
        web.clone().connect(url)
    };
    let dial = |token: String| {
        let relay_addr = relay_addr.clone();
        async move {
            let lookup = iroh::address_lookup::MemoryLookup::new();
            lookup.add_endpoint_info(relay_addr.clone());
            let client = iroh::Endpoint::builder(iroh::endpoint::presets::N0)
                .relay_mode(iroh::RelayMode::Disabled)
                .clear_address_lookup()
                .address_lookup(lookup)
                .bind_addr("127.0.0.1:0".parse::<std::net::SocketAddr>().unwrap())
                .unwrap()
                .bind()
                .await
                .unwrap();
            let node = iroh_live::Node::new(client, iroh_live::NodeConfig::default());
            let config = iroh_live::RelayConfig::iroh(relay_addr.id).with_token(token.parse().unwrap());
            let link = node.attach_relay(config).unwrap();
            (node, link.status())
        }
    };

    let owner_a = owner(0x11);
    let owner_b = owner(0x22);
    let wt_a = web_session(&sign(&signing, 0x11)).established().await.expect("owner A webtransport");
    assert!(wait_sessions(&admission, &owner_a, 1).await, "owner A webtransport did not take the shared row");

    let (_iroh_denied, mut denied_status) = dial(sign(&signing, 0x11)).await;
    assert!(
        !wait_connected(&mut denied_status, Duration::from_secs(3)).await,
        "same owner iroh was admitted beside the webtransport session"
    );
    assert_eq!(admission.counts(&owner_a).sessions, 1);

    let (iroh_b, mut status_b) = dial(sign(&signing, 0x22)).await;
    assert!(wait_connected(&mut status_b, Duration::from_secs(8)).await, "owner B iroh was blocked by owner A");
    assert_eq!(admission.counts(&owner_b).sessions, 1);
    assert_eq!(admission.counts(&owner_a).sessions, 1);

    drop(wt_a);
    assert!(wait_sessions(&admission, &owner_a, 0).await, "closing webtransport did not release owner A");
    assert_eq!(admission.counts(&owner_b).sessions, 1);

    let (iroh_a, mut status_a) = dial(sign(&signing, 0x11)).await;
    assert!(
        wait_connected(&mut status_a, Duration::from_secs(8)).await,
        "owner A iroh was refused after the webtransport slot was released"
    );
    assert_eq!(admission.counts(&owner_a).sessions, 1);

    let again = web_session(&sign(&signing, 0x11)).established().await;
    assert!(again.is_err(), "owner A webtransport was admitted beside the iroh session");
    assert_eq!(admission.counts(&owner_a).sessions, 1);

    iroh_a.shutdown().await;
    assert!(wait_sessions(&admission, &owner_a, 0).await, "closing iroh did not release owner A");
    let repeated = web_session(&sign(&signing, 0x11)).established().await.expect("owner A webtransport after release");
    assert!(wait_sessions(&admission, &owner_a, 1).await, "repeat webtransport did not take the released row");

    drop(repeated);
    iroh_b.shutdown().await;
    let _ = router.shutdown().await;
    trigger.start();
    let _ = tokio::time::timeout(Duration::from_secs(8), join).await;
}
