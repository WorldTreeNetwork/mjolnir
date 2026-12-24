// SPDX-License-Identifier: AGPL-3.0-or-later
//! Single-host publication runtime. Only the explicit provisioning operation
//! creates an authority. Never infer the latest journal from a B2 listing.

use crate::{
    backup::{BackupStore, BackupVersion, SnapshotPin},
    ingest::{self, Ingest, PublicationCatalog},
    ManagedStorage,
};
use axum::{extract::ConnectInfo, serve::IncomingStream, Router};
use mjolnir_blob_catalog::{Catalog, Config, CurrentFrontier, Sequencer, SnapshotManifest};
use mjolnir_blob_door::gateway_listener::GatewayListener;
use mjolnir_blob_public_read::EdgeboxAliases;
use mjolnir_blob_publication::{Audience, NamespaceId, Policy};
use std::{
    convert::Infallible,
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

type Error = Box<dyn std::error::Error + Send + Sync>;
pub struct Archive {
    pub manifest: SnapshotManifest,
    pub version: BackupVersion,
}
fn pin(manifest: SnapshotManifest) -> SnapshotPin {
    SnapshotPin {
        namespace: manifest.frontier.namespace,
        digest: (*manifest.digest.as_bytes()).into(),
        length: manifest.length,
    }
}

impl Archive {
    /// Scratch must be private. Copy creation blocks journal writes, but
    /// network I/O happens after releasing the sequencer mutex.
    pub async fn create(
        store: &BackupStore,
        journal: Arc<Sequencer>,
        scratch: &Path,
    ) -> Result<Self, Error> {
        let temp = tempfile::tempdir_in(scratch)?;
        let file = temp.path().join("snapshot");
        let path = file.clone();
        let manifest =
            tokio::task::spawn_blocking(move || journal.export_snapshot(&path)).await??;
        let version = store.upload(&file, pin(manifest)).await?;
        Ok(Self { manifest, version })
    }

    /// Caller must already have excluded the former host, and independently
    /// established the current frontier. Restore only into a fresh directory.
    pub async fn restore(
        &self,
        store: &BackupStore,
        scratch: &Path,
        fresh: &Path,
        current: CurrentFrontier,
    ) -> Result<Sequencer, Error> {
        if std::fs::read_dir(fresh)?.next().is_some() {
            return Err("restore directory must be empty".into());
        }
        let manifest = self.manifest;
        let snapshot = store
            .download(scratch, pin(manifest), &self.version)
            .await?;
        let dir = fresh.to_owned();
        Ok(tokio::task::spawn_blocking(move || {
            Sequencer::restore(
                &dir,
                manifest.frontier.namespace,
                snapshot.path(),
                manifest.digest,
                current,
            )
        })
        .await??)
    }
}

pub struct Settings {
    pub namespace: NamespaceId,
    pub namespace_bytes: u64,
    pub audience: Audience,
    pub origin: axum::http::Uri,
    pub limits: ingest::Limits,
}

pub struct Host {
    pub journal: Arc<Sequencer>,
    pub read: Router,
    pub ingest: Router,
}

impl ManagedStorage {
    /// Blocking startup. All subdirectories must be provisioned separately.
    pub fn open_host(&self, settings: Settings) -> Result<Host, Error> {
        let ns = settings.namespace;
        let state = self.state_dir();
        let spool = state.join("spool");
        if !spool.is_dir() || settings.namespace_bytes == 0 {
            return Err("missing spool or invalid namespace quota".into());
        }
        let aliases = EdgeboxAliases::new(ns, "edgebox-image".parse()?, settings.origin)
            .ok_or("invalid public origin")?;
        let journal = Arc::new(Sequencer::open(&state.join("sequencer"), ns)?);
        let catalog = open_catalog(state, journal.clone(), settings.namespace_bytes)?;
        catalog.reconcile()?;
        let lookup = Arc::new(PublicationCatalog::new([catalog])?);
        let store = Arc::new(ingest::VersionStore::new(
            self.client.clone(),
            self.config.bucket.clone(),
            journal.clone(),
        ));
        let read = mjolnir_blob_public_read::router(lookup.clone(), store.clone(), Some(aliases));
        let ingest = ingest::router(Arc::new(Ingest::new(
            settings.audience,
            spool,
            settings.limits,
            store,
            lookup,
        )?));
        Ok(Host {
            journal,
            read,
            ingest,
        })
    }
}

pub async fn serve(
    listener: GatewayListener,
    router: Router,
    stop: tokio_util::sync::CancellationToken,
) -> std::io::Result<()> {
    axum::serve(
        listener,
        tower::service_fn(move |stream: IncomingStream<'_, GatewayListener>| {
            let peer = *stream.remote_addr();
            std::future::ready(Ok::<_, Infallible>(
                router.clone().layer(axum::Extension(ConnectInfo(peer))),
            ))
        }),
    )
    .with_graceful_shutdown(stop.cancelled_owned())
    .await
}

impl Host {
    /// Bind both loopback sockets before accepting traffic. On shutdown,
    /// stop admitting connections and allow at most 30 seconds to drain.
    pub async fn run(
        self,
        roles: crate::ListenerRoles,
        shutdown: impl std::future::Future<Output = ()>,
    ) -> Result<(), Error> {
        let read = GatewayListener::bind(roles.read()).await?;
        let ingest = GatewayListener::bind(roles.ingest()).await?;
        let stop = tokio_util::sync::CancellationToken::new();
        let both = async {
            tokio::try_join!(
                serve(read, self.read, stop.clone()),
                serve(ingest, self.ingest, stop.clone())
            )
        };
        tokio::pin!(both);
        tokio::select! {
            result=&mut both=>{result?; Err("listeners stopped unexpectedly".into())}
            ()=shutdown=>{stop.cancel(); tokio::time::timeout(Duration::from_secs(30),both).await??; Ok(())}
        }
    }
}

/// Open without serving. Caller must reconcile before use.
pub fn open_catalog(
    state: &Path,
    journal: Arc<Sequencer>,
    quota: u64,
) -> Result<Arc<Catalog>, Error> {
    if quota == 0 {
        return Err("invalid namespace quota".into());
    }
    Ok(Arc::new(Catalog::open(Config {
        state_dir: state.join("projection"),
        namespace: journal.namespace(),
        policy: Policy::default(),
        history_policy: Policy::default(),
        limits: mjolnir_blob_catalog::Limits::with_bytes(quota),
        store: journal.clone(),
        clock: Arc::new(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(u64::MAX, |v| v.as_secs())
        }),
        on_step: None,
    })?))
}
