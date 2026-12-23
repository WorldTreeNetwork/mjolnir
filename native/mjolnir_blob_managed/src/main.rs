// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::PathBuf;

use mjolnir_blob_managed::{Config, ManagedStorage};
use tokio::signal::unix::{signal, SignalKind};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if rustix::process::geteuid().is_root() {
        return Err("managed blob service requires an unprivileged user".into());
    }
    let config = Config::from_env()?;
    let credentials = PathBuf::from(
        std::env::var_os("CREDENTIALS_DIRECTORY").ok_or("CREDENTIALS_DIRECTORY is required")?,
    );
    if !credentials.is_absolute() {
        return Err("CREDENTIALS_DIRECTORY must be absolute".into());
    }

    let mut terminate = signal(SignalKind::terminate())?;
    let _storage = ManagedStorage::open(config, &credentials.join("b2-application-key")).await?;

    // This foundation serves no traffic until ingest and read policies exist.
    eprintln!("managed blob isolation initialized; listeners disabled");
    tokio::select! {
        _ = terminate.recv() => {},
        result = tokio::signal::ctrl_c() => result?,
    }
    Ok(())
}
