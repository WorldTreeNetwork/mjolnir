// SPDX-License-Identifier: AGPL-3.0-or-later

use std::ffi::OsString;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("missing or invalid {0}")]
    Invalid(&'static str),
    #[error("managed service received forbidden configuration {0}")]
    Forbidden(&'static str),
    #[error("managed and legacy buckets must differ")]
    SharedBucket,
    #[error("managed and legacy key IDs must differ")]
    SharedKey,
}

#[derive(Clone, Copy)]
pub struct ListenerRoles {
    read: SocketAddr,
    ingest: SocketAddr,
}

impl ListenerRoles {
    pub fn read(self) -> SocketAddr {
        self.read
    }

    pub fn ingest(self) -> SocketAddr {
        self.ingest
    }
}

/// Only successfully parsed configuration can be passed to startup.
pub struct Config {
    pub(crate) bucket: String,
    pub(crate) region: String,
    pub(crate) key_id: String,
    pub(crate) cache_dir: PathBuf,
    pub(crate) state_dir: PathBuf,
    pub(crate) legacy_cache_dir: PathBuf,
    pub(crate) btrfs_root: PathBuf,
    pub(crate) cache_bytes: u64,
    listeners: ListenerRoles,
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|name| std::env::var_os(name))
    }

    /// The lookup supplies configuration only. The application key lives in
    /// a separate service credential file.
    pub fn from_lookup(get: impl Fn(&str) -> Option<OsString>) -> Result<Self, ConfigError> {
        for name in [
            "B2_BUCKET",
            "B2_KEY_ID",
            "B2_APPLICATION_KEY",
            "B2_ENDPOINT",
            "B2_REGION",
            "MANAGED_B2_APPLICATION_KEY",
            "MANAGED_B2_ENDPOINT",
            "MANAGED_RECLAIM_KEY_ID",
            "MANAGED_RECLAIM_APPLICATION_KEY",
        ] {
            if get(name).is_some() {
                return Err(ConfigError::Forbidden(name));
            }
        }

        let value = |name: &'static str| {
            get(name)
                .and_then(|v| v.into_string().ok())
                .filter(|v| !v.is_empty() && v.trim() == v)
                .ok_or(ConfigError::Invalid(name))
        };

        let bucket = value("MANAGED_B2_BUCKET")?;
        let legacy_bucket = value("MANAGED_LEGACY_BUCKET")?;
        if !bucket_name(&bucket) {
            return Err(ConfigError::Invalid("MANAGED_B2_BUCKET"));
        }
        if !bucket_name(&legacy_bucket) {
            return Err(ConfigError::Invalid("MANAGED_LEGACY_BUCKET"));
        }
        if bucket.eq_ignore_ascii_case(&legacy_bucket) {
            return Err(ConfigError::SharedBucket);
        }

        let key_id = value("MANAGED_B2_KEY_ID")?;
        let legacy_key_id = value("MANAGED_LEGACY_KEY_ID")?;
        for (name, id) in [
            ("MANAGED_B2_KEY_ID", &key_id),
            ("MANAGED_LEGACY_KEY_ID", &legacy_key_id),
        ] {
            if !id.bytes().all(|c| c.is_ascii_alphanumeric()) {
                return Err(ConfigError::Invalid(name));
            }
        }
        if key_id.eq_ignore_ascii_case(&legacy_key_id) {
            return Err(ConfigError::SharedKey);
        }

        let region = value("MANAGED_B2_REGION")?;
        if !region
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            || region.starts_with('-')
            || region.ends_with('-')
            || region.len() > 63
        {
            return Err(ConfigError::Invalid("MANAGED_B2_REGION"));
        }

        let cache_bytes = value("MANAGED_CACHE_BYTES")?
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or(ConfigError::Invalid("MANAGED_CACHE_BYTES"))?;

        let overlay = value("MANAGED_LEGACY_OVERLAY_IP")?
            .parse::<Ipv4Addr>()
            .ok()
            .filter(Ipv4Addr::is_private)
            .ok_or(ConfigError::Invalid("MANAGED_LEGACY_OVERLAY_IP"))?;
        let read = value("MANAGED_READ_BIND")?
            .parse::<SocketAddr>()
            .ok()
            .filter(|addr| addr.port() == 7224 && addr.ip().is_loopback())
            .ok_or(ConfigError::Invalid("MANAGED_READ_BIND"))?;
        let ingest = value("MANAGED_INGEST_BIND")?
            .parse::<SocketAddr>()
            .ok()
            .filter(|addr| addr.port() == 7225 && (addr.ip().is_loopback() || addr.ip() == overlay))
            .ok_or(ConfigError::Invalid("MANAGED_INGEST_BIND"))?;

        let path = |name: &'static str| {
            let path = PathBuf::from(value(name)?);
            if !path.is_absolute() {
                return Err(ConfigError::Invalid(name));
            }
            Ok(path)
        };

        Ok(Self {
            bucket,
            region,
            key_id,
            cache_dir: path("MANAGED_CACHE_DIR")?,
            state_dir: path("MANAGED_STATE_DIR")?,
            legacy_cache_dir: path("MANAGED_LEGACY_CACHE_DIR")?,
            btrfs_root: path("MANAGED_BTRFS_ROOT")?,
            cache_bytes,
            listeners: ListenerRoles { read, ingest },
        })
    }

    pub fn listeners(&self) -> ListenerRoles {
        self.listeners
    }
}

fn bucket_name(value: &str) -> bool {
    (6..=63).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
}
