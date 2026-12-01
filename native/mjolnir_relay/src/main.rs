//! Host edge relay. One WebTransport listener, deny-by-default tokens.
//!
//! Does not call `iroh_live_relay::run`. Pulls stay off.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use moq_auth::{Algorithm, Key, KeySet};
use moq_relay::shutdown::Trigger;
use moq_relay::{Config, Relay};
use mjolnir_relay::{
    Enforcement, IrohSessions, KeyWatch, TokenPolicy, cert_usable, file_sha256, key_file_trusted,
    load_verify_keys,
};
use tokio::signal::unix::{SignalKind, signal};
/// Owner-book snapshot cadence, per design.
const EXPORT_PERIOD: Duration = Duration::from_secs(60);
/// Bound on one batch write to the journal.
const EXPORT_WRITE_TIMEOUT: Duration = Duration::from_secs(2);
/// Bound on the whole final export at orderly shutdown.
const EXPORT_FINAL_DEADLINE: Duration = Duration::from_secs(5);
/// Bound on flushing queued log lines at exit.
const LOG_FLUSH_DEADLINE: Duration = Duration::from_secs(2);

struct Settings {
    host: String,
    bind: String,
    cert: PathBuf,
    key: PathBuf,
    keys: PathBuf,
    active: PathBuf,
    drain: Duration,
    max_ttl: Duration,
    state_dir: PathBuf,
}

fn settings() -> anyhow::Result<Settings> {
    let host = std::env::var("MJOLNIR_RELAY_HOST")?;
    // `tls/cert.pem` and `tls/key.pem` are symlinks to `current/`. moq watches
    // that directory, so renaming `current` is the reload. Watching
    // `current/cert.pem` follows the generation directory and misses the rename.
    let tls = std::env::var("MJOLNIR_RELAY_TLS_DIR")
        .unwrap_or_else(|_| "/var/lib/mjolnir-relay/tls".into());
    Ok(Settings {
        host,
        bind: std::env::var("MJOLNIR_RELAY_BIND").unwrap_or_else(|_| "0.0.0.0:443".into()),
        cert: PathBuf::from(&tls).join("cert.pem"),
        key: PathBuf::from(&tls).join("key.pem"),
        keys: PathBuf::from(
            std::env::var("MJOLNIR_RELAY_KEYS")
                .unwrap_or_else(|_| "/etc/mjolnir-relay/relay-keys.json".into()),
        ),
        active: PathBuf::from(
            std::env::var("MJOLNIR_RELAY_KEYS_ACTIVE")
                .unwrap_or_else(|_| "/run/mjolnir-relay/keys.active".into()),
        ),
        drain: Duration::from_secs(parse_u64("MJOLNIR_RELAY_DRAIN_SECONDS", 30)),
        max_ttl: Duration::from_secs(parse_u64("MJOLNIR_RELAY_TOKEN_MAX_TTL", 3600)),
        state_dir: PathBuf::from(
            std::env::var("MJOLNIR_RELAY_STATE_DIR")
                .unwrap_or_else(|_| "/var/lib/mjolnir-relay-state".into()),
        ),
    })
}

fn parse_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

fn write_active(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, text);
}

fn publish_locator(path: &Path, host: &str, endpoint_id: iroh::EndpointId) -> anyhow::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("no locator directory"))?;
    let file = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(
        file.as_file(),
        &serde_json::json!({"host": host, "endpoint_id": endpoint_id.to_string()}),
    )?;
    file.persist(path)?;
    Ok(())
}

fn clear_locator(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn check_cert(settings: &Settings) -> anyhow::Result<()> {
    let pem = std::fs::read_to_string(&settings.cert)
        .map_err(|err| anyhow::anyhow!("{}: {err}", settings.cert.display()))?;
    if !settings.key.is_file() {
        anyhow::bail!("{}: missing key", settings.key.display());
    }
    cert_usable(&pem, &settings.host, SystemTime::now())
}

/// `mjolnir-relay --check-keys <path>` validates a candidate set and exits.
/// `mjolnir-relay --write-mint-key <path> <kid>` writes one EdDSA private JWK.
fn cli_only() -> anyhow::Result<bool> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--check-keys") => {
            let path = args
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("--check-keys needs a path"))?;
            load_verify_keys(Path::new(path))?;
            Ok(true)
        }
        Some("--write-mint-key") => {
            let path = args
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("--write-mint-key needs a path"))?;
            let kid = args
                .get(2)
                .ok_or_else(|| anyhow::anyhow!("--write-mint-key needs a kid"))?;
            let id = moq_auth::KeyId::decode(kid)?;
            let key = Key::generate(Algorithm::EdDSA, Some(id))?;
            write_private_jwk(Path::new(path), &key)?;
            let public = KeySet {
                keys: vec![std::sync::Arc::new(key.public()?)],
            };
            println!("{}", public.to_str()?);
            Ok(true)
        }
        Some("--public-from-private") => {
            let path = args
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("--public-from-private needs a path"))?;
            let raw = std::fs::read_to_string(path)?;
            let key: moq_auth::Key = serde_json::from_str(&raw)?;
            let public = KeySet {
                keys: vec![std::sync::Arc::new(key.public()?)],
            };
            println!("{}", public.to_str()?);
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn write_private_jwk(path: &Path, key: &Key) -> anyhow::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let json = serde_json::to_string(key)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(json.as_bytes())?;
    file.write_all(b"\n")?;
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    if cli_only()? {
        return Ok(());
    }
    // The one writer for stdout: ordinary logs and owner-book export lines.
    // Logging never blocks on it (`carry/export-output.md`).
    let out = mjolnir_relay::export::LineOut::spawn(Box::new(mjolnir_relay::export::FdSink::stdout()))?;
    tracing_subscriber_lite(Arc::clone(&out));
    let locator = std::env::var_os("MJOLNIR_RELAY_LOCATOR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run/mjolnir-relay/locator.json"));
    clear_locator(&locator)?;
    let settings = settings()?;
    key_file_trusted(&settings.keys)?;
    let keys = load_verify_keys(&settings.keys).map_err(|err| {
        anyhow::anyhow!("{}: {err}", settings.keys.display())
    })?;
    check_cert(&settings)?;
    write_active(&settings.active, &file_sha256(&settings.keys)?);

    moq_tokio::crypto::install_default()?;
    let mut config = Config::default();
    config.listen.bind = Some(settings.bind.parse()?);
    config.listen.tls.cert = vec![settings.cert.clone()];
    config.listen.tls.key = vec![settings.key.clone()];
    config.web.ws = false;
    config.drain_timeout = Some(settings.drain.into());

    // Phase `owner_book` is decided before the listener exists: the lite-06
    // profile is read when the relay loads, and the payload observer and root
    // map are read when each session is admitted.
    let limits = mjolnir_relay::Limits::from_env();
    // A new export generation per process start, locked and durable in the
    // state dir. Only phase `owner_book` touches it. If it cannot be established,
    // enforcement still runs and export does not start.
    let generation = if limits.mode == mjolnir_relay::Mode::OwnerBook {
        std::fs::create_dir_all(&settings.state_dir)?;
        match mjolnir_relay::export::next_process_generation(&settings.state_dir) {
            Ok(generation) => Some(generation),
            Err(err) => {
                tracing::error!(?err, "owner-book export disabled: no unique process generation");
                None
            }
        }
    } else {
        None
    };
    let enforcement = Enforcement::from_limits_with_generation(&limits, generation.unwrap_or(1));
    if let Enforcement::Book(enforcer) = &enforcement {
        moq_relay::set_lite06_only(true);
        enforcer.install_runtime();
    }
    let mut relay = Relay::load(config).await?.with_signals(false);
    match &enforcement {
        Enforcement::Book(enforcer) => relay.cluster().set_setup_admit(enforcer.admit_root()),
        Enforcement::Closed => relay.cluster().set_setup_admit(Enforcement::refuse_all()),
        Enforcement::Baseline => {}
    }
    let trigger = relay.shutdown_trigger().clone();
    let net_admission = relay.shutdown().admission().clone();
    let admissions = relay
        .admissions()
        .ok_or_else(|| anyhow::anyhow!("relay built its own auth and left no admissions"))?;
    let keys = Arc::new(Mutex::new(keys));
    let draining = Arc::new(AtomicBool::new(false));
    let keys_ok = Arc::new(AtomicBool::new(true));
    spawn_decider(
        admissions,
        keys.clone(),
        draining.clone(),
        keys_ok.clone(),
        settings.max_ttl,
    );
    spawn_key_watch(
        settings.keys.clone(),
        settings.active.clone(),
        keys.clone(),
        keys_ok.clone(),
    );
    spawn_cert_watch(settings.cert.clone(), settings.host.clone());

    let policy = TokenPolicy {
        keys: keys.clone(),
        draining: draining.clone(),
        keys_ok: keys_ok.clone(),
        max_ttl: settings.max_ttl,
    };
    let iroh_router = mount_iroh(&relay, policy, &settings.state_dir, limits, &enforcement, &out).await?;

    // Phase `owner_book` with a unique generation only: a snapshot every 60 s
    // to stdout, which the unit sends to the journal.
    let exporter = match (&enforcement, generation) {
        (Enforcement::Book(enforcer), Some(_)) => Some(mjolnir_relay::export::Exporter::start(
            Arc::clone(enforcer),
            Arc::clone(&out),
            EXPORT_PERIOD,
            EXPORT_WRITE_TIMEOUT,
        )),
        _ => None,
    };

    // Register the signals before notifying systemd that it can stop this process.
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    if let Err(err) = publish_locator(&locator, &settings.host, iroh_router.endpoint().id()) {
        tracing::warn!(%err, "could not publish the guest relay locator");
    }
    // Cert, keys, and the UDP listener are ready. Type=notify waits for this
    // before ExecStartPost opens the firewall rule.
    notify_ready();

    let drain = settings.drain;
    let draining_signal = draining.clone();
    let drain_locator = locator.clone();
    tokio::spawn(async move {
        tokio::select! {
            _ = term.recv() => {}
            _ = interrupt.recv() => {}
        }
        drain_then_stop(draining_signal, net_admission, trigger, drain, &drain_locator).await;
    });

    let result = relay.run().await;
    if let Some(exporter) = exporter {
        // Orderly shutdown only, bounded by the deadline.
        let _ = exporter.shutdown(EXPORT_FINAL_DEADLINE).await;
    }
    if let Err(err) = clear_locator(&locator) {
        tracing::warn!(%err, "could not clear the guest relay locator at exit");
    }
    let _ = iroh_router.shutdown().await;
    // Queued log lines get a bounded chance to reach the journal. A blocked
    // stdout never holds the exit past this.
    out.flush(LOG_FLUSH_DEADLINE);
    result?;
    Ok(())
}

async fn mount_iroh(
    relay: &Relay,
    policy: TokenPolicy,
    state_dir: &Path,
    limits: mjolnir_relay::Limits,
    enforcement: &Enforcement,
    out: &mjolnir_relay::export::LineOut,
) -> anyhow::Result<iroh::protocol::Router> {
    std::fs::create_dir_all(state_dir)?;
    let secret_path = state_dir.join("iroh-secret");
    let secret = if secret_path.is_file() {
        let bytes = std::fs::read(&secret_path)?;
        let array: [u8; 32] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| anyhow::anyhow!("iroh secret must be 32 bytes"))?;
        iroh::SecretKey::from_bytes(&array)
    } else {
        let secret = iroh::SecretKey::generate();
        std::fs::write(&secret_path, secret.to_bytes())?;
        secret
    };
    // N0 so a client can dial this endpoint id. Minimal publishes no relay
    // address, and a client that only has the id never reaches the socket.
    // The MoQ ALPNs have to be on the endpoint before bind; the router accept
    // alone does not add them to the QUIC handshake.
    let alpns = moq_transport_iroh::alpns()
        .into_iter()
        .map(<[u8]>::to_vec)
        .collect();
    let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::N0)
        .secret_key(secret)
        .alpns(alpns)
        .bind()
        .await?;
    // Same text as before, through the one stdout writer.
    out.log(format!("iroh endpoint: {}\n", endpoint.id()).into_bytes());
    let sessions = IrohSessions::new(relay.cluster().clone()).with_policy(policy);
    // `Closed` keeps the fail-closed limits, so the Iroh map refuses every session.
    let sessions = match enforcement {
        Enforcement::Book(enforcer) => sessions.with_enforcer(Arc::clone(enforcer)),
        Enforcement::Closed | Enforcement::Baseline => sessions.with_limits(limits),
    };
    let router = sessions.mount(iroh::protocol::Router::builder(endpoint)).spawn();
    Ok(router)
}

async fn drain_then_stop(
    draining: Arc<AtomicBool>,
    admission: moq_net::server::Admission,
    trigger: Trigger,
    drain: Duration,
    locator: &Path,
) {
    draining.store(true, Ordering::SeqCst);
    admission.drain();
    if let Err(err) = clear_locator(locator) {
        tracing::warn!(%err, "could not withdraw the guest relay locator");
    }
    tokio::time::sleep(drain).await;
    trigger.start();
}

fn spawn_decider(
    admissions: moq_relay::auth::Admissions,
    keys: Arc<Mutex<KeySet>>,
    draining: Arc<AtomicBool>,
    keys_ok: Arc<AtomicBool>,
    max_ttl: Duration,
) {
    mjolnir_relay::spawn_web_decider(admissions, keys, draining, keys_ok, max_ttl);
}

fn spawn_key_watch(
    path: PathBuf,
    active: PathBuf,
    keys: Arc<Mutex<KeySet>>,
    keys_ok: Arc<AtomicBool>,
) {
    tokio::spawn(async move {
        let mut watch = KeyWatch::default();
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            // A bad file refuses new sessions. It does not clear a drain,
            // and a later good file does not reopen a drain. A failed load
            // does not latch the mtime, so making the file readable is enough.
            let loaded = key_file_trusted(&path).and_then(|_| watch.observe(&path));
            match loaded {
                Ok(None) => {}
                Ok(Some((set, hash))) => {
                    *keys.lock().expect("keys") = set;
                    keys_ok.store(true, Ordering::SeqCst);
                    write_active(&active, &hash);
                }
                Err(_) => {
                    keys_ok.store(false, Ordering::SeqCst);
                    write_active(&active, "invalid");
                }
            }
        }
    });
}

fn spawn_cert_watch(cert: PathBuf, host: String) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            let Ok(pem) = std::fs::read_to_string(&cert) else {
                tracing::error!(path = %cert.display(), "certificate unreadable");
                std::process::exit(1);
            };
            if cert_usable(&pem, &host, SystemTime::now()).is_err() {
                tracing::error!("certificate is no longer usable");
                std::process::exit(1);
            }
        }
    });
}

/// Tell systemd the process is serving. A start that exits before this
/// never runs ExecStartPost, so a failed start does not open UDP 443.
#[cfg(target_os = "linux")]
fn notify_ready() {
    let Ok(addr) = std::env::var("NOTIFY_SOCKET") else {
        return;
    };
    std::env::remove_var("NOTIFY_SOCKET");
    let Ok(sock) = std::os::unix::net::UnixDatagram::unbound() else {
        return;
    };
    let sent = if let Some(name) = addr.strip_prefix('@') {
        <std::os::unix::net::SocketAddr as std::os::linux::net::SocketAddrExt>::from_abstract_name(name)
            .ok()
            .and_then(|dest| sock.connect_addr(&dest).ok())
            .and_then(|_| sock.send(b"READY=1\n").ok())
    } else {
        sock.send_to(b"READY=1\n", &addr).ok()
    };
    if sent.is_none() {
        tracing::error!("sd_notify READY=1 failed");
    }
}

#[cfg(not(target_os = "linux"))]
fn notify_ready() {}

fn tracing_subscriber_lite(out: Arc<mjolnir_relay::export::LineOut>) {
    // Each event is one whole line handed to the stdout writer without blocking.
    let _ = tracing_subscriber::fmt()
        .with_writer(mjolnir_relay::export::LogWriter::new(out))
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();
}
