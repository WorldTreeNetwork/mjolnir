//! A real Iroh accept reserves one configured session and releases it on close.
//!
//! Loopback only. Both endpoints use `presets::Minimal` with `RelayMode::Disabled`,
//! no address lookup beyond a `MemoryLookup` holding the relay's direct address,
//! and a `127.0.0.1:0` bind. No n0 relay, DNS or pkarr service is configured, so a
//! dial cannot take a public path and the result does not depend on one.
//!
//! The admission map is held by the test (`with_admission`, as in
//! `mixed_admission.rs`) so every slot claim is read from the map, not inferred
//! from a client status. A refusal is proved to have reached the server: the
//! policy wrapper counts arrivals, the map still shows the one live row, and the
//! client never connects. A connect failure would leave the arrival count flat.
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moq_auth::{Algorithm, Claims, Key, KeySet};
use moq_ext_access::policy::{Decision, PeerRequest, Policy};

fn owner(byte: u8) -> String {
    bs58::encode([byte; 32]).into_string()
}

/// The product policy, plus a count of requests that reached the accept path.
struct Arrivals {
    inner: mjolnir_relay::TokenPolicy,
    seen: Arc<AtomicUsize>,
}

impl std::fmt::Debug for Arrivals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Arrivals")
    }
}

impl Policy<iroh::EndpointId> for Arrivals {
    fn decide(&self, request: &PeerRequest<iroh::EndpointId>) -> impl Future<Output = Decision> + Send {
        self.seen.fetch_add(1, Ordering::SeqCst);
        Policy::<iroh::EndpointId>::decide(&self.inner, request)
    }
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

async fn wait_sessions(admission: &mjolnir_relay::Admission, owner: &str, sessions: usize, limit: Duration) -> bool {
    tokio::time::timeout(limit, async {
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

#[tokio::test]
async fn one_live_session_blocks_the_same_owner_and_not_the_other() {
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
    let mut admissions = relay.admissions().unwrap();
    tokio::spawn(async move {
        while let Some(admission) = admissions.next().await {
            admission.refuse(moq_relay::auth::Error::Unavailable("iroh cap test".into()));
        }
    });
    let cluster = relay.cluster().clone();
    let trigger = relay.shutdown_trigger().clone();
    let ready = relay.ready();
    let join = tokio::spawn(relay.run());
    ready.wait().await.unwrap();

    let signing = Key::generate(Algorithm::EdDSA, None).unwrap();
    let policy = mjolnir_relay::TokenPolicy {
        keys: Arc::new(Mutex::new(KeySet { keys: vec![Arc::new(signing.public().unwrap())] })),
        draining: Arc::new(AtomicBool::new(false)),
        keys_ok: Arc::new(AtomicBool::new(true)),
        max_ttl: Duration::from_secs(3600),
    };
    let arrivals = Arc::new(AtomicUsize::new(0));
    let admission = mjolnir_relay::Admission::new(mjolnir_relay::Limits {
        mode: mjolnir_relay::Mode::Sessions,
        max_sessions: 1,
        max_owners: 4096,
        owner_book: None,
        owner_book_closed: false,
    });
    let alpns = moq_transport_iroh::alpns().into_iter().map(<[u8]>::to_vec).collect();
    let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(iroh::SecretKey::generate())
        .alpns(alpns)
        .relay_mode(iroh::RelayMode::Disabled)
        .bind_addr("127.0.0.1:0".parse::<std::net::SocketAddr>().unwrap())
        .unwrap()
        .bind()
        .await
        .unwrap();
    let relay_addr = endpoint.addr();
    assert!(
        relay_addr.ip_addrs().all(|addr| addr.ip().is_loopback()),
        "the relay endpoint advertises a non-loopback address: {relay_addr:?}"
    );
    assert!(relay_addr.relay_urls().next().is_none(), "the relay endpoint advertises a relay url");
    let router = mjolnir_relay::IrohSessions::new(cluster)
        .with_policy(Arrivals { inner: policy, seen: Arc::clone(&arrivals) })
        .with_admission(Arc::clone(&admission))
        .mount(iroh::protocol::Router::builder(endpoint))
        .spawn();

    let now = kio::clock::wall();
    let token_for = |byte: u8| {
        let root = format!("t/{}", owner(byte));
        let claims = Claims::default()
            .with_root(&root)
            .with_publish(["**".parse().unwrap()])
            .with_subscribe(["**".parse().unwrap()])
            .with_issued(now)
            .with_expires(now + Duration::from_secs(60));
        signing.sign(&claims).unwrap()
    };

    let dial = |token: String| {
        let relay_addr = relay_addr.clone();
        async move {
            let lookup = iroh::address_lookup::MemoryLookup::new();
            lookup.add_endpoint_info(relay_addr.clone());
            let client = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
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

    let (first_node, mut first_status) = dial(token_for(0x11)).await;
    assert!(wait_connected(&mut first_status, Duration::from_secs(8)).await, "first owner never admitted");
    assert_eq!(admission.counts(&owner_a).sessions, 1, "first owner holds no row after admission");

    // Same owner, over the total of 1: the request reaches the server, the row
    // stays the first session's, and the client never connects.
    let before = arrivals.load(Ordering::SeqCst);
    let (second_node, mut second_status) = dial(token_for(0x11)).await;
    assert!(
        !wait_connected(&mut second_status, Duration::from_secs(3)).await,
        "same owner took a second session over the configured total of 1"
    );
    assert!(
        arrivals.load(Ordering::SeqCst) > before,
        "the second dial never reached the server: this is a connect failure, not a cap refusal"
    );
    assert_eq!(admission.counts(&owner_a).sessions, 1, "the refused dial changed the owner's row");
    // Stop retries before releasing the incumbent; the denied node must not
    // race the explicit reconnect below for the newly free slot.
    second_node.shutdown().await;

    // Another owner is not blocked, and owner A's row is untouched by it.
    let (other_node, mut other_status) = dial(token_for(0x22)).await;
    assert!(
        wait_connected(&mut other_status, Duration::from_secs(8)).await,
        "other owner was blocked by the first tenant"
    );
    assert_eq!(admission.counts(&owner_b).sessions, 1);
    assert_eq!(admission.counts(&owner_a).sessions, 1);

    // Closing the first session releases its slot, read from the map, and the
    // same owner is admitted again.
    first_node.shutdown().await;
    assert!(
        wait_sessions(&admission, &owner_a, 0, Duration::from_secs(8)).await,
        "closing the first session did not release its slot"
    );
    assert_eq!(admission.counts(&owner_b).sessions, 1, "releasing owner A touched owner B");
    let (again_node, mut again_status) = dial(token_for(0x11)).await;
    assert!(
        wait_connected(&mut again_status, Duration::from_secs(8)).await,
        "closing the first session did not release its slot"
    );
    assert_eq!(admission.counts(&owner_a).sessions, 1);

    again_node.shutdown().await;
    other_node.shutdown().await;
    let _ = router.shutdown().await;
    trigger.start();
    let _ = tokio::time::timeout(Duration::from_secs(8), join).await;
}
