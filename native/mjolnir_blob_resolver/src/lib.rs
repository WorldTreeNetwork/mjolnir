//! Resolve one trusted publication name and pin the release used to resume.
//!
//! The caller supplies the namespace. This crate fetches the signed
//! three-envelope `resolve` response, checks it with
//! [`mjolnir_blob_publication::Verifier`], and stores the authority checkpoint,
//! the head checkpoint and the selected artifact before returning. Resume and
//! the final publication check fetch that release by id. They do not resolve
//! the name again, and they do not switch to a newer alias.
//!
//! Proof requests are not sent here. The parent sets `Mjolnir-Release-Id` from
//! [`PinnedArtifact::release_id`] on every proof request.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

mod error;
mod frame;
mod http;
mod store;

pub use error::Error;
pub use frame::{decode_resolve, MAX_RELEASE_BODY, MAX_RESOLVE_BODY};
pub use mjolnir_blob_publication::{self as publication, NamespaceId, Verifier};
pub use store::PinnedArtifact;

use std::path::Path;
use std::time::Duration;

use publication::{
    check_pinned_release, PublicationName, RecordId, Release, ResolveRequest, Role, Signed,
    Visibility,
};

use crate::http::Http;
use crate::store::{SavedCheckpoint, Store};

/// Header the parent adds to proof requests for a pinned download.
pub const RELEASE_ID_HEADER: &str = "Mjolnir-Release-Id";

/// What to resolve. `role` selects one artifact inside the signed release.
pub struct ResolveQuery<'a> {
    pub name: &'a PublicationName,
    pub role: &'a Role,
    /// Closes the first-contact window. See the publication verifier.
    pub minimum_head_seq: Option<u64>,
}

/// HTTPS client, verifier and local checkpoint directory.
pub struct Resolver {
    http: Http,
    verifier: Verifier,
    namespace: NamespaceId,
    store: Store,
}

impl Resolver {
    /// `origin` is `https://host` or `https://host:port`, with no user, path,
    /// query or fragment. `namespace` must be the namespace inside `verifier`.
    /// Certificates and hostnames are verified. Proxies, redirects and ambient
    /// credentials are disabled.
    pub fn https(
        origin: &str,
        timeout: Duration,
        verifier: Verifier,
        namespace: NamespaceId,
        directory: impl AsRef<Path>,
    ) -> Result<Self, Error> {
        Self::open(
            origin,
            timeout,
            verifier,
            namespace,
            directory.as_ref(),
            false,
        )
    }

    /// Cleartext HTTP limited to a literal loopback address, for fixtures.
    pub fn loopback_fixture(
        origin: &str,
        timeout: Duration,
        verifier: Verifier,
        namespace: NamespaceId,
        directory: impl AsRef<Path>,
    ) -> Result<Self, Error> {
        Self::open(
            origin,
            timeout,
            verifier,
            namespace,
            directory.as_ref(),
            true,
        )
    }

    fn open(
        origin: &str,
        timeout: Duration,
        verifier: Verifier,
        namespace: NamespaceId,
        directory: &Path,
        fixture: bool,
    ) -> Result<Self, Error> {
        if verifier.namespace() != namespace {
            return Err(Error::Origin);
        }
        Ok(Self {
            http: Http::open(origin, timeout, fixture)?,
            verifier,
            namespace,
            store: Store::open(directory)?,
        })
    }

    /// Resolve the name once and pin `query.role`.
    ///
    /// Checkpoints and the pin are durable before this returns. When a pin for
    /// another release is already stored, the checkpoints stay where they were
    /// and the error is [`Error::PinnedDiffers`].
    pub fn resolve(&self, query: &ResolveQuery<'_>, now: u64) -> Result<PinnedArtifact, Error> {
        let accepted_authority = self.store.authority(self.namespace)?;
        let accepted_head = self.store.head(self.namespace, query.name)?;
        let current_pin = self.store.pin(self.namespace, query.name)?;

        let body = self
            .http
            .get(&resolve_path(self.namespace, query.name), MAX_RESOLVE_BODY)?;
        let [authority_bytes, head_bytes, release_bytes] = frame::decode_resolve(&body)?;
        let authority = Signed::open(&authority_bytes)?;
        let head = Signed::open(&head_bytes)?;
        let release = Signed::open(&release_bytes)?;
        let resolved = match self.verifier.resolve(
            authority,
            head,
            release,
            &ResolveRequest {
                name: query.name,
                accepted_authority: accepted_authority.as_ref().map(SavedCheckpoint::checkpoint),
                accepted_head: accepted_head.as_ref().map(SavedCheckpoint::checkpoint),
                minimum_head_seq: query.minimum_head_seq,
            },
            now,
        ) {
            Err(error @ publication::VerifyError::Conflict) => {
                self.store.put_conflict(
                    self.namespace,
                    query.name,
                    accepted_authority
                        .as_ref()
                        .map(|saved| saved.envelope.as_slice())
                        .unwrap_or(&[]),
                    &authority_bytes,
                    accepted_head
                        .as_ref()
                        .map(|saved| saved.envelope.as_slice())
                        .unwrap_or(&[]),
                    &head_bytes,
                )?;
                return Err(error.into());
            }
            other => other?,
        };

        let pin = select_artifact(resolved.release(), self.namespace, query.name, query.role)?;
        if current_pin.as_ref().is_some_and(|current| current != &pin) {
            return Err(Error::PinnedDiffers);
        }
        self.store.put_authority(resolved.authority())?;
        self.store.put_head(resolved.head())?;
        self.store.put_pin(&pin)?;
        Ok(pin)
    }

    /// Continue the pinned release. The name is not resolved again.
    pub fn resume(&self, name: &PublicationName, now: u64) -> Result<PinnedArtifact, Error> {
        self.recheck(name, now)
    }

    /// Check the pinned release and artifact once more, immediately before the
    /// caller publishes the completed file.
    pub fn confirm(&self, name: &PublicationName, now: u64) -> Result<PinnedArtifact, Error> {
        self.recheck(name, now)
    }

    /// Remove the pin for `name`. Authority and head checkpoints remain, so a
    /// later resolve still refuses an older head.
    pub fn abandon(&self, name: &PublicationName) -> Result<(), Error> {
        self.store.abandon(self.namespace, name)
    }

    fn recheck(&self, name: &PublicationName, now: u64) -> Result<PinnedArtifact, Error> {
        let Some(pin) = self.store.pin(self.namespace, name)? else {
            return Err(Error::NoPin);
        };
        // The signed head anchors this release even after the alias moves.
        // Its original lifetime governed resolution, not immutable resumption.
        let _ = now;
        self.store
            .authority(self.namespace)?
            .ok_or(Error::Corrupt)?;
        let saved = self
            .store
            .head(self.namespace, name)?
            .ok_or(Error::Corrupt)?;
        let head = Signed::<publication::Head>::open(&saved.envelope)?;
        if head.record().release != pin.release_id {
            return Err(Error::Corrupt);
        }
        let body = self.http.get(
            &release_path(self.namespace, name, pin.release_id),
            MAX_RELEASE_BODY,
        )?;
        let release = Signed::<Release>::open(&body)?;
        check_pinned_release(&release, self.namespace, name, pin.release_id)?;
        if select_artifact(&release, self.namespace, name, &pin.role)? != pin {
            return Err(Error::ArtifactMissing);
        }
        Ok(pin)
    }
}

fn select_artifact(
    release: &Signed<Release>,
    namespace: NamespaceId,
    name: &PublicationName,
    role: &Role,
) -> Result<PinnedArtifact, Error> {
    let record = release.record();
    if record.visibility != Visibility::Public {
        return Err(Error::ArtifactMissing);
    }
    let artifact = record
        .artifacts
        .iter()
        .find(|artifact| artifact.role == *role && artifact.encryption.is_none())
        .ok_or(Error::ArtifactMissing)?;
    Ok(PinnedArtifact {
        namespace,
        name: name.clone(),
        release_id: release.id(),
        role: artifact.role.clone(),
        filename: artifact.filename.clone(),
        media: artifact.media.clone(),
        root: artifact.root,
        length: artifact.length,
        sha256: artifact.sha256,
    })
}

fn resolve_path(namespace: NamespaceId, name: &PublicationName) -> String {
    format!("/publications/v1/{namespace}/{name}/resolve")
}

fn release_path(namespace: NamespaceId, name: &PublicationName, id: RecordId) -> String {
    format!("/publications/v1/{namespace}/{name}/releases/{id}")
}
