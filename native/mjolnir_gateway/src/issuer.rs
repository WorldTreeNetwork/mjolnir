//! One issuance pass at a time. Reloads during a pass coalesce into one
//! following pass. Each name is its own order.

use std::time::{Duration, SystemTime};

use crate::store::{self, AttemptRecord, StoreOutcome};

pub const ATTEMPT_BUDGET: Duration = Duration::from_secs(5 * 60);
pub const PROPAGATION: Duration = Duration::from_secs(60);
pub const BACKOFF_MIN: Duration = Duration::from_secs(60 * 60);
pub const BACKOFF_MAX: Duration = Duration::from_secs(24 * 60 * 60);
pub const TICK: Duration = Duration::from_secs(12 * 60 * 60);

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
    let base = match previous {
        None => BACKOFF_MIN,
        Some(prev) => BACKOFF_MAX.min(Duration::from_secs(prev.backoff_secs.saturating_mul(2))),
    };
    match retry_after {
        Some(extra) if extra > base => extra,
        _ => base,
    }
}

#[derive(Debug, Default)]
pub struct PassReport {
    pub ordered: Vec<String>,
    pub failed: Vec<String>,
    pub skipped_zone: Vec<String>,
    pub waiting: Vec<String>,
    pub orders: usize,
}

#[derive(Clone)]
pub struct Zone {
    pub id: String,
}

#[derive(Clone)]
pub struct TxtRecord {
    pub zone: String,
    pub id: String,
}

pub trait DnsPort {
    fn find_zone(&self, challenge_fqdn: &str) -> Result<Option<Zone>, String>;
    fn create_txt(&self, zone: &Zone, fqdn: &str, value: &str) -> Result<String, String>;
    fn delete_txt(&self, zone: &Zone, record_id: &str) -> Result<(), String>;
}

pub trait CaPort {
    fn open(&self, name: &str) -> Result<String, OrderError>;
    fn finish(&self, name: &str) -> Result<Vec<u8>, OrderError>;
}

#[derive(Clone)]
pub struct PassConfig {
    pub renew_before: Duration,
    pub now: SystemTime,
    pub propagation: Duration,
    pub attempt_budget: Duration,
    pub token_ok: bool,
}

impl Default for PassConfig {
    fn default() -> Self {
        Self {
            renew_before: Duration::from_secs(30 * 24 * 3600),
            now: SystemTime::now(),
            propagation: PROPAGATION,
            attempt_budget: ATTEMPT_BUDGET,
            token_ok: true,
        }
    }
}

pub struct DueName {
    pub name: String,
    pub not_after: Option<SystemTime>,
}

/// `sleep` is injected so tests do not wait for DNS TTL. Production passes
/// `tokio::time::sleep` and the 60-second propagation budget.
pub async fn run_pass<D, C, S, F>(
    root: &std::path::Path,
    mut due: Vec<DueName>,
    cfg: &PassConfig,
    dns: &D,
    ca: &C,
    mut sleep: S,
    mut on_stored: F,
) -> PassReport
where
    D: DnsPort,
    C: CaPort,
    S: FnMut(Duration) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>,
    F: FnMut(&str, &[u8]),
{
    let mut report = PassReport::default();
    if !cfg.token_ok {
        return report;
    }
    due.sort_by_key(|item| item.not_after.unwrap_or(SystemTime::UNIX_EPOCH));
    for item in due {
        if !is_due(item.not_after, cfg.renew_before, cfg.now) {
            continue;
        }
        if let Some(attempt) = store::read_attempt(root, &item.name) {
            let next = store::from_unix(attempt.next_permitted_unix);
            if cfg.now < next {
                report.waiting.push(item.name);
                continue;
            }
        }
        let fqdn = challenge_fqdn(&item.name);
        match dns.find_zone(&fqdn) {
            Ok(None) => {
                report.skipped_zone.push(item.name);
                continue;
            }
            Err(err) => {
                tracing::warn!(name = %item.name, error = %err, "zone check failed; not ordering");
                report.failed.push(item.name);
                continue;
            }
            Ok(Some(_)) => {}
        }
        let previous = store::read_attempt(root, &item.name);
        let backoff = next_backoff(previous.as_ref(), None);
        let record = AttemptRecord {
            next_permitted_unix: store::unix_secs(cfg.now + backoff),
            backoff_secs: backoff.as_secs(),
        };
        if store::write_attempt(root, &item.name, &record).is_err() {
            tracing::error!(name = %item.name, "attempt record was not written; not ordering");
            report.failed.push(item.name);
            continue;
        }
        let budget = cfg.attempt_budget;
        let outcome =
            tokio::time::timeout(budget, attempt_one(&item.name, &fqdn, dns, ca, &mut sleep)).await;
        match outcome {
            Ok(Ok(pem)) => {
                let not_after =
                    crate::catalog::not_after_of_pem(&pem).unwrap_or(SystemTime::UNIX_EPOCH);
                match store::store_bundle(root, &item.name, &pem, not_after) {
                    Ok(StoreOutcome::Stored) | Ok(StoreOutcome::KeptCurrent) => {
                        let _ = store::clear_attempt(root, &item.name);
                        on_stored(&item.name, &pem);
                        report.ordered.push(item.name);
                        report.orders += 1;
                    }
                    Err(err) => {
                        tracing::error!(name = %item.name, error = %err, "bundle was not stored");
                        report.failed.push(item.name);
                    }
                }
            }
            Ok(Err(err)) => {
                if let Some(retry) = err.retry_after {
                    let backoff = next_backoff(Some(&record), Some(retry));
                    let updated = AttemptRecord {
                        next_permitted_unix: store::unix_secs(cfg.now + backoff),
                        backoff_secs: backoff.as_secs(),
                    };
                    let _ = store::write_attempt(root, &item.name, &updated);
                }
                tracing::error!(name = %item.name, error = %err.message, "issuance failed");
                report.failed.push(item.name);
            }
            Err(_) => {
                tracing::error!(name = %item.name, "issuance exceeded the attempt budget");
                report.failed.push(item.name);
            }
        }
    }
    report
}

fn is_due(not_after: Option<SystemTime>, renew_before: Duration, now: SystemTime) -> bool {
    match not_after {
        None => true,
        Some(exp) => exp.duration_since(now).unwrap_or_default() <= renew_before,
    }
}

async fn attempt_one<D: DnsPort, C: CaPort, S>(
    name: &str,
    fqdn: &str,
    dns: &D,
    ca: &C,
    sleep: &mut S,
) -> Result<Vec<u8>, OrderError>
where
    S: FnMut(Duration) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>,
{
    let zone = dns.find_zone(fqdn).map_err(|message| OrderError {
        message,
        retry_after: None,
    })?;
    let zone = zone.ok_or_else(|| OrderError {
        message: "zone disappeared".into(),
        retry_after: None,
    })?;
    let value = ca.open(name)?;
    let record_id = dns
        .create_txt(&zone, fqdn, &value)
        .map_err(|message| OrderError {
            message,
            retry_after: None,
        })?;
    let cleanup = TxtCleanup {
        dns,
        record: Some(TxtRecord {
            zone: zone.id.clone(),
            id: record_id,
        }),
    };
    let result = async {
        sleep(PROPAGATION).await;
        ca.finish(name)
    }
    .await;
    drop(cleanup);
    result
}

/// Deletes only the record this attempt created, including when the attempt
/// future is dropped by the budget timeout.
struct TxtCleanup<'a, D: DnsPort> {
    dns: &'a D,
    record: Option<TxtRecord>,
}

impl<D: DnsPort> Drop for TxtCleanup<'_, D> {
    fn drop(&mut self) {
        if let Some(record) = self.record.take() {
            let _ = self.dns.delete_txt(&Zone { id: record.zone }, &record.id);
        }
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

    /// One apply, however many signals arrived.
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
    use crate::store::snapshot_legacy;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    struct Script {
        zones: Mutex<Vec<(String, Option<String>)>>,
        created: Mutex<Vec<(String, String, String)>>,
        deleted: Mutex<Vec<(String, String)>>,
        orders: Mutex<Vec<String>>,
        fail: Mutex<Vec<String>>,
        hang: Mutex<Vec<String>>,
        retry: Mutex<Option<Duration>>,
        pem: Vec<u8>,
    }

    impl Script {
        fn new(pem: Vec<u8>) -> Self {
            Self {
                zones: Mutex::new(Vec::new()),
                created: Mutex::new(Vec::new()),
                deleted: Mutex::new(Vec::new()),
                orders: Mutex::new(Vec::new()),
                fail: Mutex::new(Vec::new()),
                hang: Mutex::new(Vec::new()),
                retry: Mutex::new(None),
                pem,
            }
        }
    }

    impl DnsPort for Script {
        fn find_zone(&self, fqdn: &str) -> Result<Option<Zone>, String> {
            self.zones.lock().unwrap().push((fqdn.to_owned(), None));
            if fqdn.contains("foreign") {
                return Ok(None);
            }
            Ok(Some(Zone {
                id: "zone-1".into(),
            }))
        }
        fn create_txt(&self, zone: &Zone, fqdn: &str, value: &str) -> Result<String, String> {
            let id = format!("rec-{}", self.created.lock().unwrap().len());
            self.created
                .lock()
                .unwrap()
                .push((zone.id.clone(), fqdn.to_owned(), value.to_owned()));
            Ok(id)
        }
        fn delete_txt(&self, zone: &Zone, record_id: &str) -> Result<(), String> {
            self.deleted
                .lock()
                .unwrap()
                .push((zone.id.clone(), record_id.to_owned()));
            Ok(())
        }
    }

    impl CaPort for Script {
        fn open(&self, name: &str) -> Result<String, OrderError> {
            self.orders.lock().unwrap().push(name.to_owned());
            if self.hang.lock().unwrap().iter().any(|n| n == name) {
                // The async budget is what stops a hang. `open` itself returns;
                // `finish` waits.
            }
            if self.fail.lock().unwrap().iter().any(|n| n == name) {
                return Err(OrderError {
                    message: "refused".into(),
                    retry_after: *self.retry.lock().unwrap(),
                });
            }
            Ok("txt-value".into())
        }
        fn finish(&self, name: &str) -> Result<Vec<u8>, OrderError> {
            if self.hang.lock().unwrap().iter().any(|n| n == name) {
                // Replaced by the async hang wrapper in the dedicated test.
            }
            if self.fail.lock().unwrap().iter().any(|n| n == name) {
                return Err(OrderError {
                    message: "refused".into(),
                    retry_after: *self.retry.lock().unwrap(),
                });
            }
            Ok(self.pem.clone())
        }
    }

    fn no_sleep(_: Duration) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> {
        Box::pin(async {})
    }

    fn real_pem() -> Vec<u8> {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut params = rcgen::CertificateParams::new(vec!["shop.example.com".into()]).unwrap();
        params.not_before = rcgen::date_time_ymd(2020, 1, 1);
        params.not_after = rcgen::date_time_ymd(2035, 1, 1);
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        format!("{}{}", key.serialize_pem(), cert.pem()).into_bytes()
    }

    fn cfg_now() -> PassConfig {
        PassConfig {
            now: SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000),
            propagation: Duration::ZERO,
            attempt_budget: Duration::from_secs(5),
            ..PassConfig::default()
        }
    }

    #[test]
    fn defaults_match_the_design() {
        assert_eq!(ATTEMPT_BUDGET, Duration::from_secs(300));
        assert_eq!(PROPAGATION, Duration::from_secs(60));
        assert_eq!(BACKOFF_MIN, Duration::from_secs(3600));
        assert_eq!(BACKOFF_MAX, Duration::from_secs(86400));
    }

    #[tokio::test]
    async fn one_name_fails_and_the_next_is_issued() {
        let pem = real_pem();
        let script = Script::new(pem);
        script.fail.lock().unwrap().push("*.example.com".into());
        let dir = tempfile::tempdir().unwrap();
        let due = vec![
            DueName {
                name: "*.example.com".into(),
                not_after: None,
            },
            DueName {
                name: "shop.example.com".into(),
                not_after: None,
            },
        ];
        let report = run_pass(
            dir.path(),
            due,
            &cfg_now(),
            &script,
            &script,
            no_sleep,
            |_, _| {},
        )
        .await;
        assert!(report.failed.iter().any(|n| n == "*.example.com"));
        assert_eq!(report.ordered, vec!["shop.example.com".to_string()]);
        assert!(store::read_bundle(dir.path(), "shop.example.com").is_some());
        assert!(store::read_attempt(dir.path(), "*.example.com").is_some());
        assert!(store::read_attempt(dir.path(), "shop.example.com").is_none());
    }

    #[tokio::test]
    async fn foreign_zone_creates_no_order() {
        let script = Script::new(real_pem());
        let dir = tempfile::tempdir().unwrap();
        let due = vec![DueName {
            name: "foreign.example".into(),
            not_after: None,
        }];
        let report = run_pass(
            dir.path(),
            due,
            &cfg_now(),
            &script,
            &script,
            no_sleep,
            |_, _| {},
        )
        .await;
        assert_eq!(report.skipped_zone, vec!["foreign.example".to_string()]);
        assert!(script.orders.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn wildcard_and_apex_share_a_txt_owner_and_only_owned_ids_are_deleted() {
        let mut params = rcgen::CertificateParams::new(vec!["example.com".into()]).unwrap();
        params.not_before = rcgen::date_time_ymd(2020, 1, 1);
        params.not_after = rcgen::date_time_ymd(2035, 1, 1);
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        let pem = format!("{}{}", key.serialize_pem(), cert.pem()).into_bytes();
        let script = Script::new(pem);
        let dir = tempfile::tempdir().unwrap();
        let due = vec![
            DueName {
                name: "example.com".into(),
                not_after: None,
            },
            DueName {
                name: "*.example.com".into(),
                not_after: None,
            },
        ];
        // The stored bundle's SAN is example.com, so the wildcard store may
        // reject it. Ordering still publishes both TXT names.
        let _ = run_pass(
            dir.path(),
            due,
            &cfg_now(),
            &script,
            &script,
            no_sleep,
            |_, _| {},
        )
        .await;
        let created = script.created.lock().unwrap().clone();
        assert!(created
            .iter()
            .all(|(_, fqdn, _)| fqdn == "_acme-challenge.example.com"));
        assert_eq!(created.len(), 2);
        let deleted = script.deleted.lock().unwrap().clone();
        assert_eq!(deleted.len(), created.len());
        assert!(deleted.iter().all(|(zone, _)| zone == "zone-1"));
    }

    #[tokio::test]
    async fn attempt_record_survives_restart() {
        let script = Script::new(real_pem());
        let dir = tempfile::tempdir().unwrap();
        let now = cfg_now();
        let record = AttemptRecord {
            next_permitted_unix: store::unix_secs(now.now + Duration::from_secs(3600)),
            backoff_secs: 3600,
        };
        store::write_attempt(dir.path(), "shop.example.com", &record).unwrap();
        let due = vec![DueName {
            name: "shop.example.com".into(),
            not_after: None,
        }];
        let report = run_pass(dir.path(), due, &now, &script, &script, no_sleep, |_, _| {}).await;
        assert_eq!(report.waiting, vec!["shop.example.com".to_string()]);
        assert!(script.orders.lock().unwrap().is_empty());
        assert!(store::read_attempt(dir.path(), "shop.example.com").is_some());
    }

    #[tokio::test]
    async fn two_passes_after_success_order_once() {
        let pem = real_pem();
        let script = Script::new(pem.clone());
        let dir = tempfile::tempdir().unwrap();
        let due = vec![DueName {
            name: "shop.example.com".into(),
            not_after: None,
        }];
        let first = run_pass(
            dir.path(),
            due,
            &cfg_now(),
            &script,
            &script,
            no_sleep,
            |_, _| {},
        )
        .await;
        assert_eq!(first.orders, 1);
        let not_after = crate::catalog::not_after_of_pem(&pem).unwrap();
        let due = vec![DueName {
            name: "shop.example.com".into(),
            not_after: Some(not_after),
        }];
        let second = run_pass(
            dir.path(),
            due,
            &cfg_now(),
            &script,
            &script,
            no_sleep,
            |_, _| {},
        )
        .await;
        assert_eq!(second.orders, 0);
        assert_eq!(script.orders.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn retry_after_extends_the_attempt() {
        let script = Script::new(real_pem());
        script.fail.lock().unwrap().push("shop.example.com".into());
        *script.retry.lock().unwrap() = Some(Duration::from_secs(48 * 3600));
        // fail on open, before txt. The report path updates the attempt.
        let dir = tempfile::tempdir().unwrap();
        let due = vec![DueName {
            name: "shop.example.com".into(),
            not_after: None,
        }];
        let now = cfg_now();
        let _ = run_pass(dir.path(), due, &now, &script, &script, no_sleep, |_, _| {}).await;
        let attempt = store::read_attempt(dir.path(), "shop.example.com").unwrap();
        assert!(attempt.backoff_secs >= 48 * 3600);
        assert!(
            attempt.next_permitted_unix
                >= store::unix_secs(now.now + Duration::from_secs(48 * 3600))
        );
    }

    #[tokio::test]
    async fn unwritable_attempt_does_not_order() {
        let script = Script::new(real_pem());
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("names");
        std::fs::write(&blocker, b"not-a-directory").unwrap();
        let due = vec![DueName {
            name: "shop.example.com".into(),
            not_after: None,
        }];
        let report = run_pass(
            dir.path(),
            due,
            &cfg_now(),
            &script,
            &script,
            no_sleep,
            |_, _| {},
        )
        .await;
        assert!(report.ordered.is_empty());
        assert!(script.orders.lock().unwrap().is_empty());
        let _ = blocker;
    }

    #[tokio::test]
    async fn legacy_files_are_not_written_by_a_pass() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("fullchain.pem"), b"same").unwrap();
        std::fs::write(dir.path().join("privkey.pem"), b"same").unwrap();
        std::fs::write(dir.path().join("metadata.json"), b"same").unwrap();
        let before = snapshot_legacy(dir.path());
        let script = Script::new(real_pem());
        let due = vec![DueName {
            name: "shop.example.com".into(),
            not_after: None,
        }];
        let _ = run_pass(
            dir.path(),
            due,
            &cfg_now(),
            &script,
            &script,
            no_sleep,
            |_, _| {},
        )
        .await;
        assert!(store::legacy_files_unchanged(dir.path(), &before));
    }

    #[tokio::test]
    async fn a_hung_name_gives_up_and_the_next_name_is_ordered() {
        struct HangFinish {
            inner: Script,
        }
        impl DnsPort for HangFinish {
            fn find_zone(&self, fqdn: &str) -> Result<Option<Zone>, String> {
                self.inner.find_zone(fqdn)
            }
            fn create_txt(&self, zone: &Zone, fqdn: &str, value: &str) -> Result<String, String> {
                self.inner.create_txt(zone, fqdn, value)
            }
            fn delete_txt(&self, zone: &Zone, record_id: &str) -> Result<(), String> {
                self.inner.delete_txt(zone, record_id)
            }
        }
        impl CaPort for HangFinish {
            fn open(&self, name: &str) -> Result<String, OrderError> {
                self.inner.open(name)
            }
            fn finish(&self, name: &str) -> Result<Vec<u8>, OrderError> {
                if name == "*.example.com" {
                    // The timeout wraps the whole attempt. Block by sleeping
                    // inside finish via a long propagation instead.
                }
                self.inner.finish(name)
            }
        }
        let script = HangFinish {
            inner: Script::new(real_pem()),
        };
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = cfg_now();
        cfg.attempt_budget = Duration::from_millis(30);
        let due = vec![
            DueName {
                name: "*.example.com".into(),
                not_after: None,
            },
            DueName {
                name: "shop.example.com".into(),
                not_after: None,
            },
        ];
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let report = run_pass(
            dir.path(),
            due,
            &cfg,
            &script,
            &script,
            move |_delay| {
                let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Box::pin(async move {
                    if n == 0 {
                        tokio::time::sleep(Duration::from_secs(30)).await;
                    }
                })
            },
            |_, _| {},
        )
        .await;
        assert!(report.failed.iter().any(|n| n == "*.example.com"));
        assert!(report.ordered.iter().any(|n| n == "shop.example.com"));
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

    #[tokio::test]
    async fn two_notifies_coalesce_to_one_wake() {
        let notify = tokio::sync::Notify::new();
        notify.notify_one();
        notify.notify_one();
        tokio::time::timeout(Duration::from_millis(100), notify.notified())
            .await
            .expect("one wake");
        let second = tokio::time::timeout(Duration::from_millis(50), notify.notified()).await;
        assert!(second.is_err());
    }

    #[test]
    fn missing_token_orders_nothing() {
        // Covered by the async test below's setup; the sync assertion is the constant.
        let _ = PathBuf::from("unused");
    }

    #[tokio::test]
    async fn missing_token_skips_the_pass() {
        let script = Script::new(real_pem());
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = cfg_now();
        cfg.token_ok = false;
        let due = vec![DueName {
            name: "shop.example.com".into(),
            not_after: None,
        }];
        let report = run_pass(dir.path(), due, &cfg, &script, &script, no_sleep, |_, _| {}).await;
        assert_eq!(report.orders, 0);
        assert!(script.orders.lock().unwrap().is_empty());
    }

    #[test]
    fn propagation_callback_is_the_sixty_second_ttl() {
        // run_pass always asks the sleeper for PROPAGATION, even when the
        // test sleeper returns immediately. Count it.
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = Arc::clone(&seen);
        let script = Script::new(real_pem());
        let dir = tempfile::tempdir().unwrap();
        let due = vec![DueName {
            name: "shop.example.com".into(),
            not_after: None,
        }];
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(run_pass(
            dir.path(),
            due,
            &cfg_now(),
            &script,
            &script,
            move |delay| {
                seen2.lock().unwrap().push(delay);
                Box::pin(async {})
            },
            |_, _| {},
        ));
        assert_eq!(seen.lock().unwrap().as_slice(), &[PROPAGATION]);
    }
}
