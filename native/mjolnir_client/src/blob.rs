// SPDX-License-Identifier: MIT

mod project;

use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    time::Duration,
};

use anyhow::{ensure, Context, Result};
use clap::{Args, Subcommand};
use serde::Serialize;
use serde_json::json;

const DOWNLOADER: &str = "mjolnir-blob";
const PUBLISHER: &str = "mjolnir-blob-publish";
const MANAGED: &str = "mjolnir-blob-managed";
const RECORD_INGEST_URL: &str = "http://127.0.0.1:7225/ingest/v1/records";
// Wire limit defined in mjolnir_blob_publication::envelope.
const MAX_ENVELOPE_BYTES: usize = 64 * 1024 + 256;
const MAX_APPLY_RESPONSE_BYTES: usize = 8 * 1024;
const APPLY_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Subcommand)]
pub enum BlobCommand {
    /// Stream a local file and print its base58 BLAKE3 root and byte length
    Hash {
        file: PathBuf,
        #[arg(long)]
        offline: bool,
    },
    /// Check a local file against a trusted root and byte length
    Verify {
        #[arg(long, value_parser = parse_root)]
        root: [u8; 32],
        #[arg(long)]
        length: u64,
        file: PathBuf,
        #[arg(long)]
        offline: bool,
    },
    /// Clear a publication pin while keeping rollback checkpoints
    AbandonPin(Forward),
    /// Fetch a pinned blob over HTTP, or select mesh or publication retrieval
    #[command(
        args_conflicts_with_subcommands = true,
        subcommand_precedence_over_arg = true
    )]
    Get {
        #[command(subcommand)]
        mode: Option<GetMode>,
        #[command(flatten)]
        http: Forward,
    },
}

#[derive(Subcommand)]
pub enum GetMode {
    /// Download an explicitly public whole blob from approved mesh providers
    Mesh(Forward),
    /// Resolve a signed publication and download an artifact using a durable pin
    Publication(Forward),
}

#[derive(Subcommand)]
pub enum PublishCommand {
    /// Hash and sign a release plan locally
    Plan(Forward),
    /// Plan a release locally, or upload and move the head with --execute
    Release(Forward),
    /// Renew the current head with --execute
    Renew(Forward),
    /// Move the head to an older release with --execute and --confirm-lower-build
    Rollback(Forward),
}

/// The companion remains the authority on its own arguments and validation.
#[derive(Args)]
#[command(
    after_help = "Use --offline to refuse network access, --dry-run for a preview, and -- --help for companion options. See BLOB.md for command examples."
)]
pub struct Forward {
    #[arg(
        value_name = "OPTION",
        trailing_var_arg = true,
        allow_hyphen_values = true
    )]
    args: Vec<OsString>,
}

#[derive(Args)]
pub struct AdminOptions {
    /// Refuse actions that may contact storage or start listeners
    #[arg(long)]
    offline: bool,
    /// Preview the selected action without starting the service binary
    #[arg(long)]
    dry_run: bool,
}

#[derive(Subcommand)]
pub enum ServerBlobCommand {
    /// Report the journal frontier of a stopped local service
    Status(AdminOptions),
    /// Provision a fresh journal for the configured namespace
    Init(AdminOptions),
    /// Reconcile and run the managed service listeners
    Serve(AdminOptions),
    /// Submit a signed record to the running local managed service
    Apply {
        file: PathBuf,
        #[command(flatten)]
        options: AdminOptions,
    },
    /// Reconcile and list committed records as JSON lines
    Inventory(AdminOptions),
    /// Back up the stopped journal and emit a JSON receipt
    Backup(AdminOptions),
    /// Stage recovery from a backup receipt and an independent frontier
    Restore(AdminOptions),
}

#[derive(Serialize)]
struct Fingerprint {
    root: String,
    length: u64,
}

fn parse_root(value: &str) -> Result<[u8; 32], &'static str> {
    let invalid = "expected a base58-encoded 32-byte root";
    let mut root = [0; 32];
    if value.len() > 44 || bs58::decode(value).onto(&mut root).map_err(|_| invalid)? != 32 {
        return Err(invalid);
    }
    Ok(root)
}

fn open_regular_file(path: &Path) -> Result<(File, u64)> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let file = options.open(path).context("open blob file")?;
    let metadata = file.metadata().context("inspect blob file")?;
    ensure!(metadata.is_file(), "blob input must be a regular file");
    Ok((file, metadata.len()))
}

fn fingerprint(path: &Path) -> Result<([u8; 32], u64)> {
    let (mut file, expected_length) = open_regular_file(path)?;
    let mut hash = blake3::Hasher::new();
    let length = io::copy(&mut file, &mut hash).context("read blob file")?;
    ensure!(
        expected_length == length,
        "blob file length changed while reading"
    );
    Ok((*hash.finalize().as_bytes(), length))
}

pub fn run_blob(command: BlobCommand, json: bool) -> Result<()> {
    match command {
        BlobCommand::Hash { file, .. } => {
            let (root, length) = fingerprint(&file)?;
            let root = bs58::encode(root).into_string();
            if json {
                println!("{}", serde_json::to_string(&Fingerprint { root, length })?);
            } else {
                println!("{root} {length}");
            }
        }
        BlobCommand::Verify {
            root, length, file, ..
        } => {
            ensure!(
                length <= i64::MAX as u64,
                "length exceeds the supported file offset"
            );
            ensure!(
                fingerprint(&file)? == (root, length),
                "file does not match the pinned length and root"
            );
            if json {
                println!(
                    "{}",
                    json!({"verified": true, "root": bs58::encode(root).into_string(), "length": length})
                );
            } else {
                println!("verified whole file");
            }
        }
        BlobCommand::Get { mode, http } => {
            let (action, forward) = match mode {
                None => ("fetch", http),
                Some(GetMode::Mesh(args)) => ("fetch-mesh", args),
                Some(GetMode::Publication(args)) => ("fetch-publication", args),
            };
            return run_downloader(action, forward, json);
        }
        BlobCommand::AbandonPin(forward) => return run_downloader("abandon-pin", forward, json),
    }
    Ok(())
}

fn run_downloader(action: &str, forward: Forward, json: bool) -> Result<()> {
    let args = Forwarded::from(forward);
    let json = json || args.json;
    let abandons_pin = action == "abandon-pin";
    ensure!(
        abandons_pin || args.dry_run || !args.offline,
        "blob get requires network access"
    );
    if args.dry_run {
        preview(DOWNLOADER, action, json);
    } else if args.help() {
        ensure!(!args.offline, "companion help requires removing --offline");
        return delegate(DOWNLOADER, action, &args.args);
    } else if json {
        let status = sibling(DOWNLOADER, action, &args.args)?
            .status()
            .with_context(|| launch_error(DOWNLOADER))?;
        preserve_failure(status);
        let report = if abandons_pin {
            json!({"abandoned": true})
        } else {
            json!({"downloaded": true, "mode": action})
        };
        println!("{report}");
    } else {
        return delegate(DOWNLOADER, action, &args.args);
    }
    Ok(())
}

pub fn run_publish(command: PublishCommand, json: bool) -> Result<()> {
    let (action, forward) = match command {
        PublishCommand::Plan(args) => ("plan", args),
        PublishCommand::Release(args) => ("publish", args),
        PublishCommand::Renew(args) => ("renew", args),
        PublishCommand::Rollback(args) => ("rollback", args),
    };
    let args = Forwarded::from(forward);
    ensure!(
        !args.has_option("--execute") || !(args.offline || args.dry_run || action == "plan"),
        "--execute conflicts with --offline, --dry-run and publish plan"
    );
    if args.dry_run && (args.help() || matches!(action, "renew" | "rollback")) {
        preview(PUBLISHER, action, json || args.json);
        return Ok(());
    }
    ensure!(
        !args.offline || !args.help(),
        "companion help requires removing --offline"
    );
    let expanded = project::expand(action, args.args)?;
    delegate(PUBLISHER, action, &expanded)
}

pub async fn run_server(command: ServerBlobCommand, json: bool) -> Result<()> {
    let (action, options) = match command {
        ServerBlobCommand::Status(options) => ("frontier", options),
        ServerBlobCommand::Init(options) => ("provision", options),
        ServerBlobCommand::Serve(options) => ("serve", options),
        ServerBlobCommand::Apply { file, options } => {
            return apply_record(&file, options, json).await;
        }
        ServerBlobCommand::Inventory(options) => ("inventory", options),
        ServerBlobCommand::Backup(options) => ("backup", options),
        ServerBlobCommand::Restore(options) => ("stage-restore", options),
    };
    if options.dry_run {
        preview(MANAGED, action, json);
        return Ok(());
    }
    ensure!(
        !options.offline || matches!(action, "frontier" | "provision"),
        "this server blob action may use network access"
    );
    ensure!(
        !json || matches!(action, "frontier" | "inventory" | "backup"),
        "this server blob action has no JSON output"
    );
    delegate(MANAGED, action, &[])
}

async fn apply_record(path: &Path, options: AdminOptions, json: bool) -> Result<()> {
    if options.dry_run {
        if json {
            println!(
                "{}",
                json!({"dry_run": true, "action": "apply", "url": RECORD_INGEST_URL})
            );
        } else {
            println!("dry run: POST {RECORD_INGEST_URL}");
        }
        return Ok(());
    }
    ensure!(
        !options.offline,
        "server blob apply requires network access"
    );

    let (file, length) = open_regular_file(path)?;
    ensure!(
        length <= MAX_ENVELOPE_BYTES as u64,
        "signed record exceeds {MAX_ENVELOPE_BYTES} bytes"
    );
    let mut envelope = Vec::with_capacity(length as usize);
    file.take(MAX_ENVELOPE_BYTES as u64 + 1)
        .read_to_end(&mut envelope)
        .context("read signed record file")?;
    ensure!(
        envelope.len() <= MAX_ENVELOPE_BYTES,
        "signed record exceeds {MAX_ENVELOPE_BYTES} bytes"
    );
    ensure!(
        envelope.len() as u64 == length,
        "signed record file length changed while reading"
    );

    let status = post_record(RECORD_INGEST_URL, envelope, APPLY_TIMEOUT).await?;
    if json {
        println!("{}", json!({"applied": true, "status": status.as_u16()}));
    } else {
        println!("signed record accepted (HTTP {status})");
    }
    Ok(())
}

async fn post_record(
    url: &str,
    envelope: Vec<u8>,
    timeout: Duration,
) -> Result<reqwest::StatusCode> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
        .context("build local record ingest client")?;
    let mut response = client
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, "application/cbor")
        .body(envelope)
        .send()
        .await
        .context("submit signed record to the running local managed service")?;
    let status = response.status();
    ensure!(
        matches!(
            status,
            reqwest::StatusCode::OK | reqwest::StatusCode::CREATED
        ),
        "local record ingest returned HTTP {status}"
    );
    let mut remaining = MAX_APPLY_RESPONSE_BYTES;
    while let Some(chunk) = response
        .chunk()
        .await
        .context("read local record ingest response")?
    {
        ensure!(
            chunk.len() <= remaining,
            "local record ingest response exceeds {MAX_APPLY_RESPONSE_BYTES} bytes"
        );
        remaining -= chunk.len();
    }
    Ok(status)
}

struct Forwarded {
    args: Vec<OsString>,
    offline: bool,
    dry_run: bool,
    json: bool,
}

impl From<Forward> for Forwarded {
    fn from(mut forward: Forward) -> Self {
        let mut result = Self {
            args: Vec::new(),
            offline: false,
            dry_run: false,
            json: false,
        };
        forward.args.retain(|arg| {
            match arg.to_str() {
                Some("--offline") => result.offline = true,
                Some("--dry-run") => result.dry_run = true,
                Some("--json") => result.json = true,
                _ => return true,
            }
            false
        });
        // Clap can retain the separator once the trailing positional has begun.
        if let [separator, help] = forward.args.as_slice() {
            if separator == "--" && (help == "--help" || help == "-h") {
                forward.args.remove(0);
            }
        }
        result.args = forward.args;
        result
    }
}

impl Forwarded {
    fn help(&self) -> bool {
        self.args == [OsStr::new("--help")] || self.args == [OsStr::new("-h")]
    }

    fn has_option(&self, flag: &str) -> bool {
        self.args.iter().any(|arg| {
            arg.to_str()
                .is_some_and(|arg| arg.split('=').next() == Some(flag))
        })
    }
}

fn preview(program: &str, action: &str, json: bool) {
    if json {
        println!(
            "{}",
            json!({"dry_run": true, "companion": program, "action": action})
        );
    } else {
        println!("dry run: {program} {action}");
    }
}

fn sibling(program: &str, action: &str, args: &[OsString]) -> Result<Command> {
    let executable = env::current_exe().context("locate mjolnir executable")?;
    let dir = executable
        .parent()
        .context("mjolnir has no executable directory")?;
    let path = dir.join(format!("{program}{}", env::consts::EXE_SUFFIX));
    let metadata = fs::symlink_metadata(&path).with_context(|| launch_error(program))?;
    ensure!(
        metadata.is_file(),
        "{program} must be a regular companion file, without symlinks"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.mode() & 0o022 == 0,
            "{program} companion must not be group- or other-writable"
        );
    }
    let mut command = Command::new(path);
    command.arg(action).args(args);
    Ok(command)
}

fn launch_error(program: &str) -> String {
    format!("start {program}; install the companion beside mjolnir")
}

fn preserve_failure(status: ExitStatus) {
    if !status.success() {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            if let Some(signal) = status.signal() {
                std::process::exit(128 + signal);
            }
        }
        std::process::exit(status.code().unwrap_or(1));
    }
}

fn delegate(program: &str, action: &str, args: &[OsString]) -> Result<()> {
    let mut command = sibling(program, action, args)?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(command.exec()).with_context(|| launch_error(program))
    }
    #[cfg(not(unix))]
    {
        preserve_failure(command.status().with_context(|| launch_error(program))?);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
    };

    #[tokio::test]
    async fn record_ingest_posts_exact_bytes_and_checks_response() {
        for (response, expected_error) in [
            ("200 OK\r\nContent-Length: 2\r\n\r\n{}", None),
            ("201 Created\r\nContent-Length: 2\r\n\r\n{}", None),
            (
                "202 Accepted\r\nContent-Length: 0\r\n\r\n",
                Some("HTTP 202"),
            ),
            (
                "307 Temporary Redirect\r\nLocation: /elsewhere\r\nContent-Length: 0\r\n\r\n",
                Some("HTTP 307"),
            ),
            (
                "409 Conflict\r\nContent-Length: 0\r\n\r\n",
                Some("HTTP 409"),
            ),
            (
                "200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2001\r\n",
                Some("response exceeds"),
            ),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!(
                "http://{}/ingest/v1/records",
                listener.local_addr().unwrap()
            );
            let envelope = vec![0x81, 0x18, 0xff];
            let expected_body = envelope.clone();
            let server = tokio::spawn(async move {
                let (socket, _) = listener.accept().await.unwrap();
                let mut socket = BufReader::new(socket);
                let mut headers = String::new();
                loop {
                    let count = socket.read_line(&mut headers).await.unwrap();
                    assert!(count > 0, "incomplete request headers");
                    if headers.ends_with("\r\n\r\n") {
                        break;
                    }
                }
                assert!(headers.starts_with("POST /ingest/v1/records HTTP/1.1\r\n"));
                assert!(headers.contains("\r\ncontent-type: application/cbor\r\n"));
                let mut body = vec![0; expected_body.len()];
                socket.read_exact(&mut body).await.unwrap();
                assert_eq!(body, expected_body);
                let mut wire = format!("HTTP/1.1 {response}");
                if response.contains("chunked") {
                    wire.push_str(&"x".repeat(MAX_APPLY_RESPONSE_BYTES + 1));
                    wire.push_str("\r\n0\r\n\r\n");
                }
                socket.write_all(wire.as_bytes()).await.unwrap();
            });
            let result = post_record(&url, envelope, Duration::from_secs(3)).await;
            server.await.unwrap();
            if let Some(expected_error) = expected_error {
                assert!(result.unwrap_err().to_string().contains(expected_error));
            } else {
                assert_eq!(result.unwrap().as_str(), &response[..3]);
            }
        }
    }

    #[tokio::test]
    async fn record_ingest_times_out_while_reading_response() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!(
            "http://{}/ingest/v1/records",
            listener.local_addr().unwrap()
        );
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{")
                .await
                .unwrap();
            std::future::pending::<()>().await;
        });
        let error = post_record(&url, vec![], Duration::from_millis(500))
            .await
            .unwrap_err();
        server.abort();
        assert!(error.chain().any(|cause| cause
            .downcast_ref::<reqwest::Error>()
            .is_some_and(reqwest::Error::is_timeout)));
    }
}
