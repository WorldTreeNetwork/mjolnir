//! Issuance runs on its own thread and its own Tokio runtime. It never writes
//! the serving catalog. A pass reads one immutable snapshot and cannot block
//! an accept worker.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use futures_util::FutureExt;
use tokio::sync::{mpsc, watch};

use crate::acme::{self, CaSession, DnsOrder};
use crate::cloudflare::{CloudflareClient, CloudflareError, RecordId, ZoneId};
use crate::store::{self, AttemptRead, AttemptRecord, StoreOutcome, TxtId};

pub const ATTEMPT_BUDGET: Duration = Duration::from_secs(5 * 60);
pub const PROPAGATION: Duration = Duration::from_secs(60);
pub const BACKOFF_MIN: Duration = Duration::from_secs(60 * 60);
pub const BACKOFF_MAX: Duration = Duration::from_secs(24 * 60 * 60);
pub const TICK: Duration = Duration::from_secs(12 * 60 * 60);
const CLEANUP_RESERVE: Duration = Duration::from_secs(10);
const RESTART_DELAY: Duration = Duration::from_secs(2);

#[derive(Debug)]
pub struct OrderError {
    pub message: String,
    pub retry_after: Option<Duration>,
}

pub fn challenge_fqdn(name: &str) -> String {
    let base = name.strip_prefix("*.").unwrap_or(name);
    format!("_acme-challenge.{base}")
}

pub fn next_backoff(previous: Option<&AttemptRecord>, retry_after: Option<Duration>) -> Duration {
    let doubled = match previous {
        None => BACKOFF_MIN,
        Some(prev) => prev
            .backoff_secs
            .checked_mul(2)
            .map(Duration::from_secs)
            .unwrap_or(BACKOFF_MAX),
    };
    let base = BACKOFF_MAX.min(doubled.max(BACKOFF_MIN));
    match retry_after {
        Some(extra) if extra > base => extra,
        _ => base,
    }
}

/// One configuration. A disabled snapshot orders nothing.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub enabled: bool,
    pub directory: PathBuf,
    pub email: String,
    pub directory_url: String,
    pub token_file: Option<PathBuf>,
    pub wanted: Vec<String>,
    pub renew_before: Duration,
    pub cloudflare_base: String,
    pub attempt_budget: Duration,
    pub propagation: Duration,
    pub http_timeout: Duration,
    pub poll_every: Duration,
    pub pass_interval: Duration,
}

#[derive(Clone, Debug)]
pub struct StoredName {
    pub name: String,
}

pub struct Handle {
    snapshots: watch::Sender<Snapshot>,
    shutdown: watch::Sender<bool>,
}

impl Handle {
    pub fn publish(&self, snapshot: Snapshot) {
        let _ = self.snapshots.send(snapshot);
    }

    pub fn shutdown(&self) {
        let _ = self.shutdown.send(true);
    }
}

/// The thread exists even when ACME is disabled, so a later snapshot can enable it.
pub fn start(
    initial: Snapshot,
) -> (
    Handle,
    mpsc::UnboundedReceiver<StoredName>,
    std::thread::JoinHandle<()>,
) {
    let (snapshots_tx, snapshots_rx) = watch::channel(initial);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (stored_tx, stored_rx) = mpsc::unbounded_channel();
    let join = std::thread::Builder::new()
        .name("mjolnir-issuer".into())
        .spawn(move || supervise(snapshots_rx, shutdown_rx, stored_tx))
        .expect("issuer thread");
    (
        Handle {
            snapshots: snapshots_tx,
            shutdown: shutdown_tx,
        },
        stored_rx,
        join,
    )
}

fn supervise(
    snapshots: watch::Receiver<Snapshot>,
    shutdown: watch::Receiver<bool>,
    stored: mpsc::UnboundedSender<StoredName>,
) {
    loop {
        if *shutdown.borrow() {
            break;
        }
        let snapshots = snapshots.clone();
        let mut shutdown_watch = shutdown.clone();
        let stored = stored.clone();
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("issuer runtime");
            let local = tokio::task::LocalSet::new();
            runtime.block_on(local.run_until(async move {
                tokio::select! {
                    _ = run(snapshots, stored) => {}
                    _ = shutdown_watch.changed() => {}
                }
            }));
        }));
        if *shutdown.borrow() {
            break;
        }
        if let Err(panic) = result {
            tracing::error!(?panic, "issuer thread stopped; restarting");
            std::thread::sleep(RESTART_DELAY);
            continue;
        }
        break;
    }
}

async fn run(mut snapshots: watch::Receiver<Snapshot>, stored: mpsc::UnboundedSender<StoredName>) {
    let mut account: Option<CaSession> = None;
    let mut account_key: Option<(String, String)> = None;
    let mut states: HashMap<String, &'static str> = HashMap::new();
    loop {
        let snapshot = snapshots.borrow().clone();
        if snapshot.enabled {
            if let Err(err) = one_pass(
                &snapshot,
                &mut account,
                &mut account_key,
                &stored,
                &mut states,
            )
            .await
            {
                tracing::error!(error = %err, "issuance pass failed");
            }
        } else {
            note(&mut states, "-", "disabled", "ACME is off; not ordering");
        }
        let wait = snapshot.pass_interval;
        tokio::select! {
            changed = snapshots.changed() => {
                if changed.is_err() {
                    break;
                }
            }
            _ = tokio::time::sleep(wait) => {}
        }
    }
}

fn note(states: &mut HashMap<String, &'static str>, name: &str, state: &'static str, detail: &str) {
    if states.get(name).copied() == Some(state) {
        return;
    }
    states.insert(name.to_owned(), state);
    match state {
        "failed" | "unreadable" => tracing::error!(name, state, detail, "issuance"),
        "skipped" | "waiting" | "disabled" => tracing::info!(name, state, detail, "issuance"),
        _ => tracing::info!(name, state, detail, "issuance"),
    }
}

async fn one_pass(
    snapshot: &Snapshot,
    account: &mut Option<CaSession>,
    account_key: &mut Option<(String, String)>,
    stored: &mpsc::UnboundedSender<StoredName>,
    states: &mut HashMap<String, &'static str>,
) -> Result<(), String> {
    let token = match read_token(snapshot) {
        Ok(token) => token,
        Err(err) => {
            note(states, "-", "skipped", &err);
            return Ok(());
        }
    };
    let client = CloudflareClient::with_options(
        token,
        snapshot.cloudflare_base.clone(),
        snapshot.http_timeout,
    )
    .map_err(|e| e.to_string())?;
    if let Ok(names) = store::list_name_dirs(&snapshot.directory) {
        for name in names {
            retry_txt(&client, &snapshot.directory, &name).await;
        }
    }
    let key = (snapshot.directory_url.clone(), snapshot.email.clone());
    if account_key.as_ref() != Some(&key) {
        *account = None;
        *account_key = Some(key);
    }
    let mut due = Vec::new();
    for name in &snapshot.wanted {
        let not_after = store::read_bundle(&snapshot.directory, name)
            .and_then(|pem| crate::catalog::schedule_expiry(&pem, name, SystemTime::now()));
        due.push((name.clone(), not_after));
    }
    due.sort_by_key(|(_, expiry)| expiry.unwrap_or(SystemTime::UNIX_EPOCH));
    for (name, not_after) in due {
        if !is_due(not_after, snapshot.renew_before, SystemTime::now()) {
            continue;
        }
        let directory = snapshot.directory.clone();
        let email = snapshot.email.clone();
        let directory_url = snapshot.directory_url.clone();
        let budget = snapshot.attempt_budget;
        let propagation = snapshot.propagation;
        let poll = snapshot.poll_every;
        let client = client.clone();
        let outcome = AssertUnwindSafe(attempt_name(
            snapshot,
            &name,
            account,
            &email,
            &directory_url,
            &directory,
            &client,
            budget,
            propagation,
            poll,
        ))
        .catch_unwind()
        .await;
        match outcome {
            Ok(Ok(Some(()))) => {
                let _ = stored.send(StoredName { name: name.clone() });
                note(states, &name, "stored", "certificate stored");
            }
            Ok(Ok(None)) => {}
            Ok(Err(err)) => {
                note(states, &name, "failed", &err);
            }
            Err(_) => {
                tracing::error!(name = %name, "issuance attempt panicked");
                let _ = record_failure(&directory, &name, None);
                note(states, &name, "failed", "attempt panicked");
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn attempt_name(
    snapshot: &Snapshot,
    name: &str,
    account: &mut Option<CaSession>,
    email: &str,
    directory_url: &str,
    directory: &Path,
    client: &CloudflareClient,
    budget: Duration,
    propagation: Duration,
    poll: Duration,
) -> Result<Option<()>, String> {
    let now = SystemTime::now();
    match store::read_attempt(directory, name) {
        AttemptRead::Present(record) => {
            if now < store::from_unix(record.next_permitted_unix) {
                tracing::info!(name, "waiting for the recorded attempt");
                return Ok(None);
            }
        }
        AttemptRead::Unreadable(err) => {
            return Err(format!("attempt record is unreadable: {err}"));
        }
        AttemptRead::Absent => {}
    }
    let previous = match store::read_attempt(directory, name) {
        AttemptRead::Present(record) => Some(record),
        AttemptRead::Absent => None,
        AttemptRead::Unreadable(err) => {
            return Err(format!("attempt record is unreadable: {err}"));
        }
    };
    let started = tokio::time::Instant::now();
    let deadline = started + budget;
    let work_deadline = deadline
        .checked_sub(CLEANUP_RESERVE.min(budget / 5))
        .unwrap_or(started);
    let fqdn = challenge_fqdn(name);
    let zone = match tokio::time::timeout_at(work_deadline, client.find_zone(&fqdn)).await {
        Ok(Ok((id, _))) => id,
        Ok(Err(CloudflareError::NoMatchingZone(_))) => {
            tracing::info!(name, "zone is not visible; not ordering");
            return Ok(None);
        }
        Ok(Err(err)) => return Err(err.to_string()),
        Err(_) => return Err("zone lookup exceeded the attempt budget".into()),
    };
    let session = match account {
        Some(session) => session,
        None => {
            match tokio::time::timeout_at(
                work_deadline,
                acme::open_account(directory_url, email, directory, snapshot.http_timeout),
            )
            .await
            {
                Ok(Ok(session)) => {
                    *account = Some(session);
                    account.as_mut().expect("just inserted")
                }
                Ok(Err(err)) => return Err(err.to_string()),
                Err(_) => return Err("account setup exceeded the attempt budget".into()),
            }
        }
    };
    let backoff = next_backoff(previous.as_ref(), None);
    let next = SystemTime::now()
        .checked_add(backoff)
        .ok_or_else(|| "attempt time overflowed".to_owned())?;
    let record = AttemptRecord {
        next_permitted_unix: store::unix_secs(next),
        backoff_secs: backoff.as_secs(),
    };
    // The record exists before the order, so a crash cannot immediately order
    // again. Account and zone failures happen above and are retried next pass.
    store::write_attempt(directory, name, &record).map_err(|e| e.to_string())?;
    let order = match tokio::time::timeout_at(work_deadline, session.begin(name)).await {
        Ok(Ok(order)) => order,
        Ok(Err(err)) => {
            extend_attempt(directory, name, &record, err.retry_after)?;
            return Err(err.message);
        }
        Err(_) => return Err("order open exceeded the attempt budget".into()),
    };
    let mut created: Option<TxtId> = None;
    if let Some(value) = order.txt_value().map(str::to_owned) {
        match tokio::time::timeout_at(work_deadline, client.create_txt(&zone, &fqdn, &value, 60))
            .await
        {
            Ok(Ok(id)) => {
                let txt = TxtId {
                    zone: zone.0.clone(),
                    id: id.0.clone(),
                };
                remember_txt(directory, name, &txt)?;
                created = Some(txt);
            }
            Ok(Err(err)) => return Err(err.to_string()),
            Err(_) => return Err("TXT create exceeded the attempt budget".into()),
        }
        let pause =
            propagation.min(work_deadline.saturating_duration_since(tokio::time::Instant::now()));
        tokio::time::sleep(pause).await;
    }
    let finish = finish_order(order, work_deadline, poll).await;
    if let Some(txt) = &created {
        delete_one(client, directory, name, txt).await;
    }
    match finish {
        Ok(pem) => match store::store_bundle(directory, name, &pem) {
            Ok(StoreOutcome::Stored) => {
                store::clear_attempt(directory, name).map_err(|e| e.to_string())?;
                Ok(Some(()))
            }
            Ok(StoreOutcome::KeptCurrent) => Err("incumbent is still newer".into()),
            Err(err) => Err(err.to_string()),
        },
        Err(err) => {
            extend_attempt(directory, name, &record, err.retry_after)?;
            Err(err.message)
        }
    }
}

async fn finish_order(
    order: DnsOrder,
    deadline: tokio::time::Instant,
    poll: Duration,
) -> Result<Vec<u8>, acme::OrderFail> {
    match tokio::time::timeout_at(deadline, order.finish(poll)).await {
        Ok(result) => result,
        Err(_) => Err(acme::OrderFail {
            message: "order exceeded the attempt budget".into(),
            retry_after: None,
        }),
    }
}

fn extend_attempt(
    directory: &Path,
    name: &str,
    record: &AttemptRecord,
    retry_after: Option<Duration>,
) -> Result<(), String> {
    let Some(retry_after) = retry_after else {
        return Ok(());
    };
    let now = SystemTime::now();
    let backoff = next_backoff(Some(record), Some(retry_after));
    let Some(next) = now.checked_add(backoff) else {
        tracing::error!(name, "retry-after could not be added to the clock");
        return Err("retry-after overflowed".into());
    };
    let updated = AttemptRecord {
        next_permitted_unix: store::unix_secs(next),
        backoff_secs: backoff.as_secs(),
    };
    store::write_attempt(directory, name, &updated).map_err(|e| e.to_string())
}

fn record_failure(
    directory: &Path,
    name: &str,
    retry_after: Option<Duration>,
) -> Result<(), String> {
    let now = SystemTime::now();
    let previous = match store::read_attempt(directory, name) {
        AttemptRead::Present(record) => Some(record),
        _ => None,
    };
    let backoff = next_backoff(previous.as_ref(), retry_after);
    let Some(next) = now.checked_add(backoff) else {
        return Err("backoff overflowed".into());
    };
    store::write_attempt(
        directory,
        name,
        &AttemptRecord {
            next_permitted_unix: store::unix_secs(next),
            backoff_secs: backoff.as_secs(),
        },
    )
    .map_err(|e| e.to_string())
}

fn read_token(snapshot: &Snapshot) -> Result<String, String> {
    if let Some(path) = &snapshot.token_file {
        let bytes = crate::files::read_regular(path, 4096).map_err(|e| e.to_string())?;
        let text = String::from_utf8(bytes).map_err(|_| "token file is not utf-8".to_owned())?;
        let token = text.trim().to_owned();
        if token.is_empty() {
            return Err("cloudflare token file is empty".into());
        }
        return Ok(token);
    }
    match std::env::var("CLOUDFLARE_API_TOKEN") {
        Ok(token) if !token.trim().is_empty() => Ok(token.trim().to_owned()),
        _ => Err("no Cloudflare API token".into()),
    }
}

fn remember_txt(directory: &Path, name: &str, txt: &TxtId) -> Result<(), String> {
    let mut ids = store::read_txt_ids(directory, name).map_err(|e| e.to_string())?;
    if !ids.iter().any(|existing| existing == txt) {
        ids.push(txt.clone());
    }
    store::write_txt_ids(directory, name, &ids).map_err(|e| e.to_string())
}

async fn delete_one(client: &CloudflareClient, directory: &Path, name: &str, txt: &TxtId) {
    match client
        .delete_txt(&ZoneId(txt.zone.clone()), &RecordId(txt.id.clone()))
        .await
    {
        Ok(()) => {
            if let Ok(mut ids) = store::read_txt_ids(directory, name) {
                ids.retain(|existing| existing != txt);
                let _ = store::write_txt_ids(directory, name, &ids);
            }
        }
        Err(err) => {
            tracing::error!(
                name,
                zone = %txt.zone,
                record = %txt.id,
                error = %err,
                "TXT delete failed; the record stays outstanding"
            );
        }
    }
}

async fn retry_txt(client: &CloudflareClient, directory: &Path, name: &str) {
    let Ok(ids) = store::read_txt_ids(directory, name) else {
        return;
    };
    for txt in ids {
        delete_one(client, directory, name, &txt).await;
    }
}

pub fn is_due(not_after: Option<SystemTime>, renew_before: Duration, now: SystemTime) -> bool {
    match not_after {
        None => true,
        Some(exp) => exp.duration_since(now).unwrap_or_default() <= renew_before,
    }
}

/// Signals before the server is ready become one reload. The process stays up.
#[derive(Debug)]
pub struct StartupGate {
    pub alive: bool,
    ready: bool,
    pending: u32,
}

impl StartupGate {
    pub fn new() -> Self {
        Self {
            alive: true,
            ready: false,
            pending: 0,
        }
    }

    pub fn sighup(&mut self) {
        self.pending = self.pending.saturating_add(1);
    }

    pub fn ready(&mut self) {
        self.ready = true;
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn take_reload(&mut self) -> bool {
        if self.pending == 0 {
            return false;
        }
        self.pending = 0;
        true
    }
}

impl Default for StartupGate {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_design() {
        assert_eq!(ATTEMPT_BUDGET, Duration::from_secs(300));
        assert_eq!(PROPAGATION, Duration::from_secs(60));
        assert_eq!(BACKOFF_MIN, Duration::from_secs(3600));
        assert_eq!(BACKOFF_MAX, Duration::from_secs(86400));
    }

    #[test]
    fn retry_after_uses_the_longer_delay() {
        let previous = AttemptRecord {
            next_permitted_unix: 0,
            backoff_secs: 3600,
        };
        let backoff = next_backoff(Some(&previous), Some(Duration::from_secs(48 * 3600)));
        assert_eq!(backoff, Duration::from_secs(48 * 3600));
    }

    #[test]
    fn sighup_during_slow_startup_stays_up_and_applies_once() {
        let mut gate = StartupGate::new();
        assert!(!gate.is_ready());
        gate.sighup();
        gate.sighup();
        assert!(gate.alive);
        gate.ready();
        assert!(gate.take_reload());
        assert!(!gate.take_reload());
        assert!(gate.alive);
    }

    #[test]
    fn checked_add_refuses_an_overflow() {
        let now = SystemTime::now();
        assert!(now.checked_add(Duration::from_secs(u64::MAX)).is_none());
    }
}
