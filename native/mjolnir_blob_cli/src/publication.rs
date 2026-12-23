// SPDX-License-Identifier: MIT OR Apache-2.0

use std::fs::{DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::Args;
use mjolnir_blob_http::HttpSource;
use mjolnir_blob_resolver::{
    publication::{Policy, PublicationName, Role},
    Error as ResolveError, NamespaceId, PinnedArtifact, ResolveQuery, Resolver, Verifier,
};
use mjolnir_blob_sink::{Options, SinkError, SparseSink};
use mjolnir_blob_transfer::{WireBudget, MAX_INTERVAL};
use rustix::fs::{Mode, OFlags};
use sha2::{Digest, Sha256};

use super::{check_cancel, diagnostic, io_at, validate_window, Download, Error, Pinned};

#[derive(Args)]
pub(super) struct PublicationOrigin {
    /// Trusted namespace fingerprint in base58.
    #[arg(long)]
    namespace: NamespaceId,
    /// Signed publication name.
    #[arg(long)]
    name: PublicationName,
    /// Private resolver directory. A new directory is created with mode 0700.
    #[arg(long)]
    state_dir: PathBuf,
    /// Exact HTTPS origin used for metadata and proofs.
    #[arg(long)]
    origin: String,
    /// Allow cleartext HTTP only to a literal loopback IP for fixtures.
    #[arg(long)]
    allow_loopback_fixture: bool,
    /// Deadline for one HTTP attempt.
    #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u64).range(1..=60))]
    timeout_seconds: u64,
}

impl PublicationOrigin {
    fn fixture(&self) -> bool {
        self.allow_loopback_fixture && self.origin.starts_with("http://")
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(self.timeout_seconds)
    }

    fn resolver(&self) -> Result<Resolver, Error> {
        match DirBuilder::new().mode(0o700).create(&self.state_dir) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(io_at("create private state directory")(err)),
        }
        let info = self
            .state_dir
            .symlink_metadata()
            .map_err(io_at("inspect private state directory"))?;
        if !info.is_dir()
            || info.uid() != rustix::process::geteuid().as_raw()
            || info.permissions().mode() & 0o077 != 0
        {
            return Err(Error::Input(
                "state directory must be private and must not be a symlink",
            ));
        }
        File::open(parent_dir(&self.state_dir))
            .and_then(|directory| directory.sync_all())
            .map_err(io_at("sync state directory parent"))?;
        let open = if self.fixture() {
            Resolver::loopback_fixture
        } else {
            Resolver::https
        };
        Ok(open(
            &self.origin,
            self.timeout(),
            Verifier::new(self.namespace, Policy::default()),
            self.namespace,
            self.state_dir.as_path(),
        )?)
    }
}

#[derive(Args)]
pub(super) struct FetchPublication {
    #[command(flatten)]
    publication: PublicationOrigin,
    /// Signed artifact role to select.
    #[arg(long)]
    role: Role,
    /// Minimum head sequence when resolving a new pin.
    #[arg(long)]
    minimum_head_seq: Option<u64>,
    /// Bytes per request, a multiple of 16384 up to 16 MiB.
    #[arg(long, default_value_t = MAX_INTERVAL)]
    window_bytes: u64,
    /// Maximum proof-body bytes charged for this invocation.
    #[arg(long)]
    wire_budget: u64,
    /// Extra attempts per proof window after transient transport or server errors.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u8).range(0..=4))]
    retries: u8,
    /// Destination path. Existing files are never replaced.
    #[arg(long, short)]
    output: PathBuf,
}

pub(super) fn abandon(args: PublicationOrigin) -> Result<(), Error> {
    args.resolver()?.abandon(&args.name)?;
    diagnostic(format_args!(
        "abandoned publication pin; rollback checkpoints retained"
    ));
    Ok(())
}

fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn now() -> Result<u64, Error> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Input("system clock is before the Unix epoch"))?
        .as_secs())
}

fn confirm(
    resolver: &Resolver,
    artifact: &PinnedArtifact,
    cancelled: &AtomicBool,
) -> Result<(), Error> {
    check_cancel(cancelled)?;
    if resolver.confirm(&artifact.name, now()?)? != *artifact {
        return Err(ResolveError::PinnedDiffers.into());
    }
    check_cancel(cancelled)
}

pub(super) fn fetch(args: FetchPublication, cancelled: &AtomicBool) -> Result<(), Error> {
    validate_window(args.window_bytes)?;
    let origin = &args.publication;
    let resolver = origin.resolver()?;
    let source = if origin.fixture() {
        HttpSource::loopback_fixture(&origin.origin, origin.timeout())
    } else {
        HttpSource::new(&origin.origin, origin.timeout())
    }
    .map_err(|cause| Error::Origin { index: 1, cause })?;
    check_cancel(cancelled)?;
    let artifact = match resolver.resume(&origin.name, now()?) {
        Err(ResolveError::NoPin) => {
            let query = ResolveQuery {
                name: &origin.name,
                role: &args.role,
                minimum_head_seq: args.minimum_head_seq,
            };
            let artifact = resolver.resolve(&query, now()?)?;
            confirm(&resolver, &artifact, cancelled)?;
            artifact
        }
        result => result?,
    };
    if artifact.role != args.role {
        return Err(ResolveError::PinnedDiffers.into());
    }
    let pin = Pinned {
        root: *artifact.root.as_bytes(),
        length: artifact.length,
    }
    .pin()?;
    let mut download = Download {
        pin,
        sources: vec![source.for_release(artifact.release_id.as_bytes())],
        preferred: 0,
        window_bytes: args.window_bytes,
        retries: args.retries,
        budget: WireBudget::new(args.wire_budget),
        cancelled,
        release_bound: true,
    };

    let options = Options {
        max_windows: 1,
        ..Options::default()
    };
    let (sink, recovery) = match SparseSink::open(&args.output, pin, options) {
        Err(SinkError::DestinationExists) => {
            verify_existing(&args.output, &artifact, cancelled)?;
            confirm(&resolver, &artifact, cancelled)?;
            diagnostic(format_args!("verified existing publication artifact"));
            return Ok(());
        }
        result => result?,
    };
    download.fill(&sink, recovery)?;
    check_cancel(cancelled)?;
    let published = sink.publish_checked(
        Sha256::new(),
        |sha, bytes| {
            check_cancel(cancelled)?;
            sha.update(bytes);
            Ok::<_, Error>(())
        },
        |sha| {
            if <[u8; 32]>::from(sha.finalize()) != *artifact.sha256.as_bytes() {
                return Err(Error::Sha256Mismatch);
            }
            confirm(&resolver, &artifact, cancelled)
        },
    )?;
    diagnostic(format_args!("published verified publication artifact"));
    if !published.journal_removed {
        diagnostic(format_args!("resume journal cleanup pending"));
    }
    Ok(())
}

fn verify_existing(
    path: &Path,
    artifact: &PinnedArtifact,
    cancelled: &AtomicBool,
) -> Result<(), Error> {
    let mut file = File::from(
        rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|error| io_at("open existing artifact")(error.into()))?,
    );
    let before = file
        .metadata()
        .map_err(io_at("inspect existing artifact"))?;
    if !before.is_file() || before.len() != artifact.length {
        return Err(Error::Mismatch);
    }
    let mut verified = HashingWriter::new(io::sink(), cancelled);
    let copied = io::copy(
        &mut Read::by_ref(&mut file).take(artifact.length),
        &mut verified,
    );
    check_cancel(cancelled)?;
    copied.map_err(io_at("read existing artifact"))?;
    let after = file
        .metadata()
        .map_err(io_at("inspect existing artifact"))?;
    if after.len() != before.len()
        || after
            .modified()
            .map_err(io_at("inspect existing artifact"))?
            != before
                .modified()
                .map_err(io_at("inspect existing artifact"))?
    {
        return Err(Error::Mismatch);
    }
    verified.verify(artifact)
}

struct HashingWriter<'a, W> {
    inner: W,
    blake3: blake3::Hasher,
    sha256: Sha256,
    length: u64,
    cancelled: &'a AtomicBool,
}

impl<'a, W> HashingWriter<'a, W> {
    fn new(inner: W, cancelled: &'a AtomicBool) -> Self {
        Self {
            inner,
            blake3: blake3::Hasher::new(),
            sha256: Sha256::new(),
            length: 0,
            cancelled,
        }
    }

    fn verify(self, artifact: &PinnedArtifact) -> Result<(), Error> {
        if self.length != artifact.length
            || self.blake3.finalize().as_bytes() != artifact.root.as_bytes()
        {
            return Err(Error::Mismatch);
        }
        let sha256: [u8; 32] = self.sha256.finalize().into();
        if &sha256 != artifact.sha256.as_bytes() {
            return Err(Error::Sha256Mismatch);
        }
        Ok(())
    }
}

impl<W: Write> Write for HashingWriter<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(io::Error::other("cancelled"));
        }
        let written = self.inner.write(bytes)?;
        let written_bytes = &bytes[..written];
        self.blake3.update(written_bytes);
        self.sha256.update(written_bytes);
        self.length += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}
