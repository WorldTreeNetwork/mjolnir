// SPDX-License-Identifier: AGPL-3.0-or-later

//! Offline startup and storage separation for the managed blob service.

pub mod backup;
mod config;
pub mod host;
pub mod ingest;
mod paths;

pub use config::{Config, ConfigError, ListenerRoles};

use aws_sdk_s3::config::{BehaviorVersion, Credentials, Region};
use mjolnir_blob_door::{store::S3RangeReader, DiskCache};
use std::{io, path::Path};

pub struct ManagedStorage {
    cache: DiskCache,
    ranges: std::sync::Arc<S3RangeReader>,
    backups: backup::BackupStore,
    writer: std::sync::Arc<ingest::B2Writer>,
    config: Config,
}

impl ManagedStorage {
    /// Open local storage after validating the isolation contract. Creating the
    /// S3 client does not send a request or use ambient AWS credentials.
    pub async fn open(config: Config, credential: &Path) -> Result<Self, StartupError> {
        paths::validate_layout(&config, credential)?;
        let key = paths::service_key(credential)?;
        let client = aws_sdk_s3::Client::from_conf(
            aws_sdk_s3::Config::builder()
                .endpoint_url(format!("https://s3.{}.backblazeb2.com", config.region))
                .region(Region::new(config.region.clone()))
                .credentials_provider(Credentials::new(
                    config.key_id.clone(),
                    key,
                    None,
                    None,
                    "blob-managed",
                ))
                .force_path_style(true)
                .behavior_version(BehaviorVersion::latest())
                .build(),
        );
        let cache = DiskCache::open(config.cache_dir.clone(), config.cache_bytes)
            .await
            .map_err(StartupError::Cache)?;
        let ranges = std::sync::Arc::new(S3RangeReader::new(client.clone(), config.bucket.clone()));
        let backups = backup::BackupStore::new(client.clone(), config.bucket.clone());
        let writer = std::sync::Arc::new(ingest::B2Writer::new(client, config.bucket.clone()));
        Ok(Self {
            cache,
            ranges,
            backups,
            writer,
            config,
        })
    }

    pub fn backups(&self) -> &backup::BackupStore {
        &self.backups
    }

    pub fn cache(&self) -> &DiskCache {
        &self.cache
    }

    pub fn ranges(&self) -> &S3RangeReader {
        &self.ranges
    }

    pub fn writer(&self) -> std::sync::Arc<ingest::B2Writer> {
        self.writer.clone()
    }

    pub fn state_dir(&self) -> &Path {
        &self.config.state_dir
    }

    pub fn listeners(&self) -> ListenerRoles {
        self.config.listeners()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    #[error("managed and protected paths overlap ({0} and {1})")]
    Overlap(&'static str, &'static str),
    #[error("unsafe directory or entry in {0}")]
    UnsafePath(&'static str),
    #[error("cannot inspect {0}: {1}")]
    Inspect(&'static str, #[source] io::Error),
    #[error("invalid or unreadable managed service credential")]
    Credential,
    #[error("cannot open managed cache: {0}")]
    Cache(#[source] io::Error),
}
