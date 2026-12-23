//! Authority, time, sequence and resolution checks.
//!
//! Time rule: a window is half-open, `[from, until)`. Clock skew only widens the
//! "not from the future" side. Nothing is accepted after it expires.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use crate::envelope::Signed;
use crate::error::VerifyError;
use crate::record::{
    same_name, same_ns, Authority, Head, Operation, Release, Sequenced, UploadIntent, Visibility,
    Withdrawal,
};
use crate::value::{Audience, BlobRoot, NamespaceId, PublicKey, PublicationName, RecordId};

const DAY: u64 = 86_400;

/// Time limits in seconds. `Default` holds the draft values from design D13.
///
/// The service and its clients need compatible values: a client with a shorter
/// `max_head_lifetime` refuses heads the service accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// How far in the future `issued`, `created` and `nbf` may lie.
    pub clock_skew: u64,
    /// Longest `expires - issued` of an authority.
    pub max_authority_lifetime: u64,
    /// Longest `expires - issued` of a head.
    pub max_head_lifetime: u64,
    /// Longest `retain_until - created` of a release.
    pub max_retention: u64,
    /// Longest remaining life of an upload intent, before skew.
    pub max_upload_lifetime: u64,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            clock_skew: 5 * 60,
            max_authority_lifetime: 400 * DAY,
            max_head_lifetime: 90 * DAY,
            max_retention: 400 * DAY,
            max_upload_lifetime: 5 * 60,
        }
    }
}

impl Policy {
    fn not_future(&self, at: u64, now: u64) -> Result<(), VerifyError> {
        ensure(
            at <= now.saturating_add(self.clock_skew),
            VerifyError::IssuedInFuture,
        )
    }
}

fn ensure(ok: bool, error: VerifyError) -> Result<(), VerifyError> {
    if ok {
        Ok(())
    } else {
        Err(error)
    }
}

/// Trust anchor: one namespace, obtained out of band, and the time limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verifier {
    namespace: NamespaceId,
    policy: Policy,
}

impl Verifier {
    pub const fn new(namespace: NamespaceId, policy: Policy) -> Self {
        Self { namespace, policy }
    }

    /// The caller-provided trust anchor.
    pub const fn namespace(&self) -> NamespaceId {
        self.namespace
    }

    /// Accept `authority` as this namespace's authority at `now`.
    ///
    /// This does not know whether a newer one exists. Use [`check_advance`] in
    /// the service and [`check_remembered`] in a client. To replay history, pass
    /// the original acceptance time as `now`.
    pub fn authority(
        &self,
        authority: Signed<Authority>,
        now: u64,
    ) -> Result<CurrentAuthority, VerifyError> {
        let record = authority.record();
        same_ns(self.namespace, record.ns)?;
        self.policy.not_future(record.issued, now)?;
        ensure(now < record.expires, VerifyError::AuthorityExpired)?;
        ensure(
            record.expires - record.issued <= self.policy.max_authority_lifetime,
            VerifyError::LifetimeTooLong,
        )?;
        Ok(CurrentAuthority {
            authority,
            policy: self.policy,
        })
    }

    /// Client check of one `resolve` answer, in the order of design D17.
    ///
    /// Save [`Resolved::authority_checkpoint`] and [`Resolved::head_checkpoint`]
    /// durably before requesting any artifact.
    pub fn resolve(
        &self,
        authority: Signed<Authority>,
        head: Signed<Head>,
        release: Signed<Release>,
        request: &ResolveRequest<'_>,
        now: u64,
    ) -> Result<Resolved, VerifyError> {
        let current = self.authority(authority, now)?;
        same_name(request.name, &head.record().name)?;
        current.authorize_head(&head, now)?;
        check_head_target(&head, &release)?;
        ensure(
            release.record().visibility == Visibility::Public,
            VerifyError::NotPublic,
        )?;

        check_remembered(request.accepted_authority, current.authority())?;
        check_remembered(request.accepted_head, &head)?;
        if let Some(minimum) = request.minimum_head_seq {
            let received = head.record().seq;
            ensure(
                received >= minimum,
                VerifyError::BelowMinimum { minimum, received },
            )?;
        }
        Ok(Resolved {
            authority: current.authority,
            head,
            release,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignerRole {
    Owner,
    Delegate,
}

/// Why a signer may act, and until when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permit {
    pub signer: SignerRole,
    /// The earlier of the authority's and the delegate entry's expiry.
    pub valid_until: u64,
}

/// An authority checked against its namespace. Every call checks time again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentAuthority {
    authority: Signed<Authority>,
    policy: Policy,
}

impl CurrentAuthority {
    pub fn authority(&self) -> &Signed<Authority> {
        &self.authority
    }

    /// May `key` perform `op` for `name` now? The `authorize_*` methods use
    /// this. Call it directly for a proof that is not one of the records, such as
    /// receipt recovery, after proving possession of `key`.
    pub fn permit(
        &self,
        key: &PublicKey,
        name: &PublicationName,
        op: Operation,
        now: u64,
    ) -> Result<Permit, VerifyError> {
        let authority = self.authority.record();
        ensure(now < authority.expires, VerifyError::AuthorityExpired)?;
        if *key == self.authority.signer() {
            return Ok(Permit {
                signer: SignerRole::Owner,
                valid_until: authority.expires,
            });
        }
        let delegate = authority
            .delegates
            .iter()
            .find(|d| d.key == *key)
            .ok_or(VerifyError::NotDelegated)?;
        ensure(
            delegate.ops.contains(&op),
            VerifyError::OperationNotGranted(op),
        )?;
        ensure(delegate.names.contains(name), VerifyError::NameNotGranted)?;
        ensure(
            delegate.nbf <= now.saturating_add(self.policy.clock_skew),
            VerifyError::DelegateNotYetValid,
        )?;
        ensure(now < delegate.exp, VerifyError::DelegateExpired)?;
        Ok(Permit {
            signer: SignerRole::Delegate,
            valid_until: authority.expires.min(delegate.exp),
        })
    }

    fn permit_signer<R>(
        &self,
        signed: &Signed<R>,
        ns: NamespaceId,
        name: &PublicationName,
        op: Operation,
        now: u64,
    ) -> Result<Permit, VerifyError> {
        same_ns(self.authority.record().ns, ns)?;
        self.permit(&signed.signer(), name, op, now)
    }

    /// May this release be committed now?
    ///
    /// Commit-time only. A committed release outlives its signer's delegation;
    /// check one named by a head with [`check_head_target`]. The caller still
    /// has to check receipts, quota and `allow_restricted`.
    pub fn authorize_release(
        &self,
        release: &Signed<Release>,
        now: u64,
    ) -> Result<Permit, VerifyError> {
        let record = release.record();
        let permit =
            self.permit_signer(release, record.ns, &record.name, Operation::Release, now)?;
        self.policy.not_future(record.created, now)?;
        ensure(
            record.retain_until - record.created <= self.policy.max_retention,
            VerifyError::RetentionTooLong,
        )?;
        Ok(permit)
    }

    /// Is this head acceptable now? Use it to commit and again each time the head
    /// is served, so a removed or expired delegate stops being current.
    pub fn authorize_head(&self, head: &Signed<Head>, now: u64) -> Result<Permit, VerifyError> {
        let record = head.record();
        let permit = self.permit_signer(head, record.ns, &record.name, Operation::Head, now)?;
        self.policy.not_future(record.issued, now)?;
        ensure(now < record.expires, VerifyError::Expired)?;
        ensure(
            record.expires - record.issued <= self.policy.max_head_lifetime,
            VerifyError::LifetimeTooLong,
        )?;
        ensure(
            record.expires <= self.authority.record().expires,
            VerifyError::OutlivesAuthority,
        )?;
        ensure(
            record.expires <= permit.valid_until,
            VerifyError::OutlivesDelegate,
        )?;
        Ok(permit)
    }

    /// May this withdrawal be committed now? Also call
    /// [`check_withdrawal_target`] with the release it names.
    pub fn authorize_withdrawal(
        &self,
        withdrawal: &Signed<Withdrawal>,
        now: u64,
    ) -> Result<Permit, VerifyError> {
        let record = withdrawal.record();
        let permit = self.permit_signer(
            withdrawal,
            record.ns,
            &record.name,
            Operation::Withdraw,
            now,
        )?;
        self.policy.not_future(record.issued, now)?;
        Ok(permit)
    }

    /// May this upload start now?
    ///
    /// The caller must then spend [`UploadIntent::nonce`] exactly once, before
    /// reading the body. This crate cannot detect a replay.
    pub fn authorize_upload(
        &self,
        intent: &Signed<UploadIntent>,
        request: &UploadRequest<'_>,
        now: u64,
    ) -> Result<Permit, VerifyError> {
        let record = intent.record();
        ensure(
            record.aud == *request.audience,
            VerifyError::AudienceMismatch,
        )?;
        let permit = self.permit_signer(intent, record.ns, &record.name, Operation::Upload, now)?;
        ensure(now < record.expires, VerifyError::Expired)?;
        // An intent has no `issued`, so the signer's fast clock is allowed for here.
        let longest = self
            .policy
            .max_upload_lifetime
            .saturating_add(self.policy.clock_skew);
        ensure(
            record.expires - now <= longest,
            VerifyError::LifetimeTooLong,
        )?;
        ensure(record.root == request.root, VerifyError::RootMismatch)?;
        ensure(record.length == request.length, VerifyError::LengthMismatch)?;
        Ok(permit)
    }
}

/// What the ingest service knows about an upload before reading the body.
#[derive(Debug, Clone, Copy)]
pub struct UploadRequest<'a> {
    /// This service's configured audience.
    pub audience: &'a Audience,
    /// Root in the request path.
    pub root: BlobRoot,
    /// Declared body length.
    pub length: u64,
}

/// The head names exactly this release, in the same namespace and name.
///
/// The release's own signer may have been removed since: the head vouches for
/// it by ID.
pub fn check_head_target(
    head: &Signed<Head>,
    release: &Signed<Release>,
) -> Result<(), VerifyError> {
    let head = head.record();
    check_pinned_release(release, head.ns, &head.name, head.release)
}

/// `release` is the one a client pinned. Use it before each start, resume and
/// final publication, after fetching the release by ID.
pub fn check_pinned_release(
    release: &Signed<Release>,
    ns: NamespaceId,
    name: &PublicationName,
    id: RecordId,
) -> Result<(), VerifyError> {
    same_ns(ns, release.record().ns)?;
    same_name(name, &release.record().name)?;
    ensure(release.id() == id, VerifyError::ReleaseMismatch)
}

/// The withdrawal names exactly this release, in the same namespace and name.
pub fn check_withdrawal_target(
    withdrawal: &Signed<Withdrawal>,
    release: &Signed<Release>,
) -> Result<(), VerifyError> {
    let withdrawal = withdrawal.record();
    check_pinned_release(release, withdrawal.ns, &withdrawal.name, withdrawal.release)
}

/// Result of a service-side sequence check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Advance {
    /// Commit this record.
    New,
    /// These exact bytes are already current. Succeed without a change.
    Unchanged,
}

/// Service rule: the candidate is the current record byte for byte, or exactly
/// the next one, naming the current one as its predecessor.
///
/// Run it inside the transaction that advances the sequence.
pub fn check_advance<R: Sequenced>(
    current: Option<&Signed<R>>,
    candidate: &Signed<R>,
) -> Result<Advance, VerifyError> {
    let Some(current) = current else {
        // Validation already ties sequence 1 to an absent predecessor.
        return if candidate.record().seq() == 1 {
            Ok(Advance::New)
        } else {
            Err(VerifyError::NotFirst)
        };
    };
    current.record().same_chain(candidate.record())?;
    if candidate.id() == current.id() {
        return if candidate.envelope() == current.envelope() {
            Ok(Advance::Unchanged)
        } else {
            Err(VerifyError::ReplacementSignature)
        };
    }
    let current_seq = current.record().seq();
    if current_seq.checked_add(1) != Some(candidate.record().seq()) {
        return Err(VerifyError::SequenceConflict {
            current_seq,
            current_id: current.id(),
        });
    }
    ensure(
        candidate.record().prev() == Some(current.id()),
        VerifyError::WrongPredecessor,
    )?;
    Ok(Advance::New)
}

/// The highest sequence a client accepted, and the record that had it.
///
/// Key saved authority checkpoints by namespace, and saved head checkpoints by
/// namespace and name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checkpoint {
    pub seq: u64,
    pub id: RecordId,
}

impl Checkpoint {
    pub fn of<R: Sequenced>(signed: &Signed<R>) -> Self {
        Self {
            seq: signed.record().seq(),
            id: signed.id(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    /// Nothing was saved. An older record that has not expired looks the same.
    FirstContact,
    Same,
    Newer,
}

/// Client rule: never go back, and never accept two records at one sequence.
/// Gaps are allowed. The direct successor must link to the accepted record.
///
/// On [`VerifyError::Conflict`], keep both envelopes as evidence.
pub fn check_remembered<R: Sequenced>(
    accepted: Option<Checkpoint>,
    received: &Signed<R>,
) -> Result<Freshness, VerifyError> {
    let Some(accepted) = accepted else {
        return Ok(Freshness::FirstContact);
    };
    let seq = received.record().seq();
    if seq < accepted.seq {
        return Err(VerifyError::Rollback {
            accepted: accepted.seq,
            received: seq,
        });
    }
    if seq == accepted.seq {
        ensure(received.id() == accepted.id, VerifyError::Conflict)?;
        return Ok(Freshness::Same);
    }
    if seq - accepted.seq == 1 {
        ensure(
            received.record().prev() == Some(accepted.id),
            VerifyError::Conflict,
        )?;
    }
    Ok(Freshness::Newer)
}

/// What a client asks for and what it remembers.
#[derive(Debug, Clone, Copy)]
pub struct ResolveRequest<'a> {
    pub name: &'a PublicationName,
    pub accepted_authority: Option<Checkpoint>,
    pub accepted_head: Option<Checkpoint>,
    /// Closes the first-contact window when the caller knows a recent sequence.
    pub minimum_head_seq: Option<u64>,
}

/// A verified chain from the namespace to one release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    authority: Signed<Authority>,
    head: Signed<Head>,
    release: Signed<Release>,
}

impl Resolved {
    pub fn authority(&self) -> &Signed<Authority> {
        &self.authority
    }

    pub fn head(&self) -> &Signed<Head> {
        &self.head
    }

    /// Pin this release's ID, and one artifact's root and length, for the whole
    /// download.
    pub fn release(&self) -> &Signed<Release> {
        &self.release
    }

    pub fn authority_checkpoint(&self) -> Checkpoint {
        Checkpoint::of(&self.authority)
    }

    pub fn head_checkpoint(&self) -> Checkpoint {
        Checkpoint::of(&self.head)
    }
}
