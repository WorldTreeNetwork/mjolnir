//! Product EdDSA assess is the only source of the tenant key.
//!
//! The setup slot is `admission::Admission`. The held observation is a test
//! latch keyed by that same owner string. It is not the moq Writer terminal,
//! not the scratch `Slots` map, and not an Iroh session.

use std::sync::Arc;
use std::time::Duration;

use moq_auth::{Algorithm, Claims, Key};

use super::admission::{Admission, AdmitError, Limits, Mode};
use super::{DEFAULT_MAX_TTL, KeySet, assess};

fn owner_id() -> String {
    bs58::encode([7u8; 32]).into_string()
}

fn other_id() -> String {
    bs58::encode([9u8; 32]).into_string()
}

fn sign(root: &str) -> (KeySet, String) {
    let key = Key::generate(Algorithm::EdDSA, None).unwrap();
    let now = kio::clock::wall();
    let claims = Claims::default()
        .with_root(root)
        .with_publish(["**".parse().unwrap()])
        .with_subscribe(["**".parse().unwrap()])
        .with_issued(now)
        .with_expires(now + Duration::from_secs(60));
    let token = key.sign(&claims).unwrap();
    let set = KeySet { keys: vec![Arc::new(key.public().unwrap())] };
    (set, token)
}

fn verified_root(root: &str) -> String {
    let (set, token) = sign(root);
    let grant = assess(Some(&token), root, &set, DEFAULT_MAX_TTL).expect("assess");
    grant.root.expect("grant root")
}

/// Bytes kept after the setup guard is gone. `release` retires them once.
struct Held {
    owner: String,
    bytes: u64,
    retired: bool,
}

impl Held {
    fn release(&mut self) -> u64 {
        if self.retired {
            return 0;
        }
        self.retired = true;
        let n = self.bytes;
        self.bytes = 0;
        n
    }
}

fn sessions(max: usize) -> Arc<Admission> {
    Admission::new(Limits {
        mode: Mode::Sessions,
        max_sessions: max,
        max_owners: 4096,
        owner_book: None,
        owner_book_closed: false,
    })
}

#[test]
fn assessed_owner_is_the_setup_key_and_outlives_the_slot() {
    let owner = owner_id();
    let open = verified_root(&format!("t/{owner}/~open/room"));
    let protected = verified_root(&format!("t/{owner}/room"));
    let wide = verified_root(&format!("t/{owner}/extra/room"));
    let bare = verified_root(&format!("t/{owner}"));
    for root in [&open, &protected, &wide, &bare] {
        let (id, _) = super::admission::owner_of_root(root).unwrap();
        assert_eq!(id, owner);
    }

    let (set, bad) = sign("t/not-an-owner/room");
    assert!(assess(Some(&bad), "", &set, DEFAULT_MAX_TTL).is_err());
    assert_eq!(
        super::admission::owner_of_root("t/not-an-owner/room"),
        Err(AdmitError::BadRoot)
    );
    assert_eq!(
        super::admission::owner_of_root(&format!("t/{owner}/")),
        Err(AdmitError::BadRoot)
    );

    let adm = sessions(1);
    let mut live = adm.decide(&open).unwrap();
    live.setup().unwrap();
    live.ok().unwrap();
    live.run().unwrap();
    assert_eq!(adm.decide(&protected).err(), Some(AdmitError::SessionsFull));
    assert_eq!(adm.decide(&wide).err(), Some(AdmitError::SessionsFull));
    assert_eq!(adm.decide(&bare).err(), Some(AdmitError::SessionsFull));
    assert_eq!(adm.decide("t/not-an-owner/room").err(), Some(AdmitError::BadRoot));
    assert_eq!(adm.counts(&owner).sessions, 1);

    let other = other_id();
    let other_root = verified_root(&format!("t/{other}/room"));
    let mut other_live = adm.decide(&other_root).unwrap();
    other_live.setup().unwrap();
    other_live.ok().unwrap();
    other_live.run().unwrap();
    assert_eq!(adm.counts(&other).sessions, 1);

    let mut held = Held { owner: owner.clone(), bytes: 18, retired: false };
    drop(live);
    assert_eq!(adm.counts(&owner).sessions, 0, "the setup slot released once");
    assert_eq!(adm.counts(&other).sessions, 1, "the other owner stays");
    assert_eq!(held.owner, owner);
    assert_eq!(held.bytes, 18, "slot release does not clear the held observation");
    assert_eq!(held.release(), 18);
    assert_eq!(held.release(), 0, "the observation retires once");
    assert_eq!(held.bytes, 0);
    assert_eq!(adm.counts(&other).sessions, 1);
    drop(other_live);
    assert_eq!(adm.counts(&other).sessions, 0);
}
