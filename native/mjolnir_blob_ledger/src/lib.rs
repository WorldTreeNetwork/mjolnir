// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Shared byte accounting for blob-use grants.
//!
//! One SQLite file is the linearizable ledger. Connections take an immediate
//! transaction, so two processes cannot both pass a ceiling. The crate does
//! not mint tokens, store secrets, or listen on a socket.
//!
//! See `README.md` for the host integration order.

use std::collections::HashSet;
use std::path::Path;

use rusqlite::{
    params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
};

/// Current on-disk schema version.
pub const MIGRATION_VERSION: i32 = 2;

/// A lease lasts at most this many seconds and never past grant expiry.
pub const MAX_LEASE_SECS: i64 = 5;

/// Ancestor walk bound. A longer chain fails closed.
const MAX_CHAIN: usize = 32;

const MIGRATION_V1: &str = include_str!("../migrations/0001_shared_ledger.sql");
const MIGRATION_V2: &str = include_str!("../migrations/0002_regrant_registrations.sql");

/// Opaque issuer label. Not a public key and not a secret.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct IssuerId(String);

/// Namespace, matching `blob_ns` bounds: 1..=128 bytes, no NUL.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Namespace(String);

/// Stable grant id: 32 bytes as 64 lowercase hex characters.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GrantId(String);

/// Caller-chosen reservation id. Unique per ledger. Not a secret.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ReservationId(String);

/// Caller-chosen lease id. Not a secret.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LeaseId(String);

/// 32-byte scope digest as 64 lowercase hex characters.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ScopeDigest(String);

/// Opaque holder, session, or audience label. Not key material.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Label(String);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GrantKey {
    pub issuer: IssuerId,
    pub namespace: Namespace,
    pub grant_id: GrantId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantRegistration {
    pub key: GrantKey,
    pub parent: Option<GrantKey>,
    /// Effective cumulative byte ceiling. Positive. A child cannot exceed its parent.
    pub ceiling: i64,
    /// Policy generation stamped on the grant. Must equal the live epoch.
    pub epoch: i64,
    /// Unix seconds. The grant is unusable at this instant.
    pub expires_at: i64,
    /// Caller clock, Unix seconds.
    pub now: i64,
}

/// Verified regrant facts supplied by the issuer's authorization layer.
#[derive(Clone, PartialEq, Eq)]
pub struct RegrantRegistration {
    pub child: GrantRegistration,
    /// The immediate parent's own parent, as signed in its token.
    pub signed_parent_grant_id: Option<GrantId>,
    pub parent_ceiling: i64,
    pub parent_expires_at: i64,
    pub holder_fingerprint: [u8; 32],
    pub recipient_fingerprint: [u8; 32],
    pub session_id: [u8; 32],
    pub nonce: [u8; 32],
    pub parent_token_identity: [u8; 32],
    pub scope_digest: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reserve {
    pub key: GrantKey,
    pub reservation_id: ReservationId,
    /// Positive byte count. The caller includes proof overhead.
    pub bytes: i64,
    pub now: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Completion {
    Delivered,
    Disconnected,
    Ambiguous,
}

impl Completion {
    fn as_str(self) -> &'static str {
        match self {
            Self::Delivered => "delivered",
            Self::Disconnected => "disconnected",
            Self::Ambiguous => "ambiguous",
        }
    }

    fn parse(value: &str) -> Result<Self, Error> {
        match value {
            "delivered" => Ok(Self::Delivered),
            "disconnected" => Ok(Self::Disconnected),
            "ambiguous" => Ok(Self::Ambiguous),
            _ => Err(Error::Unavailable("bad completion".into())),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reservation {
    pub reservation_id: ReservationId,
    pub key: GrantKey,
    pub bytes: i64,
    pub settled: bool,
    pub completion: Option<Completion>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub ceiling: i64,
    pub charged: i64,
    pub outstanding: i64,
}

impl Account {
    pub fn used(&self) -> Result<i64, Error> {
        self.charged
            .checked_add(self.outstanding)
            .ok_or(Error::Overflow)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaseRequest {
    pub lease_id: LeaseId,
    pub key: GrantKey,
    pub scope: ScopeDigest,
    pub holder: Label,
    pub session: Label,
    pub audience: Label,
    pub now: i64,
    /// One to [`MAX_LEASE_SECS`] inclusive.
    pub ttl_secs: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lease {
    pub lease_id: LeaseId,
    pub key: GrantKey,
    pub scope: ScopeDigest,
    pub holder: Label,
    pub session: Label,
    pub audience: Label,
    pub expires_at: i64,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("invalid identifier: {0}")]
    InvalidId(&'static str),
    #[error("live epoch is not set")]
    EpochMissing,
    #[error("policy epoch cannot decrease")]
    EpochRollback,
    #[error("epoch mismatch for grant {grant_id}")]
    EpochMismatch { grant_id: String },
    #[error("grant is not registered")]
    GrantMissing,
    #[error("parent grant is not registered")]
    ParentMissing,
    #[error("signed parent differs from registered parent")]
    ParentMismatch,
    #[error("child grant id already exists")]
    GrantConflict,
    #[error("parent nonce has already registered a child")]
    RegrantReplay,
    #[error("parent issuer does not match")]
    WrongIssuer,
    #[error("parent namespace does not match")]
    WrongNamespace,
    #[error("parent chain is cyclic")]
    Cycle,
    #[error("parent chain is too deep")]
    ChainTooDeep,
    #[error("ceiling exceeded for grant {grant_id}")]
    CeilingExceeded { grant_id: String },
    #[error("grant {grant_id} is expired")]
    Expired { grant_id: String },
    #[error("grant {grant_id} is revoked")]
    Revoked { grant_id: String },
    #[error("integer overflow")]
    Overflow,
    #[error("child ceiling exceeds the parent ceiling")]
    ChildCeiling,
    #[error("child expiry exceeds the parent expiry")]
    ChildExpiry,
    #[error("reservation is missing")]
    ReservationMissing,
    #[error("reservation id conflicts with an existing row")]
    ReservationConflict,
    #[error("reservation was already settled with a different completion")]
    CompletionConflict,
    #[error("lease is missing")]
    LeaseMissing,
    #[error("lease expired")]
    LeaseExpired,
    #[error("lease renewal changed holder, scope, session, audience, or grant")]
    LeaseIdentityMismatch,
    #[error("lease ttl must be from 1 to 5 seconds")]
    LeaseTtl,
    #[error("ledger schema version {0} is not supported")]
    UnsupportedSchema(i32),
    #[error("ledger state is unreadable")]
    Unavailable(String),
}

#[derive(Clone, Debug)]
struct GrantRow {
    key: GrantKey,
    parent: Option<GrantKey>,
    ceiling: i64,
    epoch: i64,
    expires_at: i64,
    revoked: bool,
    parent_ceiling: Option<i64>,
}

/// Open ledger. One connection. Share the path across processes.
pub struct Ledger {
    conn: Connection,
}

impl Ledger {
    /// Open or create `path`, apply pending migrations, and use WAL.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let mut conn = Connection::open(path).map_err(unavailable)?;
        configure(&conn)?;
        migrate(&mut conn, true)?;
        Ok(Self { conn })
    }

    /// Open a provisioned ledger without recreating lost accounting state.
    /// Use this path when serving reads. Bootstrap is a separate operation.
    pub fn open_existing(path: &Path) -> Result<Self, Error> {
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(unavailable)?;
        configure(&conn)?;
        migrate(&mut conn, false)?;
        Ok(Self { conn })
    }

    /// Set the live policy generation for one issuer and namespace.
    pub fn set_epoch(
        &self,
        issuer: &IssuerId,
        namespace: &Namespace,
        epoch: i64,
    ) -> Result<(), Error> {
        if epoch < 0 {
            return Err(Error::InvalidId("epoch"));
        }
        let changed = self.conn
            .execute(
                "INSERT INTO epochs (issuer, namespace, epoch) VALUES (?1, ?2, ?3)
                 ON CONFLICT (issuer, namespace) DO UPDATE SET epoch = excluded.epoch WHERE excluded.epoch >= epochs.epoch",
                params![issuer.as_str(), namespace.as_str(), epoch],
            )
            .map_err(unavailable)?;
        if changed == 0 {
            return Err(Error::EpochRollback);
        }
        Ok(())
    }

    pub fn epoch(&self, issuer: &IssuerId, namespace: &Namespace) -> Result<i64, Error> {
        self.conn
            .query_row(
                "SELECT epoch FROM epochs WHERE issuer = ?1 AND namespace = ?2",
                params![issuer.as_str(), namespace.as_str()],
                |row| row.get(0),
            )
            .optional()
            .map_err(unavailable)?
            .ok_or(Error::EpochMissing)
    }

    /// Register a grant and a zero counter. Parent linkage is atomic.
    pub fn register_grant(&mut self, reg: &GrantRegistration) -> Result<(), Error> {
        let tx = immediate(&mut self.conn)?;
        Self::insert_grant(&tx, reg, None)?;
        tx.commit().map_err(unavailable)
    }

    /// Atomically register a new child, its zero counter and verified lineage.
    pub fn register_child(&mut self, registration: &RegrantRegistration) -> Result<(), Error> {
        let reg = &registration.child;
        let parent = reg.parent.as_ref().ok_or(Error::ParentMissing)?;
        let tx = immediate(&mut self.conn)?;
        Self::insert_grant(&tx, reg, Some(registration))?;
        let inserted = tx
            .execute(
                "INSERT INTO regrant_registrations (
                issuer, namespace, grant_id, parent_grant_id, signed_parent_grant_id,
                parent_ceiling, parent_expires_at, holder_fingerprint, recipient_fingerprint,
                session_id, nonce, parent_token_identity, scope_digest
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT (issuer, namespace, parent_grant_id, nonce) DO NOTHING",
                params![
                    reg.key.issuer.as_str(),
                    reg.key.namespace.as_str(),
                    reg.key.grant_id.as_str(),
                    parent.grant_id.as_str(),
                    registration
                        .signed_parent_grant_id
                        .as_ref()
                        .map(GrantId::as_str),
                    registration.parent_ceiling,
                    registration.parent_expires_at,
                    &registration.holder_fingerprint[..],
                    &registration.recipient_fingerprint[..],
                    &registration.session_id[..],
                    &registration.nonce[..],
                    &registration.parent_token_identity[..],
                    &registration.scope_digest[..],
                ],
            )
            .map_err(unavailable)?;
        if inserted != 1 {
            return Err(Error::RegrantReplay);
        }
        tx.commit().map_err(unavailable)
    }

    fn insert_grant(
        tx: &Transaction<'_>,
        reg: &GrantRegistration,
        regrant: Option<&RegrantRegistration>,
    ) -> Result<(), Error> {
        if reg.ceiling <= 0 {
            return Err(Error::InvalidId("ceiling"));
        }
        if reg.epoch < 0 {
            return Err(Error::InvalidId("epoch"));
        }
        if reg.expires_at <= reg.now {
            return Err(Error::Expired {
                grant_id: reg.key.grant_id.as_str().to_owned(),
            });
        }
        if let Some(parent) = &reg.parent {
            if parent.grant_id == reg.key.grant_id
                && parent.issuer == reg.key.issuer
                && parent.namespace == reg.key.namespace
            {
                return Err(Error::Cycle);
            }
            if parent.issuer != reg.key.issuer {
                return Err(Error::WrongIssuer);
            }
            if parent.namespace != reg.key.namespace {
                return Err(Error::WrongNamespace);
            }
        }

        let live = live_epoch(tx, &reg.key.issuer, &reg.key.namespace)?;
        if live != reg.epoch {
            return Err(Error::EpochMismatch {
                grant_id: reg.key.grant_id.as_str().to_owned(),
            });
        }
        if let Some(parent) = &reg.parent {
            let row = load_grant(tx, parent)?.ok_or(Error::ParentMissing)?;
            if reg.ceiling > row.ceiling {
                return Err(Error::ChildCeiling);
            }
            if reg.expires_at > row.expires_at {
                return Err(Error::ChildExpiry);
            }
            if row.epoch != reg.epoch {
                return Err(Error::EpochMismatch {
                    grant_id: parent.grant_id.as_str().to_owned(),
                });
            }
            // Fail closed if the parent chain is already cyclic or too deep.
            let ancestry = chain(tx, parent)?;
            if ancestry.len() >= MAX_CHAIN {
                return Err(Error::ChainTooDeep);
            }
            ensure_active(tx, &ancestry, reg.now)?;
            let effective_ceiling = if let Some(regrant) = regrant {
                if row.parent.as_ref().map(|p| &p.grant_id)
                    != regrant.signed_parent_grant_id.as_ref()
                {
                    return Err(Error::ParentMismatch);
                }
                if regrant.parent_ceiling <= 0 || regrant.parent_ceiling > row.ceiling {
                    return Err(Error::ChildCeiling);
                }
                if regrant.parent_expires_at > row.expires_at
                    || reg.expires_at > regrant.parent_expires_at
                {
                    return Err(Error::ChildExpiry);
                }
                regrant.parent_ceiling
            } else {
                row.ceiling
            };
            for (ancestor, limit) in spend_limits(&ancestry, effective_ceiling) {
                let (charged, pending) = counters(tx, &ancestor.key)?;
                let used = charged.checked_add(pending).ok_or(Error::Overflow)?;
                if reg.ceiling > limit.checked_sub(used).ok_or(Error::Overflow)? {
                    return Err(Error::ChildCeiling);
                }
            }
        }
        if regrant.is_some() && load_grant(tx, &reg.key)?.is_some() {
            return Err(Error::GrantConflict);
        }
        tx.execute(
            "INSERT INTO grants (
                issuer, namespace, grant_id,
                parent_issuer, parent_namespace, parent_grant_id,
                ceiling, epoch, expires_at, revoked, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, ?10)",
            params![
                reg.key.issuer.as_str(),
                reg.key.namespace.as_str(),
                reg.key.grant_id.as_str(),
                reg.parent.as_ref().map(|p| p.issuer.as_str()),
                reg.parent.as_ref().map(|p| p.namespace.as_str()),
                reg.parent.as_ref().map(|p| p.grant_id.as_str()),
                reg.ceiling,
                reg.epoch,
                reg.expires_at,
                reg.now,
            ],
        )
        .map_err(unavailable)?;
        tx.execute(
            "INSERT INTO counters (issuer, namespace, grant_id, charged, outstanding)
             VALUES (?1, ?2, ?3, 0, 0)",
            params![
                reg.key.issuer.as_str(),
                reg.key.namespace.as_str(),
                reg.key.grant_id.as_str()
            ],
        )
        .map_err(unavailable)?;
        Ok(())
    }

    /// Revoke one stable grant id. Descendants fail later checks by walking to it.
    pub fn revoke(&mut self, key: &GrantKey) -> Result<(), Error> {
        let tx = immediate(&mut self.conn)?;
        let changed = tx
            .execute(
                "UPDATE grants SET revoked = 1
                 WHERE issuer = ?1 AND namespace = ?2 AND grant_id = ?3",
                params![
                    key.issuer.as_str(),
                    key.namespace.as_str(),
                    key.grant_id.as_str()
                ],
            )
            .map_err(unavailable)?;
        if changed == 0 {
            return Err(Error::GrantMissing);
        }
        tx.commit().map_err(unavailable)?;
        Ok(())
    }

    pub fn account(&self, key: &GrantKey) -> Result<Account, Error> {
        let ceiling = self
            .conn
            .query_row(
                "SELECT ceiling FROM grants
                 WHERE issuer = ?1 AND namespace = ?2 AND grant_id = ?3",
                params![
                    key.issuer.as_str(),
                    key.namespace.as_str(),
                    key.grant_id.as_str()
                ],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(unavailable)?
            .ok_or(Error::GrantMissing)?;
        let (charged, outstanding) = self
            .conn
            .query_row(
                "SELECT charged, outstanding FROM counters
                 WHERE issuer = ?1 AND namespace = ?2 AND grant_id = ?3",
                params![
                    key.issuer.as_str(),
                    key.namespace.as_str(),
                    key.grant_id.as_str()
                ],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )
            .optional()
            .map_err(unavailable)?
            .ok_or(Error::Unavailable("counter missing".into()))?;
        Ok(Account {
            ceiling,
            charged,
            outstanding,
        })
    }

    /// Compare issuer-authenticated lineage with the immutable registration.
    /// This is also required on metadata-only requests. Spending and renewal
    /// check the live chain again in their own transactions.
    pub fn check_grant(
        &mut self,
        key: &GrantKey,
        parent: Option<&GrantId>,
        epoch: i64,
        now: i64,
    ) -> Result<(), Error> {
        let tx = immediate(&mut self.conn)?;
        let rows = chain(&tx, key)?;
        ensure_active(&tx, &rows, now)?;
        if rows[0].epoch != epoch {
            return Err(Error::EpochMismatch {
                grant_id: key.grant_id.as_str().to_owned(),
            });
        }
        if rows[0].parent.as_ref().map(|p| &p.grant_id) != parent {
            return Err(Error::ParentMismatch);
        }
        Ok(())
    }

    /// Reserve `bytes` against the grant and every ancestor.
    ///
    /// Each delivery requires a fresh id. Only settlement is idempotent.
    pub fn reserve(&mut self, req: &Reserve) -> Result<Reservation, Error> {
        self.reserve_attenuated(req, i64::MAX)
    }

    /// Apply the verified presentation's additional ceiling inside the same
    /// transaction as the stable grant counter and its ancestors.
    pub fn reserve_attenuated(
        &mut self,
        req: &Reserve,
        effective_ceiling: i64,
    ) -> Result<Reservation, Error> {
        if req.bytes <= 0 {
            return Err(Error::InvalidId("bytes"));
        }
        let tx = immediate(&mut self.conn)?;
        if load_reservation(&tx, &req.reservation_id)?.is_some() {
            return Err(Error::ReservationConflict);
        }
        let rows = chain(&tx, &req.key)?;
        ensure_active(&tx, &rows, req.now)?;
        for (row, limit) in spend_limits(&rows, effective_ceiling) {
            let (charged, outstanding) = counters(&tx, &row.key)?;
            let next = outstanding.checked_add(req.bytes).ok_or(Error::Overflow)?;
            let used = next.checked_add(charged).ok_or(Error::Overflow)?;
            if used > limit {
                return Err(Error::CeilingExceeded {
                    grant_id: row.key.grant_id.as_str().to_owned(),
                });
            }
        }
        tx.execute(
            "INSERT INTO reservations (
                reservation_id, issuer, namespace, grant_id, bytes,
                state, completion, created_at, settled_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, 'reserved', NULL, ?6, NULL)",
            params![
                req.reservation_id.as_str(),
                req.key.issuer.as_str(),
                req.key.namespace.as_str(),
                req.key.grant_id.as_str(),
                req.bytes,
                req.now,
            ],
        )
        .map_err(unavailable)?;
        for row in &rows {
            add_outstanding(&tx, &row.key, req.bytes)?;
        }
        tx.commit().map_err(unavailable)?;
        Ok(Reservation {
            reservation_id: req.reservation_id.clone(),
            key: req.key.clone(),
            bytes: req.bytes,
            settled: false,
            completion: None,
        })
    }

    /// Charge the full reservation once. There is no partial refund.
    ///
    /// A repeated call with the same completion is a no-op. A different
    /// completion leaves the charged bytes in place and returns
    /// [`Error::CompletionConflict`].
    pub fn settle(
        &mut self,
        reservation_id: &ReservationId,
        completion: Completion,
        now: i64,
    ) -> Result<Reservation, Error> {
        let tx = immediate(&mut self.conn)?;
        let existing = load_reservation(&tx, reservation_id)?.ok_or(Error::ReservationMissing)?;
        if existing.settled {
            if existing.completion != Some(completion) {
                return Err(Error::CompletionConflict);
            }
            return Ok(existing);
        }
        let rows = chain(&tx, &existing.key)?;
        for row in &rows {
            let (charged, outstanding) = counters(&tx, &row.key)?;
            if outstanding < existing.bytes {
                return Err(Error::Unavailable("outstanding below reservation".into()));
            }
            let next_charged = charged.checked_add(existing.bytes).ok_or(Error::Overflow)?;
            tx.execute(
                "UPDATE counters SET charged = ?1, outstanding = ?2
                 WHERE issuer = ?3 AND namespace = ?4 AND grant_id = ?5",
                params![
                    next_charged,
                    outstanding - existing.bytes,
                    row.key.issuer.as_str(),
                    row.key.namespace.as_str(),
                    row.key.grant_id.as_str(),
                ],
            )
            .map_err(unavailable)?;
        }
        tx.execute(
            "UPDATE reservations
             SET state = 'settled', completion = ?1, settled_at = ?2
             WHERE reservation_id = ?3 AND state = 'reserved'",
            params![completion.as_str(), now, reservation_id.as_str()],
        )
        .map_err(unavailable)?;
        tx.commit().map_err(unavailable)?;
        Ok(Reservation {
            settled: true,
            completion: Some(completion),
            ..existing
        })
    }

    /// Charge every still-open reservation as [`Completion::Ambiguous`].
    ///
    /// Call this once when a process starts, before new reserves. A crash
    /// cannot refund bytes that might already have left the host.
    pub fn recover_ambiguous(&mut self, now: i64) -> Result<u64, Error> {
        // Query only open rows via reservations_open. Fully settled pages
        // leave that index prefix, so no cursor or growing offset is needed.
        let mut charged = 0u64;
        loop {
            let ids: Vec<String> = self
                .conn
                .prepare_cached(
                    "SELECT reservation_id FROM reservations WHERE state = 'reserved' LIMIT 64",
                )
                .map_err(unavailable)?
                .query_map([], |row| row.get(0))
                .map_err(unavailable)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(unavailable)?;
            if ids.is_empty() {
                break;
            }
            for id in ids {
                self.settle(&ReservationId::parse(&id)?, Completion::Ambiguous, now)?;
                charged += 1;
            }
        }
        Ok(charged)
    }

    /// Issue a lease. Does not move byte counters.
    pub fn issue_lease(&mut self, req: &LeaseRequest) -> Result<Lease, Error> {
        check_ttl(req.ttl_secs)?;
        let tx = immediate(&mut self.conn)?;
        let rows = chain(&tx, &req.key)?;
        ensure_active(&tx, &rows, req.now)?;
        let expires_at = lease_deadline(rows[0].expires_at, req.now, req.ttl_secs)?;
        tx.execute(
            "INSERT INTO leases (
                lease_id, issuer, namespace, grant_id, scope_digest,
                holder_id, session_id, audience, expires_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                req.lease_id.as_str(),
                req.key.issuer.as_str(),
                req.key.namespace.as_str(),
                req.key.grant_id.as_str(),
                req.scope.as_str(),
                req.holder.as_str(),
                req.session.as_str(),
                req.audience.as_str(),
                expires_at,
            ],
        )
        .map_err(unavailable)?;
        tx.commit().map_err(unavailable)?;
        Ok(lease_from_request(req, expires_at))
    }

    /// Extend a lease. Holder, scope, session, audience, grant, and counters stay put.
    pub fn renew_lease(&mut self, req: &LeaseRequest) -> Result<Lease, Error> {
        check_ttl(req.ttl_secs)?;
        let tx = immediate(&mut self.conn)?;
        let current = load_lease(&tx, &req.lease_id)?.ok_or(Error::LeaseMissing)?;
        if current.expires_at <= req.now {
            return Err(Error::LeaseExpired);
        }
        if current.key != req.key
            || current.scope != req.scope
            || current.holder != req.holder
            || current.session != req.session
            || current.audience != req.audience
        {
            return Err(Error::LeaseIdentityMismatch);
        }
        let rows = chain(&tx, &req.key)?;
        ensure_active(&tx, &rows, req.now)?;
        let expires_at = lease_deadline(rows[0].expires_at, req.now, req.ttl_secs)?;
        tx.execute(
            "UPDATE leases SET expires_at = ?1 WHERE lease_id = ?2",
            params![expires_at, req.lease_id.as_str()],
        )
        .map_err(unavailable)?;
        tx.commit().map_err(unavailable)?;
        Ok(Lease {
            expires_at,
            ..current
        })
    }

    pub fn lease(&self, lease_id: &LeaseId) -> Result<Lease, Error> {
        load_lease_conn(&self.conn, lease_id)?.ok_or(Error::LeaseMissing)
    }
}

fn configure(conn: &Connection) -> Result<(), Error> {
    conn.busy_timeout(std::time::Duration::from_secs(1))
        .map_err(unavailable)?;
    conn.pragma_update(None, "journal_mode", "WAL")
        .map_err(unavailable)?;
    conn.pragma_update(None, "synchronous", "FULL")
        .map_err(unavailable)?;
    conn.pragma_update(None, "foreign_keys", "ON")
        .map_err(unavailable)?;
    Ok(())
}

fn migrate(conn: &mut Connection, provision: bool) -> Result<(), Error> {
    let tx = immediate(conn)?;
    let version: i32 = tx
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(unavailable)?;
    match version {
        0 if provision => tx.execute_batch(MIGRATION_V1).map_err(unavailable)?,
        1 => {}
        MIGRATION_VERSION => return Ok(()),
        _ => return Err(Error::UnsupportedSchema(version)),
    }
    tx.execute_batch(MIGRATION_V2).map_err(unavailable)?;
    tx.pragma_update(None, "user_version", MIGRATION_VERSION)
        .map_err(unavailable)?;
    tx.commit().map_err(unavailable)
}

fn immediate(conn: &mut Connection) -> Result<Transaction<'_>, Error> {
    conn.transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(unavailable)
}

fn unavailable(err: rusqlite::Error) -> Error {
    Error::Unavailable(err.to_string())
}

fn live_epoch(
    tx: &Transaction<'_>,
    issuer: &IssuerId,
    namespace: &Namespace,
) -> Result<i64, Error> {
    tx.query_row(
        "SELECT epoch FROM epochs WHERE issuer = ?1 AND namespace = ?2",
        params![issuer.as_str(), namespace.as_str()],
        |row| row.get(0),
    )
    .optional()
    .map_err(unavailable)?
    .ok_or(Error::EpochMissing)
}

fn load_grant(tx: &Transaction<'_>, key: &GrantKey) -> Result<Option<GrantRow>, Error> {
    let row = tx
        .query_row(
            "SELECT g.parent_issuer, g.parent_namespace, g.parent_grant_id,
                    g.ceiling, g.epoch, g.expires_at, g.revoked, r.parent_ceiling
             FROM grants g LEFT JOIN regrant_registrations r USING (issuer, namespace, grant_id)
             WHERE g.issuer = ?1 AND g.namespace = ?2 AND g.grant_id = ?3",
            params![
                key.issuer.as_str(),
                key.namespace.as_str(),
                key.grant_id.as_str()
            ],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, Option<i64>>(7)?,
                ))
            },
        )
        .optional()
        .map_err(unavailable)?;
    let Some((pi, pn, pg, ceiling, epoch, expires_at, revoked, parent_ceiling)) = row else {
        return Ok(None);
    };
    let parent = match (pi, pn, pg) {
        (None, None, None) => None,
        (Some(i), Some(n), Some(g)) => Some(GrantKey {
            issuer: IssuerId::parse(&i)?,
            namespace: Namespace::parse(&n)?,
            grant_id: GrantId::parse(&g)?,
        }),
        _ => return Err(Error::Unavailable("broken parent columns".into())),
    };
    Ok(Some(GrantRow {
        key: key.clone(),
        parent,
        ceiling,
        epoch,
        expires_at,
        revoked: revoked != 0,
        parent_ceiling,
    }))
}

fn chain(tx: &Transaction<'_>, key: &GrantKey) -> Result<Vec<GrantRow>, Error> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor = Some(key.clone());
    while let Some(current) = cursor {
        if !seen.insert(current.clone()) {
            return Err(Error::Cycle);
        }
        if out.len() >= MAX_CHAIN {
            return Err(Error::ChainTooDeep);
        }
        let row = load_grant(tx, &current)?.ok_or(Error::GrantMissing)?;
        if let Some(parent) = &row.parent {
            if parent.issuer != key.issuer {
                return Err(Error::WrongIssuer);
            }
            if parent.namespace != key.namespace {
                return Err(Error::WrongNamespace);
            }
        }
        cursor = row.parent.clone();
        out.push(row);
    }
    Ok(out)
}

// Each link can tighten the total spend on its immediate parent's account.
fn spend_limits(rows: &[GrantRow], first_ceiling: i64) -> impl Iterator<Item = (&GrantRow, i64)> {
    let link_ceilings =
        std::iter::once(Some(first_ceiling)).chain(rows.iter().map(|row| row.parent_ceiling));
    rows.iter()
        .zip(link_ceilings)
        .map(|(row, ceiling)| (row, row.ceiling.min(ceiling.unwrap_or(i64::MAX))))
}

fn ensure_active(tx: &Transaction<'_>, rows: &[GrantRow], now: i64) -> Result<(), Error> {
    let Some(first) = rows.first() else {
        return Err(Error::GrantMissing);
    };
    let live = live_epoch(tx, &first.key.issuer, &first.key.namespace)?;
    for row in rows {
        if row.revoked {
            return Err(Error::Revoked {
                grant_id: row.key.grant_id.as_str().to_owned(),
            });
        }
        if row.expires_at <= now {
            return Err(Error::Expired {
                grant_id: row.key.grant_id.as_str().to_owned(),
            });
        }
        if row.epoch != live {
            return Err(Error::EpochMismatch {
                grant_id: row.key.grant_id.as_str().to_owned(),
            });
        }
    }
    Ok(())
}

fn counters(tx: &Transaction<'_>, key: &GrantKey) -> Result<(i64, i64), Error> {
    tx.query_row(
        "SELECT charged, outstanding FROM counters
         WHERE issuer = ?1 AND namespace = ?2 AND grant_id = ?3",
        params![
            key.issuer.as_str(),
            key.namespace.as_str(),
            key.grant_id.as_str()
        ],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
    )
    .map_err(unavailable)
}

fn add_outstanding(tx: &Transaction<'_>, key: &GrantKey, delta: i64) -> Result<(), Error> {
    let (charged, outstanding) = counters(tx, key)?;
    let next = outstanding.checked_add(delta).ok_or(Error::Overflow)?;
    if next < 0 {
        return Err(Error::Unavailable("outstanding underflow".into()));
    }
    tx.execute(
        "UPDATE counters SET outstanding = ?1
         WHERE issuer = ?2 AND namespace = ?3 AND grant_id = ?4",
        params![
            next,
            key.issuer.as_str(),
            key.namespace.as_str(),
            key.grant_id.as_str()
        ],
    )
    .map_err(unavailable)?;
    let _ = charged;
    Ok(())
}

fn load_reservation(
    tx: &Transaction<'_>,
    id: &ReservationId,
) -> Result<Option<Reservation>, Error> {
    reservation_from(tx, id)
}

fn reservation_from(conn: &Connection, id: &ReservationId) -> Result<Option<Reservation>, Error> {
    let row = conn
        .query_row(
            "SELECT issuer, namespace, grant_id, bytes, state, completion
             FROM reservations WHERE reservation_id = ?1",
            params![id.as_str()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            },
        )
        .optional()
        .map_err(unavailable)?;
    let Some((issuer, namespace, grant_id, bytes, state, completion)) = row else {
        return Ok(None);
    };
    let completion = match completion {
        None => None,
        Some(value) => Some(Completion::parse(&value)?),
    };
    Ok(Some(Reservation {
        reservation_id: id.clone(),
        key: GrantKey {
            issuer: IssuerId::parse(&issuer)?,
            namespace: Namespace::parse(&namespace)?,
            grant_id: GrantId::parse(&grant_id)?,
        },
        bytes,
        settled: state == "settled",
        completion,
    }))
}

fn load_lease(tx: &Transaction<'_>, id: &LeaseId) -> Result<Option<Lease>, Error> {
    lease_from(tx, id)
}

fn load_lease_conn(conn: &Connection, id: &LeaseId) -> Result<Option<Lease>, Error> {
    lease_from(conn, id)
}

fn lease_from(conn: &Connection, id: &LeaseId) -> Result<Option<Lease>, Error> {
    let row = conn
        .query_row(
            "SELECT issuer, namespace, grant_id, scope_digest, holder_id, session_id, audience, expires_at
             FROM leases WHERE lease_id = ?1",
            params![id.as_str()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, i64>(7)?,
                ))
            },
        )
        .optional()
        .map_err(unavailable)?;
    let Some((issuer, namespace, grant_id, scope, holder, session, audience, expires_at)) = row
    else {
        return Ok(None);
    };
    Ok(Some(Lease {
        lease_id: id.clone(),
        key: GrantKey {
            issuer: IssuerId::parse(&issuer)?,
            namespace: Namespace::parse(&namespace)?,
            grant_id: GrantId::parse(&grant_id)?,
        },
        scope: ScopeDigest::parse(&scope)?,
        holder: Label::parse(&holder)?,
        session: Label::parse(&session)?,
        audience: Label::parse(&audience)?,
        expires_at,
    }))
}

fn check_ttl(ttl_secs: i64) -> Result<(), Error> {
    if (1..=MAX_LEASE_SECS).contains(&ttl_secs) {
        Ok(())
    } else {
        Err(Error::LeaseTtl)
    }
}

fn lease_deadline(grant_expires: i64, now: i64, ttl_secs: i64) -> Result<i64, Error> {
    let requested = now.checked_add(ttl_secs).ok_or(Error::Overflow)?;
    let expires_at = requested.min(grant_expires);
    if expires_at <= now {
        return Err(Error::Expired {
            grant_id: String::new(),
        });
    }
    Ok(expires_at)
}

fn lease_from_request(req: &LeaseRequest, expires_at: i64) -> Lease {
    Lease {
        lease_id: req.lease_id.clone(),
        key: req.key.clone(),
        scope: req.scope.clone(),
        holder: req.holder.clone(),
        session: req.session.clone(),
        audience: req.audience.clone(),
        expires_at,
    }
}

fn parse_label(kind: &'static str, value: &str, max: usize) -> Result<String, Error> {
    if value.is_empty() || value.len() > max || value.as_bytes().contains(&0) {
        return Err(Error::InvalidId(kind));
    }
    if !value.is_char_boundary(value.len()) {
        return Err(Error::InvalidId(kind));
    }
    Ok(value.to_owned())
}

impl IssuerId {
    pub fn parse(value: &str) -> Result<Self, Error> {
        Ok(Self(parse_label("issuer", value, 128)?))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Namespace {
    pub fn parse(value: &str) -> Result<Self, Error> {
        Ok(Self(parse_label("namespace", value, 128)?))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl GrantId {
    pub fn parse(value: &str) -> Result<Self, Error> {
        if value.len() != 64
            || !value
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(Error::InvalidId("grant_id"));
        }
        Ok(Self(value.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl ReservationId {
    pub fn parse(value: &str) -> Result<Self, Error> {
        Ok(Self(parse_label("reservation_id", value, 128)?))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl LeaseId {
    pub fn parse(value: &str) -> Result<Self, Error> {
        Ok(Self(parse_label("lease_id", value, 128)?))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl ScopeDigest {
    pub fn parse(value: &str) -> Result<Self, Error> {
        if value.len() != 64
            || !value
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(Error::InvalidId("scope"));
        }
        Ok(Self(value.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Label {
    pub fn parse(value: &str) -> Result<Self, Error> {
        Ok(Self(parse_label("label", value, 128)?))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
