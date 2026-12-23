// SPDX-License-Identifier: MIT OR Apache-2.0

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
use mjolnir_blob_http::{FetchError, HttpSource};
use mjolnir_blob_sink::{verify_file, Options, SinkError, SparseSink};
use mjolnir_blob_transfer::{
    empty_root, wire_upper_bound, GroupSink, Interval, Pin, SinkReject, WireBudget, MAX_INTERVAL,
};
use tempfile::NamedTempFile;

#[cfg(feature = "mesh")]
mod mesh;
mod publication;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Fetch a pinned whole blob or a fresh proof-verified slice.
    Fetch(Fetch),
    /// Fetch a whole public blob from an approved provider directory.
    #[cfg(feature = "mesh")]
    FetchMesh(mesh::FetchMesh),
    /// Fetch a public artifact using a trusted namespace and a durable release pin.
    FetchPublication(publication::FetchPublication),
    /// Remove a publication pin while retaining rollback checkpoints.
    AbandonPin(publication::PublicationOrigin),
    /// Verify a local whole file against its pinned length and root.
    Verify {
        #[command(flatten)]
        pinned: Pinned,
        file: PathBuf,
    },
}

#[derive(Args)]
struct Pinned {
    /// Trusted base58 BLAKE3 digest of the whole stored object.
    #[arg(long, value_parser = parse_root)]
    root: [u8; 32],
    /// Trusted length of the whole stored object in bytes.
    #[arg(long)]
    length: u64,
}

impl Pinned {
    fn pin(self) -> Result<Pin, Error> {
        if self.length > i64::MAX as u64 {
            return Err(Error::Input("length exceeds the supported file offset"));
        }
        if self.length == 0 && self.root != empty_root() {
            return Err(Error::Input("empty object has the wrong root"));
        }
        Ok(Pin {
            root: self.root,
            len: self.length,
        })
    }
}

#[derive(Args)]
struct Fetch {
    #[command(flatten)]
    pinned: Pinned,
    /// Exact HTTPS origin. Repeat to configure more providers (up to 16).
    #[arg(long, required = true)]
    origin: Vec<String>,
    /// Allow cleartext HTTP to literal loopback IPs for fixtures.
    #[arg(long)]
    allow_loopback_fixture: bool,
    /// START:END byte interval. Boundaries must align to 16 KiB or end at EOF.
    #[arg(long, value_parser = parse_range)]
    range: Option<Interval>,
    /// Bytes per request, a multiple of 16384 up to 16 MiB.
    #[arg(long, default_value_t = MAX_INTERVAL)]
    window_bytes: u64,
    /// Maximum proof-body bytes charged across all origins and retries.
    #[arg(long)]
    wire_budget: u64,
    /// Extra rounds through the configured origins per proof window.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(0..=4))]
    retries: u8,
    /// Deadline for one HTTP attempt.
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u64).range(1..=60))]
    timeout_seconds: u64,
    /// Destination path. Existing files are never replaced.
    #[arg(long, short)]
    output: PathBuf,
}

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("{0}")]
    Input(&'static str),
    #[error("invalid interval: {0:?}")]
    Range(mjolnir_blob_transfer::PlanError),
    #[error("origin #{index}: {cause}")]
    Origin { index: usize, cause: FetchError },
    #[error("proof window {start}:{end} failed: {cause}")]
    Fetch {
        start: u64,
        end: u64,
        cause: FetchError,
    },
    #[error(transparent)]
    Sink(#[from] SinkError),
    #[error("{action}: {cause}")]
    Io {
        action: &'static str,
        cause: io::Error,
    },
    #[error("file does not match the pinned length and root")]
    Mismatch,
    #[error(transparent)]
    Resolve(#[from] mjolnir_blob_resolver::Error),
    #[error("file does not match the signed SHA-256 digest")]
    Sha256Mismatch,
    #[cfg(feature = "mesh")]
    #[error(transparent)]
    Mesh(#[from] mjolnir_blob_mesh::Error),
    #[error("cancelled")]
    Cancelled,
}

fn parse_root(value: &str) -> Result<[u8; 32], &'static str> {
    let invalid = "expected a base58-encoded 32-byte root";
    if value.len() > 44 {
        return Err(invalid);
    }
    let mut root = [0; 32];
    let count = bs58::decode(value).onto(&mut root).map_err(|_| invalid)?;
    if count != root.len() {
        return Err(invalid);
    }
    Ok(root)
}

fn parse_range(value: &str) -> Result<Interval, &'static str> {
    let invalid = "expected START:END with unsigned byte offsets";
    let (start, end) = value.split_once(':').ok_or(invalid)?;
    Ok(Interval {
        start: start.parse().map_err(|_| invalid)?,
        end: end.parse().map_err(|_| invalid)?,
    })
}

fn io_at(action: &'static str) -> impl FnOnce(io::Error) -> Error {
    move |cause| Error::Io { action, cause }
}

fn check_cancel(cancelled: &AtomicBool) -> Result<(), Error> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    Ok(())
}

struct Download<'a> {
    pin: Pin,
    sources: Vec<HttpSource>,
    preferred: usize,
    window_bytes: u64,
    retries: u8,
    budget: WireBudget,
    cancelled: &'a AtomicBool,
    release_bound: bool,
}

impl Download<'_> {
    // A failed HTTP attempt may already have delivered provisional groups.
    // Give each attempt its own receiver and release it only after success.
    fn fetch<S: GroupSink>(
        &mut self,
        interval: Interval,
        mut receiver: impl FnMut() -> Result<S, Error>,
    ) -> Result<S, Error> {
        let mut last_error = None;
        let count = self.sources.len();
        for attempt in 0..count * (usize::from(self.retries) + 1) {
            check_cancel(self.cancelled)?;
            let source = (self.preferred + attempt) % count;
            let mut sink = receiver()?;
            let mut cancellable = Cancellable {
                inner: &mut sink,
                cancelled: self.cancelled,
            };
            let result =
                self.sources[source].fetch(&self.pin, interval, &self.budget, &mut cancellable);
            check_cancel(self.cancelled)?;
            match result {
                Ok(()) => {
                    self.preferred = source;
                    return Ok(sink);
                }
                Err(cause) => {
                    diagnostic(format_args!(
                        "origin #{} for {}:{}: {cause}",
                        source + 1,
                        interval.start,
                        interval.end
                    ));
                    let transient = matches!(
                        cause,
                        FetchError::Transport | FetchError::Timeout | FetchError::Status(500..=599)
                    );
                    let stop = matches!(cause, FetchError::Budget(_))
                        || (self.release_bound && !transient);
                    last_error = Some(cause);
                    if stop {
                        break;
                    }
                }
            }
        }
        Err(Error::Fetch {
            start: interval.start,
            end: interval.end,
            cause: last_error.expect("at least one configured origin"),
        })
    }

    fn progress(&self, scope: &str, done: u64, total: u64) {
        diagnostic(format_args!(
            "{scope} progress {done}/{total} bytes, {} proof bytes charged",
            self.budget.charged()
        ));
    }

    fn whole(&mut self, output: &Path) -> Result<(), Error> {
        let options = Options {
            max_windows: 1,
            ..Options::default()
        };
        check_cancel(self.cancelled)?;
        let (sink, recovery) = match SparseSink::open(output, self.pin, options) {
            Err(SinkError::DestinationExists) if verify_file(output, self.pin)? => {
                check_cancel(self.cancelled)?;
                diagnostic(format_args!("verified existing whole file"));
                return Ok(());
            }
            result => result?,
        };
        self.fill(&sink, recovery)?;
        check_cancel(self.cancelled)?;
        let published = sink.publish()?;
        diagnostic(format_args!("published verified whole file"));
        if !published.journal_removed {
            diagnostic(format_args!("resume journal cleanup is pending"));
        }
        Ok(())
    }

    fn fill(
        &mut self,
        sink: &SparseSink,
        recovery: mjolnir_blob_sink::Recovery,
    ) -> Result<(), Error> {
        let len = self.pin.len;
        diagnostic(format_args!(
            "resume found {} bytes matching journal records and discarded {} groups",
            recovery.verified, recovery.discarded
        ));
        let mut done = recovery.verified;
        let mut cursor = 0;
        while cursor < len {
            check_cancel(self.cancelled)?;
            let missing = sink.missing(cursor, len, 32)?;
            for gap in missing.extents {
                for window in windows(gap, self.window_bytes) {
                    let received =
                        self.fetch(window, || Ok(sink.begin(window.start, window.end)?))?;
                    received.finish(Ok(()))?;
                    done += window.len();
                    self.progress("whole", done, len);
                }
            }
            let Some(next) = missing.next else { break };
            cursor = next;
        }
        Ok(())
    }

    fn slice(&mut self, output: &Path, interval: Interval) -> Result<(), Error> {
        check_cancel(self.cancelled)?;
        if output.symlink_metadata().is_ok() {
            return Err(SinkError::DestinationExists.into());
        }
        let parent = output
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let mut stage =
            NamedTempFile::new_in(parent).map_err(io_at("create range staging file"))?;
        for window in windows(interval, self.window_bytes) {
            let payload = self.fetch(window, || {
                Ok(Payload(Vec::with_capacity(window.len() as usize)))
            })?;
            stage
                .write_all(&payload.0)
                .map_err(io_at("write verified range"))?;
            self.progress("range", window.end - interval.start, interval.len());
        }
        stage
            .as_file()
            .sync_all()
            .map_err(io_at("sync range staging file"))?;
        let directory = std::fs::File::open(parent).map_err(io_at("open destination directory"))?;
        check_cancel(self.cancelled)?;
        stage
            .persist_noclobber(output)
            .map_err(|err| io_at("publish verified range")(err.error))?;
        directory
            .sync_all()
            .map_err(io_at("range published but directory sync failed"))?;
        diagnostic(format_args!(
            "published verified range {}:{}",
            interval.start, interval.end
        ));
        Ok(())
    }
}

struct Cancellable<'a, S> {
    inner: &'a mut S,
    cancelled: &'a AtomicBool,
}

impl<S: GroupSink> GroupSink for Cancellable<'_, S> {
    fn write_group(&mut self, offset: u64, bytes: &[u8]) -> Result<(), SinkReject> {
        check_cancel(self.cancelled).map_err(|_| SinkReject)?;
        self.inner.write_group(offset, bytes)
    }
}

struct Payload(Vec<u8>);

impl GroupSink for Payload {
    fn write_group(&mut self, _offset: u64, bytes: &[u8]) -> Result<(), SinkReject> {
        self.0.extend_from_slice(bytes);
        Ok(())
    }
}

fn windows(interval: Interval, size: u64) -> impl Iterator<Item = Interval> {
    (interval.start..interval.end)
        .step_by(size as usize)
        .map(move |start| Interval {
            start,
            end: start.saturating_add(size).min(interval.end),
        })
}

fn validate_window(window_bytes: u64) -> Result<(), Error> {
    if window_bytes == 0
        || window_bytes > MAX_INTERVAL
        || !window_bytes.is_multiple_of(mjolnir_blob_transfer::GROUP)
    {
        return Err(Error::Input(
            "window size must be a multiple of 16384 bytes from 16 KiB to 16 MiB",
        ));
    }
    Ok(())
}

fn fetch(args: Fetch, cancelled: &AtomicBool) -> Result<(), Error> {
    let pin = args.pinned.pin()?;
    validate_window(args.window_bytes)?;
    if args.origin.len() > 16 {
        return Err(Error::Input("at most 16 origins may be configured"));
    }
    let interval = args
        .range
        .map(|range| {
            if range.end > pin.len {
                return Err(Error::Input("range extends past the pinned length"));
            }
            wire_upper_bound(pin.len, range.start, range.end).map_err(Error::Range)?;
            Ok(range)
        })
        .transpose()?;

    let timeout = Duration::from_secs(args.timeout_seconds);
    let sources = args
        .origin
        .iter()
        .enumerate()
        .map(|(i, origin)| {
            let source = if args.allow_loopback_fixture && origin.starts_with("http://") {
                HttpSource::loopback_fixture(origin, timeout)
            } else {
                HttpSource::new(origin, timeout)
            };
            source.map_err(|cause| Error::Origin {
                index: i + 1,
                cause,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut download = Download {
        pin,
        sources,
        preferred: 0,
        window_bytes: args.window_bytes,
        retries: args.retries,
        budget: WireBudget::new(args.wire_budget),
        cancelled,
        release_bound: false,
    };
    match interval {
        Some(range) => download.slice(&args.output, range),
        None => download.whole(&args.output),
    }
}

fn diagnostic(message: std::fmt::Arguments<'_>) {
    let _ = writeln!(io::stderr().lock(), "{message}");
}

fn run(command: Command) -> Result<(), Error> {
    let cancelled = Arc::new(AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        signal_hook::flag::register(signal, Arc::clone(&cancelled))
            .map_err(io_at("install cancellation handler"))?;
    }
    match command {
        Command::Fetch(args) => fetch(args, &cancelled),
        #[cfg(feature = "mesh")]
        Command::FetchMesh(args) => mesh::fetch(args, &cancelled),
        Command::FetchPublication(args) => publication::fetch(args, &cancelled),
        Command::AbandonPin(args) => publication::abandon(args),
        Command::Verify { pinned, file } => {
            let valid = verify_file(file, pinned.pin()?)?;
            check_cancel(&cancelled)?;
            if !valid {
                return Err(Error::Mismatch);
            }
            diagnostic(format_args!("verified whole file"));
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            diagnostic(format_args!("error: {error}"));
            if matches!(error, Error::Cancelled) {
                ExitCode::from(130)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}
