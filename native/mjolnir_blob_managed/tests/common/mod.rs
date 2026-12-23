// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::PathBuf,
};

use mjolnir_blob_managed::{Config, ConfigError, ManagedStorage, StartupError};

pub struct Fixture {
    _temp: tempfile::TempDir,
    pub paths: PathBuf,
    pub vars: BTreeMap<&'static str, OsString>,
    pub credential: PathBuf,
}

impl Fixture {
    pub fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let paths = temp.path().canonicalize().unwrap();
        let mut fixture = Self {
            _temp: temp,
            credential: paths.join("b2-application-key"),
            paths,
            vars: BTreeMap::new(),
        };
        for (name, path) in [
            ("MANAGED_CACHE_DIR", "cache"),
            ("MANAGED_STATE_DIR", "state"),
            ("MANAGED_LEGACY_CACHE_DIR", "guest"),
            ("MANAGED_BTRFS_ROOT", "btrfs"),
        ] {
            let path = fixture.paths.join(path);
            fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
            fixture.vars.insert(name, path.into_os_string());
        }
        for (name, value) in [
            ("MANAGED_B2_BUCKET", "test-managed"),
            ("MANAGED_B2_REGION", "us-west-004"),
            ("MANAGED_B2_KEY_ID", "fakeManagedId"),
            ("MANAGED_LEGACY_BUCKET", "test-guest"),
            ("MANAGED_LEGACY_KEY_ID", "fakeGuestId"),
            ("MANAGED_LEGACY_OVERLAY_IP", "10.200.0.1"),
            ("MANAGED_CACHE_BYTES", "8192"),
            ("MANAGED_READ_BIND", "127.0.0.1:7224"),
            ("MANAGED_INGEST_BIND", "10.200.0.1:7225"),
        ] {
            fixture.vars.insert(name, value.into());
        }
        use std::io::Write;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o400)
            .open(&fixture.credential)
            .unwrap()
            .write_all(b"fake-application-key\n")
            .unwrap();
        fixture
    }

    pub fn config(&self) -> Result<Config, ConfigError> {
        Config::from_lookup(|name| self.vars.get(name).cloned())
    }

    pub async fn open(&self) -> Result<ManagedStorage, StartupError> {
        ManagedStorage::open(self.config().unwrap(), &self.credential).await
    }
}
