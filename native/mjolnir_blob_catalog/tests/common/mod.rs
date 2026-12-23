// SPDX-License-Identifier: AGPL-3.0-or-later
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use mjolnir_blob_catalog::local::LocalStore;
use mjolnir_blob_catalog::*;
use mjolnir_blob_publication::*;

pub const NOW: u64 = 1_800_000_000;
pub const DAY: u64 = 86_400;

/// Public test seeds.
pub fn key(seed: u8) -> SoftwareSigner {
    SoftwareSigner::from_ed25519_seed([seed; 32])
}

pub fn owner() -> SoftwareSigner {
    key(1)
}

/// May upload, release and move heads for `image` and `tools`. Not withdraw.
pub fn ci() -> SoftwareSigner {
    key(2)
}

pub fn public(signer: &SoftwareSigner) -> PublicKey {
    PublicKey::from_identikey(&signer.classical_public_key()).unwrap()
}

pub fn ns() -> NamespaceId {
    public(&owner()).namespace()
}

pub fn name(text: &str) -> PublicationName {
    PublicationName::new(text).unwrap()
}

pub fn sign<R: Record>(record: &R, signer: &SoftwareSigner) -> Signed<R> {
    Signed::sign(record, signer).unwrap()
}

pub fn delegate(exp: u64) -> Delegate {
    Delegate {
        key: public(&ci()),
        names: [name("image"), name("tools")].into(),
        ops: [Operation::Upload, Operation::Release, Operation::Head].into(),
        nbf: NOW - DAY,
        exp,
    }
}

pub fn authority() -> Signed<Authority> {
    let delegates = vec![delegate(NOW + 300 * DAY)];
    let record = Authority::first(&public(&owner()), NOW - DAY, NOW + 390 * DAY, delegates);
    sign(&record, &owner())
}

/// The owner removes CI.
pub fn authority_without_ci(current: &Signed<Authority>, now: u64) -> Signed<Authority> {
    let record = Authority::following(current, now, now + 390 * DAY, vec![]).unwrap();
    sign(&record, &owner())
}

pub fn root(byte: u8) -> BlobRoot {
    BlobRoot::from_bytes([byte; 32])
}

pub fn sha(byte: u8) -> Sha256Digest {
    Sha256Digest::from_bytes([byte ^ 0xff; 32])
}

pub const LENGTH: u64 = 1000;

pub fn artifact(byte: u8) -> Artifact {
    Artifact {
        role: Role::new(format!("role-{byte}")).unwrap(),
        root: root(byte),
        length: LENGTH,
        sha256: sha(byte),
        media: MediaType::new("application/octet-stream").unwrap(),
        filename: FileName::new(format!("file-{byte}.bin")).unwrap(),
        encryption: None,
    }
}

/// `build` makes the record ID unique.
pub fn release_record(of: &str, build: u64, roots: &[u8], retain_until: u64) -> Release {
    Release {
        ns: ns(),
        name: name(of),
        version: ReleaseVersion::new("1").unwrap(),
        build,
        created: NOW,
        commit: None,
        visibility: Visibility::Public,
        retain_until,
        artifacts: roots.iter().map(|byte| artifact(*byte)).collect(),
    }
}

pub fn release(of: &str, build: u64, roots: &[u8]) -> Signed<Release> {
    sign(&release_record(of, build, roots, NOW + 60 * DAY), &ci())
}

pub fn withdrawal(of: &Signed<Release>, now: u64) -> Signed<Withdrawal> {
    let record = Withdrawal {
        ns: ns(),
        name: of.record().name.clone(),
        release: of.id(),
        issued: now,
        reason: Reason::new("broken").unwrap(),
    };
    sign(&record, &owner())
}

pub fn first_head(target: &Signed<Release>) -> Signed<Head> {
    sign(&Head::first(target, NOW, NOW + 30 * DAY), &ci())
}

pub fn next_head(current: &Signed<Head>, target: &Signed<Release>, now: u64) -> Signed<Head> {
    let record = Head::following(current, target, now, now + 30 * DAY).unwrap();
    sign(&record, &ci())
}

pub fn intent(of: &str, byte: u8, nonce: u8, now: u64) -> Signed<UploadIntent> {
    let record = UploadIntent {
        ns: ns(),
        name: name(of),
        aud: Audience::new("https://ingest.example").unwrap(),
        nonce: Nonce::from_bytes([nonce; 32]),
        root: root(byte),
        length: LENGTH,
        expires: now + 300,
    };
    sign(&record, &ci())
}

pub fn evidence(intent: &Signed<UploadIntent>, byte: u8, now: u64) -> ReceiptEvidence {
    ReceiptEvidence {
        issuer: intent.signer(),
        namespace: ns(),
        name: intent.record().name.clone(),
        root: root(byte),
        length: LENGTH,
        sha256: sha(byte),
        expires: now + DAY,
        proof: ProofReady::confirmed(root(byte), LENGTH),
    }
}

pub fn upload(catalog: &Catalog, of: &str, byte: u8, now: u64) -> Result<Receipt, Error> {
    let intent = intent(of, byte, byte, now);
    let admission = catalog.admit(&intent)?;
    catalog.record_receipt(&intent, &evidence(&intent, byte, now), &admission)
}

pub type OnStep = Arc<dyn Fn(Step) + Send + Sync>;

/// One host directory, one bucket directory, one clock.
pub struct World {
    pub dir: tempfile::TempDir,
    pub store: Arc<LocalStore>,
    pub clock: Arc<AtomicU64>,
}

impl World {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("state")).unwrap();
        let store = Arc::new(LocalStore::open(dir.path().join("bucket")).unwrap());
        Self {
            dir,
            store,
            clock: Arc::new(AtomicU64::new(NOW)),
        }
    }

    /// With the first authority committed.
    pub fn published() -> (Self, Catalog) {
        let world = Self::new();
        let catalog = world.ready();
        catalog.commit(authority().envelope()).unwrap();
        (world, catalog)
    }

    pub fn state(&self) -> PathBuf {
        self.dir.path().join("state")
    }

    pub fn set(&self, now: u64) {
        self.clock.store(now, Ordering::SeqCst);
    }

    pub fn config(&self, state: &Path) -> Config {
        let clock = self.clock.clone();
        config(state, self.store.clone(), move || {
            clock.load(Ordering::SeqCst)
        })
    }

    pub fn open(&self) -> Catalog {
        Catalog::open(self.config(&self.state())).unwrap()
    }

    pub fn ready(&self) -> Catalog {
        let catalog = self.open();
        catalog.reconcile().unwrap();
        catalog
    }

    pub fn observed(&self, on_step: OnStep) -> Catalog {
        let catalog = Catalog::open(Config {
            on_step: Some(on_step),
            ..self.config(&self.state())
        })
        .unwrap();
        catalog.reconcile().unwrap();
        catalog
    }

    /// A new host with nothing but the bucket.
    pub fn rebuilt(&self, state: &str) -> Catalog {
        let state = self.dir.path().join(state);
        std::fs::create_dir(&state).unwrap();
        Catalog::open(self.config(&state)).unwrap()
    }
}

pub fn config(
    state: &Path,
    store: Arc<dyn JournalStore>,
    clock: impl Fn() -> u64 + Send + Sync + 'static,
) -> Config {
    Config {
        state_dir: state.to_owned(),
        namespace: ns(),
        policy: Policy::default(),
        history_policy: Policy::default(),
        limits: Limits::with_bytes(1_000_000),
        store,
        clock: Arc::new(clock),
        on_step: None,
    }
}

#[track_caller]
pub fn refused<T: std::fmt::Debug>(result: Result<T, Error>, expected: impl Into<Refusal>) {
    match result {
        Err(Error::Refused(refusal)) => assert_eq!(refusal, expected.into()),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// Everything a reader can see of these releases and names.
pub fn view(catalog: &Catalog, names: &[&str], releases: &[&Signed<Release>]) -> Vec<String> {
    let mut seen = Vec::new();
    for of in names {
        seen.push(match catalog.resolve(&name(of)) {
            Ok(s) => format!("{:?}", (s.authority.id(), s.head.id(), s.release.id())),
            Err(error) => format!("{error:?}"),
        });
    }
    for release in releases {
        seen.push(match catalog.pinned(&release.record().name, release.id()) {
            Ok(p) => format!("{:?}", (p.release.id(), p.live_until)),
            Err(error) => format!("{error:?}"),
        });
        for artifact in &release.record().artifacts {
            seen.push(format!("{:?}", catalog.live_root(artifact.root)));
        }
    }
    seen
}
