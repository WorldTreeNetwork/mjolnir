// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

use std::{
    fmt,
    ops::Range,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use http::{header, HeaderMap, Method};
use mjolnir_blob_door::{proof_stream, selection};
use mjolnir_blob_ledger::{
    Completion, GrantId, GrantKey, GrantRegistration, IssuerId, Label, Ledger, Namespace,
    ReservationId, Reserve, MAX_LEASE_SECS,
};
use rusqlite::{params, Connection, OpenFlags};

pub const AUDIENCE: &str = "mjolnir-blob-share";
pub const CACHE_CONTROL: &str = "private, no-store, no-transform";
pub const REFERRER_POLICY: &str = "no-referrer";

type Result<T> = std::result::Result<T, Denied>;

/// All failures are deliberately indistinguishable to an HTTP adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Denied;

impl fmt::Display for Denied {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("share denied")
    }
}

impl std::error::Error for Denied {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Resource {
    pub root: [u8; 32],
    pub length: u64,
}

pub struct Issue {
    pub parent: GrantKey,
    pub parent_of_parent: Option<GrantId>,
    pub epoch: i64,
    pub resource: Resource,
    pub interval: Range<u64>,
    pub ceiling: i64,
    pub expires_at: i64,
}

/// Trusted in-process issuer. Approval must verify delegation authority and
/// bind this exact request to the verified parent's scope, including any
/// presentation restrictions. The registered ancestry must represent all
/// applicable shared ceilings. Deny if any restriction cannot be preserved.
/// This interface must never be implemented from HTTP-supplied assertions.
pub trait IssueAuthority {
    fn approves(&self, service: &str, request: &Issue) -> bool;
}

/// The verified confidential HTTP exchange, supplied by the trusted host.
/// Keep this object bound to one exchange until the response is finished.
pub trait HttpExchange: Sync {
    fn audience(&self) -> &str;
    fn service(&self) -> &str;
    fn namespace(&self) -> &Namespace;
    /// True only while the verified confidential exchange is live.
    fn is_live(&self) -> bool;
}

pub struct IssuedShare {
    secret: [u8; 32],
    id: GrantId,
}

impl IssuedShare {
    /// This string is secret and should only go into the Authorization field.
    pub fn authorization(&self) -> String {
        format!("Bearer share:{}", hex::encode(self.secret))
    }

    pub fn revocation_id(&self) -> &GrantId {
        &self.id
    }
}

pub struct ShareStore {
    database: PathBuf,
    ledger: PathBuf,
    service: Label,
    namespace: Namespace,
    session_timeout: Duration,
    max_share_lifetime: Duration,
}

pub enum Read {
    Raw,
    Proof { length: u64, interval: Range<u64> },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Representation {
    Raw,
    BaoG16V1,
}

pub struct Plan {
    pub resource: Resource,
    pub representation: Representation,
    pub interval: Range<u64>,
    pub etag: String,
    pub partial: bool,
    pub head: bool,
    /// Content-Length for the selected representation, including on HEAD.
    pub content_length: u64,
    /// Exact wire body length, zero for HEAD.
    pub body_bytes: u64,
}

#[derive(PartialEq, Eq)]
struct Grant {
    key: GrantKey,
    parent: GrantId,
    epoch: i64,
    expires_at: i64,
    resource: Resource,
    interval: Range<u64>,
}

impl ShareStore {
    /// Explicit provisioning. Serving code opens existing files only.
    pub fn provision(database: &Path) -> Result<()> {
        let mut conn = connect(database, true)?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| Denied)?;
        match version(&tx)? {
            0 => {
                tx.execute_batch(include_str!("schema.sql"))
                    .map_err(|_| Denied)?;
                tx.pragma_update(None, "user_version", 1)
                    .map_err(|_| Denied)?;
            }
            1 => {}
            _ => return Err(Denied),
        }
        tx.commit().map_err(|_| Denied)
    }

    pub fn open(
        database: PathBuf,
        ledger: PathBuf,
        service: &str,
        namespace: Namespace,
        session_timeout: Duration,
        max_share_lifetime: Duration,
    ) -> Result<Self> {
        if session_timeout.is_zero() || max_share_lifetime.as_secs() == 0 {
            return Err(Denied);
        }
        let store = Self {
            database,
            ledger,
            service: Label::parse(service).map_err(|_| Denied)?,
            namespace,
            session_timeout,
            max_share_lifetime,
        };
        store.database()?;
        store.ledger()?;
        Ok(store)
    }

    /// Only a trusted host with an explicit issuance decision may call this.
    pub fn issue(&self, authority: &dyn IssueAuthority, request: &Issue) -> Result<IssuedShare> {
        let now = unix()?;
        let length = signed(request.resource.length)?;
        let range = &request.interval;
        let valid_interval = if length == 0 {
            *range == (0..0)
        } else {
            range.start < range.end && range.end <= request.resource.length
        };
        if !valid_interval
            || request.parent.namespace != self.namespace
            || request.ceiling <= 0
            || request.expires_at <= now
            || (request.expires_at - now) as u64 > self.max_share_lifetime.as_secs()
            || !authority.approves(self.service.as_str(), request)
        {
            return Err(Denied);
        }

        let conn = self.database()?;
        let mut ledger = self.ledger()?;
        let now = unix()?;
        ledger
            .check_grant(
                &request.parent,
                request.parent_of_parent.as_ref(),
                request.epoch,
                now,
            )
            .map_err(|_| Denied)?;

        let secret = random()?;
        let digest = digest(&secret);
        let id = GrantId::parse(&hex::encode(random()?)).map_err(|_| Denied)?;
        let key = GrantKey {
            grant_id: id.clone(),
            ..request.parent.clone()
        };
        ledger
            .register_grant(&GrantRegistration {
                key,
                parent: Some(request.parent.clone()),
                ceiling: request.ceiling,
                epoch: request.epoch,
                expires_at: request.expires_at,
                now,
            })
            .map_err(|_| Denied)?;

        // The ledger commits first. A crash here strands only an unused child
        // with no credential mapping. It cannot reset or spend parent budget.
        conn.execute(
            "INSERT INTO shares VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                digest.as_bytes(),
                self.service.as_str(),
                request.parent.issuer.as_str(),
                self.namespace.as_str(),
                id.as_str(),
                request.parent.grant_id.as_str(),
                request.epoch,
                request.expires_at,
                &request.resource.root,
                length,
                signed(range.start)?,
                signed(range.end)?
            ],
        )
        .map_err(|_| Denied)?;
        Ok(IssuedShare { secret, id })
    }

    /// Trusted host-only revocation. Share IDs are independent of the bearer.
    pub fn revoke(&self, id: &GrantId) -> Result<()> {
        let issuer: String = self
            .database()?
            .query_row(
                "SELECT issuer FROM shares WHERE child = ?1 AND service = ?2 AND namespace = ?3",
                params![id.as_str(), self.service.as_str(), self.namespace.as_str()],
                |row| row.get(0),
            )
            .map_err(|_| Denied)?;
        let key = GrantKey {
            issuer: IssuerId::parse(&issuer).map_err(|_| Denied)?,
            namespace: self.namespace.clone(),
            grant_id: id.clone(),
        };
        self.ledger()?.revoke(&key).map_err(|_| Denied)
    }

    /// Authorize and reserve before the host accesses metadata, cache or origin.
    /// `alternate_credentials` flags URL credential attempts detected by the
    /// host's request parser. Pass the original header map, with duplicates.
    pub fn authorize<'a>(
        &'a self,
        exchange: &'a dyn HttpExchange,
        method: &Method,
        headers: &HeaderMap,
        alternate_credentials: bool,
        root: [u8; 32],
        read: Read,
    ) -> Result<Session<'a>> {
        let deadline = Instant::now()
            .checked_add(self.session_timeout)
            .ok_or(Denied)?;
        if !self.live_exchange(exchange)
            || alternate_credentials
            || (*method != Method::GET && *method != Method::HEAD)
        {
            return Err(Denied);
        }
        let digest = credential(headers)?;
        let grant = self.lookup(&digest)?;
        if root != grant.resource.root {
            return Err(Denied);
        }
        let plan = select(&grant, method, headers, read)?;
        let mut ledger = self.ledger()?;
        let (lease, now) = check(&mut ledger, &grant)?;
        let reservation = if plan.body_bytes == 0 {
            None
        } else {
            let id = ReservationId::parse(&hex::encode(random()?)).map_err(|_| Denied)?;
            ledger
                .reserve(&Reserve {
                    key: grant.key.clone(),
                    reservation_id: id.clone(),
                    bytes: signed(plan.body_bytes)?,
                    now,
                })
                .map_err(|_| Denied)?;
            Some(id)
        };
        let session = Session {
            store: self,
            exchange,
            grant,
            digest,
            remaining: plan.body_bytes,
            plan,
            lease,
            deadline,
            reservation,
            begun: false,
            failed: false,
        };
        session.ensure_live()?;
        Ok(session)
    }

    fn live_exchange(&self, exchange: &dyn HttpExchange) -> bool {
        exchange.audience() == AUDIENCE
            && exchange.service() == self.service.as_str()
            && exchange.namespace() == &self.namespace
            && exchange.is_live()
    }

    fn database(&self) -> Result<Connection> {
        let conn = connect(&self.database, false)?;
        if version(&conn)? != 1 {
            return Err(Denied);
        }
        Ok(conn)
    }

    fn ledger(&self) -> Result<Ledger> {
        Ledger::open_existing(&self.ledger).map_err(|_| Denied)
    }

    fn lookup(&self, digest: &blake3::Hash) -> Result<Grant> {
        let conn = self.database()?;
        conn.query_row(
            "SELECT digest, issuer, child, parent, epoch, expires_at, root, length, first, last
             FROM shares WHERE digest = ?1 AND service = ?2 AND namespace = ?3",
            params![
                digest.as_bytes(),
                self.service.as_str(),
                self.namespace.as_str()
            ],
            |row| {
                let found = blake3::Hash::from_bytes(row.get(0)?);
                if found != *digest {
                    return Ok(Err(Denied));
                }
                let issuer: String = row.get(1)?;
                let child: String = row.get(2)?;
                let parent: String = row.get(3)?;
                Ok((|| {
                    Ok(Grant {
                        key: GrantKey {
                            issuer: IssuerId::parse(&issuer).map_err(|_| Denied)?,
                            namespace: self.namespace.clone(),
                            grant_id: GrantId::parse(&child).map_err(|_| Denied)?,
                        },
                        parent: GrantId::parse(&parent).map_err(|_| Denied)?,
                        epoch: row.get(4).map_err(|_| Denied)?,
                        expires_at: row.get(5).map_err(|_| Denied)?,
                        resource: Resource {
                            root: row.get(6).map_err(|_| Denied)?,
                            length: row.get(7).map_err(|_| Denied)?,
                        },
                        interval: row.get(8).map_err(|_| Denied)?
                            ..row.get(9).map_err(|_| Denied)?,
                    })
                })())
            },
        )
        .map_err(|_| Denied)?
    }
}

/// Non-cloneable response permit borrowed from one verified HTTP exchange.
/// The host must enforce these gates at the origin and response boundaries.
pub struct Session<'a> {
    store: &'a ShareStore,
    exchange: &'a dyn HttpExchange,
    grant: Grant,
    digest: blake3::Hash,
    plan: Plan,
    remaining: u64,
    lease: Instant,
    deadline: Instant,
    reservation: Option<ReservationId>,
    begun: bool,
    failed: bool,
}

impl Session<'_> {
    /// Unlock the immutable plan once, immediately before any origin work.
    /// Verify any origin metadata against the pinned resource before sending.
    pub fn begin(&mut self) -> Result<&Plan> {
        if self.begun {
            return Err(Denied);
        }
        self.renew()?;
        self.begun = true;
        Ok(&self.plan)
    }

    /// Recheck live authority at window boundaries and before the lease
    /// elapses. A failed or expired lease cannot be resumed.
    pub fn renew(&mut self) -> Result<()> {
        let result = (|| {
            self.ensure_live()?;
            if self.store.lookup(&self.digest)? != self.grant {
                return Err(Denied);
            }
            let (lease, _) = check(&mut self.store.ledger()?, &self.grant)?;
            self.ensure_live()?;
            self.lease = lease;
            self.ensure_live()
        })();
        self.failed |= result.is_err();
        result
    }

    /// Schedule a timer at this deadline to cancel pending storage and writes.
    pub fn deadline(&self) -> Instant {
        self.deadline.min(self.lease)
    }

    /// Check immediately before disclosing headers or starting origin work.
    pub fn check_live(&self) -> Result<()> {
        if !self.begun {
            return Err(Denied);
        }
        self.ensure_live()
    }

    /// Debit bytes immediately before handing a chunk to the transport.
    /// The host must drop the origin and response on denial.
    pub fn release(&mut self, bytes: u64) -> Result<()> {
        let result = (|| {
            self.check_live()?;
            self.remaining = self.remaining.checked_sub(bytes).ok_or(Denied)?;
            Ok(())
        })();
        self.failed |= result.is_err();
        result
    }

    /// Consume the permit after the response is handed off. The reserve is
    /// charged in full on success, disconnect, an error or process crash.
    pub fn finish(mut self) -> Result<()> {
        self.check_live()?;
        if self.remaining != 0 {
            return Err(Denied);
        }
        self.settle(Completion::Delivered)
    }

    fn ensure_live(&self) -> Result<()> {
        if self.failed
            || Instant::now() >= self.deadline()
            || unix()? >= self.grant.expires_at
            || !self.store.live_exchange(self.exchange)
        {
            return Err(Denied);
        }
        Ok(())
    }

    fn settle(&mut self, completion: Completion) -> Result<()> {
        if let Some(id) = self.reservation.take() {
            self.store
                .ledger()?
                .settle(&id, completion, unix()?)
                .map_err(|_| Denied)?;
        }
        Ok(())
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        // Failure leaves a durable outstanding charge against every ceiling.
        let _ = self.settle(Completion::Disconnected);
    }
}

fn check(ledger: &mut Ledger, grant: &Grant) -> Result<(Instant, i64)> {
    let started = Instant::now();
    let now = unix()?;
    if now >= grant.expires_at {
        return Err(Denied);
    }
    ledger
        .check_grant(&grant.key, Some(&grant.parent), grant.epoch, now)
        .map_err(|_| Denied)?;
    let ttl = (grant.expires_at - now).min(MAX_LEASE_SECS);
    let deadline = started
        .checked_add(Duration::from_secs(ttl as u64))
        .ok_or(Denied)?;
    if Instant::now() >= deadline || unix()? >= grant.expires_at {
        return Err(Denied);
    }
    Ok((deadline, now))
}

fn select(grant: &Grant, method: &Method, headers: &HeaderMap, read: Read) -> Result<Plan> {
    let length = grant.resource.length;
    let hash = bs58::encode(grant.resource.root).into_string();
    let head = *method == Method::HEAD;
    // This narrow adapter does not implement HTTP precondition responses.
    if [
        header::IF_MATCH,
        header::IF_NONE_MATCH,
        header::IF_MODIFIED_SINCE,
        header::IF_UNMODIFIED_SINCE,
    ]
    .iter()
    .any(|name| headers.contains_key(name))
    {
        return Err(Denied);
    }
    let (representation, interval, etag, partial, size) = match read {
        Read::Raw => {
            let etag = format!("\"b3-{hash}\"");
            let selection = selection::select(headers, length, &etag, head);
            if !selection.within(length, grant.interval.clone()) {
                return Err(Denied);
            }
            let (interval, partial) = match selection {
                selection::Selection::Full => (0..length, false),
                selection::Selection::Partial(interval) => (interval, true),
                selection::Selection::Unsatisfiable => return Err(Denied),
            };
            let size = interval.end - interval.start;
            (Representation::Raw, interval, etag, partial, size)
        }
        Read::Proof {
            length: pinned,
            interval,
        } => {
            if pinned != length
                || headers.contains_key(header::RANGE)
                || headers.contains_key(header::IF_RANGE)
                || interval.start < grant.interval.start
                || interval.end > grant.interval.end
            {
                return Err(Denied);
            }
            let size =
                proof_stream::encoded_length(length, interval.clone()).map_err(|_| Denied)?;
            let etag = format!(
                "\"bao-g16-v1:{hash}:{length}:{}-{}\"",
                interval.start, interval.end
            );
            (Representation::BaoG16V1, interval, etag, false, size)
        }
    };
    Ok(Plan {
        resource: grant.resource.clone(),
        representation,
        interval,
        etag,
        partial,
        head,
        content_length: size,
        body_bytes: if head { 0 } else { size },
    })
}

fn credential(headers: &HeaderMap) -> Result<blake3::Hash> {
    if headers.contains_key(header::COOKIE) || headers.contains_key("mjolnir-blob-proof") {
        return Err(Denied);
    }
    let mut fields = headers.get_all(header::AUTHORIZATION).iter();
    let (scheme, value) = fields
        .next()
        .ok_or(Denied)?
        .to_str()
        .map_err(|_| Denied)?
        .split_once(' ')
        .ok_or(Denied)?;
    if fields.next().is_some() || !scheme.eq_ignore_ascii_case("bearer") {
        return Err(Denied);
    }
    let value = value.strip_prefix("share:").ok_or(Denied)?;
    if value.len() != 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(Denied);
    }
    let mut raw = [0; 32];
    hex::decode_to_slice(value, &mut raw).map_err(|_| Denied)?;
    Ok(digest(&raw))
}

fn digest(secret: &[u8; 32]) -> blake3::Hash {
    blake3::Hasher::new()
        .update(b"mjolnir/blob-share/v1")
        .update(secret)
        .finalize()
}

fn random() -> Result<[u8; 32]> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| Denied)?;
    Ok(bytes)
}

fn signed(value: u64) -> Result<i64> {
    i64::try_from(value).map_err(|_| Denied)
}

fn unix() -> Result<i64> {
    signed(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Denied)?
            .as_secs(),
    )
}

fn connect(path: &Path, provision: bool) -> Result<Connection> {
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    if provision {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let conn = Connection::open_with_flags(path, flags).map_err(|_| Denied)?;
    conn.busy_timeout(Duration::from_millis(250))
        .map_err(|_| Denied)?;
    if provision {
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|_| Denied)?;
    }
    conn.pragma_update(None, "synchronous", "FULL")
        .map_err(|_| Denied)?;
    Ok(conn)
}

fn version(conn: &Connection) -> Result<i64> {
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|_| Denied)
}
