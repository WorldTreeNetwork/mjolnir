//! Scratch fixture. Compile only against the admission-guard successor.
//! The decider grants a lease and does not reserve. connection::start reserves
//! the shared Admission before SETUP OK and supervise drops that guard after
//! the end report.
use std::sync::atomic::{AtomicBool, Ordering};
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
        .with_expires(now + Duration::from_secs(120));
    key.sign(&claims).unwrap()
}

struct Hold {
    guard: mjolnir_relay::Guard,
    released: Arc<AtomicBool>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.released.store(true, Ordering::SeqCst);
    }
}

impl moq_relay::SetupHold for Hold {
    fn admitted(&mut self) -> Result<(), ()> {
        self.guard.ok().map_err(|_| ())?;
        self.guard.run().map_err(|_| ())?;
        Ok(())
    }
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

async fn wait_pending(admission: &mjolnir_relay::Admission, owner: &str, pending: usize) -> bool {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if admission.counts(owner).pending == pending {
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
async fn supervise_owns_the_shared_admission_guard() {
    let dir = tempfile::tempdir().unwrap();
    let key = rcgen::KeyPair::generate().unwrap();
    let params = rcgen::CertificateParams::new(vec!["localhost".into()]).unwrap();
    let cert = params.self_signed(&key).unwrap();
    std::fs::write(dir.path().join("cert.pem"), cert.pem()).unwrap();
    std::fs::write(dir.path().join("key.pem"), key.serialize_pem()).unwrap();
    moq_tokio::crypto::install_default().unwrap();

    let mut config = moq_relay::Config::default();
    config.listen.bind = Some("127.0.0.1:0".parse().unwrap());
    config.listen.tls.cert = vec![dir.path().join("cert.pem")];
    config.listen.tls.key = vec![dir.path().join("key.pem")];
    config.listen.timeout = Some(Duration::from_millis(400).into());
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
    });
    let producers: Arc<Mutex<Vec<moq_auth::lease::Producer>>> = Arc::new(Mutex::new(Vec::new()));
    let producers_decider = Arc::clone(&producers);
    let keys_decider = Arc::clone(&keys);
    tokio::spawn(async move {
        let mut admissions = admissions;
        while let Some(incoming) = admissions.next().await {
            let path = incoming.request.path.clone();
            let token = incoming.request.query.as_deref().and_then(|query| {
                query.split('&').find_map(|pair| {
                    let (key, value) = pair.split_once('=')?;
                    (key == "jwt").then(|| value.to_string())
                })
            });
            let set = keys_decider.lock().expect("keys").clone();
            let grant = match mjolnir_relay::web_grant(incoming.attached(), token.as_deref(), &path, &set, Duration::from_secs(3600))
            {
                Ok(grant) => grant,
                Err(err) => {
                    incoming.refuse(moq_relay::auth::Error::Forbidden(err.to_string()));
                    continue;
                }
            };
            if grant.validate().is_err() {
                incoming.refuse(moq_relay::auth::Error::Forbidden("grant rejected".into()));
                continue;
            }
            let (producer, consumer) = moq_auth::lease::Producer::new(grant);
            producers_decider.lock().expect("producers").push(producer);
            incoming.grant(consumer);
        }
    });

    let released_live = Arc::new(AtomicBool::new(false));
    let admission_cb = Arc::clone(&admission);
    let released_cb = Arc::clone(&released_live);
    let owner_a_holds = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    cluster.set_setup_admit(Arc::new(move |root| {
        let mut guard = admission_cb.decide(root).map_err(|err| match err {
            mjolnir_relay::AdmitError::SessionsFull => moq_relay::AdmitFail::SessionsFull,
            _ => moq_relay::AdmitFail::Other,
        })?;
        guard.setup().map_err(|_| moq_relay::AdmitFail::Other)?;
        let released = if root.ends_with(&owner(0x11)) && owner_a_holds.fetch_add(1, Ordering::SeqCst) == 1 {
            Arc::clone(&released_cb)
        } else {
            Arc::new(AtomicBool::new(false))
        };
        Ok(Box::new(Hold { guard, released }) as Box<dyn moq_relay::SetupHold>)
    }));

    let policy = mjolnir_relay::TokenPolicy {
        keys: Arc::clone(&keys),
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
    moq_relay::clear_report_held();
    moq_relay::clear_setup();
    moq_relay::record_branches(true);
    let full_before_cancel = admission.full_refusals();
    moq_relay::arm_hold();
    let early_token = sign(&signing, 0x11);
    let early = tokio::spawn({
        let connect = web_session(&early_token);
        async move { connect.established().await }
    });
    assert!(wait_pending(&admission, &owner_a, 1).await, "pre-OK reserve did not take pending");
    assert_eq!(admission.counts(&owner_a).sessions, 0);
    moq_relay::wait_for_hold().await;
    early.abort();
    let _ = early.await;
    // The gate stays closed. `request.expired` is the other arm of that select,
    // so the setup deadline drops the pending guard before SETUP OK and before
    // supervise. Notifying the gate let request.ok succeed and run the report.
    assert!(wait_pending(&admission, &owner_a, 0).await, "pre-OK failure kept the pending reserve");
    assert_eq!(admission.counts(&owner_a).sessions, 0);
    assert!(moq_relay::setup_branches().is_empty(), "pre-OK deadline took the OK select: {:?}", moq_relay::setup_branches());
    assert!(!moq_relay::report_held(), "pre-OK cancel reached the supervise report");
    moq_relay::record_branches(false);
    assert_eq!(admission.full_refusals(), full_before_cancel);
    moq_relay::disarm_hold();

    let seen = Arc::new(AtomicBool::new(false));
    let armed = Arc::new(AtomicBool::new(false));
    let seen_hook = Arc::clone(&seen);
    let armed_hook = Arc::clone(&armed);
    let released_hook = Arc::clone(&released_live);
    let admission_hook = Arc::clone(&admission);
    let owner_hook = owner_a.clone();
    moq_relay::set_report_hook(Arc::new(move || {
        if !armed_hook.swap(false, Ordering::SeqCst) {
            return;
        }
        assert!(!released_hook.load(Ordering::SeqCst), "guard dropped before the end report");
        assert_eq!(admission_hook.counts(&owner_hook).sessions, 1, "lease end released the session early");
        seen_hook.store(true, Ordering::SeqCst);
    }));

    let wt_a = web_session(&sign(&signing, 0x11)).established().await.expect("owner A webtransport");
    assert!(wait_sessions(&admission, &owner_a, 1).await, "owner A did not become a supervised session");
    assert_eq!(admission.counts(&owner_a).pending, 0);

    let full_before_iroh = admission.full_refusals();
    let (denied, mut denied_status) = dial(sign(&signing, 0x11)).await;
    let saw_full = tokio::time::timeout(Duration::from_secs(3), async {
        while admission.full_refusals() == full_before_iroh {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .is_ok();
    let iroh_refusals = admission.full_refusals();
    denied.shutdown().await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(saw_full && iroh_refusals == full_before_iroh + 1, "iroh denial was not one SessionsFull: before={full_before_iroh} at_stop={iroh_refusals}");
    assert_eq!(admission.full_refusals(), iroh_refusals, "iroh kept reserving after shutdown");
    assert!(!wait_connected(&mut denied_status, Duration::from_millis(300)).await, "same owner iroh connected");
    assert_eq!(admission.counts(&owner_a).sessions, 1);
    assert_eq!(admission.counts(&owner_a).pending, 0);

    let (iroh_b, mut status_b) = dial(sign(&signing, 0x22)).await;
    assert!(wait_connected(&mut status_b, Duration::from_secs(8)).await, "owner B iroh");
    assert_eq!(admission.counts(&owner_b).sessions, 1);

    armed.store(true, Ordering::SeqCst);
    {
        let live = producers.lock().expect("producers").pop().expect("live producer");
        live.revoke(moq_auth::lease::Reason::Refused);
    }
    assert!(
        tokio::time::timeout(Duration::from_secs(5), async {
            while !seen.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .is_ok(),
        "supervise did not reach the end report while still holding the guard"
    );
    assert!(wait_sessions(&admission, &owner_a, 0).await, "report return did not drop the guard");
    assert!(released_live.load(Ordering::SeqCst), "guard drop flag");
    drop(wt_a);

    let wt_again = web_session(&sign(&signing, 0x11)).established().await.expect("owner A reconnect");
    assert!(wait_sessions(&admission, &owner_a, 1).await, "reconnect");
    let full_before_wt = admission.full_refusals();
    drop(wt_again);
    assert!(wait_sessions(&admission, &owner_a, 0).await, "reconnect close");

    let (iroh_a, mut status_a) = dial(sign(&signing, 0x11)).await;
    assert!(wait_connected(&mut status_a, Duration::from_secs(8)).await, "owner A iroh");
    assert_eq!(admission.counts(&owner_a).sessions, 1);
    let denied_wt = web_session(&sign(&signing, 0x11)).established().await;
    assert!(denied_wt.is_err(), "webtransport admitted beside iroh");
    assert_eq!(admission.full_refusals(), full_before_wt + 1, "webtransport denial was not SessionsFull");
    assert_eq!(admission.counts(&owner_a).sessions, 1);
    assert_eq!(admission.counts(&owner_a).pending, 0);
    assert_eq!(admission.counts(&owner_b).sessions, 1);
    iroh_a.shutdown().await;
    assert!(wait_sessions(&admission, &owner_a, 0).await, "iroh close");
    let repeated = web_session(&sign(&signing, 0x11)).established().await.expect("webtransport after iroh close");
    assert!(wait_sessions(&admission, &owner_a, 1).await, "final reconnect");
    drop(repeated);
    iroh_b.shutdown().await;
    let _ = router.shutdown().await;
    trigger.start();
    let _ = tokio::time::timeout(Duration::from_secs(8), join).await;
}
