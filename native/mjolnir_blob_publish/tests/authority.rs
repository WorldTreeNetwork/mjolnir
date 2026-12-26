//! Offline owner operations with throwaway keys. No socket is opened.

use std::os::unix::fs::{symlink, DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use dcbor::{CBORCase, CBOR};
use mjolnir_blob_publication::{
    check_advance, Advance, Artifact, Authority, BlobRoot, Delegate, FileName, Head, MediaType,
    NamespaceId, Operation, Policy, PublicKey, PublicationName, RecordId, Release, ReleaseVersion,
    Role, Sha256Digest, Signed, Signer, SoftwareSigner, Verifier, Visibility, Withdrawal,
};
use mjolnir_blob_publish::authority::{
    add_ci, export_public, extend, first, inspect, keygen, recover_head, remove_ci, withdraw,
    AuthorityError, KeyRole, Owner, Previous, Provenance, Removal, Target,
};
use mjolnir_blob_publish::{load_seed, SignerSource};

const NOW: u64 = 1_800_000_000;
const DAY: u64 = 86_400;
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

struct Lab {
    dir: PathBuf,
    namespace: NamespaceId,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// An owner, two CI keys `ci-1` and `ci-2`, and the first authority `a1`.
fn lab() -> Lab {
    let dir = empty_dir();
    let body = keygen(KeyRole::Owner, &dir.join("owner.key")).unwrap();
    let namespace = body["namespace"].as_str().unwrap().parse().unwrap();
    for name in ["ci-1", "ci-2"] {
        keygen(KeyRole::Ci, &dir.join(format!("{name}.key"))).unwrap();
        export_public(
            KeyRole::Ci,
            &SignerSource::KeyFile(&dir.join(format!("{name}.key"))),
            &dir.join(format!("{name}.pub")),
        )
        .unwrap();
    }
    let lab = Lab { dir, namespace };
    lab.sign("a1", NOW, |owner| {
        first(owner, &lab.path("ci-1.pub"), 365, 180)
    })
    .unwrap();
    lab
}

fn empty_dir() -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "mjolnir-blob-authority-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    dir
}

impl Lab {
    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn sign<T>(
        &self,
        out: &str,
        now: u64,
        run: impl FnOnce(&Owner<'_>) -> Result<T, AuthorityError>,
    ) -> Result<T, AuthorityError> {
        run(&Owner {
            key: SignerSource::KeyFile(&self.path("owner.key")),
            namespace: self.namespace,
            now,
            out: &self.path(out),
        })
    }

    fn signer(&self, name: &str) -> SoftwareSigner {
        SoftwareSigner::from_ed25519_seed(load_seed(&self.path(&format!("{name}.key"))).unwrap())
    }

    fn key(&self, name: &str) -> PublicKey {
        PublicKey::from_identikey(&self.signer(name).classical_public_key()).unwrap()
    }

    fn authority(&self, name: &str) -> Signed<Authority> {
        Signed::open(&std::fs::read(self.path(name)).unwrap()).unwrap()
    }

    fn release(&self, file: &str, build: u64, commit: Option<&str>) -> Signed<Release> {
        let release = Release {
            ns: self.namespace,
            name: name(),
            version: ReleaseVersion::new("2027.01.15").unwrap(),
            build,
            created: NOW,
            commit: commit.map(|text| text.parse().unwrap()),
            visibility: Visibility::Public,
            retain_until: NOW + 30 * DAY,
            artifacts: vec![Artifact {
                role: Role::new("image").unwrap(),
                root: BlobRoot::from_bytes([7; 32]),
                length: 1024,
                sha256: Sha256Digest::from_bytes([8; 32]),
                media: MediaType::new("application/octet-stream").unwrap(),
                filename: FileName::new("edgebox.img.xz").unwrap(),
                encryption: None,
            }],
        };
        let signed = Signed::sign(&release, &self.signer("ci-1")).unwrap();
        std::fs::write(self.path(file), signed.envelope()).unwrap();
        signed
    }

    /// Save a `resolve` body as the service frames it.
    fn resolve(&self, file: &str, authority: &str, head: &Signed<Head>, release: &Signed<Release>) {
        let body: Vec<CBOR> = [
            self.authority(authority).envelope(),
            head.envelope(),
            release.envelope(),
        ]
        .into_iter()
        .map(|item| CBORCase::ByteString(item.into()).into())
        .collect();
        std::fs::write(self.path(file), CBOR::from(body).to_cbor_data()).unwrap();
    }
}

fn name() -> PublicationName {
    PublicationName::new("edgebox-image").unwrap()
}

fn verifier(lab: &Lab) -> Verifier {
    Verifier::new(lab.namespace, Policy::default())
}

fn text(error: AuthorityError) -> String {
    error.to_string()
}

#[test]
fn keys_are_private_distinct_and_never_replaced() {
    let lab = lab();
    let owner = lab.path("owner.key");
    let meta = std::fs::metadata(&owner).unwrap();
    assert_eq!((meta.mode() & 0o777, meta.nlink()), (0o600, 1));
    assert_ne!(lab.key("ci-1"), lab.key("ci-2"));
    assert_eq!(lab.key("owner").namespace(), lab.namespace);

    let before = std::fs::read(&owner).unwrap();
    for role in [KeyRole::Owner, KeyRole::Ci] {
        assert!(matches!(keygen(role, &owner), Err(AuthorityError::Exists)));
    }
    let export = export_public(
        KeyRole::Ci,
        &SignerSource::KeyFile(&lab.path("ci-1.key")),
        &owner,
    );
    assert!(matches!(export, Err(AuthorityError::Exists)));
    assert_eq!(std::fs::read(&owner).unwrap(), before);

    // A dangling symlink is not followed.
    symlink(lab.path("elsewhere"), lab.path("link")).unwrap();
    let linked = keygen(KeyRole::Owner, &lab.path("link"));
    assert!(matches!(linked, Err(AuthorityError::Exists)));
    assert!(!lab.path("elsewhere").exists());

    std::fs::set_permissions(&lab.dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(keygen(KeyRole::Owner, &lab.path("shared")).is_err());
    assert!(!lab.path("shared").exists());
}

#[test]
fn first_authority_binds_one_narrow_ci_key() {
    let lab = lab();
    let signed = lab.authority("a1");
    let record = signed.record();
    assert_eq!((record.seq, record.prev), (1, None));
    assert_eq!(record.expires, NOW + 365 * DAY);
    let [delegate] = record.delegates.as_slice() else {
        panic!("one delegate");
    };
    assert_eq!(delegate.key, lab.key("ci-1"));
    assert_eq!(delegate.names, [name()].into());
    assert_eq!(delegate.exp, NOW + 180 * DAY);

    let current = verifier(&lab).authority(signed.clone(), NOW).unwrap();
    for op in [Operation::Upload, Operation::Release, Operation::Head] {
        assert!(current.permit(&delegate.key, &name(), op, NOW).is_ok());
    }
    let denied = current.permit(&delegate.key, &name(), Operation::Withdraw, NOW);
    assert!(denied.is_err());

    let again = lab.sign("a1", NOW, |o| first(o, &lab.path("ci-2.pub"), 365, 180));
    assert!(matches!(again, Err(AuthorityError::Exists)));
    assert_eq!(lab.authority("a1"), signed);
}

#[test]
fn wrong_owner_and_wrong_public_file_are_refused() {
    let lab = lab();
    let wrong = first(
        &Owner {
            key: SignerSource::KeyFile(&lab.path("ci-1.key")),
            namespace: lab.namespace,
            now: NOW,
            out: &lab.path("x"),
        },
        &lab.path("ci-2.pub"),
        365,
        180,
    );
    assert_eq!(
        text(wrong.unwrap_err()),
        "this key does not own the namespace"
    );
    export_public(
        KeyRole::Owner,
        &SignerSource::KeyFile(&lab.path("owner.key")),
        &lab.path("owner.pub"),
    )
    .unwrap();
    // A seed file and an owner export are both refused as a CI public key.
    for file in ["owner.pub", "ci-2.key"] {
        let made = lab.sign("x", NOW, |o| first(o, &lab.path(file), 365, 180));
        assert!(made.is_err(), "{file}");
    }
    assert!(!lab.path("x").exists());
}

#[test]
fn routine_rotation_keeps_the_head_valid() {
    let lab = lab();
    let (a1, a2) = (lab.path("a1"), lab.path("a2"));
    let release = lab.release("r", 41, Some(COMMIT));
    let old = Signed::sign(
        &Head::first(&release, NOW, NOW + 60 * DAY),
        &lab.signer("ci-1"),
    )
    .unwrap();

    let later = NOW + DAY;
    lab.sign("a2", later, |o| {
        add_ci(o, &a1, &lab.path("ci-2.pub"), 180, None)
    })
    .unwrap();
    let (first, second) = (lab.authority("a1"), lab.authority("a2"));
    assert_eq!(check_advance(Some(&first), &second), Ok(Advance::New));
    assert_eq!(second.record().delegates.len(), 2);
    // The head the old key signed is still served.
    let current = verifier(&lab).authority(second.clone(), later).unwrap();
    current.authorize_head(&old, later).unwrap();

    let gone = lab.key("ci-1");
    lab.resolve("resolve-old", "a2", &old, &release);
    let resolve = lab.path("resolve-old");
    let early = lab.sign("a3", later, |o| {
        remove_ci(o, &a2, &gone, &Removal::Routine { resolve: &resolve }, None)
    });
    assert!(text(early.unwrap_err()).contains("current head would stop"));

    // The new key renews. Removal is then safe.
    let renewed = Head::following(&old, &release, later, later + 60 * DAY).unwrap();
    let renewed = Signed::sign(&renewed, &lab.signer("ci-2")).unwrap();
    lab.resolve("resolve-new", "a2", &renewed, &release);
    let resolve = lab.path("resolve-new");
    lab.sign("a3", later, |o| {
        remove_ci(o, &a2, &gone, &Removal::Routine { resolve: &resolve }, None)
    })
    .unwrap();
    let third = lab.authority("a3");
    assert_eq!(check_advance(Some(&second), &third), Ok(Advance::New));
    let current = verifier(&lab).authority(third, later).unwrap();
    current.authorize_head(&renewed, later).unwrap();
    assert!(current.authorize_head(&old, later).is_err());

    // A snapshot from under another authority is stale evidence.
    let stale = lab.sign("x", later, |o| {
        let removal = Removal::Routine { resolve: &resolve };
        remove_ci(o, &lab.path("a3"), &lab.key("ci-2"), &removal, None)
    });
    assert!(text(stale.unwrap_err()).contains("different authority"));
}

#[test]
fn stolen_key_is_removed_its_release_withdrawn_and_the_head_replaced() {
    let lab = lab();
    let good = lab.release("good", 41, Some(COMMIT));
    let bad = lab.release("bad", 42, None);
    let thief = lab.signer("ci-1");
    let one = Signed::sign(&Head::first(&good, NOW, NOW + 60 * DAY), &thief).unwrap();
    let two = Head::following(&one, &bad, NOW, NOW + 60 * DAY).unwrap();
    let two = Signed::sign(&two, &thief).unwrap();
    lab.resolve("resolve", "a1", &two, &bad);

    let later = NOW + DAY;
    lab.sign("a2", later, |o| {
        remove_ci(
            o,
            &lab.path("a1"),
            &lab.key("ci-1"),
            &Removal::Emergency,
            None,
        )
    })
    .unwrap();
    let authority = lab.path("a2");
    assert!(lab.authority("a2").record().delegates.is_empty());
    let current = verifier(&lab)
        .authority(lab.authority("a2"), later)
        .unwrap();
    assert!(current.authorize_head(&two, later).is_err());

    let target = Target {
        file: &lab.path("bad"),
        id: bad.id(),
    };
    lab.sign("w", later, |o| {
        withdraw(o, &authority, &target, "signing key was stolen")
    })
    .unwrap();
    let withdrawal = Signed::<Withdrawal>::open(&std::fs::read(lab.path("w")).unwrap()).unwrap();
    assert_eq!(withdrawal.record().release, bad.id());
    current.authorize_withdrawal(&withdrawal, later).unwrap();

    // The snapshot and the service's 409 fields give the same link.
    let target = Target {
        file: &lab.path("good"),
        id: good.id(),
    };
    let build = Provenance {
        build: 41,
        commit: COMMIT,
    };
    let resolve = lab.path("resolve");
    let conflict = Previous::Conflict {
        seq: 2,
        id: two.id(),
    };
    for (out, previous) in [("h1", Previous::Resolve(&resolve)), ("h2", conflict)] {
        lab.sign(out, later, |o| {
            recover_head(o, &authority, &previous, &target, &build, 90)
        })
        .unwrap();
        let head = Signed::<Head>::open(&std::fs::read(lab.path(out)).unwrap()).unwrap();
        assert_eq!(check_advance(Some(&two), &head), Ok(Advance::New));
        assert_eq!(head.record().release, good.id());
        assert_eq!(head.record().expires, later + 90 * DAY);
        current.authorize_head(&head, later).unwrap();
        inspect(&lab.path(out), lab.namespace, Some(&authority), later).unwrap();
    }

    let wrong = Provenance {
        build: 42,
        commit: COMMIT,
    };
    let made = lab.sign("x", later, |o| {
        recover_head(
            o,
            &authority,
            &Previous::Resolve(&resolve),
            &target,
            &wrong,
            90,
        )
    });
    assert!(text(made.unwrap_err()).contains("build or commit"));
    let swapped = Target {
        file: &lab.path("bad"),
        id: good.id(),
    };
    let made = lab.sign("x", later, |o| withdraw(o, &authority, &swapped, "wrong"));
    assert!(matches!(made, Err(AuthorityError::Verify(_))));
    assert!(!lab.path("x").exists());
}

#[test]
fn expired_authority_is_extended_before_a_head_is_recovered() {
    let lab = lab();
    let release = lab.release("r", 41, Some(COMMIT));
    let head = Signed::sign(
        &Head::first(&release, NOW, NOW + 60 * DAY),
        &lab.signer("ci-1"),
    )
    .unwrap();
    lab.resolve("resolve", "a1", &head, &release);
    let later = NOW + 366 * DAY;
    let target = Target {
        file: &lab.path("r"),
        id: release.id(),
    };
    let build = Provenance {
        build: 41,
        commit: COMMIT,
    };
    let resolve = lab.path("resolve");
    let recover = |out: &str, authority: &str| {
        lab.sign(out, later, |o| {
            let previous = Previous::Resolve(&resolve);
            recover_head(o, &lab.path(authority), &previous, &target, &build, 90)
        })
    };
    assert!(recover("x", "a1").is_err());
    lab.sign("a2", later, |o| extend(o, &lab.path("a1"), 365))
        .unwrap();
    recover("h", "a2").unwrap();
}

#[test]
fn authority_changes_that_would_break_service_are_refused() {
    let lab = lab();
    let a1 = lab.path("a1");
    let new = lab.path("ci-2.pub");
    let cases: [(&str, Result<_, _>); 5] = [
        ("expire before", lab.sign("x", NOW, |o| extend(o, &a1, 100))),
        (
            "outlive",
            lab.sign("x", NOW, |o| add_ci(o, &a1, &new, 400, None)),
        ),
        (
            "already listed",
            lab.sign("x", NOW, |o| {
                add_ci(o, &a1, &lab.path("ci-1.pub"), 90, None)
            }),
        ),
        ("clock", lab.sign("x", NOW - 1, |o| extend(o, &a1, 400))),
        (
            "not in the current",
            lab.sign("x", NOW, |o| {
                remove_ci(o, &a1, &lab.key("ci-2"), &Removal::Emergency, None)
            }),
        ),
    ];
    for (want, got) in cases {
        let got = text(got.unwrap_err());
        assert!(got.contains(want), "{want}: {got}");
    }
    assert!(!lab.path("x").exists());

    // An authority made elsewhere with a wider delegate is not carried on.
    let wide = Authority::following(
        &lab.authority("a1"),
        NOW,
        NOW + 365 * DAY,
        vec![Delegate {
            key: lab.key("ci-1"),
            names: [name()].into(),
            ops: [Operation::Withdraw].into(),
            nbf: NOW,
            exp: NOW + 90 * DAY,
        }],
    )
    .unwrap();
    let wide = Signed::sign(&wide, &lab.signer("owner")).unwrap();
    std::fs::write(lab.path("wide"), wide.envelope()).unwrap();
    let kept = lab.sign("x", NOW, |o| extend(o, &lab.path("wide"), 400));
    assert!(text(kept.unwrap_err()).contains("wider"));
}

/// The commands in OFFLINE.md, through the binaries, with every output searched
/// for both seeds.
#[test]
fn commands_run_from_files_and_print_no_seed() {
    let dir = empty_dir();
    let mut all = String::new();
    let mut run = |line: &str, ok: bool| {
        let (tool, line) = match line.strip_prefix("publish: ") {
            Some(line) => (env!("CARGO_BIN_EXE_mjolnir-blob-publish"), line),
            None => (env!("CARGO_BIN_EXE_mjolnir-blob-authority"), line),
        };
        let out = Command::new(tool)
            .args(line.split(' '))
            .current_dir(&dir)
            .output()
            .unwrap();
        let shown = String::from_utf8(out.stdout).unwrap();
        let errors = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.success(), ok, "{line}: {shown}{errors}");
        all.push_str(&shown);
        all.push_str(&errors);
        shown
    };
    run("owner-keygen --out owner.key", true);
    run("owner-keygen --out owner.key", false);
    let public = run(
        "public --role owner --key-file owner.key --out owner.pub",
        true,
    );
    let public: serde_json::Value = serde_json::from_str(&public).unwrap();
    let ns = public["namespace"].as_str().unwrap();
    for ci in ["ci-1", "ci-2"] {
        run(&format!("ci-keygen --out {ci}.key"), true);
        run(
            &format!("public --role ci --key-file {ci}.key --out {ci}.pub"),
            true,
        );
    }
    let sign = format!("--owner-key-file owner.key --namespace {ns}");
    run(
        &format!("first {sign} --ci-public ci-1.pub --authority-days 365 --ci-days 180 --out a1"),
        true,
    );
    let shown = run(&format!("inspect --file a1 --namespace {ns}"), true);
    let shown: serde_json::Value = serde_json::from_str(&shown).unwrap();
    let key = shown["delegates"][0]["public_key"].as_str().unwrap();

    // The existing publisher accepts this key file and authority.
    std::fs::write(dir.join("edgebox.img.xz"), b"image").unwrap();
    let sha = "6105d6cc76af400325e94d588ce511be5bfdbb73b437dc51eca43917d7a43e3d";
    std::fs::write(
        dir.join("edgebox.img.xz.sha256"),
        format!("{sha}  edgebox.img.xz\n"),
    )
    .unwrap();
    std::fs::write(
        dir.join("edgebox.img.xz.manifest"),
        format!("format_version=1\ngit_commit={COMMIT}\nimage_sha256={sha}\nimage=edgebox.img.xz\nprofiles=pi\n"),
    )
    .unwrap();
    let plan = |ci: &str, authority: &str| {
        format!(
            "publish: plan --key-file {ci}.key --authority {authority} --namespace {ns} \
             --version 1 --build 41 --commit {COMMIT} --image edgebox.img.xz \
             --checksum edgebox.img.xz.sha256 --record edgebox.img.xz.manifest"
        )
    };
    run(&plan("ci-1", "a1"), true);
    run(&plan("ci-2", "a1"), false);

    run(
        &format!("add-ci {sign} --current a1 --ci-public ci-2.pub --ci-days 180 --out a2"),
        true,
    );
    run(&plan("ci-2", "a2"), true);
    // A removal must say how it treats the head.
    let remove = format!("remove-ci {sign} --current a2 --public-key {key} --out a3");
    run(&remove, false);
    run(&format!("{remove} --emergency"), true);
    run(&plan("ci-1", "a3"), false);
    run(
        &format!("extend {sign} --current a3 --authority-days 400 --out a4"),
        true,
    );
    run(
        &format!("inspect --file a4 --authority a3 --namespace {ns}"),
        true,
    );

    let lab = Lab {
        namespace: ns.parse().unwrap(),
        dir: dir.clone(),
    };
    let id = lab.release("r", 41, Some(COMMIT)).id();
    let target = format!("--authority a4 --release r --release-id {id}");
    let withdraw = format!("withdraw {sign} {target} --reason stolen-key --out w");
    run(&withdraw, false);
    run(&format!("{withdraw} --confirm-permanent"), true);
    let recover = format!("recover-head {sign} {target} --build 41 --commit {COMMIT} --out h");
    run(&recover, false);
    run(&format!("{recover} --current-seq 7"), false);
    run(
        &format!("{recover} --current-seq 7 --current-id {id}"),
        true,
    );
    for file in ["w", "h"] {
        run(
            &format!("inspect --file {file} --authority a4 --namespace {ns}"),
            true,
        );
    }

    for file in ["owner.key", "ci-1.key", "ci-2.key"] {
        let stored = std::fs::read_to_string(dir.join(file)).unwrap();
        let seed = stored.trim_end().strip_prefix("ed25519-seed:").unwrap();
        assert_eq!(seed.len(), 64);
        assert!(!all.contains(seed), "{file} leaked");
        let raw = load_seed(&dir.join(file)).unwrap();
        assert!(!all.contains(&RecordId::from_bytes(raw).to_string()));
    }
}
