// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is pinned, who may hold or supply it, and the epoch that orders both.

use std::fmt;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension, Transaction};

use crate::db;
use crate::error::Error;
use crate::Pin;

pub const MAX_COPIES: u32 = 16;
/// Approved and revoked members together. Bounds every per-window scan.
pub const MAX_MEMBERS: u32 = 64;

const SCHEMA: db::Schema = db::Schema {
    application_id: 0x6d6a_7270, // "mjrp"
    migration: include_str!("../migrations/0001_policy.sql"),
};

/// One policy history. A node obeys exactly one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthorityId(pub [u8; 32]);

/// A node or an external source.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MemberId(pub [u8; 32]);

impl fmt::Debug for MemberId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MemberId({})", bs58::encode(self.0).into_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Holds replicas and may supply repairs.
    Node,
    /// Supplies bytes only, for example the canonical store. Never a replica.
    Source,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Source => "source",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub kind: Kind,
    /// Set by the operator. A node cannot choose its own.
    pub domain: String,
    pub revoked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectRule {
    Live {
        len: u64,
        copies: u32,
    },
    Deleted,
    /// Never pinned. This is not an instruction to delete.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tombstone {
    pub root: [u8; 32],
    pub epoch: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthorityError {
    #[error("unreachable")]
    Unreachable,
    #[error("failed: {0}")]
    Failed(String),
}

/// Live policy. Every change raises the epoch, and a caller that sees the same
/// epoch twice may assume nothing changed between.
pub trait Authority {
    fn id(&self) -> Result<AuthorityId, AuthorityError>;
    fn epoch(&self) -> Result<u64, AuthorityError>;
    fn member(&self, id: MemberId) -> Result<Option<Member>, AuthorityError>;
    fn object(&self, root: &[u8; 32]) -> Result<ObjectRule, AuthorityError>;
    /// Up to `limit` tombstones with a later epoch, in epoch order.
    fn deleted_after(&self, epoch: u64, limit: u32) -> Result<Vec<Tombstone>, AuthorityError>;
    /// Up to `limit` live pins after `after`, in root order.
    fn live_after(&self, after: Option<[u8; 32]>, limit: u32) -> Result<Vec<Pin>, AuthorityError>;
}

#[derive(Debug, Clone, Copy)]
pub struct PolicyLimits {
    pub max_object_bytes: u64,
    /// Live pins. Tombstones do not count.
    pub max_objects: u64,
    /// Sum of length times copies over live pins.
    pub max_pinned_bytes: u64,
}

/// A local, single-process [`Authority`] in one SQLite file.
pub struct PolicyStore {
    conn: Connection,
    id: AuthorityId,
    limits: PolicyLimits,
}

impl PolicyStore {
    pub fn create(
        path: impl AsRef<Path>,
        id: AuthorityId,
        limits: PolicyLimits,
    ) -> Result<Self, Error> {
        let conn = db::create(path.as_ref(), &SCHEMA, |tx| {
            tx.execute("INSERT INTO policy VALUES (1, ?1, 0)", [id.0])?;
            Ok(())
        })?;
        Ok(Self { conn, id, limits })
    }

    pub fn open(path: impl AsRef<Path>, limits: PolicyLimits) -> Result<Self, Error> {
        let conn = db::open(path.as_ref(), &SCHEMA)?;
        let id = AuthorityId(conn.query_row("SELECT id FROM policy", [], |r| r.get(0))?);
        Ok(Self { conn, id, limits })
    }

    /// Approve a member in a failure domain. Repeating it is harmless. A
    /// member never changes domain or kind and never returns from revocation.
    pub fn approve(&self, id: MemberId, kind: Kind, domain: &str) -> Result<u64, Error> {
        let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b);
        // One spelling per domain, so "Rack" and "rack " cannot count twice.
        if domain.is_empty() || domain.len() > 64 || !domain.bytes().all(plain) {
            return Err(Error::Invalid("domain is 1..=64 of a-z 0-9 . _ -"));
        }
        self.change(|tx| {
            if let Some(m) = member(tx, id)? {
                return match m {
                    m if m.revoked => Err(Error::Revoked),
                    m if m.kind == kind && m.domain == domain => Ok(false),
                    _ => Err(Error::Invalid("member already has another role or domain")),
                };
            }
            let count: u32 = tx.query_row("SELECT count(*) FROM member", [], |r| r.get(0))?;
            if count >= MAX_MEMBERS {
                return Err(Error::TooMany);
            }
            tx.execute(
                "INSERT INTO member VALUES (?1, ?2, ?3, 0)",
                params![id.0, kind.as_str(), domain],
            )?;
            Ok(true)
        })
    }

    /// Permanent. A replacement disk gets a new id.
    pub fn revoke(&self, id: MemberId) -> Result<u64, Error> {
        self.change(|tx| match member(tx, id)? {
            None => Err(Error::NotApproved),
            Some(m) if m.revoked => Ok(false),
            Some(_) => {
                tx.execute("UPDATE member SET revoked = 1 WHERE id = ?1", [id.0])?;
                Ok(true)
            }
        })
    }

    /// Ask for `copies` complete copies in as many failure domains. This is
    /// intent only. Nothing is stored until a node issues a receipt.
    pub fn pin(&self, pin: Pin, copies: u32) -> Result<u64, Error> {
        if copies == 0 || copies > MAX_COPIES {
            return Err(Error::Invalid("copies"));
        }
        if pin.len > self.limits.max_object_bytes {
            return Err(Error::TooLarge);
        }
        self.change(|tx| {
            let old = match object(tx, &pin.root)? {
                ObjectRule::Deleted => return Err(Error::Deleted),
                ObjectRule::Live { len, .. } if len != pin.len => {
                    return Err(Error::LengthConflict)
                }
                ObjectRule::Live { copies: c, .. } if c == copies => return Ok(false),
                ObjectRule::Live { copies, .. } => Some(copies),
                ObjectRule::Unknown => None,
            };
            let domains: u32 = tx.query_row(
                "SELECT count(DISTINCT domain) FROM member WHERE kind = 'node' AND revoked = 0",
                [],
                |r| r.get(0),
            )?;
            if copies > domains {
                return Err(Error::TooFewDomains);
            }
            let (count, bytes): (u64, u64) = tx.query_row(
                "SELECT count(*), coalesce(sum(len * copies), 0)
                 FROM object WHERE deleted_epoch IS NULL AND root != ?1",
                [pin.root],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if old.is_none() && count >= self.limits.max_objects {
                return Err(Error::TooMany);
            }
            let needed = pin
                .len
                .checked_mul(u64::from(copies))
                .ok_or(Error::TooLarge)?;
            let available = self.limits.max_pinned_bytes.saturating_sub(bytes);
            if needed > available {
                return Err(Error::Quota { needed, available });
            }
            tx.execute(
                "INSERT INTO object VALUES (?1, ?2, ?3, NULL)
                 ON CONFLICT (root) DO UPDATE SET copies = excluded.copies",
                params![pin.root, pin.len, copies],
            )?;
            Ok(true)
        })
    }

    /// Leave a permanent tombstone. Nodes erase when they next renew.
    pub fn delete(&self, root: &[u8; 32]) -> Result<u64, Error> {
        self.change(|tx| match object(tx, root)? {
            ObjectRule::Unknown => Err(Error::NotPinned),
            ObjectRule::Deleted => Ok(false),
            ObjectRule::Live { .. } => {
                tx.execute(
                    "UPDATE object SET deleted_epoch = (SELECT epoch + 1 FROM policy)
                     WHERE root = ?1",
                    [root],
                )?;
                Ok(true)
            }
        })
    }

    /// Run one change and raise the epoch if it did anything.
    fn change(
        &self,
        apply: impl FnOnce(&Transaction<'_>) -> Result<bool, Error>,
    ) -> Result<u64, Error> {
        let tx = db::immediate(&self.conn)?;
        if apply(&tx)? {
            tx.execute("UPDATE policy SET epoch = epoch + 1", [])?;
        }
        let epoch = tx.query_row("SELECT epoch FROM policy", [], |r| r.get(0))?;
        tx.commit()?;
        Ok(epoch)
    }
}

fn member(conn: &Connection, id: MemberId) -> rusqlite::Result<Option<Member>> {
    conn.query_row(
        "SELECT kind = 'node', domain, revoked FROM member WHERE id = ?1",
        [id.0],
        |r| {
            Ok(Member {
                kind: if r.get(0)? { Kind::Node } else { Kind::Source },
                domain: r.get(1)?,
                revoked: r.get(2)?,
            })
        },
    )
    .optional()
}

fn object(conn: &Connection, root: &[u8; 32]) -> rusqlite::Result<ObjectRule> {
    let row = conn
        .query_row(
            "SELECT len, copies, deleted_epoch IS NOT NULL FROM object WHERE root = ?1",
            [root],
            |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, bool>(2)?)),
        )
        .optional()?;
    Ok(match row {
        None => ObjectRule::Unknown,
        Some((_, _, true)) => ObjectRule::Deleted,
        Some((len, copies, false)) => ObjectRule::Live { len, copies },
    })
}

impl From<rusqlite::Error> for AuthorityError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Failed(e.to_string())
    }
}

impl Authority for PolicyStore {
    fn id(&self) -> Result<AuthorityId, AuthorityError> {
        Ok(self.id)
    }

    fn epoch(&self) -> Result<u64, AuthorityError> {
        Ok(self
            .conn
            .query_row("SELECT epoch FROM policy", [], |r| r.get(0))?)
    }

    fn member(&self, id: MemberId) -> Result<Option<Member>, AuthorityError> {
        Ok(member(&self.conn, id)?)
    }

    fn object(&self, root: &[u8; 32]) -> Result<ObjectRule, AuthorityError> {
        Ok(object(&self.conn, root)?)
    }

    fn deleted_after(&self, epoch: u64, limit: u32) -> Result<Vec<Tombstone>, AuthorityError> {
        let mut q = self.conn.prepare_cached(
            "SELECT root, deleted_epoch FROM object
             WHERE deleted_epoch > ?1 ORDER BY deleted_epoch LIMIT ?2",
        )?;
        let rows = q.query_map(params![epoch, limit], |r| {
            Ok(Tombstone {
                root: r.get(0)?,
                epoch: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn live_after(&self, after: Option<[u8; 32]>, limit: u32) -> Result<Vec<Pin>, AuthorityError> {
        let mut q = self.conn.prepare_cached(
            "SELECT root, len FROM object
             WHERE deleted_epoch IS NULL AND (?1 IS NULL OR root > ?1) ORDER BY root LIMIT ?2",
        )?;
        let rows = q.query_map(params![after, limit], |r| {
            Ok(Pin {
                root: r.get(0)?,
                len: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
