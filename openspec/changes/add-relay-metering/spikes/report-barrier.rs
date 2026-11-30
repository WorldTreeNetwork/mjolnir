//! Deterministic lease-close barrier. The synchronous report hook is not this proof.
//! Negative control: a detached poll_closed waiter drops its Admission guard, then acks.
//! Corrected path: supervise pauses after lease close and before the report await.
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

fn held(sessions: usize, released: bool) -> bool {
    sessions == 1 && !released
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

#[tokio::test]
async fn detached_waiter_fails_the_held_assertion() {
    let who = owner(0x11);
    let root = format!("t/{who}");
    let admission = mjolnir_relay::Admission::new(mjolnir_relay::Limits {
        mode: mjolnir_relay::Mode::Sessions,
        max_sessions: 1,
        max_owners: 8,
    });
    let mut guard = admission.decide(&root).unwrap();
    guard.setup().unwrap();
    guard.ok().unwrap();
    guard.run().unwrap();
    assert!(held(admission.counts(&who).sessions, false));

    let (producer, consumer) = moq_auth::lease::Producer::new(moq_auth::Grant::new(
        "**".parse::<moq_auth::Pattern>().unwrap(),
        "**".parse::<moq_auth::Pattern>().unwrap(),
    ));
    let dropped = Arc::new(AtomicBool::new(false));
    let dropped_task = Arc::clone(&dropped);
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let _ = kio::wait(|waiter| producer.poll_closed(waiter)).await;
        drop(guard);
        dropped_task.store(true, Ordering::SeqCst);
        let _ = tx.send(());
    });
    consumer.close(moq_auth::lease::Reason::Refused, moq_auth::Bytes::default());
    tokio::time::timeout(Duration::from_secs(2), rx)
        .await
        .expect("ack bound")
        .expect("ack");
    let sessions = admission.counts(&who).sessions;
    let released = dropped.load(Ordering::SeqCst);
    assert!(released && sessions == 0, "waiter acked before dropping the guard");
    let panicked = std::panic::catch_unwind(|| {
        assert!(held(sessions, released), "held while the detached waiter still owned the guard");
    })
    .is_err();
    assert!(panicked, "negative control must fail the held assertion");
    assert_eq!(sessions, 0);
}

#[tokio::test]
async fn supervise_pause_acks_poll_closed_while_guard_held() {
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
    config.web.ws = false;
    let mut relay = moq_relay::Relay::load(config).await.unwrap().with_signals(false);
    let quic = relay.quic_addr().unwrap();
    let admissions = relay.admissions().unwrap();
    let cluster = relay.cluster().clone();
    let trigger = relay.shutdown_trigger().clone();
    let ready = relay.ready();
    tokio::spawn(relay.run());
    ready.wait().await.unwrap();

    let signing = Key::generate(Algorithm::EdDSA, None).unwrap();
    let keys = Arc::new(Mutex::new(KeySet { keys: vec![Arc::new(signing.public().unwrap())] }));
    let admission = mjolnir_relay::Admission::new(mjolnir_relay::Limits {
        mode: mjolnir_relay::Mode::Sessions,
        max_sessions: 1,
        max_owners: 8,
    });
    let producers = Arc::new(Mutex::new(Vec::new()));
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
            let grant = match mjolnir_relay::web_grant(
                incoming.attached(),
                token.as_deref(),
                &path,
                &set,
                Duration::from_secs(3600),
            ) {
                Ok(grant) => grant,
                Err(err) => {
                    incoming.refuse(moq_relay::auth::Error::Forbidden(err.to_string()));
                    continue;
                }
            };
            let (producer, consumer) = moq_auth::lease::Producer::new(grant);
            producers_decider.lock().expect("producers").push(producer);
            incoming.grant(consumer);
        }
    });

    let released_live = Arc::new(AtomicBool::new(false));
    let admission_cb = Arc::clone(&admission);
    let released_cb = Arc::clone(&released_live);
    let who = owner(0x11);
    cluster.set_setup_admit(Arc::new(move |root| {
        let mut guard = admission_cb.decide(root).map_err(|_| moq_relay::AdmitFail::Other)?;
        guard.setup().map_err(|_| moq_relay::AdmitFail::Other)?;
        let released = if root.ends_with(&who) {
            Arc::clone(&released_cb)
        } else {
            Arc::new(AtomicBool::new(false))
        };
        Ok(Box::new(Hold { guard, released }) as Box<dyn moq_relay::SetupHold>)
    }));

    let mut web = moq_tokio::connect::Config::default();
    web.tls.insecure = Some(true);
    web.bind = Some("127.0.0.1:0".parse().unwrap());
    let web = web.init(Default::default()).unwrap().with_reconnect(false);
    let token = sign(&signing, 0x11);
    let url: url::Url = format!("https://{quic}/?jwt={token}").parse().unwrap();
    let session = web.connect(url.clone()).established().await.expect("owner A");
    let who = owner(0x11);
    tokio::time::timeout(Duration::from_secs(5), async {
        while admission.counts(&who).sessions != 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("session counted");

    moq_relay::arm_report_pause();
    let mut watch = moq_relay::report_pause_watch();
    let producer = producers.lock().expect("producers").pop().expect("producer");
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let closed = kio::wait(|waiter| producer.poll_closed(waiter)).await;
        let _ = tx.send(closed);
    });
    drop(session);
    tokio::time::timeout(Duration::from_secs(5), watch.wait_for(|reached| *reached))
        .await
        .expect("pause reached")
        .expect("watch");
    assert!(
        held(admission.counts(&who).sessions, released_live.load(Ordering::SeqCst)),
        "guard released before the report pause"
    );
    tokio::time::timeout(Duration::from_secs(2), rx)
        .await
        .expect("poll_closed ack bound")
        .expect("ack");
    assert!(
        held(admission.counts(&who).sessions, released_live.load(Ordering::SeqCst)),
        "poll_closed ack ran after the guard drop"
    );
    moq_relay::release_report_pause();
    tokio::time::timeout(Duration::from_secs(5), async {
        while admission.counts(&who).sessions != 0 || !released_live.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("release did not drop the guard");

    let again = web.connect(url).established().await.expect("re-admit");
    tokio::time::timeout(Duration::from_secs(5), async {
        while admission.counts(&who).sessions != 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("re-admit did not count");
    drop(again);
    trigger.start();
}
