use std::future::{Future, IntoFuture};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::serve::Listener;
use futures_util::FutureExt;
use mjolnir_blob_door::gateway;
use mjolnir_blob_door::s3::S3Canonical;
use mjolnir_blob_door::{
    resolve_cache_dir, router, AppState, DiskCache, FsStore, MemoryStore, DEFAULT_BIND,
    DEFAULT_BTRFS_ROOT, DEFAULT_CACHE_BYTES, DEFAULT_CACHE_DIR, DEFAULT_FS_CACHE_BYTES,
    DEFAULT_MAX_BYTES,
};
use tokio::net::TcpListener;
use tokio::signal::unix::{signal, SignalKind};

use mjolnir_blob_door::gateway_listener::{self, GatewayListener};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let bind: SocketAddr = std::env::var("BLOB_DOOR_BIND")
        .unwrap_or_else(|_| DEFAULT_BIND.to_owned())
        .parse()?;
    if !bind.ip().is_loopback() && std::env::var("BLOB_DOOR_ALLOW_NONLOCAL").as_deref() != Ok("1") {
        return Err("BLOB_DOOR_BIND must be loopback unless BLOB_DOOR_ALLOW_NONLOCAL=1".into());
    }

    let max_bytes = std::env::var("BLOB_DOOR_MAX_BYTES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(DEFAULT_MAX_BYTES);
    // Unset is the local filesystem door. Production sets BLOB_DOOR_BACKEND=b2
    // in the unit env (systemd/blob-door.env.example).
    let backend = std::env::var("BLOB_DOOR_BACKEND").unwrap_or_else(|_| "fs".into());
    let cache_budget = std::env::var("BLOB_DOOR_CACHE_BYTES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(if backend == "fs" {
            DEFAULT_FS_CACHE_BYTES
        } else {
            DEFAULT_CACHE_BYTES
        });
    let gateway_bind = gateway_listener::configured_bind()?;
    if gateway_bind.is_some() && backend != "b2" {
        return Err("BLOB_DOOR_GATEWAY_BIND requires BLOB_DOOR_BACKEND=b2".into());
    }
    let fs_dir = if backend == "fs" {
        Some(fs_root()?)
    } else {
        None
    };
    let requested_cache_dir = std::env::var("BLOB_DOOR_CACHE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| match backend.as_str() {
            "memory" => std::env::temp_dir().join("mjolnir-blob-door-memory"),
            "fs" => fs_cache_dir(fs_dir.as_ref().expect("fs root")),
            _ => PathBuf::from(DEFAULT_CACHE_DIR),
        });
    let btrfs_root = std::env::var("MJOLNIR_BTRFS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(DEFAULT_BTRFS_ROOT));
    let cache_dir = resolve_cache_dir(&requested_cache_dir, &btrfs_root)?;

    let cache = DiskCache::open(cache_dir.clone(), cache_budget).await?;
    tracing::info!(
        cache = %cache_dir.display(),
        cache_budget,
        max_bytes,
        "blob door cache"
    );

    match backend.as_str() {
        "memory" => {
            tracing::warn!("BLOB_DOOR_BACKEND=memory — not durable");
            serve(
                bind,
                AppState {
                    store: Arc::new(MemoryStore::new()),
                    cache: Arc::new(cache),
                    max_bytes,
                },
                None,
            )
            .await
        }
        "fs" => {
            let root = fs_dir.expect("fs root");
            let store = FsStore::open(&root).await?;
            let root = store.root().to_path_buf();
            if cache_dir == root || cache_dir.starts_with(&root) || root.starts_with(&cache_dir) {
                return Err(format!(
                    "BLOB_DOOR_FS_DIR ({}) and the cache ({}) must not nest",
                    root.display(),
                    cache_dir.display()
                )
                .into());
            }
            tracing::info!(dir = %root.display(), "blob door filesystem store");
            serve(
                bind,
                AppState {
                    store: Arc::new(store),
                    cache: Arc::new(cache),
                    max_bytes,
                },
                None,
            )
            .await
        }
        "b2" => {
            let store = S3Canonical::from_env().await?;
            let gateway = match gateway_bind {
                Some(addr) => Some((
                    GatewayListener::bind(addr).await?,
                    gateway::router(
                        Arc::new(store.ranges()),
                        Arc::new(gateway::VerifiedProofs),
                        None,
                    ),
                )),
                None => None,
            };
            serve(
                bind,
                AppState {
                    store: Arc::new(store),
                    cache: Arc::new(cache),
                    max_bytes,
                },
                gateway,
            )
            .await
        }
        other => Err(format!("unknown BLOB_DOOR_BACKEND={other}").into()),
    }
}

async fn serve<S: mjolnir_blob_door::CanonicalStore + 'static>(
    bind: SocketAddr,
    state: AppState<S>,
    gateway: Option<(GatewayListener, axum::Router)>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let listener = TcpListener::bind(bind).await?;
    tracing::info!(%bind, "blob door listening");
    let drain = drain_limit()?;
    let shutdown = shutdown()?.shared();
    let overlay = axum::serve(listener, router(state)).with_graceful_shutdown(shutdown.clone());
    let deadline = shutdown.clone();
    let serving = async move {
        if let Some((listener, app)) = gateway {
            tracing::info!(bind = %listener.local_addr()?, "blob read gateway listening");
            let gateway = axum::serve(listener, app).with_graceful_shutdown(shutdown);
            tokio::try_join!(overlay.into_future(), gateway.into_future())?;
        } else {
            overlay.await?;
        }
        Ok(())
    };
    // A slow client must not hold the restart open. New connections are
    // already refused while the accepted ones finish.
    tokio::select! {
        result = serving => result,
        _ = async { deadline.await; tokio::time::sleep(drain).await } => {
            tracing::warn!(seconds = drain.as_secs(), "drain limit reached, closing open transfers");
            Ok(())
        }
    }
}

fn fs_root() -> Result<PathBuf, Box<dyn std::error::Error + Send + Sync>> {
    match std::env::var("BLOB_DOOR_FS_DIR") {
        Ok(raw) if !raw.is_empty() => Ok(PathBuf::from(raw)),
        _ => Ok(local_data_dir()?.join("blob-door")),
    }
}

/// Cache sits beside the store. A store at the default path uses
/// `blob-door-cache` in the same data directory. A custom
/// `BLOB_DOOR_FS_DIR` gets a sibling `mjolnir-blob-door-cache`.
fn fs_cache_dir(store: &PathBuf) -> PathBuf {
    match store.file_name().and_then(|n| n.to_str()) {
        Some("blob-door") => store.with_file_name("blob-door-cache"),
        _ => match store.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => {
                parent.join("mjolnir-blob-door-cache")
            }
            _ => PathBuf::from("mjolnir-blob-door-cache"),
        },
    }
}

fn local_data_dir() -> Result<PathBuf, Box<dyn std::error::Error + Send + Sync>> {
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            return Ok(PathBuf::from(xdg).join("mjolnir"));
        }
    }
    let home = std::env::var("HOME").map_err(|_| "HOME is unset; set BLOB_DOOR_FS_DIR")?;
    let base = PathBuf::from(home);
    if cfg!(target_os = "macos") {
        Ok(base.join("Library/Application Support/mjolnir"))
    } else {
        Ok(base.join(".local/share/mjolnir"))
    }
}

/// Keep below TimeoutStopSec in mjolnir-blob-door.service.
fn drain_limit() -> Result<Duration, Box<dyn std::error::Error + Send + Sync>> {
    match std::env::var("BLOB_DOOR_DRAIN_SECS") {
        Ok(v) => Ok(Duration::from_secs(v.parse().map_err(|_| {
            format!("BLOB_DOOR_DRAIN_SECS is not a number: {v}")
        })?)),
        Err(_) => Ok(Duration::from_secs(15)),
    }
}

#[cfg(test)]
mod defaults {
    use super::*;

    #[test]
    fn cache_sits_beside_the_default_store() {
        let store = PathBuf::from("/tmp/data/blob-door");
        assert_eq!(
            fs_cache_dir(&store),
            PathBuf::from("/tmp/data/blob-door-cache")
        );
    }

    #[test]
    fn custom_store_gets_a_sibling_cache() {
        let store = PathBuf::from("/tmp/my-blobs");
        assert_eq!(
            fs_cache_dir(&store),
            PathBuf::from("/tmp/mjolnir-blob-door-cache")
        );
    }
}

/// systemd stops the service with SIGTERM. Ctrl-C covers a terminal.
fn shutdown() -> std::io::Result<impl Future<Output = ()>> {
    let mut term = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
        tracing::info!("shutdown, finishing open transfers");
    })
}
