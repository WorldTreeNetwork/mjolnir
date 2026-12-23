//! Offline plan, then an explicit execute against two origins.

use std::path::Path;
use std::time::Duration;

use mjolnir_blob_http::HttpSource;
use mjolnir_blob_publication::{
    check_head_target, Artifact, Audience, Authority, Head, NamespaceId, Nonce, Operation, Policy,
    PublicKey, PublicationName, RecordId, Release, ReleaseVersion, Role, Signed, Signer,
    SoftwareSigner, SourceCommit, UploadIntent, UploadRequest, Verifier, Visibility,
};
use mjolnir_blob_transfer::{
    wire_upper_bound, GroupSink, Interval, Pin, SinkReject, WireBudget, MAX_INTERVAL,
};
use serde_json::{json, Value};
use std::io::{Read, Seek};

use crate::artifacts::{load_three, ArtifactBytes};
use crate::decide::{decide_head, HeadMove, ALERT_WINDOW, HEAD_LIFETIME, RETAIN};
use crate::http::{object_path, receipt_path, Origin};
use crate::key::load_seed;
use crate::DEFAULT_MAX_ARTIFACT;

const ATTEMPTS: u8 = 3;
const UPLOAD_LIFE: u64 = 4 * 60;

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("{0}")]
    Input(&'static str),
    #[error("signing failed")]
    Sign,
    #[error("record was rejected")]
    Record,
    #[error("the delegate key is not limited to upload, release and head")]
    Delegate,
    #[error("the service refused the request")]
    Status(u16),
    #[error("the service could not be reached")]
    Transport,
    #[error("downloaded bytes do not match the signed release")]
    Mismatch,
    #[error("fewer than 30 days remain on the current head")]
    Alert,
}

#[derive(Clone, Copy)]
pub enum Command {
    Plan,
    Publish,
    Renew { check_only: bool },
    Rollback { release_id: RecordId },
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub namespace: NamespaceId,
    pub name: PublicationName,
    pub release: Signed<Release>,
    pub image_sha256: String,
    pub artifacts: Vec<ArtifactBytes>,
    pub now: u64,
    pub signer: PublicKey,
}

#[derive(Debug)]
pub struct Outcome {
    pub plan: Plan,
    pub head_moved: bool,
    pub stale: bool,
    pub network: bool,
}

impl Outcome {
    pub fn summary(&self) -> Value {
        json!({
            "network": if self.network { "executed" } else { "not contacted" },
            "namespace": self.plan.namespace.to_string(),
            "name": self.plan.name.as_str(),
            "release_id": self.plan.release.id().to_string(),
            "build": self.plan.release.record().build,
            "commit": self.plan.release.record().commit.as_ref().map(|c| c.to_string()),
            "image_sha256": self.plan.image_sha256,
            "artifacts": self.plan.artifacts.iter().map(|item| json!({
                "role": item.kind.tag(),
                "filename": item.filename.as_str(),
                "length": item.digests.length,
                "root": item.digests.root.to_string(),
                "sha256": item.digests.sha256.to_string(),
            })).collect::<Vec<_>>(),
            "head": if !self.network {
                "not signed; advance only after the current build is lower"
            } else if self.stale {
                "kept; this build is not newer"
            } else if self.head_moved {
                "advanced"
            } else {
                "unchanged"
            },
            "gates": {
                "offline_by_default": !self.network,
                "record_commit_route": "POST /ingest/v1/records",
                "objects_over_16_mib": "refused until a windowed proof walk is reviewed",
                "external_alert": "not sent; renew --check exits when under 30 days",
                "edgebox_ci": "not modified",
                "restricted_and_withdraw": "refused"
            }
        })
    }
}

pub struct Inputs<'a> {
    pub key_file: &'a Path,
    pub authority: &'a Path,
    pub namespace: &'a str,
    pub name: &'a str,
    pub version: &'a str,
    pub build: u64,
    pub commit: &'a str,
    pub image: &'a Path,
    pub checksum: &'a Path,
    pub record: &'a Path,
    pub audience: &'a str,
    pub now: u64,
    pub max_artifact: u64,
    pub wire_budget: u64,
    pub timeout: Duration,
    pub loopback: bool,
    pub execute: bool,
    pub allow_lower_build: bool,
    pub ingest: Option<&'a str>,
    pub public: Option<&'a str>,
}

pub fn plan(inputs: &Inputs<'_>) -> Result<Plan, RunError> {
    if inputs.execute && (inputs.ingest.is_none() || inputs.public.is_none()) {
        return Err(RunError::Input(
            "execute needs both --ingest and --public origins",
        ));
    }
    if !inputs.execute && (inputs.ingest.is_some() || inputs.public.is_some()) {
        return Err(RunError::Input(
            "origins are refused without --execute, so a plan cannot look connected",
        ));
    }
    if inputs.build == 0 {
        return Err(RunError::Input("build must be positive"));
    }
    let (signer, public) = open_signer(inputs.key_file)?;
    let namespace: NamespaceId = inputs
        .namespace
        .parse()
        .map_err(|_| RunError::Input("namespace is not a fingerprint"))?;
    let name = PublicationName::new(inputs.name)
        .map_err(|_| RunError::Input("publication name is not allowed"))?;
    let authority = read_authority(inputs.authority, &namespace, &name, &public, inputs.now)?;
    let (artifacts, image_sha256) = load_three(
        inputs.image,
        inputs.checksum,
        inputs.record,
        inputs.commit,
        inputs.max_artifact.clamp(1, DEFAULT_MAX_ARTIFACT),
    )?;
    require_budget(&artifacts, inputs.wire_budget)?;
    let release = Release {
        ns: namespace,
        name: name.clone(),
        version: ReleaseVersion::new(inputs.version)
            .map_err(|_| RunError::Input("version is not allowed"))?,
        build: inputs.build,
        created: inputs.now,
        commit: Some(
            inputs
                .commit
                .parse::<SourceCommit>()
                .map_err(|_| RunError::Input("commit must be 40 or 64 lowercase hex digits"))?,
        ),
        visibility: Visibility::Public,
        retain_until: inputs
            .now
            .checked_add(RETAIN)
            .ok_or(RunError::Input("retention overflow"))?,
        artifacts: artifacts
            .iter()
            .map(|item| Artifact {
                role: Role::new(item.kind.tag()).expect("fixed role"),
                root: item.digests.root,
                length: item.digests.length,
                sha256: item.digests.sha256,
                media: item.media.clone(),
                filename: item.filename.clone(),
                encryption: None,
            })
            .collect(),
    };
    let release = Signed::sign(&release, &signer).map_err(|_| RunError::Sign)?;
    Verifier::new(namespace, Policy::default())
        .authority(authority, inputs.now)
        .map_err(|_| RunError::Record)?
        .authorize_release(&release, inputs.now)
        .map_err(|_| RunError::Record)?;
    Ok(Plan {
        namespace,
        name,
        release,
        image_sha256,
        artifacts,
        now: inputs.now,
        signer: public,
    })
}

pub fn execute(command: Command, inputs: &Inputs<'_>) -> Result<Outcome, RunError> {
    let planned = plan(inputs)?;
    if !inputs.execute || matches!(command, Command::Plan) {
        return Ok(Outcome {
            plan: planned,
            head_moved: false,
            stale: false,
            network: false,
        });
    }
    let ingest = Origin::new(
        inputs.ingest.expect("checked"),
        inputs.timeout,
        inputs.loopback,
    )?;
    let public = Origin::new(
        inputs.public.expect("checked"),
        inputs.timeout,
        inputs.loopback,
    )?;
    let (signer, key) = open_signer(inputs.key_file)?;
    if key != planned.signer {
        return Err(RunError::Delegate);
    }
    match command {
        Command::Plan => unreachable!("returned above"),
        Command::Publish => {
            let audience = Audience::new(inputs.audience)
                .map_err(|_| RunError::Input("audience is not allowed"))?;
            publish(&planned, &ingest, &public, &signer, &audience, inputs)
        }
        Command::Renew { check_only } => {
            renew(&planned, &public, &ingest, &signer, inputs, check_only)
        }
        Command::Rollback { release_id } => {
            if !inputs.allow_lower_build {
                return Err(RunError::Input(
                    "rollback needs --confirm-lower-build; CI must not set it",
                ));
            }
            rollback(&planned, &public, &ingest, &signer, inputs, release_id)
        }
    }
}

fn publish(
    plan: &Plan,
    ingest: &Origin,
    public: &Origin,
    signer: &SoftwareSigner,
    audience: &Audience,
    inputs: &Inputs<'_>,
) -> Result<Outcome, RunError> {
    for artifact in &plan.artifacts {
        upload_one(plan, inputs, ingest, signer, audience, artifact)?;
    }
    post_record(ingest, plan.release.envelope(), &plan.release.id())?;
    verify_public(plan, public, inputs)?;
    match move_ci_head(plan, inputs, ingest, public, signer)? {
        Move::Advanced => Ok(done(plan, true, false)),
        Move::Stale => Ok(done(plan, false, true)),
    }
}

fn renew(
    plan: &Plan,
    public: &Origin,
    ingest: &Origin,
    signer: &SoftwareSigner,
    inputs: &Inputs<'_>,
    check_only: bool,
) -> Result<Outcome, RunError> {
    let snapshot = resolve(public, plan)?.ok_or(RunError::Input("nothing to renew"))?;
    let remaining = snapshot.head.record().expires.saturating_sub(inputs.now);
    if check_only {
        return if remaining < ALERT_WINDOW {
            Err(RunError::Alert)
        } else {
            Ok(done(plan, false, false))
        };
    }
    let expiry = head_expiry(inputs.now, &snapshot.authority, plan.signer)?;
    let head = Head::following(&snapshot.head, &snapshot.release, inputs.now, expiry)
        .map_err(|_| RunError::Record)?;
    let signed = Signed::sign(&head, signer).map_err(|_| RunError::Sign)?;
    post_record(ingest, signed.envelope(), &signed.id())?;
    Ok(done(plan, true, false))
}

fn rollback(
    plan: &Plan,
    public: &Origin,
    ingest: &Origin,
    signer: &SoftwareSigner,
    inputs: &Inputs<'_>,
    release_id: RecordId,
) -> Result<Outcome, RunError> {
    let snapshot = resolve(public, plan)?.ok_or(RunError::Input("no current head"))?;
    if snapshot.release.id() == release_id {
        return Ok(done(plan, false, false));
    }
    let older = fetch_release(public, plan, &release_id)?;
    if older.record().build >= snapshot.release.record().build {
        return Err(RunError::Input("rollback target is not an older build"));
    }
    let expiry = head_expiry(inputs.now, &snapshot.authority, plan.signer)?;
    let head = Head::following(&snapshot.head, &older, inputs.now, expiry)
        .map_err(|_| RunError::Record)?;
    let signed = Signed::sign(&head, signer).map_err(|_| RunError::Sign)?;
    post_record(ingest, signed.envelope(), &signed.id())?;
    Ok(done(plan, true, false))
}

fn done(plan: &Plan, head_moved: bool, stale: bool) -> Outcome {
    Outcome {
        plan: Plan {
            namespace: plan.namespace,
            name: plan.name.clone(),
            release: plan.release.clone(),
            image_sha256: plan.image_sha256.clone(),
            artifacts: plan.artifacts.clone(),
            now: plan.now,
            signer: plan.signer,
        },
        head_moved,
        stale,
        network: true,
    }
}

enum Move {
    Advanced,
    Stale,
}

/// Re-read the public head after every conflict. A late older build keeps
/// its release and does not become latest.
fn move_ci_head(
    plan: &Plan,
    inputs: &Inputs<'_>,
    ingest: &Origin,
    public: &Origin,
    signer: &SoftwareSigner,
) -> Result<Move, RunError> {
    let file_authority = read_signed(inputs.authority)?;
    for _ in 0..ATTEMPTS {
        let snapshot = resolve(public, plan)?;
        let decision = decide_head(
            snapshot.as_ref().map(|item| item.release.record().build),
            plan.release.record().build,
        )
        .map_err(RunError::Input)?;
        if matches!(decision, HeadMove::Stale { .. }) {
            return Ok(Move::Stale);
        }
        let authority = match &snapshot {
            Some(item) => &item.authority,
            None => &file_authority,
        };
        let expiry = head_expiry(inputs.now, authority, plan.signer)?;
        let head = match &snapshot {
            None => Head::first(&plan.release, inputs.now, expiry),
            Some(item) => Head::following(&item.head, &plan.release, inputs.now, expiry)
                .map_err(|_| RunError::Record)?,
        };
        let signed = Signed::sign(&head, signer).map_err(|_| RunError::Sign)?;
        match post_record(ingest, signed.envelope(), &signed.id()) {
            Ok(()) => return Ok(Move::Advanced),
            Err(RunError::Status(409)) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(RunError::Status(409))
}

struct Snapshot {
    authority: Signed<Authority>,
    head: Signed<Head>,
    release: Signed<Release>,
}

fn resolve(origin: &Origin, plan: &Plan) -> Result<Option<Snapshot>, RunError> {
    let path = format!("/publications/v1/{}/{}/resolve", plan.namespace, plan.name);
    let response = origin.get(&path)?;
    if response.status == 404 {
        return Ok(None);
    }
    if response.status != 200 {
        return Err(RunError::Status(response.status));
    }
    let envelopes =
        mjolnir_blob_resolver::decode_resolve(&response.bytes).map_err(|_| RunError::Record)?;
    let authority = Signed::<Authority>::open(&envelopes[0]).map_err(|_| RunError::Record)?;
    let head = Signed::<Head>::open(&envelopes[1]).map_err(|_| RunError::Record)?;
    let release = Signed::<Release>::open(&envelopes[2]).map_err(|_| RunError::Record)?;
    Verifier::new(plan.namespace, Policy::default())
        .resolve(
            authority.clone(),
            head.clone(),
            release.clone(),
            &mjolnir_blob_publication::ResolveRequest {
                name: &plan.name,
                accepted_authority: None,
                accepted_head: None,
                minimum_head_seq: None,
            },
            plan.now,
        )
        .map_err(|_| RunError::Record)?;
    check_head_target(&head, &release).map_err(|_| RunError::Record)?;
    Ok(Some(Snapshot {
        authority,
        head,
        release,
    }))
}

fn fetch_release(origin: &Origin, plan: &Plan, id: &RecordId) -> Result<Signed<Release>, RunError> {
    let path = format!(
        "/publications/v1/{}/{}/releases/{id}",
        plan.namespace, plan.name
    );
    let response = origin.get(&path)?;
    if response.status != 200 {
        return Err(RunError::Status(response.status));
    }
    let release = Signed::<Release>::open(&response.bytes).map_err(|_| RunError::Record)?;
    if &release.id() != id {
        return Err(RunError::Mismatch);
    }
    Ok(release)
}

fn verify_public(plan: &Plan, origin: &Origin, inputs: &Inputs<'_>) -> Result<(), RunError> {
    let source = if inputs.loopback {
        HttpSource::loopback_fixture(origin.base(), inputs.timeout)
    } else {
        HttpSource::new(origin.base(), inputs.timeout)
    }
    .map_err(|_| RunError::Input("public origin was refused"))?
    .for_release(plan.release.id().as_bytes());
    let budget = WireBudget::new(inputs.wire_budget);
    for artifact in &plan.artifacts {
        let path = format!(
            "/publications/v1/{}/{}/releases/{}/{}",
            plan.namespace,
            plan.name,
            plan.release.id(),
            artifact.filename
        );
        origin.verify_artifact(&path, &artifact.digests)?;
        let pin = Pin {
            root: *artifact.digests.root.as_bytes(),
            len: artifact.digests.length,
        };
        for window in windows(pin.len) {
            let mut sink = Count(window.start);
            source
                .fetch(&pin, window, &budget, &mut sink)
                .map_err(|_| RunError::Mismatch)?;
            if sink.0 != window.end {
                return Err(RunError::Mismatch);
            }
        }
    }
    Ok(())
}

struct Count(u64);
impl GroupSink for Count {
    fn write_group(&mut self, offset: u64, bytes: &[u8]) -> Result<(), SinkReject> {
        if offset != self.0 {
            return Err(SinkReject);
        }
        self.0 = self.0.checked_add(bytes.len() as u64).ok_or(SinkReject)?;
        Ok(())
    }
}
fn windows(len: u64) -> impl Iterator<Item = Interval> {
    (0..len)
        .step_by(MAX_INTERVAL as usize)
        .map(move |start| Interval {
            start,
            end: start.saturating_add(MAX_INTERVAL).min(len),
        })
}

fn upload_one(
    plan: &Plan,
    inputs: &Inputs<'_>,
    ingest: &Origin,
    signer: &SoftwareSigner,
    audience: &Audience,
    artifact: &ArtifactBytes,
) -> Result<(), RunError> {
    let challenge = ingest.post_empty("/ingest/v1/challenges")?;
    if challenge.status != 200 {
        return Err(RunError::Status(challenge.status));
    }
    let signed = sign_intent(plan, inputs, signer, audience, artifact, &challenge.json()?)?;
    let mut file = &*artifact.file;
    file.rewind()
        .map_err(|_| RunError::Input("cannot rewind upload"))?;
    if file
        .metadata()
        .map_err(|_| RunError::Input("artifact changed"))?
        .len()
        != artifact.digests.length
    {
        return Err(RunError::Mismatch);
    }
    let response = match ingest.put_file(
        &object_path(&artifact.digests.root),
        &signed.to_text(),
        file,
        artifact.digests.length,
    ) {
        Ok(response) => response,
        Err(RunError::Transport) => {
            return recover(
                plan,
                inputs,
                ingest,
                signer,
                audience,
                artifact,
                &signed.id(),
            );
        }
        Err(error) => return Err(error),
    };
    if response.status != 201 {
        return Err(RunError::Status(response.status));
    }
    let body = response.json()?;
    let id = body
        .get("intent_id")
        .and_then(|value| value.as_str())
        .ok_or(RunError::Record)?;
    if id == signed.id().to_string() {
        Ok(())
    } else {
        Err(RunError::Mismatch)
    }
}

fn sign_intent(
    plan: &Plan,
    inputs: &Inputs<'_>,
    signer: &SoftwareSigner,
    audience: &Audience,
    artifact: &ArtifactBytes,
    challenge: &Value,
) -> Result<Signed<UploadIntent>, RunError> {
    let nonce = decode_nonce(
        challenge
            .get("nonce")
            .and_then(|v| v.as_str())
            .unwrap_or(""),
    )?;
    let expires = challenge
        .get("expires")
        .and_then(|v| v.as_u64())
        .ok_or(RunError::Record)?;
    let intent_exp = expires.min(plan.now.saturating_add(UPLOAD_LIFE));
    if intent_exp <= plan.now {
        return Err(RunError::Record);
    }
    let intent = UploadIntent {
        ns: plan.namespace,
        name: plan.name.clone(),
        aud: audience.clone(),
        nonce,
        root: artifact.digests.root,
        length: artifact.digests.length,
        expires: intent_exp,
    };
    let signed = Signed::sign(&intent, signer).map_err(|_| RunError::Sign)?;
    let authority = read_signed(inputs.authority)?;
    Verifier::new(plan.namespace, Policy::default())
        .authority(authority, plan.now)
        .map_err(|_| RunError::Record)?
        .authorize_upload(
            &signed,
            &UploadRequest {
                audience,
                root: artifact.digests.root,
                length: artifact.digests.length,
            },
            plan.now,
        )
        .map_err(|_| RunError::Record)?;
    Ok(signed)
}

fn recover(
    plan: &Plan,
    inputs: &Inputs<'_>,
    ingest: &Origin,
    signer: &SoftwareSigner,
    audience: &Audience,
    artifact: &ArtifactBytes,
    intent_id: &RecordId,
) -> Result<(), RunError> {
    let challenge = ingest.post_empty(&format!("/ingest/v1/challenges?receipt={intent_id}"))?;
    if challenge.status != 200 {
        return Err(RunError::Status(challenge.status));
    }
    let proof = sign_intent(plan, inputs, signer, audience, artifact, &challenge.json()?)?;
    let response = ingest.get_proof_header(
        &receipt_path(intent_id),
        "mjolnir-receipt-proof",
        &proof.to_text(),
    )?;
    if response.status != 200 {
        return Err(RunError::Status(response.status));
    }
    let body = response.json()?;
    let matches = body.get("namespace").and_then(|v| v.as_str())
        == Some(plan.namespace.to_string().as_str())
        && body.get("name").and_then(|v| v.as_str()) == Some(plan.name.as_str())
        && body.get("intent_id").and_then(|v| v.as_str()) == Some(intent_id.to_string().as_str())
        && body
            .get("expires")
            .and_then(|v| v.as_u64())
            .is_some_and(|t| t > plan.now)
        && body.get("root").and_then(|v| v.as_str())
            == Some(artifact.digests.root.to_string().as_str())
        && body.get("length").and_then(|v| v.as_u64()) == Some(artifact.digests.length)
        && body.get("sha256").and_then(|v| v.as_str())
            == Some(artifact.digests.sha256.to_string().as_str());
    if matches {
        Ok(())
    } else {
        Err(RunError::Mismatch)
    }
}

fn post_record(ingest: &Origin, envelope: &[u8], id: &RecordId) -> Result<(), RunError> {
    let response = ingest.post_bytes("/ingest/v1/records", "application/cbor", envelope)?;
    if response.status == 409 {
        return Err(RunError::Status(409));
    }
    if response.status != 200 && response.status != 201 {
        return Err(RunError::Status(response.status));
    }
    let body = response.json()?;
    let got = body
        .get("id")
        .and_then(|value| value.as_str())
        .ok_or(RunError::Record)?;
    if got == id.to_string() {
        Ok(())
    } else {
        Err(RunError::Mismatch)
    }
}

fn head_expiry(
    now: u64,
    authority: &Signed<Authority>,
    signer: PublicKey,
) -> Result<u64, RunError> {
    let delegate = authority
        .record()
        .delegates
        .iter()
        .find(|item| item.key == signer)
        .ok_or(RunError::Delegate)?;
    let mut expires = now.saturating_add(HEAD_LIFETIME);
    let cap = authority.record().expires.min(delegate.exp);
    if expires > cap {
        expires = cap;
    }
    if expires <= now || expires - now < ALERT_WINDOW {
        return Err(RunError::Input(
            "the delegate cannot sign a head that stays valid for 30 days",
        ));
    }
    Ok(expires)
}

fn read_authority(
    path: &Path,
    namespace: &NamespaceId,
    name: &PublicationName,
    signer: &PublicKey,
    now: u64,
) -> Result<Signed<Authority>, RunError> {
    let signed = read_signed(path)?;
    if &signed.record().ns != namespace || signed.signer().namespace() != *namespace {
        return Err(RunError::Input("authority is for a different namespace"));
    }
    let delegate = signed
        .record()
        .delegates
        .iter()
        .find(|item| &item.key == signer)
        .ok_or(RunError::Delegate)?;
    let allowed = delegate.ops.len() == 3
        && delegate.ops.contains(&Operation::Upload)
        && delegate.ops.contains(&Operation::Release)
        && delegate.ops.contains(&Operation::Head)
        && !delegate.ops.contains(&Operation::Withdraw)
        && delegate.names.len() == 1
        && delegate.names.contains(name)
        && delegate.nbf <= now
        && now < delegate.exp;
    if !allowed {
        return Err(RunError::Delegate);
    }
    Verifier::new(*namespace, Policy::default())
        .authority(signed.clone(), now)
        .map_err(|_| RunError::Record)?;
    Ok(signed)
}

fn read_signed(path: &Path) -> Result<Signed<Authority>, RunError> {
    let bytes = {
        let file = std::fs::File::open(path)
            .map_err(|_| RunError::Input("authority file could not be read"))?;
        let mut bytes = Vec::new();
        file.take(64 * 1024 + 257)
            .read_to_end(&mut bytes)
            .map_err(|_| RunError::Record)?;
        bytes
    };
    if bytes.len() > 64 * 1024 + 256 {
        return Err(RunError::Input("authority file is too large"));
    }
    Signed::open(&bytes).map_err(|_| RunError::Record)
}

fn require_budget(artifacts: &[ArtifactBytes], budget: u64) -> Result<(), RunError> {
    let mut need = 0u64;
    for artifact in artifacts {
        for window in windows(artifact.digests.length) {
            let bound = wire_upper_bound(artifact.digests.length, window.start, window.end)
                .map_err(|_| RunError::Input("invalid proof window"))?;
            need = need
                .checked_add(bound)
                .ok_or(RunError::Input("wire budget overflow"))?;
        }
    }
    if need > budget {
        Err(RunError::Input(
            "wire budget is too small to verify all three artifacts",
        ))
    } else {
        Ok(())
    }
}

fn decode_nonce(text: &str) -> Result<Nonce, RunError> {
    let bytes = bs58::decode(text)
        .into_vec()
        .map_err(|_| RunError::Record)?;
    let bytes: [u8; 32] = bytes.try_into().map_err(|_| RunError::Record)?;
    Ok(Nonce::from_bytes(bytes))
}

fn open_signer(path: &Path) -> Result<(SoftwareSigner, PublicKey), RunError> {
    let mut seed = load_seed(path).map_err(|_| RunError::Input("signing key file was refused"))?;
    let signer = SoftwareSigner::from_ed25519_seed(seed);
    seed.fill(0);
    let public = PublicKey::from_identikey(&signer.classical_public_key()).ok_or(RunError::Sign)?;
    Ok((signer, public))
}
