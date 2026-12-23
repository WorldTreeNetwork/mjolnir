// SPDX-License-Identifier: AGPL-3.0-or-later

mod common;

use std::{fs, os::unix::fs::symlink};

use common::Fixture;
use mjolnir_blob_managed::{ConfigError, StartupError};

#[test]
fn rejects_shared_or_incomplete_configuration() {
    let mut f = Fixture::new();
    f.vars.insert("MANAGED_B2_BUCKET", "TEST-GUEST".into());
    assert!(matches!(f.config(), Err(ConfigError::SharedBucket)));
    f.vars.insert("MANAGED_B2_BUCKET", "test-managed".into());
    f.vars.insert("MANAGED_B2_KEY_ID", "fakeGuestId".into());
    assert!(matches!(f.config(), Err(ConfigError::SharedKey)));
    f.vars.insert("MANAGED_B2_KEY_ID", "fakeManagedId".into());
    f.vars.remove("MANAGED_LEGACY_KEY_ID");
    assert!(matches!(
        f.config(),
        Err(ConfigError::Invalid("MANAGED_LEGACY_KEY_ID"))
    ));
    assert!(matches!(
        mjolnir_blob_managed::Config::from_lookup(|_| None),
        Err(ConfigError::Invalid(_))
    ));
}

#[test]
fn rejects_ambient_guest_or_reclaim_credentials() {
    for name in [
        "B2_APPLICATION_KEY",
        "MANAGED_B2_APPLICATION_KEY",
        "MANAGED_RECLAIM_KEY_ID",
    ] {
        let mut f = Fixture::new();
        f.vars.insert(name, "fake".into());
        assert!(matches!(f.config(), Err(ConfigError::Forbidden(key)) if key == name));
    }
}

#[test]
fn listener_addresses_are_fixed_by_role() {
    let mut f = Fixture::new();
    let roles = f.config().unwrap().listeners();
    assert_eq!(roles.read().to_string(), "127.0.0.1:7224");
    assert_eq!(roles.ingest().to_string(), "10.200.0.1:7225");

    for (role, addresses) in [
        (
            "MANAGED_READ_BIND",
            [
                "0.0.0.0:7224",
                "[::]:7224",
                "10.200.0.1:7224",
                "127.0.0.1:7225",
            ],
        ),
        (
            "MANAGED_INGEST_BIND",
            [
                "0.0.0.0:7225",
                "[::]:7225",
                "203.0.113.10:7225",
                "10.200.0.2:7225",
            ],
        ),
    ] {
        let original = f.vars[role].clone();
        for addr in addresses {
            f.vars.insert(role, addr.into());
            assert!(matches!(f.config(), Err(ConfigError::Invalid(key)) if key == role));
        }
        f.vars.insert(role, original);
    }
    f.vars.insert("MANAGED_INGEST_BIND", "[::1]:7225".into());
    assert!(f.config().is_ok());
}

#[tokio::test]
async fn refuses_missing_credential_and_preserves_state() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let metadata = f.paths.join("state/metadata");
    fs::write(&metadata, b"reference state").unwrap();
    fs::set_permissions(&metadata, fs::Permissions::from_mode(0o600)).unwrap();
    let store = f.open().await.unwrap();
    assert_eq!(store.state_dir(), f.paths.join("state"));
    assert_eq!(store.cache().budget(), 8192);
    assert_eq!(
        fs::read(store.state_dir().join("metadata")).unwrap(),
        b"reference state"
    );
    drop(store);

    fs::remove_file(&f.credential).unwrap();
    let pending = f.paths.join("cache/incoming/untouched");
    fs::write(&pending, b"pending").unwrap();
    for entry in [
        "cache/incoming",
        "cache/objects",
        "cache/incoming/untouched",
    ] {
        let path = f.paths.join(entry);
        fs::set_permissions(
            &path,
            fs::Permissions::from_mode(if path.is_dir() { 0o700 } else { 0o600 }),
        )
        .unwrap();
    }
    assert!(matches!(f.open().await, Err(StartupError::Credential)));
    assert_eq!(fs::read(&pending).unwrap(), b"pending");

    symlink(&pending, &f.credential).unwrap();
    assert!(matches!(f.open().await, Err(StartupError::Credential)));
}

#[tokio::test]
async fn rejects_overlap_in_either_direction_and_resolves_legacy_alias() {
    for (name, path) in [
        ("MANAGED_CACHE_DIR", "guest"),
        ("MANAGED_STATE_DIR", "guest/child"),
        ("MANAGED_CACHE_DIR", "btrfs/child"),
        ("MANAGED_BTRFS_ROOT", "state/child"),
        ("MANAGED_LEGACY_CACHE_DIR", "cache/child"),
        ("MANAGED_STATE_DIR", "cache/child"),
        ("MANAGED_LEGACY_CACHE_DIR", "alias"),
    ] {
        let mut f = Fixture::new();
        fs::create_dir(f.paths.join("guest/child")).unwrap();
        fs::create_dir(f.paths.join("btrfs/child")).unwrap();
        fs::create_dir(f.paths.join("cache/child")).unwrap();
        symlink(f.paths.join("cache"), f.paths.join("alias")).unwrap();
        f.vars.insert(name, f.paths.join(path).into_os_string());
        assert!(
            matches!(f.open().await, Err(StartupError::Overlap(_, _))),
            "{name}={path}"
        );
        assert!(!f.paths.join("cache/objects").exists());
        assert!(!f.paths.join("guest/incoming").exists());
    }
}

#[tokio::test]
async fn refuses_symlink_roots_ancestors_and_entries_before_cache_sweep() {
    for (name, requested, link, target) in [
        ("MANAGED_CACHE_DIR", "alias", "alias", "guest"),
        ("MANAGED_STATE_DIR", "alias/child", "alias", "guest"),
        ("MANAGED_CACHE_DIR", "cache", "cache/incoming", "guest"),
        ("MANAGED_CACHE_DIR", "cache", "cache/objects", "btrfs"),
        ("MANAGED_STATE_DIR", "state", "state/catalog", "guest"),
    ] {
        let mut f = Fixture::new();
        fs::create_dir(f.paths.join("guest/child")).unwrap();
        let marker = f.paths.join("guest/marker");
        fs::write(&marker, b"keep").unwrap();
        symlink(f.paths.join(target), f.paths.join(link)).unwrap();
        f.vars
            .insert(name, f.paths.join(requested).into_os_string());

        assert!(
            matches!(f.open().await, Err(StartupError::UnsafePath(_))),
            "{link}"
        );
        assert_eq!(fs::read(marker).unwrap(), b"keep");
    }
}

#[tokio::test]
async fn refuses_hard_linked_metadata() {
    let f = Fixture::new();
    let file = f.paths.join("guest/marker");
    fs::write(&file, b"keep").unwrap();
    fs::hard_link(&file, f.paths.join("state/metadata")).unwrap();
    assert!(matches!(
        f.open().await,
        Err(StartupError::UnsafePath("MANAGED_STATE_DIR"))
    ));
    assert_eq!(fs::read(file).unwrap(), b"keep");
}

#[tokio::test]
async fn refuses_credentials_inside_storage_trees() {
    let mut f = Fixture::new();
    let credential = f.paths.join("state/application-key");
    fs::rename(&f.credential, &credential).unwrap();
    f.credential = credential;
    assert!(matches!(
        f.open().await,
        Err(StartupError::Overlap(
            "CREDENTIALS_DIRECTORY",
            "MANAGED_STATE_DIR"
        ))
    ));
    assert!(!f.paths.join("cache/objects").exists());
}

#[test]
fn binary_refuses_a_shared_key_before_initializing() {
    let mut f = Fixture::new();
    f.vars.insert("MANAGED_B2_KEY_ID", "fakeGuestId".into());
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_mjolnir-blob-managed"))
        .env_clear()
        .envs(&f.vars)
        .env("CREDENTIALS_DIRECTORY", &f.paths)
        .output()
        .unwrap();
    assert!(!result.status.success());
    let message = String::from_utf8(result.stderr).unwrap();
    if rustix::process::geteuid().is_root() {
        assert!(message.contains("requires an unprivileged user"));
    } else {
        assert!(message.contains("SharedKey"));
    }
    assert!(!message.contains("fakeGuestId"));
    assert!(!f.paths.join("cache/objects").exists());
}
