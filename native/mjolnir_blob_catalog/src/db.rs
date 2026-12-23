// SPDX-License-Identifier: AGPL-3.0-or-later

//! SQLite schema and queries. No policy: `rules` decides, `catalog` orders.

use std::collections::BTreeMap;
use std::path::Path;

use mjolnir_blob_publication::{
    AnySigned, Authority, BlobRoot, Head, NamespaceId, PublicationName, Record, RecordId, Release,
    Sha256Digest, Signed,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

use crate::error::Error;
use crate::marker::{digest, Marker};

pub(crate) const SCHEMA_VERSION: i32 = 1;
const MIGRATION: &str = include_str!("../migrations/0001_catalog.sql");
/// Marks the file as ours: "mjpc".
const APPLICATION_ID: i32 = 0x6d6a_7063;

/// A name keeps this many earlier targets, for this long after supersession.
pub(crate) const KEPT_TARGETS: usize = 3;
pub(crate) const KEPT_SECONDS: u64 = 30 * 86_400;
/// Expired receipts stay this long, so reclaim can see when they ended.
const RECEIPT_HISTORY: u64 = 30 * 86_400;

pub(crate) fn open(
    path: &Path,
    ns: NamespaceId,
    new_hold: impl FnOnce() -> u64,
) -> Result<Connection, Error> {
    let mut conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::ZERO)?;
    // EXCLUSIVE before WAL: the first write takes the file for this process,
    // and no shared-memory file is needed.
    conn.pragma_update(None, "locking_mode", "EXCLUSIVE")?;
    let mode: String =
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
    if mode != "wal" {
        return Err(Error::Corrupt("WAL is not available"));
    }
    conn.pragma_update(None, "synchronous", "FULL")?;
    // macOS needs these for a flush that reaches the disk. No effect elsewhere.
    conn.pragma_update(None, "fullfsync", true)?;
    conn.pragma_update(None, "checkpoint_fullfsync", true)?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update(None, "trusted_schema", false)?;

    let tx = immediate(&mut conn)?;
    let version: i32 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    match version {
        0 => {
            tx.execute_batch(MIGRATION)?;
            tx.pragma_update(None, "application_id", APPLICATION_ID)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            tx.execute(
                "INSERT INTO catalog VALUES (1, ?1, 0, NULL, 0, ?2)",
                params![ns.as_bytes(), new_hold()],
            )?;
        }
        SCHEMA_VERSION => {
            let stored: [u8; 32] = tx.query_row("SELECT ns FROM catalog", [], |row| row.get(0))?;
            if stored != *ns.as_bytes() {
                return Err(Error::WrongNamespace);
            }
        }
        other => return Err(Error::UnsupportedSchema(other)),
    }
    tx.commit()?;
    Ok(conn)
}

pub(crate) fn immediate(conn: &mut Connection) -> Result<Transaction<'_>, Error> {
    Ok(conn.transaction_with_behavior(TransactionBehavior::Immediate)?)
}

// --- journal position ----------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tip {
    pub index: u64,
    pub digest: Option<BlobRoot>,
}

pub(crate) fn tip(conn: &Connection) -> Result<Tip, Error> {
    Ok(
        conn.query_row("SELECT tip_index, tip_digest FROM catalog", [], |row| {
            Ok(Tip {
                index: row.get(0)?,
                digest: row.get::<_, Option<[u8; 32]>>(1)?.map(BlobRoot::from_bytes),
            })
        })?,
    )
}

pub(crate) fn clock_floor(conn: &Connection) -> Result<u64, Error> {
    Ok(conn.query_row("SELECT clock_floor FROM catalog", [], |row| row.get(0))?)
}

pub(crate) fn raise_clock_floor(conn: &Connection, to: u64) -> Result<(), Error> {
    conn.execute(
        "UPDATE catalog SET clock_floor = max(clock_floor, ?1)",
        [to],
    )?;
    Ok(())
}

pub(crate) fn recovery_hold(conn: &Connection) -> Result<u64, Error> {
    Ok(conn.query_row("SELECT recovery_hold FROM catalog", [], |row| row.get(0))?)
}

pub(crate) fn raise_recovery_hold(conn: &Connection, to: u64) -> Result<(), Error> {
    conn.execute(
        "UPDATE catalog SET recovery_hold = max(recovery_hold, ?1)",
        [to],
    )?;
    Ok(())
}

pub(crate) fn last_accepted(conn: &Connection) -> Result<u64, Error> {
    Ok(conn.query_row(
        "SELECT coalesce(max(accepted_at), 0) FROM records",
        [],
        |row| row.get(0),
    )?)
}

// --- records -------------------------------------------------------------------

fn opened<R: Record>(envelope: Option<Vec<u8>>) -> Result<Option<Signed<R>>, Error> {
    envelope
        .map(|bytes| Signed::open(&bytes).map_err(|_| Error::Corrupt("stored envelope")))
        .transpose()
}

/// The committed envelope of a record ID, whatever its kind.
pub(crate) fn envelope(conn: &Connection, id: RecordId) -> Result<Option<Vec<u8>>, Error> {
    Ok(conn
        .query_row(
            "SELECT envelope FROM records WHERE record_id = ?1",
            [id.as_bytes()],
            |row| row.get(0),
        )
        .optional()?)
}

pub(crate) fn authority(conn: &Connection) -> Result<Option<Signed<Authority>>, Error> {
    opened(
        conn.query_row(
            "SELECT r.envelope FROM authorities a JOIN records r USING (record_id)
             ORDER BY a.seq DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?,
    )
}

pub(crate) fn head(
    conn: &Connection,
    name: &PublicationName,
) -> Result<Option<Signed<Head>>, Error> {
    opened(
        conn.query_row(
            "SELECT r.envelope FROM heads h JOIN records r USING (record_id)
             WHERE h.name = ?1 ORDER BY h.seq DESC LIMIT 1",
            [name.as_str()],
            |row| row.get(0),
        )
        .optional()?,
    )
}

// --- releases and pins -----------------------------------------------------------

pub(crate) struct ReleaseState {
    pub signed: Signed<Release>,
    pub withdrawn: bool,
    /// The release is live strictly before this time, if nothing else commits.
    pub ends: u64,
}

pub(crate) fn release(
    conn: &Connection,
    name: &PublicationName,
    id: RecordId,
) -> Result<Option<ReleaseState>, Error> {
    let row = conn
        .query_row(
            "SELECT r.envelope, l.retain_until, l.ended_at,
                    EXISTS (SELECT 1 FROM withdrawals w WHERE w.release_id = l.record_id)
             FROM releases l JOIN records r USING (record_id)
             WHERE l.record_id = ?1 AND l.name = ?2",
            params![id.as_bytes(), name.as_str()],
            |row| {
                Ok((
                    row.get::<_, Vec<u8>>(0)?,
                    row.get::<_, u64>(1)?,
                    row.get::<_, Option<u64>>(2)?,
                    row.get::<_, bool>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((envelope, retain_until, ended_at, withdrawn)) = row else {
        return Ok(None);
    };
    let ends = match ended_at {
        Some(at) => at,
        None => pinned_until(&windows(conn, name.as_str())?, id, retain_until),
    };
    Ok(Some(ReleaseState {
        signed: opened(Some(envelope))?.ok_or(Error::Corrupt("stored envelope"))?,
        withdrawn,
        ends,
    }))
}

/// Ends of the pins that heads provide: the current target until its head
/// expires, and the last distinct earlier targets for a while after each was
/// superseded.
///
/// A withdrawn target still uses its place, so a withdrawal never brings an
/// older release back.
fn windows(conn: &Connection, name: &str) -> Result<Vec<([u8; 32], u64)>, Error> {
    let mut targets = conn.prepare_cached(
        "SELECT release_id, max(seq) AS last FROM heads WHERE name = ?1
         GROUP BY release_id ORDER BY last DESC LIMIT ?2",
    )?;
    let targets = targets
        .query_map(params![name, KEPT_TARGETS + 1], |row| {
            Ok((row.get::<_, [u8; 32]>(0)?, row.get::<_, u64>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    targets
        .into_iter()
        .enumerate()
        .map(|(place, (id, seq))| {
            let end = if place == 0 {
                conn.query_row(
                    "SELECT expires FROM heads WHERE name = ?1 AND seq = ?2",
                    params![name, seq],
                    |row| row.get::<_, u64>(0),
                )?
            } else {
                // The next head named something else, or `last` would be higher.
                conn.query_row(
                    "SELECT accepted_at FROM heads WHERE name = ?1 AND seq = ?2",
                    params![name, seq + 1],
                    |row| row.get::<_, u64>(0),
                )?
                .saturating_add(KEPT_SECONDS)
            };
            Ok((id, end))
        })
        .collect()
}

fn pinned_until(windows: &[([u8; 32], u64)], id: RecordId, retain_until: u64) -> u64 {
    windows
        .iter()
        .find(|(target, _)| target == id.as_bytes())
        .map_or(retain_until, |(_, end)| retain_until.max(*end))
}

/// Releases that have not ended durably, with the end of their pins.
fn open_releases(conn: &Connection, name: &str) -> Result<Vec<(RecordId, u64)>, Error> {
    let windows = windows(conn, name)?;
    let mut rows = conn.prepare_cached(
        "SELECT record_id, retain_until FROM releases WHERE name = ?1 AND ended_at IS NULL",
    )?;
    let rows = rows.query_map([name], |row| {
        let id = RecordId::from_bytes(row.get(0)?);
        Ok((id, pinned_until(&windows, id, row.get(1)?)))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub(crate) fn live_releases(conn: &Connection, name: &str, at: u64) -> Result<usize, Error> {
    let releases = open_releases(conn, name)?;
    Ok(releases.iter().filter(|(_, ends)| at < *ends).count())
}

pub(crate) fn names(conn: &Connection) -> Result<Vec<String>, Error> {
    let mut rows = conn.prepare_cached("SELECT DISTINCT name FROM releases")?;
    let rows = rows.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Record the end of every release of `name` whose pins are over at `at`.
///
/// `mark` picks the time to store. Doing this around each head keeps a dead
/// release dead: without it, superseding an expired head would pin its target
/// again.
fn end_releases(
    conn: &Connection,
    name: &str,
    at: u64,
    mark: impl Fn(u64) -> u64,
) -> Result<(), Error> {
    for (id, ends) in open_releases(conn, name)? {
        if ends <= at {
            conn.execute(
                "UPDATE releases SET ended_at = ?2 WHERE record_id = ?1",
                params![id.as_bytes(), mark(ends)],
            )?;
        }
    }
    Ok(())
}

// --- evidence and references -----------------------------------------------------

pub(crate) type Digest = (u64, Sha256Digest);

fn digest_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Digest> {
    Ok((row.get(0)?, Sha256Digest::from_bytes(row.get(1)?)))
}

/// Length and SHA-256 of every live proof under `name` that `root` was uploaded.
pub(crate) fn evidence(
    conn: &Connection,
    name: &PublicationName,
    root: BlobRoot,
    at: u64,
) -> Result<Vec<Digest>, Error> {
    let mut found = conn
        .prepare_cached(
            "SELECT length, sha256 FROM receipts
             WHERE root = ?1 AND name = ?2 AND expires_at > ?3",
        )?
        .query_map(params![root.as_bytes(), name.as_str(), at], digest_row)?
        .collect::<Result<Vec<_>, _>>()?;
    for (id, ends) in open_releases(conn, name.as_str())? {
        if at < ends {
            found.extend(
                conn.prepare_cached(
                    "SELECT length, sha256 FROM pins WHERE release_id = ?1 AND root = ?2",
                )?
                .query_row(params![id.as_bytes(), root.as_bytes()], digest_row)
                .optional()?,
            );
        }
    }
    Ok(found)
}

/// Distinct objects held by live pins, live receipts and the reservation.
pub(crate) fn held_objects(conn: &Connection, at: u64) -> Result<BTreeMap<[u8; 32], u64>, Error> {
    let object = |row: &rusqlite::Row<'_>| Ok((row.get(0)?, row.get(1)?));
    let mut held = conn
        .prepare_cached(
            "SELECT root, length FROM receipts WHERE expires_at > ?1
             UNION SELECT root, length FROM pending_pins",
        )?
        .query_map([at], object)?
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let mut pins = conn.prepare_cached("SELECT root, length FROM pins WHERE release_id = ?1")?;
    for name in names(conn)? {
        for (id, ends) in open_releases(conn, &name)? {
            if at < ends {
                for pin in pins.query_map([id.as_bytes()], object)? {
                    let (root, length) = pin?;
                    held.insert(root, length);
                }
            }
        }
    }
    Ok(held)
}

/// Every release that pins `root`, with the end of its pins, past or future.
pub(crate) fn pin_ends(conn: &Connection, root: BlobRoot) -> Result<Vec<Pin>, Error> {
    let rows = conn
        .prepare_cached(
            "SELECT l.name, l.record_id, l.retain_until, l.ended_at, p.length
             FROM pins p JOIN releases l ON l.record_id = p.release_id WHERE p.root = ?1",
        )?
        .query_map([root.as_bytes()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                RecordId::from_bytes(row.get(1)?),
                row.get::<_, u64>(2)?,
                row.get::<_, Option<u64>>(3)?,
                row.get::<_, u64>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(name, id, retain_until, ended_at, length)| {
            let ends = match ended_at {
                Some(at) => at,
                None => pinned_until(&windows(conn, &name)?, id, retain_until),
            };
            Ok(Pin { ends, length })
        })
        .collect()
}

pub(crate) struct Pin {
    pub ends: u64,
    pub length: u64,
}

pub(crate) fn receipts_end(conn: &Connection, root: BlobRoot) -> Result<Option<u64>, Error> {
    Ok(conn.query_row(
        "SELECT max(expires_at) FROM receipts WHERE root = ?1",
        [root.as_bytes()],
        |row| row.get(0),
    )?)
}

pub(crate) fn is_reserved(conn: &Connection, root: BlobRoot) -> Result<bool, Error> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM pending_pins WHERE root = ?1)",
        [root.as_bytes()],
        |row| row.get(0),
    )?)
}

pub(crate) fn drop_old_receipts(conn: &Connection, at: u64) -> Result<(), Error> {
    conn.execute(
        "DELETE FROM receipts WHERE expires_at <= ?1",
        [at.saturating_sub(RECEIPT_HISTORY)],
    )?;
    Ok(())
}

// --- reservation -----------------------------------------------------------------

pub(crate) struct Pending {
    pub record: AnySigned,
    pub marker: Option<Vec<u8>>,
}

/// Identity and exact bytes of a publication record. `None` for an upload.
pub(crate) fn identity(record: &AnySigned) -> Option<(RecordId, &[u8])> {
    match record {
        AnySigned::Authority(r) => Some((r.id(), r.envelope())),
        AnySigned::Release(r) => Some((r.id(), r.envelope())),
        AnySigned::Head(r) => Some((r.id(), r.envelope())),
        AnySigned::Withdrawal(r) => Some((r.id(), r.envelope())),
        AnySigned::Upload(_) => None,
    }
}

pub(crate) fn reserve(conn: &Connection, record: &AnySigned) -> Result<(), Error> {
    let (id, envelope) = identity(record).ok_or(Error::Corrupt("reserved an upload"))?;
    conn.execute(
        "INSERT INTO pending (one, record_id, envelope) VALUES (1, ?1, ?2)",
        params![id.as_bytes(), envelope],
    )?;
    if let AnySigned::Release(release) = record {
        for artifact in &release.record().artifacts {
            conn.execute(
                "INSERT OR IGNORE INTO pending_pins VALUES (?1, ?2)",
                params![artifact.root.as_bytes(), artifact.length],
            )?;
        }
    }
    Ok(())
}

pub(crate) fn stage_marker(conn: &Connection, marker: &[u8]) -> Result<(), Error> {
    if conn.execute("UPDATE pending SET marker = ?1", [marker])? != 1 {
        return Err(Error::Corrupt("the reservation is missing"));
    }
    Ok(())
}

pub(crate) fn pending(conn: &Connection) -> Result<Option<Pending>, Error> {
    conn.query_row("SELECT envelope, marker FROM pending", [], |row| {
        Ok((row.get::<_, Vec<u8>>(0)?, row.get(1)?))
    })
    .optional()?
    .map(|(envelope, marker)| {
        let record = AnySigned::open(&envelope).map_err(|_| Error::Corrupt("reserved envelope"))?;
        Ok(Pending { record, marker })
    })
    .transpose()
}

pub(crate) fn clear_pending(conn: &Connection) -> Result<(), Error> {
    conn.execute_batch("DELETE FROM pending; DELETE FROM pending_pins;")?;
    Ok(())
}

// --- apply -------------------------------------------------------------------------

/// Apply one confirmed marker. Any reservation ends with it: the reservation was
/// for this index, so it either became this commit or lost its place.
///
/// Uses only the marker's own time, so replay gives the same rows.
pub(crate) fn apply(
    conn: &Connection,
    marker: &Marker,
    marker_bytes: &[u8],
    record: &AnySigned,
) -> Result<(), Error> {
    let tip = tip(conn)?;
    if marker.index != tip.index + 1 || marker.prev != tip.digest {
        return Err(Error::Corrupt("commit applied out of order"));
    }
    let (id, envelope) = identity(record).ok_or(Error::Corrupt("applied an upload"))?;
    let at = marker.accepted;
    conn.execute(
        "INSERT INTO records VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            marker.index,
            id.as_bytes(),
            record.kind().tag(),
            envelope,
            marker_bytes,
            at
        ],
    )?;
    match record {
        AnySigned::Authority(signed) => {
            conn.execute(
                "INSERT INTO authorities VALUES (?1, ?2)",
                params![signed.record().seq, id.as_bytes()],
            )?;
        }
        AnySigned::Release(signed) => {
            let release = signed.record();
            conn.execute(
                "INSERT INTO releases VALUES (?1, ?2, ?3, NULL)",
                params![id.as_bytes(), release.name.as_str(), release.retain_until],
            )?;
            for artifact in &release.artifacts {
                // Two roles may share one root. The record already proves that
                // their lengths and digests agree.
                conn.execute(
                    "INSERT OR IGNORE INTO pins VALUES (?1, ?2, ?3, ?4)",
                    params![
                        id.as_bytes(),
                        artifact.root.as_bytes(),
                        artifact.length,
                        artifact.sha256.as_bytes()
                    ],
                )?;
            }
        }
        AnySigned::Head(signed) => {
            let head = signed.record();
            end_releases(conn, head.name.as_str(), at, |ends| ends)?;
            conn.execute(
                "INSERT INTO heads VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    head.name.as_str(),
                    head.seq,
                    id.as_bytes(),
                    head.release.as_bytes(),
                    head.expires,
                    at
                ],
            )?;
            // A release that lost its last place was live until now.
            end_releases(conn, head.name.as_str(), at, |_| at)?;
        }
        AnySigned::Withdrawal(signed) => {
            let withdrawal = signed.record();
            end_releases(conn, withdrawal.name.as_str(), at, |ends| ends)?;
            conn.execute(
                "INSERT INTO withdrawals VALUES (?1, ?2)",
                params![withdrawal.release.as_bytes(), id.as_bytes()],
            )?;
            conn.execute(
                "UPDATE releases SET ended_at = coalesce(ended_at, ?2) WHERE record_id = ?1",
                params![withdrawal.release.as_bytes(), at],
            )?;
        }
        AnySigned::Upload(_) => return Err(Error::Corrupt("applied an upload")),
    }
    conn.execute(
        "UPDATE catalog SET tip_index = ?1, tip_digest = ?2, clock_floor = max(clock_floor, ?3)",
        params![marker.index, digest(marker_bytes).as_bytes(), at],
    )?;
    clear_pending(conn)
}
