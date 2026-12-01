//! A real Iroh accept reserves one configured session and releases it on close.
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moq_auth::{Algorithm, Claims, Key, KeySet};

fn owner(byte: u8) -> String {
    bs58::encode([byte; 32]).into_string()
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
    let alpns = moq_transport_iroh::alpns().into_iter().map(<[u8]>::to_vec).collect();
    let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::N0)
        .secret_key(iroh::SecretKey::generate())
        .alpns(alpns)
        .bind()
        .await
        .unwrap();
    let relay_id = endpoint.id();
    let router = mjolnir_relay::IrohSessions::new(cluster)
        .with_policy(policy)
        .with_limits(mjolnir_relay::Limits {
            mode: mjolnir_relay::Mode::Sessions,
            max_sessions: 1,
            max_owners: 4096,
            owner_book: None,
            owner_book_closed: false,
        })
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

    let dial = |token: String| async move {
        let client = iroh::Endpoint::builder(iroh::endpoint::presets::N0).bind().await.unwrap();
        let node = iroh_live::Node::new(client, iroh_live::NodeConfig::default());
        let config = iroh_live::RelayConfig::iroh(relay_id).with_token(token.parse().unwrap());
        let link = node.attach_relay(config).unwrap();
        (node, link.status())
    };

    let (first_node, mut first_status) = dial(token_for(0x11)).await;
    assert!(wait_connected(&mut first_status, Duration::from_secs(8)).await, "first owner never admitted");

    let (_second_node, mut second_status) = dial(token_for(0x11)).await;
    assert!(
        !wait_connected(&mut second_status, Duration::from_secs(3)).await,
        "same owner took a second session over the configured total of 1"
    );

    let (other_node, mut other_status) = dial(token_for(0x22)).await;
    assert!(
        wait_connected(&mut other_status, Duration::from_secs(8)).await,
        "other owner was blocked by the first tenant"
    );

    first_node.shutdown().await;
    let (_again_node, mut again_status) = dial(token_for(0x11)).await;
    assert!(
        wait_connected(&mut again_status, Duration::from_secs(8)).await,
        "closing the first session did not release its slot"
    );
    other_node.shutdown().await;
    let _ = router.shutdown().await;
    trigger.start();
    let _ = join.await;
}
