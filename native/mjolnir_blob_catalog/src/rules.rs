// SPDX-License-Identifier: AGPL-3.0-or-later

//! May this record follow the current state? The same function decides a new
//! commit and replays an old one.

use std::collections::BTreeMap;

use mjolnir_blob_publication::{
    check_advance, check_head_target, check_withdrawal_target, Advance, AnySigned, Artifact,
    CurrentAuthority, Policy, PublicationName, RecordId, Release, Signed, Verifier, VerifyError,
    Visibility,
};
use rusqlite::Connection;

use crate::catalog::Limits;
use crate::db;
use crate::error::{Error, Refusal};

/// Objects held in memory by admitted uploads: root to length.
pub(crate) type Uploads = BTreeMap<[u8; 32], u64>;

pub(crate) enum Mode<'a> {
    /// A new commit: also needs evidence and quota.
    Live {
        limits: &'a Limits,
        uploads: &'a Uploads,
    },
    /// The marker already decided. Evidence was local and quota may have
    /// changed, so only signatures, rights, times and sequence are checked.
    Replay,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Check {
    /// These exact bytes are already committed.
    Unchanged,
    /// Acceptable under this authority.
    New { authority: RecordId },
}

pub(crate) fn current_authority(
    conn: &Connection,
    verifier: &Verifier,
    at: u64,
) -> Result<CurrentAuthority, Error> {
    let signed = db::authority(conn)?.ok_or(Refusal::NoAuthority)?;
    Ok(verifier.authority(signed, at)?)
}

/// Every limit in `history` is at least as wide as in `policy`.
pub(crate) fn covers(history: &Policy, policy: &Policy) -> bool {
    history.clock_skew >= policy.clock_skew
        && history.max_authority_lifetime >= policy.max_authority_lifetime
        && history.max_head_lifetime >= policy.max_head_lifetime
        && history.max_retention >= policy.max_retention
}

pub(crate) fn check(
    conn: &Connection,
    verifier: &Verifier,
    mode: &Mode<'_>,
    record: &AnySigned,
    at: u64,
) -> Result<Check, Error> {
    let authority = match record {
        AnySigned::Authority(next) => {
            let current = db::authority(conn)?;
            let advance = check_advance(current.as_ref(), next);
            if advance == Ok(Advance::Unchanged) {
                return Ok(Check::Unchanged);
            }
            verifier.authority(next.clone(), at)?;
            advance?;
            current.map_or(next.id(), |current| current.id())
        }
        AnySigned::Release(release) => {
            if already_committed(conn, release.id(), release.envelope())? {
                return Ok(Check::Unchanged);
            }
            let current = current_authority(conn, verifier, at)?;
            current.authorize_release(release, at)?;
            check_release(conn, mode, release, at)?;
            current.authority().id()
        }
        AnySigned::Head(head) => {
            let name = &head.record().name;
            let advance = check_advance(db::head(conn, name)?.as_ref(), head);
            if advance == Ok(Advance::Unchanged) {
                return Ok(Check::Unchanged);
            }
            let current = current_authority(conn, verifier, at)?;
            current.authorize_head(head, at)?;
            advance?;
            let target =
                db::release(conn, name, head.record().release)?.ok_or(Refusal::UnknownRelease)?;
            check_head_target(head, &target.signed)?;
            if target.withdrawn {
                return Err(Refusal::Withdrawn.into());
            }
            if at >= target.ends {
                return Err(Refusal::NotLive.into());
            }
            current.authority().id()
        }
        AnySigned::Withdrawal(withdrawal) => {
            if already_committed(conn, withdrawal.id(), withdrawal.envelope())? {
                return Ok(Check::Unchanged);
            }
            let current = current_authority(conn, verifier, at)?;
            current.authorize_withdrawal(withdrawal, at)?;
            let record = withdrawal.record();
            let target =
                db::release(conn, &record.name, record.release)?.ok_or(Refusal::UnknownRelease)?;
            check_withdrawal_target(withdrawal, &target.signed)?;
            if target.withdrawn {
                return Err(Refusal::Withdrawn.into());
            }
            current.authority().id()
        }
        AnySigned::Upload(_) => return Err(Refusal::NotARecord.into()),
    };
    Ok(Check::New { authority })
}

/// A record ID does not cover the signature, so one ID can arrive in two
/// envelopes. Only the first is ever accepted.
fn already_committed(conn: &Connection, id: RecordId, envelope: &[u8]) -> Result<bool, Error> {
    match db::envelope(conn, id)? {
        None => Ok(false),
        Some(committed) if committed == envelope => Ok(true),
        Some(_) => Err(VerifyError::ReplacementSignature.into()),
    }
}

fn check_release(
    conn: &Connection,
    mode: &Mode<'_>,
    release: &Signed<Release>,
    at: u64,
) -> Result<(), Error> {
    let record = release.record();
    if record.visibility != Visibility::Public {
        return Err(Refusal::Restricted.into());
    }
    if at >= record.retain_until {
        return Err(Refusal::RetentionElapsed.into());
    }
    let Mode::Live { limits, uploads } = mode else {
        return Ok(());
    };
    for artifact in &record.artifacts {
        check_evidence(conn, &record.name, artifact, at)?;
    }
    let name = record.name.as_str();
    let names = db::names(conn)?;
    if names.iter().all(|known| known != name) && names.len() >= limits.names {
        return Err(Refusal::NameQuota.into());
    }
    if db::live_releases(conn, name, at)? >= limits.live_releases_per_name {
        return Err(Refusal::ReleaseQuota.into());
    }
    let objects = record
        .artifacts
        .iter()
        .map(|a| (*a.root.as_bytes(), a.length));
    check_bytes(conn, limits, uploads, objects, at)
}

fn check_evidence(
    conn: &Connection,
    name: &PublicationName,
    artifact: &Artifact,
    at: u64,
) -> Result<(), Error> {
    let found = db::evidence(conn, name, artifact.root, at)?;
    if found.is_empty() {
        Err(Refusal::NoReceipt.into())
    } else if found.contains(&(artifact.length, artifact.sha256)) {
        Ok(())
    } else {
        Err(Refusal::EvidenceMismatch.into())
    }
}

/// Would holding `objects` as well stay within the byte quota?
pub(crate) fn check_bytes(
    conn: &Connection,
    limits: &Limits,
    uploads: &Uploads,
    objects: impl IntoIterator<Item = ([u8; 32], u64)>,
    at: u64,
) -> Result<(), Error> {
    let mut held = db::held_objects(conn, at)?;
    held.extend(uploads);
    held.extend(objects);
    let total = held
        .values()
        .try_fold(0u64, |sum, length| sum.checked_add(*length));
    if total.is_some_and(|total| total <= limits.namespace_bytes) {
        Ok(())
    } else {
        Err(Refusal::ByteQuota.into())
    }
}
