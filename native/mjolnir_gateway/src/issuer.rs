//! Issuance runs on its own thread and its own Tokio runtime. It never writes
//! the serving catalog: it stores a certificate and hands the parsed material
//! to the publisher. A pass reads one immutable snapshot.
//!
//! A pass contacts the CA only when it has something to order. In order: the
//! Cloudflare token, the TXT records an earlier attempt left behind, the names
//! that are due, the shared account wait, and then for each name its recorded
//! wait, its DNS zone, the account, the attempt record and the order.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use futures_util::FutureExt;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::acme::{self, CaSession};
use crate::catalog::{self, Material};
use crate::cloudflare::{CloudflareClient, CloudflareError, RecordId, ZoneId};
use crate::store::{self, AttemptRead, AttemptRecord, TxtId};

pub const ATTEMPT_BUDGET: Duration = Duration::from_secs(5 * 60);
pub const PROPAGATION: Duration = Duration::from_secs(60);
pub const BACKOFF_MIN: Duration = Duration::from_secs(60 * 60);
pub const BACKOFF_MAX: Duration = Duration::from_secs(24 * 60 * 60);
pub const TICK: Duration = Duration::from_secs(12 * 60 * 60);
/// Wait after an account failure that did not reach the CA's registration.
pub const ACCOUNT_RETRY: Duration = Duration::from_secs(5 * 60);
/// Time kept back from an attempt for deleting its TXT record, and the time
/// one pass may spend on records left by earlier attempts.
const CLEANUP_RESERVE: Duration = Duration::from_secs(10);
/// TXT records left by earlier attempts that one pass tries to delete.
const REPLAY_CAP: usize = 4;
const RESTART_DELAY: Duration = Duration::from_secs(2);

pub fn challenge_fqdn(name: &str) -> String {
    let base = name.strip_prefix("*.").unwrap_or(name);
    format!("_acme-challenge.{base}")
}

/// One hour, doubling to a day. A longer `Retry-After` wins.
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
    base.max(retry_after.unwrap_or_default())
}

/// How long every name waits after the account could not be opened. A request
/// that may have reached the CA's registration waits an hour, or `Retry-After`
/// if that is longer. Anything earlier, such as a CA that does not answer or
/// an account file that does not parse, waits `before_ca`.
pub fn account_hold(
    reached_ca: bool,
    retry_after: Option<Duration>,
    before_ca: Duration,
) -> Duration {
    let floor = if reached_ca { BACKOFF_MIN } else { before_ca };
    floor.max(retry_after.unwrap_or_default())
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
    pub account_retry: Duration,
}

/// A certificate that is on disk and ready to serve.
pub struct StoredCert {
    pub name: String,
    pub material: Material,
}

pub struct Handle {
    snapshots: watch::Sender<Snapshot>,
}

impl Handle {
    pub fn publish(&self, snapshot: Snapshot) {
        let _ = self.snapshots.send(snapshot);
    }
}

/// Start the issuer. The thread exists even when ACME is off, so a later
/// snapshot can turn it on. A thread the OS refuses is retried from a task, so
/// the caller goes on serving.
pub fn start(initial: Snapshot) -> (Handle, mpsc::UnboundedReceiver<StoredCert>) {
    let (snapshots_tx, snapshots_rx) = watch::channel(initial);
    let (stored_tx, stored_rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let snapshots = snapshots_rx.clone();
            let stored = stored_tx.clone();
            match std::thread::Builder::new()
                .name("mjolnir-issuer".into())
                .spawn(move || supervise(snapshots, stored))
            {
                Ok(_) => return,
                Err(err) => {
                    tracing::error!(error = %err, "issuer thread did not start; retrying");
                    tokio::time::sleep(RESTART_DELAY).await;
                }
            }
        }
    });
    (
        Handle {
            snapshots: snapshots_tx,
        },
        stored_rx,
    )
}

/// The account request a pass would make. A different one may be tried at
/// once; the same one waits out its hold.
#[derive(Clone, PartialEq, Eq)]
struct AccountKey {
    directory_url: String,
    email: String,
    token: String,
}

/// What the issuer remembers between passes. It outlives a reload and a
/// restart of the issuer's runtime.
#[derive(Default)]
struct Memory {
    account: Option<(AccountKey, CaSession)>,
    /// No name is ordered for this account request before this time.
    hold: Option<(AccountKey, Instant)>,
    /// The last name whose TXT journal a pass replayed. The next pass starts
    /// after it.
    replayed: Option<String>,
    states: HashMap<String, &'static str>,
}

fn supervise(mut snapshots: watch::Receiver<Snapshot>, stored: mpsc::UnboundedSender<StoredCert>) {
    let mut memory = Memory::default();
    loop {
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?;
            runtime.block_on(run(&mut snapshots, &stored, &mut memory));
            Ok::<(), std::io::Error>(())
        }));
        match result {
            // The gateway dropped its handle: it is shutting down.
            Ok(Ok(())) => return,
            Ok(Err(err)) => tracing::error!(error = %err, "issuer runtime did not start; retrying"),
            Err(_) => tracing::error!("issuer stopped; restarting"),
        }
        std::thread::sleep(RESTART_DELAY);
    }
}

async fn run(
    snapshots: &mut watch::Receiver<Snapshot>,
    stored: &mpsc::UnboundedSender<StoredCert>,
    memory: &mut Memory,
) {
    loop {
        // Marks the snapshot seen. A reload during the pass wakes the wait
        // below once, however many there were.
        let snapshot = snapshots.borrow_and_update().clone();
        let now = Instant::now();
        memory.hold = memory.hold.take().filter(|(_, until)| *until > now);
        if snapshot.enabled {
            if let Err(err) = one_pass(&snapshot, memory, stored).await {
                tracing::error!(error = %err, "issuance pass failed");
            }
        } else {
            note(memory, "-", "disabled", "ACME is off; not ordering");
        }
        // Wake for the end of the account wait, not only for the next tick.
        let wait = match &memory.hold {
            Some((_, until)) => snapshot
                .pass_interval
                .min(until.saturating_duration_since(Instant::now())),
            None => snapshot.pass_interval,
        };
        tokio::select! {
            changed = snapshots.changed() => {
                if changed.is_err() {
                    return;
                }
            }
            _ = tokio::time::sleep(wait) => {}
        }
    }
}

/// Log a name's state when it changes, not on every pass.
fn note(memory: &mut Memory, name: &str, state: &'static str, detail: &str) {
    if memory.states.insert(name.to_owned(), state) == Some(state) {
        return;
    }
    match state {
        "failed" | "unreadable" => tracing::error!(name, state, detail, "issuance"),
        _ => tracing::info!(name, state, detail, "issuance"),
    }
}

async fn one_pass(
    snapshot: &Snapshot,
    memory: &mut Memory,
    stored: &mpsc::UnboundedSender<StoredCert>,
) -> Result<(), String> {
    let token = match read_token(snapshot) {
        Ok(token) => token,
        Err(err) => {
            note(memory, "-", "skipped", &err);
            return Ok(());
        }
    };
    let client = CloudflareClient::with_options(
        token.clone(),
        snapshot.cloudflare_base.clone(),
        snapshot.http_timeout,
    )
    .map_err(|e| e.to_string())?;
    // A store that cannot be listed is not an empty store. Nothing is ordered
    // against it.
    let journals = match store::list_name_dirs(&snapshot.directory) {
        Ok(names) => names,
        Err(err) => {
            note(
                memory,
                "-",
                "unreadable",
                &format!("certificate store: {err}"),
            );
            return Ok(());
        }
    };
    let replay_until = Instant::now() + CLEANUP_RESERVE.min(snapshot.attempt_budget / 5);
    replay_txt(
        &client,
        &snapshot.directory,
        &journals,
        &mut memory.replayed,
        replay_until,
    )
    .await;

    let now = SystemTime::now();
    let mut due = Vec::new();
    for name in &snapshot.wanted {
        let window = stored_window(&snapshot.directory, name, now);
        if is_due(window, snapshot.renew_before, now) {
            due.push((name.clone(), window.map(|(_, not_after)| not_after)));
            continue;
        }
        // The next state of this name is logged again, whatever the last was.
        // Its attempt record stays: a certificate that looks fresh in this
        // pass does not show that the last order ended well. Only `keep`
        // removes a record, and a leftover one runs out by itself.
        memory.states.remove(name);
    }
    if due.is_empty() {
        note(memory, "-", "idle", "no certificate is due");
        return Ok(());
    }
    // A name with no certificate comes before one that is only due.
    due.sort_by_key(|(_, not_after)| *not_after);

    let key = AccountKey {
        directory_url: snapshot.directory_url.clone(),
        email: snapshot.email.clone(),
        token,
    };
    if memory.hold.as_ref().is_some_and(|(held, _)| *held != key) {
        // A new directory, email or token is a new request.
        memory.hold = None;
    }
    for (name, _) in due {
        if memory.hold.is_some() {
            note(memory, "-", "waiting", "every name waits for the account");
            return Ok(());
        }
        let attempt =
            AssertUnwindSafe(attempt_name(snapshot, &name, &key, &client, memory, stored))
                .catch_unwind()
                .await;
        match attempt {
            Ok(Ok(state)) => note(memory, &name, state, ""),
            Ok(Err(err)) => note(memory, &name, "failed", &err),
            // Its attempt record, if it got that far, already holds the wait.
            Err(_) => tracing::error!(name = %name, "issuance attempt panicked"),
        }
    }
    Ok(())
}

/// Validity of the stored certificate for `name`. A bundle that is missing,
/// unreadable, for other names or not valid yet counts as no certificate.
fn stored_window(
    directory: &Path,
    name: &str,
    now: SystemTime,
) -> Option<(SystemTime, SystemTime)> {
    catalog::schedule_window(&store::read_bundle(directory, name)?, name, now)
}

/// Order one name. `Ok` is the state to log; an error is a failed attempt.
async fn attempt_name(
    snapshot: &Snapshot,
    name: &str,
    key: &AccountKey,
    client: &CloudflareClient,
    memory: &mut Memory,
    stored: &mpsc::UnboundedSender<StoredCert>,
) -> Result<&'static str, String> {
    let directory = snapshot.directory.as_path();
    // Read once. A record that cannot be used is never replaced by a shorter one.
    let previous = match store::read_attempt(directory, name) {
        AttemptRead::Absent => None,
        AttemptRead::Unreadable(err) => {
            return Err(format!("attempt record is unreadable: {err}"));
        }
        AttemptRead::Present(record) => match store::from_unix(record.next_permitted_unix) {
            Some(permitted) if SystemTime::now() >= permitted => Some(record),
            _ => return Ok("waiting"),
        },
    };
    let started = Instant::now();
    let deadline = started + snapshot.attempt_budget;
    let work_deadline = deadline - CLEANUP_RESERVE.min(snapshot.attempt_budget / 5);

    // No order, and no account, for a zone the token cannot see.
    let fqdn = challenge_fqdn(name);
    let zone = match tokio::time::timeout_at(work_deadline, client.find_zone(&fqdn)).await {
        Ok(Ok((id, _))) => id,
        Ok(Err(CloudflareError::NoMatchingZone(_))) => return Ok("zone not visible"),
        Ok(Err(err)) => return Err(err.to_string()),
        Err(_) => return Err("zone lookup exceeded the attempt budget".into()),
    };

    if !memory
        .account
        .as_ref()
        .is_some_and(|(opened, _)| opened == key)
    {
        memory.account = None;
        let opened = tokio::time::timeout_at(
            work_deadline,
            acme::open_account(
                &snapshot.directory_url,
                &snapshot.email,
                directory,
                snapshot.http_timeout,
            ),
        )
        .await;
        let (message, hold) = match opened {
            Ok(Ok(session)) => {
                memory.account = Some((key.clone(), session));
                (String::new(), None)
            }
            Ok(Err(fail)) => (
                fail.message,
                Some(account_hold(
                    fail.reached_ca,
                    fail.retry_after,
                    snapshot.account_retry,
                )),
            ),
            // Cut off mid-request: the registration may have arrived.
            Err(_) => (
                "account setup exceeded the attempt budget".to_owned(),
                Some(account_hold(true, None, snapshot.account_retry)),
            ),
        };
        if let Some(hold) = hold {
            let now = Instant::now();
            let until = wait_end(now, hold);
            tracing::error!(
                error = %message,
                hold_secs = until.duration_since(now).as_secs(),
                "account setup failed; no name is ordered until the wait is over"
            );
            memory.hold = Some((key.clone(), until));
            return Ok("waiting for the account");
        }
    }
    let Some((_, session)) = memory.account.as_mut() else {
        return Err("account is not open".into());
    };
    if let Err(err) = session.flush_pending() {
        tracing::error!(error = %err, "account file was not written; keeping the registered key");
    }

    // The record is on disk before the order exists, so a crash cannot order
    // again at once.
    let backoff = next_backoff(previous.as_ref(), None);
    let record = attempt_record(SystemTime::now(), backoff);
    store::write_attempt(directory, name, &record).map_err(|e| e.to_string())?;
    let order = match tokio::time::timeout_at(work_deadline, session.begin(name)).await {
        Ok(Ok(order)) => order,
        Ok(Err(err)) => {
            extend_attempt(directory, name, &record, err.retry_after);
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
                    id: id.0,
                };
                if let Err(err) = remember_txt(directory, name, &txt) {
                    tracing::error!(
                        name,
                        error = %err,
                        "TXT journal was not written; the known record will still be deleted"
                    );
                }
                created = Some(txt);
            }
            Ok(Err(err)) => return Err(err.to_string()),
            Err(_) => return Err("TXT create exceeded the attempt budget".into()),
        }
        tokio::time::sleep_until(work_deadline.min(Instant::now() + snapshot.propagation)).await;
    }
    let finished =
        match tokio::time::timeout_at(work_deadline, order.finish(snapshot.poll_every)).await {
            Ok(result) => result,
            Err(_) => Err(acme::OrderFail {
                message: "order exceeded the attempt budget".into(),
                retry_after: None,
            }),
        };
    // The certificate is stored and handed over, or the longer wait written
    // down, before the TXT record is deleted. A slow Cloudflare then delays
    // neither.
    let outcome = match finished {
        Ok(pem) => keep(snapshot, name, &pem, stored),
        Err(err) => {
            extend_attempt(directory, name, &record, err.retry_after);
            Err(err.message)
        }
    };
    if let Some(txt) = &created {
        delete_one(client, directory, name, txt, deadline).await;
    }
    outcome
}

/// Store an issued certificate and hand it to the publisher.
fn keep(
    snapshot: &Snapshot,
    name: &str,
    pem: &[u8],
    stored: &mpsc::UnboundedSender<StoredCert>,
) -> Result<&'static str, String> {
    let directory = snapshot.directory.as_path();
    let (material, durable) =
        store::store_bundle(directory, name, pem).map_err(|e| e.to_string())?;
    let window = Some((material.not_before, material.not_after));
    let _ = stored.send(StoredCert {
        name: name.to_owned(),
        material,
    });
    // A certificate that is due the moment it arrives keeps its wait, so it is
    // not ordered again on every pass. So does one a crash could still lose.
    if !durable || is_due(window, snapshot.renew_before, SystemTime::now()) {
        return Ok("certificate stored; the next order waits");
    }
    if let Err(err) = store::clear_attempt(directory, name) {
        tracing::error!(name, error = %err, "attempt file was not removed");
    }
    Ok("certificate stored")
}

/// When a wait that starts at `now` ends. A wait too long to add to the clock
/// ends after [`BACKOFF_MAX`], the longest ordinary wait, instead of not
/// being kept at all.
fn wait_end(now: Instant, wait: Duration) -> Instant {
    now.checked_add(wait).unwrap_or(now + BACKOFF_MAX)
}

/// The record of a wait that starts at `now`, with the same fallback.
fn attempt_record(now: SystemTime, backoff: Duration) -> AttemptRecord {
    let (next, backoff) = match now.checked_add(backoff) {
        Some(next) => (next, backoff),
        None => (now + BACKOFF_MAX, BACKOFF_MAX),
    };
    AttemptRecord {
        next_permitted_unix: store::unix_secs(next),
        backoff_secs: backoff.as_secs(),
    }
}

/// Lengthen the recorded wait to a `Retry-After` that asks for more.
fn extend_attempt(
    directory: &Path,
    name: &str,
    record: &AttemptRecord,
    retry_after: Option<Duration>,
) {
    let Some(hint) = retry_after else { return };
    // Round a fraction of a second up.
    let hint = Duration::from_secs(
        hint.as_secs()
            .saturating_add(u64::from(hint.subsec_nanos() > 0)),
    );
    if hint.as_secs() <= record.backoff_secs {
        return;
    }
    let longer = attempt_record(SystemTime::now(), hint);
    if let Err(err) = store::write_attempt(directory, name, &longer) {
        tracing::error!(name, error = %err, "retry time was not stored");
    }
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

async fn delete_one(
    client: &CloudflareClient,
    directory: &Path,
    name: &str,
    txt: &TxtId,
    deadline: Instant,
) {
    let deleted = tokio::time::timeout_at(
        deadline,
        client.delete_txt(&ZoneId(txt.zone.clone()), &RecordId(txt.id.clone())),
    )
    .await;
    match deleted {
        Err(_) => {
            tracing::error!(name, record = %txt.id, "TXT delete ran out of time; the record stays outstanding");
        }
        Ok(Ok(())) => {
            if let Ok(mut ids) = store::read_txt_ids(directory, name) {
                ids.retain(|existing| existing != txt);
                let _ = store::write_txt_ids(directory, name, &ids);
            }
        }
        Ok(Err(err)) => {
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

/// Delete TXT records an earlier attempt left behind. One cap and one
/// deadline cover the whole pass, however many names have a journal.
///
/// `names` is sorted. A pass starts after the name the last one ended on, so
/// records that cannot be deleted do not keep the journals behind them waiting.
async fn replay_txt(
    client: &CloudflareClient,
    directory: &Path,
    names: &[String],
    replayed: &mut Option<String>,
    deadline: Instant,
) {
    let first = match replayed.as_ref() {
        Some(last) => names.partition_point(|name| name <= last),
        None => 0,
    };
    let mut left = REPLAY_CAP;
    for name in names[first..].iter().chain(&names[..first]) {
        let Ok(ids) = store::read_txt_ids(directory, name) else {
            continue;
        };
        for txt in ids {
            if left == 0 || Instant::now() >= deadline {
                return;
            }
            left -= 1;
            *replayed = Some(name.clone());
            delete_one(client, directory, name, &txt, deadline).await;
        }
    }
}

/// The renewal lead, at most a third of the certificate's life. A short-lived
/// certificate is then not due the moment it is issued.
pub fn capped_lead(
    not_before: SystemTime,
    not_after: SystemTime,
    configured: Duration,
) -> Duration {
    let life = not_after.duration_since(not_before).unwrap_or_default();
    configured.min(life / 3)
}

/// `window` is `(not_before, not_after)` of the usable stored certificate.
pub fn is_due(
    window: Option<(SystemTime, SystemTime)>,
    renew_before: Duration,
    now: SystemTime,
) -> bool {
    let Some((not_before, not_after)) = window else {
        return true;
    };
    let left = not_after.duration_since(now).unwrap_or_default();
    left <= capped_lead(not_before, not_after, renew_before)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Duration = Duration::from_secs(24 * 3600);

    #[test]
    fn defaults_match_the_design() {
        assert_eq!(ATTEMPT_BUDGET, Duration::from_secs(300));
        assert_eq!(PROPAGATION, Duration::from_secs(60));
        assert_eq!(BACKOFF_MIN, Duration::from_secs(3600));
        assert_eq!(BACKOFF_MAX, Duration::from_secs(86400));
    }

    #[test]
    fn a_short_lifetime_caps_the_renewal_lead() {
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let end = start + 15 * DAY;
        assert_eq!(capped_lead(start, end, 30 * DAY), 5 * DAY);
        assert!(!is_due(Some((start, end)), 30 * DAY, start));
        assert!(is_due(Some((start, end)), 30 * DAY, start + 10 * DAY));
        assert!(is_due(Some((start, end)), 30 * DAY, end + DAY));
        assert!(is_due(None, 30 * DAY, start));
    }

    #[test]
    fn backoff_doubles_to_a_day_and_a_longer_retry_after_wins() {
        let record = |backoff_secs| AttemptRecord {
            next_permitted_unix: 0,
            backoff_secs,
        };
        assert_eq!(next_backoff(None, None), BACKOFF_MIN);
        assert_eq!(next_backoff(Some(&record(3600)), None), 2 * BACKOFF_MIN);
        assert_eq!(next_backoff(Some(&record(80_000)), None), BACKOFF_MAX);
        assert_eq!(next_backoff(Some(&record(u64::MAX)), None), BACKOFF_MAX);
        assert_eq!(next_backoff(Some(&record(0)), None), BACKOFF_MIN);
        assert_eq!(
            next_backoff(None, Some(Duration::from_secs(5))),
            BACKOFF_MIN
        );
        assert_eq!(next_backoff(Some(&record(3600)), Some(2 * DAY)), 2 * DAY);
    }

    #[test]
    fn a_wait_too_long_for_the_clock_becomes_a_day() {
        let forever = Duration::from_secs(u64::MAX);
        let now = Instant::now();
        assert_eq!(wait_end(now, forever), now + BACKOFF_MAX);
        assert_eq!(wait_end(now, 2 * DAY), now + 2 * DAY);
        let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let record = attempt_record(start, forever);
        assert_eq!(record.backoff_secs, BACKOFF_MAX.as_secs());
        assert_eq!(record.next_permitted_unix, 1_000_000 + 86_400);
        let record = attempt_record(start, 2 * DAY);
        assert_eq!(record.backoff_secs, 2 * 86_400);
        assert_eq!(record.next_permitted_unix, 1_000_000 + 2 * 86_400);
    }

    #[test]
    fn account_hold_is_an_hour_once_the_ca_may_have_been_asked() {
        let before_ca = Duration::from_secs(300);
        assert_eq!(account_hold(true, None, before_ca), BACKOFF_MIN);
        assert_eq!(
            account_hold(true, Some(Duration::from_secs(60)), before_ca),
            BACKOFF_MIN
        );
        assert_eq!(account_hold(true, Some(2 * DAY), before_ca), 2 * DAY);
        // The CA never saw a registration: the short wait, or what it asked for.
        assert_eq!(account_hold(false, None, before_ca), before_ca);
        assert_eq!(account_hold(false, Some(DAY), before_ca), DAY);
    }
}
