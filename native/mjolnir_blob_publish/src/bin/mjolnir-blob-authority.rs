//! Owner tool for the Edgebox publication namespace. Run it offline.
//!
//! It opens no sockets. Keys are files or ikey identities, never arguments, and
//! no output file is ever replaced. See `OFFLINE.md` and `SIGNERS.md`.
//!
//! `new`, `delegate`, `revoke` and `renew` are the `ikey auth` names of `first`,
//! `add-ci`, `remove-ci` and `extend`. Same flags, same checks.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use clap::{Args, Parser, Subcommand, ValueEnum};
use mjolnir_blob_publication::{NamespaceId, PublicKey, RecordId};
use mjolnir_blob_publish::authority::{
    self, AuthorityError, KeyRole, Owner, Previous, Provenance, Removal, Target,
};
use mjolnir_blob_publish::{IdentityArgs, SignerSource};
use serde_json::Value;

#[derive(Parser)]
#[command(
    version,
    about = "Offline keys and owner-signed records for edgebox-image. Never uses the network."
)]
struct Cli {
    /// Rules to sign under. This tool has only one set.
    #[arg(long, global = true, value_enum, default_value_t = Profile::BlobPublication)]
    profile: Profile,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Clone, Copy, ValueEnum)]
enum Profile {
    BlobPublication,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create the owner key. Its fingerprint is the namespace.
    OwnerKeygen(Out),
    /// Create a CI key. It has no rights until the owner lists it.
    CiKeygen(Out),
    /// Write the public half of a key file or an ikey identity.
    Public(Public),
    /// Sign the first authority of a new namespace, with one CI key.
    #[command(visible_alias = "new")]
    First(First),
    /// Sign the next authority with one more CI key. First half of a rotation.
    #[command(visible_alias = "delegate")]
    AddCi(AddCi),
    /// Sign the next authority without one CI key. Second half of a rotation.
    #[command(visible_alias = "revoke")]
    RemoveCi(RemoveCi),
    /// Sign the next authority with a later expiry and the same CI keys.
    #[command(visible_alias = "renew")]
    Extend(Extend),
    /// Sign a permanent withdrawal of one release.
    Withdraw(Withdraw),
    /// Sign the next head with the owner key, when no CI key can.
    RecoverHead(RecoverHead),
    /// Check and describe a signed record. Needs no key.
    Inspect(Inspect),
}

#[derive(Args)]
struct Out {
    /// New file. An existing one is never replaced.
    #[arg(long)]
    out: PathBuf,
}

#[derive(Clone, Copy, ValueEnum)]
enum Role {
    Owner,
    Ci,
}

#[derive(Args)]
struct Public {
    #[arg(long)]
    role: Role,
    /// Seed file, mode 0600. Never pass the seed itself.
    #[arg(
        long,
        required_unless_present = "identity",
        conflicts_with_all = ["identity", "wallet"]
    )]
    key_file: Option<PathBuf>,
    #[command(flatten)]
    identity: IdentityArgs,
    #[command(flatten)]
    out: Out,
}

#[derive(Args)]
struct Signing {
    /// Owner seed file, mode 0600. Never pass the seed itself.
    #[arg(
        long,
        required_unless_present = "identity",
        conflicts_with_all = ["identity", "wallet"]
    )]
    owner_key_file: Option<PathBuf>,
    #[command(flatten)]
    identity: IdentityArgs,
    /// Namespace from the owner's public export. The key must own it.
    #[arg(long)]
    namespace: NamespaceId,
    #[command(flatten)]
    out: Out,
}

#[derive(Args)]
struct First {
    #[command(flatten)]
    signing: Signing,
    /// File from `public --role ci`.
    #[arg(long)]
    ci_public: PathBuf,
    #[arg(long, value_parser = clap::value_parser!(u64).range(30..=400))]
    authority_days: u64,
    #[arg(long, value_parser = clap::value_parser!(u64).range(30..=400))]
    ci_days: u64,
}

#[derive(Args)]
struct AddCi {
    #[command(flatten)]
    signing: Signing,
    /// Authority in force now.
    #[arg(long)]
    current: PathBuf,
    /// File from `public --role ci`.
    #[arg(long)]
    ci_public: PathBuf,
    #[arg(long, value_parser = clap::value_parser!(u64).range(30..=400))]
    ci_days: u64,
    /// New authority lifetime from now. Default: keep the current expiry.
    #[arg(long, value_parser = clap::value_parser!(u64).range(30..=400))]
    authority_days: Option<u64>,
}

#[derive(Args)]
struct RemoveCi {
    #[command(flatten)]
    signing: Signing,
    /// Authority in force now.
    #[arg(long)]
    current: PathBuf,
    /// Base58 public key to remove, as `inspect` prints it.
    #[arg(long)]
    public_key: PublicKey,
    #[command(flatten)]
    head: HeadState,
    /// New authority lifetime from now. Default: keep the current expiry.
    #[arg(long, value_parser = clap::value_parser!(u64).range(30..=400))]
    authority_days: Option<u64>,
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct HeadState {
    /// Fresh `resolve` body. Proves that a remaining key signed the head.
    #[arg(long)]
    resolve: Option<PathBuf>,
    /// Remove now. The alias can answer 503 until `recover-head`.
    #[arg(long)]
    emergency: bool,
}

#[derive(Args)]
struct Extend {
    #[command(flatten)]
    signing: Signing,
    /// Authority in force now. It may have expired.
    #[arg(long)]
    current: PathBuf,
    #[arg(long, value_parser = clap::value_parser!(u64).range(30..=400))]
    authority_days: u64,
}

#[derive(Args)]
struct ReleaseArgs {
    /// Signed release envelope.
    #[arg(long)]
    release: PathBuf,
    /// Release ID from your own records.
    #[arg(long)]
    release_id: RecordId,
}

#[derive(Args)]
struct Withdraw {
    #[command(flatten)]
    signing: Signing,
    /// Authority that will be in force when this is committed.
    #[arg(long)]
    authority: PathBuf,
    #[command(flatten)]
    target: ReleaseArgs,
    /// Public text, 1 to 256 printable ASCII characters.
    #[arg(long)]
    reason: String,
    /// Required. A withdrawal cannot be undone.
    #[arg(long, required = true)]
    confirm_permanent: bool,
}

#[derive(Args)]
struct RecoverHead {
    #[command(flatten)]
    signing: Signing,
    /// Authority that will be in force when this is committed.
    #[arg(long)]
    authority: PathBuf,
    #[command(flatten)]
    target: ReleaseArgs,
    /// Workflow run number in the build record.
    #[arg(long)]
    build: u64,
    /// Full git commit in the build record.
    #[arg(long)]
    commit: String,
    #[command(flatten)]
    previous: PreviousArgs,
    #[arg(long, default_value_t = 90, value_parser = clap::value_parser!(u64).range(30..=90))]
    head_days: u64,
}

#[derive(Args)]
#[group(required = true, multiple = true)]
struct PreviousArgs {
    /// Last saved `resolve` body.
    #[arg(long, conflicts_with_all = ["current_seq", "current_id"])]
    resolve: Option<PathBuf>,
    /// `current_seq` from a 409 answer.
    #[arg(long, requires = "current_id")]
    current_seq: Option<u64>,
    /// `current_id` from the same 409 answer.
    #[arg(long, requires = "current_seq")]
    current_id: Option<RecordId>,
}

#[derive(Args)]
struct Inspect {
    #[arg(long)]
    file: PathBuf,
    #[arg(long)]
    namespace: NamespaceId,
    /// Also check the signer against this authority, or the link to it.
    #[arg(long)]
    authority: Option<PathBuf>,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(body) => {
            println!("{body:#}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<Value, AuthorityError> {
    let Cli {
        profile: Profile::BlobPublication,
        command,
    } = cli;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| AuthorityError::Input("the clock is before the epoch"))?
        .as_secs();
    match command {
        Cmd::OwnerKeygen(args) => authority::keygen(KeyRole::Owner, &args.out),
        Cmd::CiKeygen(args) => authority::keygen(KeyRole::Ci, &args.out),
        Cmd::Public(args) => {
            let role = match args.role {
                Role::Owner => KeyRole::Owner,
                Role::Ci => KeyRole::Ci,
            };
            let source = source(&args.identity, args.key_file.as_deref())?;
            authority::export_public(role, &source, &args.out.out)
        }
        Cmd::First(args) => authority::first(
            &args.signing.owner(now)?,
            &args.ci_public,
            args.authority_days,
            args.ci_days,
        ),
        Cmd::AddCi(args) => authority::add_ci(
            &args.signing.owner(now)?,
            &args.current,
            &args.ci_public,
            args.ci_days,
            args.authority_days,
        ),
        Cmd::RemoveCi(args) => {
            let removal = match &args.head.resolve {
                Some(resolve) => Removal::Routine { resolve },
                None => Removal::Emergency,
            };
            authority::remove_ci(
                &args.signing.owner(now)?,
                &args.current,
                &args.public_key,
                &removal,
                args.authority_days,
            )
        }
        Cmd::Extend(args) => authority::extend(
            &args.signing.owner(now)?,
            &args.current,
            args.authority_days,
        ),
        Cmd::Withdraw(args) => authority::withdraw(
            &args.signing.owner(now)?,
            &args.authority,
            &args.target.target(),
            &args.reason,
        ),
        Cmd::RecoverHead(args) => {
            let last = &args.previous;
            let previous = match (&last.resolve, last.current_seq, last.current_id) {
                (Some(path), None, None) => Previous::Resolve(path),
                (None, Some(seq), Some(id)) => Previous::Conflict { seq, id },
                _ => return Err(AuthorityError::Input("name one source for the last head")),
            };
            authority::recover_head(
                &args.signing.owner(now)?,
                &args.authority,
                &previous,
                &args.target.target(),
                &Provenance {
                    build: args.build,
                    commit: &args.commit,
                },
                args.head_days,
            )
        }
        Cmd::Inspect(args) => {
            authority::inspect(&args.file, args.namespace, args.authority.as_deref(), now)
        }
    }
}

fn source<'a>(
    identity: &'a IdentityArgs,
    key_file: Option<&'a Path>,
) -> Result<SignerSource<'a>, AuthorityError> {
    identity
        .source(key_file)
        .ok_or(AuthorityError::Input("name one signing key"))
}

impl Signing {
    fn owner(&self, now: u64) -> Result<Owner<'_>, AuthorityError> {
        Ok(Owner {
            key: source(&self.identity, self.owner_key_file.as_deref())?,
            namespace: self.namespace,
            now,
            out: &self.out.out,
        })
    }
}

impl ReleaseArgs {
    fn target(&self) -> Target<'_> {
        Target {
            file: &self.release,
            id: self.release_id,
        }
    }
}
