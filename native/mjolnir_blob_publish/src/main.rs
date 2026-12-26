//! Edgebox publication publisher.
//!
//! `plan` never opens a socket. `publish`, `renew` and `rollback` send bytes
//! only with `--execute` and only to the origins on that command.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::{Parser, Subcommand};
use mjolnir_blob_publish::{
    execute, Command, IdentityArgs, Inputs, DEFAULT_MAX_ARTIFACT, DEFAULT_NAME,
    DEFAULT_WIRE_BUDGET, HEAD_LIFETIME,
};

#[derive(Parser)]
#[command(
    version,
    about = "Sign and upload an Edgebox publication. The default does not use the network."
)]
struct Cli {
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Hash the three artifacts and sign a release. Does not sign a head.
    Plan(Job),
    /// Upload, commit the release, verify it, then move the head if this build is newer.
    Publish(Job),
    /// Sign a new head for the release that is already current. Does not read the image.
    Renew(Renew),
    /// Operator only. Point the head at an older committed release. Does not read the image.
    Rollback(Rollback),
}

#[derive(Parser)]
struct Job {
    #[command(flatten)]
    shared: Shared,
    #[command(flatten)]
    bundle: Bundle,
    /// Report head lifetime and exit 2 when fewer than 30 days remain.
    #[arg(long)]
    check: bool,
}

#[derive(Parser)]
struct Renew {
    #[command(flatten)]
    shared: Shared,
    #[command(flatten)]
    pin: Pin,
    /// Read the current head and exit 2 when fewer than 30 days remain.
    #[arg(long)]
    check: bool,
}

#[derive(Parser)]
struct Rollback {
    #[command(flatten)]
    shared: Shared,
    #[command(flatten)]
    pin: Pin,
    /// Release id to make current. Must have a lower build number.
    #[arg(long)]
    release_id: String,
    /// Required. CI publish must not set this.
    #[arg(long)]
    confirm_lower_build: bool,
}

#[derive(Parser)]
struct Bundle {
    #[arg(long)]
    version: String,
    /// Workflow run number. Zero is refused.
    #[arg(long)]
    build: u64,
    /// Full git commit. Must match the build record.
    #[arg(long)]
    commit: String,
    #[arg(long)]
    image: PathBuf,
    #[arg(long)]
    checksum: PathBuf,
    #[arg(long)]
    record: PathBuf,
}

/// Build and commit that must match the release the head will name.
#[derive(Parser)]
struct Pin {
    /// Workflow run number of that release. Zero is refused.
    #[arg(long)]
    build: u64,
    /// Full git commit. Must match that release.
    #[arg(long)]
    commit: String,
}

#[derive(Parser)]
struct Shared {
    /// Regular file, mode 0600, owned by this user. Never pass the seed itself.
    #[arg(
        long,
        required_unless_present = "identity",
        conflicts_with_all = ["identity", "wallet"]
    )]
    key_file: Option<PathBuf>,
    #[command(flatten)]
    identity: IdentityArgs,
    /// Signed authority envelope. This command does not create one.
    #[arg(long)]
    authority: PathBuf,
    /// Owner namespace fingerprint, checked against the authority.
    #[arg(long)]
    namespace: String,
    #[arg(long, default_value = DEFAULT_NAME)]
    name: String,
    /// Head lifetime in days. The draft default and the maximum are 90.
    #[arg(long, default_value_t = 90, value_parser = clap::value_parser!(u64).range(1..=90))]
    head_ttl_days: u64,
    /// Ingest audience. Compared exactly. Unused while planning.
    #[arg(long, default_value = "blob-ingest")]
    audience: String,
    /// Epoch seconds. Defaults to the clock. Tests set it.
    #[arg(long)]
    now: Option<u64>,
    #[arg(long, default_value_t = DEFAULT_MAX_ARTIFACT)]
    max_artifact_bytes: u64,
    #[arg(long, default_value_t = DEFAULT_WIRE_BUDGET)]
    wire_budget: u64,
    #[arg(long, default_value_t = 180, value_parser = clap::value_parser!(u64).range(1..=240))]
    timeout_seconds: u64,
    /// Send to the origins below. Without this, origins are refused.
    #[arg(long)]
    execute: bool,
    /// Cleartext HTTP, and only to literal 127.0.0.1 or ::1.
    #[arg(long)]
    loopback: bool,
    /// Ingest origin, for example https://ingest.example.
    #[arg(long)]
    ingest: Option<String>,
    /// Public read origin, for example https://downloads.example.
    #[arg(long)]
    public: Option<String>,
}

fn main() -> ExitCode {
    match run() {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            if error.to_string() == "fewer than 30 days remain on the current head" {
                eprintln!("{error}");
                ExitCode::from(2)
            } else {
                eprintln!("{error}");
                ExitCode::from(1)
            }
        }
    }
}

fn run() -> Result<String, mjolnir_blob_publish::RunError> {
    let cli = Cli::parse();
    let (command, shared, bundle, pin, allow_lower) = match cli.command {
        Cmd::Plan(job) => {
            if job.check {
                return Err(mjolnir_blob_publish::RunError::Input(
                    "plan has no head to check",
                ));
            }
            (Command::Plan, job.shared, Some(job.bundle), None, false)
        }
        Cmd::Publish(job) => {
            if job.check {
                return Err(mjolnir_blob_publish::RunError::Input(
                    "publish does not check renewal; use renew --check",
                ));
            }
            (Command::Publish, job.shared, Some(job.bundle), None, false)
        }
        Cmd::Renew(job) => (
            Command::Renew {
                check_only: job.check,
            },
            job.shared,
            None,
            Some(job.pin),
            false,
        ),
        Cmd::Rollback(job) => {
            let id = job
                .release_id
                .parse()
                .map_err(|_| mjolnir_blob_publish::RunError::Input("release id is not base58"))?;
            (
                Command::Rollback { release_id: id },
                job.shared,
                None,
                Some(job.pin),
                job.confirm_lower_build,
            )
        }
    };
    if shared.execute && shared.now.is_some() && !shared.loopback {
        return Err(mjolnir_blob_publish::RunError::Input(
            "clock override requires offline or loopback mode",
        ));
    }
    let now = shared.now.unwrap_or(clock()?);
    let absent = PathBuf::new();
    let version = bundle
        .as_ref()
        .map(|item| item.version.as_str())
        .unwrap_or("");
    let image = bundle.as_ref().map(|item| &item.image).unwrap_or(&absent);
    let checksum = bundle
        .as_ref()
        .map(|item| &item.checksum)
        .unwrap_or(&absent);
    let record = bundle.as_ref().map(|item| &item.record).unwrap_or(&absent);
    let build = pin
        .as_ref()
        .map(|item| item.build)
        .or_else(|| bundle.as_ref().map(|item| item.build))
        .unwrap_or(0);
    let commit_text = pin
        .as_ref()
        .map(|item| item.commit.clone())
        .or_else(|| bundle.as_ref().map(|item| item.commit.clone()))
        .unwrap_or_default();
    let signer = shared.identity.source(shared.key_file.as_deref()).ok_or(
        mjolnir_blob_publish::RunError::Input("name one signing key"),
    )?;
    let inputs = Inputs {
        signer,
        authority: &shared.authority,
        namespace: &shared.namespace,
        name: &shared.name,
        version,
        build,
        commit: &commit_text,
        image,
        checksum,
        record,
        audience: &shared.audience,
        now,
        max_artifact: shared.max_artifact_bytes,
        wire_budget: shared.wire_budget,
        timeout: Duration::from_secs(shared.timeout_seconds),
        loopback: shared.loopback,
        execute: shared.execute,
        allow_lower_build: allow_lower,
        head_ttl: shared.head_ttl_days.saturating_mul(HEAD_LIFETIME / 90),
        ingest: shared.ingest.as_deref(),
        public: shared.public.as_deref(),
    };
    let outcome = execute(command, &inputs)?;
    Ok(serde_json::to_string(&outcome.summary()).expect("summary is json"))
}

fn clock() -> Result<u64, mjolnir_blob_publish::RunError> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| mjolnir_blob_publish::RunError::Input("the clock is before the epoch"))?
        .as_secs();
    Ok(seconds)
}
