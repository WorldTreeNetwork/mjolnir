// SPDX-License-Identifier: AGPL-3.0-or-later

mod recovery;
use mjolnir_blob_catalog::Sequencer;
use mjolnir_blob_managed::{
    host::{Archive, Settings},
    ingest::Limits,
    Config, ManagedStorage,
};
use std::{env::var, path::PathBuf, sync::Arc, time::Duration};
use tokio::signal::unix::{signal, SignalKind};

type Error = Box<dyn std::error::Error + Send + Sync>;

#[tokio::main]
async fn main() -> Result<(), Error> {
    if rustix::process::geteuid().is_root() {
        return Err("managed blob service requires an unprivileged user".into());
    }
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    if args.next().is_some()
        || !matches!(
            command.as_str(),
            "" | "provision" | "backup" | "serve" | "inventory" | "frontier" | "stage-restore"
        )
    {
        return Err(
            "expected no arguments, provision, backup, inventory, frontier, stage-restore or serve"
                .into(),
        );
    }
    let config = Config::from_env()?;
    let credentials = PathBuf::from(
        std::env::var_os("CREDENTIALS_DIRECTORY").ok_or("CREDENTIALS_DIRECTORY is required")?,
    );
    if !credentials.is_absolute() {
        return Err("CREDENTIALS_DIRECTORY must be absolute".into());
    }
    let mut terminate = signal(SignalKind::terminate())?;
    let storage = ManagedStorage::open(config, &credentials.join("b2-application-key")).await?;
    let shutdown = async move {
        tokio::select! {
            _ = terminate.recv() => {},
            _ = tokio::signal::ctrl_c() => {},
        }
    };
    if command.is_empty() {
        eprintln!("managed blob isolation initialized; listeners disabled");
        shutdown.await;
        return Ok(());
    }
    let namespace = var("MANAGED_NAMESPACE")?.parse()?;
    let dir = storage.state_dir().join("sequencer");
    // Refuse before creating a writer lock in a never-provisioned directory.
    if matches!(
        command.as_str(),
        "serve" | "inventory" | "frontier" | "backup"
    ) && !dir.join("journal.sqlite").is_file()
    {
        return Err("missing authority journal".into());
    }
    match command.as_str() {
        "provision" => {
            if storage
                .state_dir()
                .join("projection")
                .read_dir()?
                .next()
                .is_some()
                || dir.read_dir()?.next().is_some()
            {
                return Err("provision requires fresh sequencer and projection directories".into());
            }
            Sequencer::provision(&dir, namespace)?;
        }
        "inventory" => {
            // This claims a new writer epoch. Use the real projection so
            // interrupted reservations are reconciled before the report.
            let journal = Arc::new(Sequencer::open(&dir, namespace)?);
            let catalog = mjolnir_blob_managed::host::open_catalog(
                storage.state_dir(),
                journal,
                var("MANAGED_NAMESPACE_BYTES")?.parse()?,
            )?;
            let count = catalog.reconcile()?.commits;
            for index in 1..=count {
                use mjolnir_blob_publication::AnySigned;
                let item = match catalog.audit_record(index)? {
                    AnySigned::Release(r) => {
                        serde_json::json!({"kind":"release","index":index,"signer":r.signer().to_string(),"id":r.id().to_string(),"name":r.record().name.as_str(),"build":r.record().build,"commit":r.record().commit.as_ref().map(ToString::to_string),"envelope":r.envelope()})
                    }
                    AnySigned::Withdrawal(w) => {
                        serde_json::json!({"kind":"withdrawal","index":index,"release":w.record().release.to_string()})
                    }
                    _ => continue,
                };
                println!("{item}");
            }
            println!(
                "{}",
                serde_json::json!({"kind":"complete","commits":count,"namespace":namespace.to_string()})
            );
        }
        "backup" => {
            let journal = Arc::new(Sequencer::open(&dir, namespace)?);
            let archive = Archive::create(storage.backups(), journal, storage.state_dir()).await?;
            println!(
                "{}",
                serde_json::to_string(&recovery::Receipt::from(archive))?
            );
        }
        "frontier" => {
            let journal = Sequencer::open(&dir, namespace)?;
            println!(
                "{}",
                serde_json::to_string(&recovery::Position::from(journal.frontier()?))?
            );
        }
        "stage-restore" => {
            if var("MANAGED_FORMER_PRIMARY_EXCLUDED")? != "1" {
                return Err("exclude the former primary before recovery".into());
            }
            let (archive, current) = recovery::validate(
                namespace,
                &std::fs::read(credentials.join("backup-receipt"))?,
                &std::fs::read(credentials.join("current-frontier"))?,
            )?;
            let fresh = storage.state_dir().join("recovery-stage");
            archive
                .restore(storage.backups(), storage.state_dir(), &fresh, current)
                .await?;
            eprintln!("journal staged only. Reconcile in isolation and hold reclamation for at least 24 hours.");
        }
        "serve" => {
            let settings = Settings {
                namespace,
                namespace_bytes: var("MANAGED_NAMESPACE_BYTES")?.parse()?,
                origin: var("MANAGED_PUBLIC_ORIGIN")?.parse()?,
                audience: var("MANAGED_INGEST_AUDIENCE")?.parse()?,
                limits: Limits {
                    object_bytes: var("MANAGED_OBJECT_BYTES")?.parse()?,
                    spool_bytes: var("MANAGED_SPOOL_BYTES")?.parse()?,
                    timeout: Duration::from_secs(300),
                },
            };
            let roles = storage.listeners();
            let host = tokio::task::spawn_blocking(move || storage.open_host(settings)).await??;
            host.run(roles, shutdown).await?;
        }
        _ => unreachable!(),
    }
    Ok(())
}
