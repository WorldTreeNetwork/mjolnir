//! A key file, a `file:` reference and a wallet identity give the same signer,
//! and nothing else is tried. Throwaway keys and wallets. No socket is opened.
//!
//! Each command runs without the user's IdentiKey variables, with its own home
//! directory and with the OS keychain off.

use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use identikey_wallet::{BasicIdentity, Wallet, WalletData};
use mjolnir_blob_publication::{Authority, Signed, Signer, SoftwareSigner};
use mjolnir_blob_publish::authority::{export_public, first, keygen, KeyRole, Owner};
use mjolnir_blob_publish::{load_seed, SignerSource};
use serde_json::Value;

const NOW: u64 = 1_800_000_000;
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const PASSWORD: &str = "disposable-test-password";
const NOT_OPENED: &str = "signing identity could not be opened; no other identity was tried";

struct Lab {
    dir: PathBuf,
    namespace: String,
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Ran {
    ok: bool,
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// An owner and two CI keys as files, and a wallet that holds the owner as
/// `owner` and the first CI key as `ci-1`. `owner` is the active identity.
fn lab() -> Lab {
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "mjolnir-blob-signers-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let owner = keygen(KeyRole::Owner, &dir.join("owner.key")).unwrap();
    for name in ["ci-1", "ci-2"] {
        let key = dir.join(format!("{name}.key"));
        keygen(KeyRole::Ci, &key).unwrap();
        let source = SignerSource::KeyFile(&key);
        export_public(KeyRole::Ci, &source, &dir.join(format!("{name}.pub"))).unwrap();
    }

    let mut data = WalletData::<BasicIdentity>::new();
    for name in ["owner", "ci-1"] {
        let seed = load_seed(&dir.join(format!("{name}.key"))).unwrap();
        let public = SoftwareSigner::from_ed25519_seed(seed).classical_public_key();
        let identity = BasicIdentity::new(NOW, public.bytes.to_vec(), seed.to_vec());
        data.identities.insert(name.into(), identity);
    }
    data.active_identity = Some("owner".into());
    Wallet::create(dir.join("test.ikeyw"), data, PASSWORD).unwrap();

    Lab {
        namespace: owner["namespace"].as_str().unwrap().into(),
        dir,
    }
}

impl Lab {
    fn run(&self, tool: &str, line: &str, env: &[(&str, &str)]) -> Ran {
        let mut command = Command::new(tool);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("IDENTIKEY_") {
                command.env_remove(name);
            }
        }
        let out = command
            .args(line.split_whitespace())
            .current_dir(&self.dir)
            .env("HOME", &self.dir)
            .env("XDG_DATA_HOME", &self.dir)
            .env("IDENTIKEY_NO_KEYCHAIN", "1")
            .envs(env.iter().copied())
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        Ran {
            ok: out.status.success(),
            code: out.status.code(),
            stdout: String::from_utf8(out.stdout).unwrap(),
            stderr: String::from_utf8(out.stderr).unwrap(),
        }
    }

    fn authority(&self, line: &str, env: &[(&str, &str)]) -> Ran {
        self.run(env!("CARGO_BIN_EXE_mjolnir-blob-authority"), line, env)
    }

    fn publish(&self, line: &str, env: &[(&str, &str)]) -> Ran {
        self.run(env!("CARGO_BIN_EXE_mjolnir-blob-publish"), line, env)
    }

    /// Sign the first authority with a fixed clock and return its bytes.
    fn first(&self, key: SignerSource<'_>, out: &str) -> Result<Vec<u8>, String> {
        let owner = Owner {
            key,
            namespace: self.namespace.parse().unwrap(),
            now: NOW,
            out: &self.dir.join(out),
        };
        first(&owner, &self.dir.join("ci-1.pub"), 365, 180).map_err(|e| e.to_string())?;
        Ok(std::fs::read(self.dir.join(out)).unwrap())
    }

    /// Write the three artifacts and return the flags `plan` needs for them.
    fn bundle(&self) -> String {
        let image = "edgebox.img.xz";
        let sha = "6105d6cc76af400325e94d588ce511be5bfdbb73b437dc51eca43917d7a43e3d";
        let write = |name: String, text: String| std::fs::write(self.dir.join(name), text).unwrap();
        write(image.into(), "image".into());
        write(format!("{image}.sha256"), format!("{sha}  {image}\n"));
        write(
            format!("{image}.manifest"),
            format!("format_version=1\ngit_commit={COMMIT}\nimage_sha256={sha}\nimage={image}\nprofiles=pi\n"),
        );
        format!(
            "--namespace {} --version 1 --build 41 --commit {COMMIT} --image {image} \
             --checksum {image}.sha256 --record {image}.manifest --now {NOW}",
            self.namespace
        )
    }
}

fn wallet_env() -> [(&'static str, &'static str); 2] {
    [
        ("IDENTIKEY_WALLET", "test.ikeyw"),
        ("IDENTIKEY_WALLET_PASSWORD", PASSWORD),
    ]
}

#[test]
fn file_reference_signs_the_same_bytes_as_a_key_file() {
    let lab = lab();
    let path = lab.dir.join("owner.key");
    let reference = format!("file:{}", path.display());
    let from_file = lab.first(SignerSource::KeyFile(&path), "a-file").unwrap();
    let identity = SignerSource::Identity {
        reference: &reference,
        wallet: None,
        non_interactive: true,
    };
    assert_eq!(lab.first(identity, "a-ref").unwrap(), from_file);

    let bundle = lab.bundle();
    std::fs::write(lab.dir.join("a1"), &from_file).unwrap();
    let plan = |key: &str| lab.publish(&format!("plan {key} --authority a1 {bundle}"), &[]);
    let old = plan("--key-file ci-1.key");
    let new = plan("--identity file:ci-1.key --non-interactive");
    assert!(old.ok, "{}", old.stderr);
    assert!(new.ok, "{}", new.stderr);
    assert_eq!(old.stdout, new.stdout);
    let body: Value = serde_json::from_str(&new.stdout).unwrap();
    assert_eq!(body["network"], "not contacted");
}

#[test]
fn file_reference_keeps_the_key_file_protections() {
    let lab = lab();
    let path = lab.dir.join("owner.key");
    std::os::unix::fs::symlink(&path, lab.dir.join("link.key")).unwrap();
    std::fs::write(lab.dir.join("open.key"), std::fs::read(&path).unwrap()).unwrap();
    let shared = std::fs::Permissions::from_mode(0o644);
    std::fs::set_permissions(lab.dir.join("open.key"), shared).unwrap();
    for name in ["link.key", "open.key", "absent.key"] {
        let reference = format!("file:{}", lab.dir.join(name).display());
        let identity = SignerSource::Identity {
            reference: &reference,
            wallet: None,
            non_interactive: true,
        };
        assert_eq!(lab.first(identity, "x").unwrap_err(), NOT_OPENED, "{name}");
    }
    assert!(!lab.dir.join("x").exists());
}

#[test]
fn wallet_identity_is_the_same_key_as_its_file() {
    let lab = lab();
    let env = wallet_env();
    let file = lab.authority("public --role owner --key-file owner.key --out f.pub", &[]);
    assert!(file.ok, "{}", file.stderr);
    let by_env = lab.authority(
        "public --role owner -i owner --non-interactive --out e.pub",
        &env,
    );
    assert!(by_env.ok, "{}", by_env.stderr);
    let by_flag = lab.authority(
        "public --role owner -i owner --wallet test.ikeyw --non-interactive --out w.pub",
        &env[1..],
    );
    assert!(by_flag.ok, "{}", by_flag.stderr);
    for name in ["e.pub", "w.pub"] {
        let made = std::fs::read(lab.dir.join(name)).unwrap();
        assert_eq!(made, std::fs::read(lab.dir.join("f.pub")).unwrap());
    }

    let a1 = lab
        .first(SignerSource::KeyFile(&lab.dir.join("owner.key")), "a1")
        .unwrap();
    assert_eq!(Signed::<Authority>::open(&a1).unwrap().record().seq, 1);
    let bundle = lab.bundle();
    let plan = |key: &str| lab.publish(&format!("plan {key} --authority a1 {bundle}"), &env);
    let old = plan("--key-file ci-1.key");
    let new = plan("-i ci-1 --non-interactive");
    assert!(new.ok, "{}", new.stderr);
    assert_eq!(old.stdout, new.stdout);

    for name in ["owner.key", "ci-1.key"] {
        let stored = std::fs::read_to_string(lab.dir.join(name)).unwrap();
        let seed = stored.trim_end().strip_prefix("ed25519-seed:").unwrap();
        for ran in [&by_env, &by_flag, &new] {
            assert!(!ran.stdout.contains(seed) && !ran.stderr.contains(seed));
        }
    }
}

/// The active identity owns the namespace, so a fallback would succeed.
#[test]
fn a_failed_reference_never_uses_another_key() {
    let lab = lab();
    let env = wallet_env();
    let sign = |key: &str, env: &[(&str, &str)]| {
        let ran = lab.authority(
            &format!(
                "first {key} --non-interactive --namespace {} --ci-public ci-1.pub \
                 --authority-days 365 --ci-days 180 --out x",
                lab.namespace
            ),
            env,
        );
        assert!(!lab.dir.join("x").exists(), "{key}");
        ran
    };
    // A missing name, a missing file and a path that lacks `file:`.
    for key in ["-i missing", "-i file:missing.key", "-i owner.key"] {
        let ran = sign(key, &env);
        assert!(!ran.ok, "{key}");
        assert_eq!(ran.stderr.trim(), NOT_OPENED, "{key}");
    }
    // The wallet flag wins over the variable, and a missing wallet is an error.
    let ran = sign("-i owner --wallet absent.ikeyw", &env);
    assert!(!ran.ok && ran.stderr.contains(NOT_OPENED), "{}", ran.stderr);
    assert!(!lab.dir.join("absent.ikeyw").exists());
    // No password, and no permission to ask for one.
    let ran = sign("-i owner", &env[..1]);
    assert!(!ran.ok && ran.stderr.contains(NOT_OPENED), "{}", ran.stderr);
    // A CI identity has no owner rights.
    let ran = sign("-i ci-1", &env);
    assert!(!ran.ok);
    assert_eq!(ran.stderr.trim(), "this key does not own the namespace");
}

#[test]
fn a_command_needs_exactly_one_key() {
    let lab = lab();
    let ns = &lab.namespace;
    let env = wallet_env();
    let plan = format!("plan --authority a1 {}", lab.bundle());
    let extend = format!("extend --namespace {ns} --current a1 --authority-days 365 --out x");
    let public = "public --role ci --out x";
    for (publish, line, file) in [
        (true, plan.as_str(), "--key-file ci-1.key"),
        (false, extend.as_str(), "--owner-key-file owner.key"),
        (false, public, "--key-file ci-1.key"),
    ] {
        for keys in [
            String::new(),
            "-i".into(),
            "--identity=".into(),
            "--wallet test.ikeyw".into(),
            format!("{file} -i ci-1"),
            format!("{file} --wallet test.ikeyw"),
        ] {
            let line = format!("{line} {keys}");
            let ran = if publish {
                lab.publish(&line, &env)
            } else {
                lab.authority(&line, &env)
            };
            assert_eq!(ran.code, Some(2), "{line}: {}", ran.stderr);
            assert!(!lab.dir.join("x").exists(), "{line}");
        }
    }
    // The wallet variable alone does not conflict with a key file.
    let ran = lab.authority("public --role ci --key-file ci-1.key --out ok", &env);
    assert!(ran.ok, "{}", ran.stderr);
}

#[test]
fn ikey_auth_names_run_the_owner_commands() {
    let lab = lab();
    let env = wallet_env();
    let sign = format!("-i owner --non-interactive --namespace {}", lab.namespace);
    let run = |line: &str, ok: bool| {
        let ran = lab.authority(line, &env);
        assert_eq!(ran.ok, ok, "{line}: {}", ran.stderr);
        ran
    };
    let shown = run(
        &format!(
            "new --profile blob-publication {sign} --ci-public ci-1.pub \
             --authority-days 365 --ci-days 180 --out a1"
        ),
        true,
    );
    let shown: Value = serde_json::from_str(&shown.stdout).unwrap();
    let ci = &shown["delegates"][0];
    assert_eq!(ci["ops"], serde_json::json!(["head", "release", "upload"]));
    let old = ci["public_key"].as_str().unwrap();
    run(
        &format!("delegate {sign} --current a1 --ci-public ci-2.pub --ci-days 180 --out a2"),
        true,
    );
    // The aliases keep the checks: a removal must say how it treats the head.
    let revoke = format!("revoke {sign} --current a2 --public-key {old} --out a3");
    run(&revoke, false);
    run(&format!("{revoke} --emergency"), true);
    run(
        &format!(
            "--profile blob-publication renew {sign} --current a3 --authority-days 400 --out a4"
        ),
        true,
    );
    let ns = &lab.namespace;
    let last = run(
        &format!("inspect --file a4 --authority a3 --namespace {ns}"),
        true,
    );
    let last: Value = serde_json::from_str(&last.stdout).unwrap();
    assert_eq!(last["seq"], 4);
    assert_eq!(last["delegates"].as_array().unwrap().len(), 1);

    let other = format!("renew --profile other {sign} --current a4 --authority-days 400 --out x");
    run(&other, false);
    assert!(!lab.dir.join("x").exists());
}
