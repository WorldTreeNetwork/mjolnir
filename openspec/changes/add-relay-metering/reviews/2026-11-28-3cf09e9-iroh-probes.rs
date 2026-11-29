#[path = "../../../../native/mjolnir_relay/src/admission.rs"]
mod inspected_admission;
fn canonical_owner(text: &str) -> bool { mjolnir_relay::canonical_owner(text) }
// Review probe against the installed library: peer closes while policy is pending.
use moq_ext_access::policy::{Policy, PeerRequest, Decision};
#[derive(Debug)]
struct HeldPolicy { inner: mjolnir_relay::TokenPolicy, entered: Arc<tokio::sync::Notify>, resume: Arc<tokio::sync::Notify>, once: AtomicBool }
impl Policy<iroh::EndpointId> for HeldPolicy {
 async fn decide(&self, request: &PeerRequest<iroh::EndpointId>) -> Decision {
  let decision = self.inner.decide(request).await;
  if self.once.swap(false, std::sync::atomic::Ordering::SeqCst) {
   self.entered.notify_one(); self.resume.notified().await;
  }
  decision
 }
}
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
async fn closed_pending_peer_releases_reservation_before_readmit() {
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
    let entered = Arc::new(tokio::sync::Notify::new());
    let resume = Arc::new(tokio::sync::Notify::new());
    let policy = HeldPolicy { inner: policy, entered: entered.clone(), resume: resume.clone(), once: AtomicBool::new(true) };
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

    let (first_node, _status) = dial(token_for(0x11)).await;
    tokio::time::timeout(Duration::from_secs(8), entered.notified()).await.unwrap();
    first_node.shutdown().await;
    resume.notify_one();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (again_node, mut again_status) = dial(token_for(0x11)).await;
    assert!(wait_connected(&mut again_status, Duration::from_secs(8)).await, "closed pending peer leaked its reservation");
    again_node.shutdown().await;
    let _ = router.shutdown().await;
    trigger.start();
    let _ = join.await;
}

#[test]
fn owner_limit_validates_and_retains_known_owners() {
    use inspected_admission::{Admission, Limits, Mode, AdmitError};
    std::env::set_var("MJOLNIR_RELAY_LIMITS", "true");
    std::env::set_var("MJOLNIR_RELAY_LIMITS_PHASE", "mint_iroh");
    std::env::set_var("MJOLNIR_RELAY_MAX_SESSIONS", "1");
    std::env::remove_var("MJOLNIR_RELAY_MAX_OWNERS");
    assert_eq!(mjolnir_relay::Limits::from_env().mode, mjolnir_relay::Mode::FailClosed);
    for invalid in ["0", "4097", "oops", "1.5", "-1", "", " 1"] {
        std::env::set_var("MJOLNIR_RELAY_MAX_OWNERS", invalid);
        assert_eq!(mjolnir_relay::Limits::from_env().mode, mjolnir_relay::Mode::FailClosed);
    }
    for cap in [1, 4096] {
        std::env::set_var("MJOLNIR_RELAY_MAX_OWNERS", cap.to_string());
        assert_eq!(mjolnir_relay::Limits::from_env().max_owners, cap);
        let limits = Limits::from_env();
        assert_eq!(limits.mode, Mode::Sessions);
        let admission = Admission::new(limits);
        for i in 0..cap {
            let mut bytes = [0u8; 32]; bytes[..8].copy_from_slice(&(i as u64).to_le_bytes());
            let id = bs58::encode(bytes).into_string();
            let mut guard = admission.decide(&format!("t/{id}/room")).unwrap();
            assert_eq!(admission.decide(&format!("t/{id}/~open/room")).err(), Some(AdmitError::SessionsFull));
            guard.setup().unwrap(); guard.ok().unwrap(); guard.run().unwrap(); guard.drain();
            assert_eq!(admission.counts(&id).sessions, 0);
            drop(admission.decide(&format!("t/{id}/~open/room")).unwrap());
        }
        assert_eq!(admission.decide(&format!("t/{}/room", owner(0xff))).err(), Some(AdmitError::OwnersFull));
        let first = bs58::encode([0u8; 32]).into_string();
        drop(admission.decide(&format!("t/{first}/~open/reconnect")).unwrap());
    }
    for key in ["MJOLNIR_RELAY_LIMITS", "MJOLNIR_RELAY_LIMITS_PHASE", "MJOLNIR_RELAY_MAX_SESSIONS", "MJOLNIR_RELAY_MAX_OWNERS"] { std::env::remove_var(key); }
}
