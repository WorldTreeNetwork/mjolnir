//! Setup-guard release while a retained Writer terminal is still outstanding.
//!
//! A live session writer is dropped inside supervise when the WebTransport
//! connection closes. `Writer` drop resets that stream, so a later acknowledgement
//! on it cannot be observed. This test does not invent that delivery.
//!
//! The retained terminal is a real `Writer` on the same process-owned `Accounts`
//! book installed as the relay observer. Its acknowledgement gate is the scripted
//! budget pipe (`0` pending, `1` delivered), not a live QUIC window. Settlement
//! happens inside `Terminal::poll` after `deliver`. The test does not call the ledger.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;

use moq_auth::{Algorithm, Claims, Key, KeySet};

const KNOWN_N: usize = 32;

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

#[tokio::test]
async fn setup_release_keeps_terminal_then_settles_once() {
    let book = moq_net::hook_spike::Accounts::new(10_000, 64);
    let mut held = book.charge_known(KNOWN_N);
    assert!(held.poll().is_pending(), "scripted ack is still held");
    assert_eq!(book.settled(), 0);
    assert_eq!(book.released(), 0, "the written known-N is not refunded at flush");
    moq_relay::install_observer(book.adapter());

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
    let keys = Arc::new(Mutex::new(KeySet {
        keys: vec![Arc::new(signing.public().unwrap())],
    }));
    let admission = mjolnir_relay::Admission::new(mjolnir_relay::Limits {
        mode: mjolnir_relay::Mode::Sessions,
        max_sessions: 1,
        max_owners: 8,
    });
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
            let (_producer, consumer) = moq_auth::lease::Producer::new(grant);
            incoming.grant(consumer);
        }
    });

    let released_a = Arc::new(AtomicBool::new(false));
    let admission_cb = Arc::clone(&admission);
    let released_cb = Arc::clone(&released_a);
    let who_a = owner(0x11);
    cluster.set_setup_admit(Arc::new(move |root| {
        let mut guard = admission_cb.decide(root).map_err(|_| moq_relay::AdmitFail::Other)?;
        guard.setup().map_err(|_| moq_relay::AdmitFail::Other)?;
        let released = if root.ends_with(&who_a) {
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
    let token_a = sign(&signing, 0x11);
    let url_a: url::Url = format!("https://{quic}/?jwt={token_a}").parse().unwrap();
    let session_a = web.connect(url_a).established().await.expect("owner A");
    let who_a = owner(0x11);
    tokio::time::timeout(Duration::from_secs(5), async {
        while admission.counts(&who_a).sessions != 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("owner A counted");
    assert!(held.poll().is_pending(), "connect did not settle the retained terminal");

    drop(session_a);
    tokio::time::timeout(Duration::from_secs(5), async {
        while admission.counts(&who_a).sessions != 0 || !released_a.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("setup guard did not release");
    assert!(held.poll().is_pending(), "closing the connection did not ack this terminal");
    assert_eq!(book.settled(), 0, "connection shutdown did not settle the known-N");
    assert_eq!(book.released(), 0, "connection shutdown did not refund the known-N");

    let token_b = sign(&signing, 0x22);
    let url_b: url::Url = format!("https://{quic}/?jwt={token_b}").parse().unwrap();
    let session_b = web.connect(url_b).established().await.expect("owner B");
    let who_b = owner(0x22);
    tokio::time::timeout(Duration::from_secs(5), async {
        while admission.counts(&who_b).sessions != 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("owner B counted");
    assert_eq!(admission.counts(&who_a).sessions, 0);
    assert!(held.poll().is_pending(), "owner B did not settle owner A's terminal");

    let settled = book.settled();
    let released = book.released();
    let residue = book.residue();
    held.deliver();
    assert_eq!(held.poll(), Poll::Ready(true), "scripted delivery settles once");
    assert_eq!(book.settled(), settled + KNOWN_N as u64);
    assert_eq!(book.released(), released, "written bytes are not refunded");
    assert_eq!(book.residue(), residue, "settlement does not return the written quota");
    assert_eq!(held.poll(), Poll::Ready(true));
    assert_eq!(book.settled(), settled + KNOWN_N as u64, "a second poll does not charge again");
    assert_eq!(book.released(), released);
    assert_eq!(admission.counts(&who_a).sessions, 0);
    assert_eq!(admission.counts(&who_b).sessions, 1);

    drop(session_b);
    drop(held);
    trigger.start();
}
