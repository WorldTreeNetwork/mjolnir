// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! One live read: its lease, its reservation and its settlement.

use std::{
    pin::Pin,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, MutexGuard, PoisonError, Weak,
    },
    task::{Context, Poll},
    time::Duration,
};

use axum::body::{Body, Bytes};
use futures_util::{Stream, StreamExt};
use mjolnir_blob_auth::VerifiedRead;
use mjolnir_blob_door::BlobStream;
use mjolnir_blob_ledger::{
    Completion, Error, GrantId, GrantKey, Lease, LeaseRequest, Ledger, ReservationId, Reserve,
    MAX_LEASE_SECS,
};
use tokio::{
    runtime::Handle,
    task::spawn_blocking,
    time::{interval_at, timeout_at, Instant, MissedTickBehavior},
};
use tokio_util::sync::CancellationToken;

use crate::{
    books::{category, Books, Refusal},
    slots::Slot,
    Clock,
};

/// Time between authority checks on an active read. With a healthy ledger a
/// revocation takes effect within this. Without one, the lease runs out.
pub const RENEW_EVERY: Duration = Duration::from_secs(1);
/// A body that nobody has polled for this long loses its lease.
pub const STALL_LIMIT: Duration = Duration::from_secs(30);

static NEXT_AUDIT: AtomicU64 = AtomicU64::new(1);

/// When the current lease ends, on both clocks. Whichever comes first wins, so
/// a wall clock that steps backwards cannot stretch a lease.
#[derive(Clone, Copy)]
struct Deadline {
    unix: u64,
    at: Instant,
}

enum Spend {
    /// No ledger row can exist.
    None,
    /// The row exists, or the ledger could not say.
    Open,
}

type OriginCell = Mutex<Option<BlobStream>>;

pub(crate) struct Session {
    books: Arc<Books>,
    clock: Arc<dyn Clock>,
    read: VerifiedRead,
    key: GrantKey,
    /// Exact body size. Zero for HEAD and for an empty object.
    cost: u64,
    reservation: ReservationId,
    lease: LeaseRequest,
    deadline: Mutex<Deadline>,
    spend: Mutex<Spend>,
    outcome: Mutex<Completion>,
    polled: Mutex<Instant>,
    /// The open storage stream, so that a stopped read releases it even when
    /// the client has stopped polling.
    origin: Mutex<Weak<OriginCell>>,
    stopped: CancellationToken,
    audit: u64,
    _slot: Slot,
}

/// Everything that admission established. See `admit.rs`.
pub(crate) struct Admitted {
    pub read: VerifiedRead,
    pub key: GrantKey,
    pub cost: u64,
    pub reservation: ReservationId,
    pub lease: LeaseRequest,
    pub granted: Granted,
    pub slot: Slot,
}

/// A lease row, and the moment just before it was requested.
pub(crate) struct Granted {
    pub lease: Lease,
    pub asked: Instant,
    pub ttl: u64,
}

/// Ask for as long as the ledger allows, but never past this presentation's
/// own expiry, which attenuation can bring forward of the registered one.
pub(crate) fn lease_ttl(now: u64, expires_at: u64) -> u64 {
    expires_at.saturating_sub(now).min(MAX_LEASE_SECS as u64)
}

pub(crate) fn unix(value: u64) -> Result<i64, Error> {
    i64::try_from(value).map_err(|_| Error::Overflow)
}

/// Compare the signed parent and epoch with the register, and require every
/// ancestor to be live.
pub(crate) fn check_grant(
    ledger: &mut Ledger,
    key: &GrantKey,
    read: &VerifiedRead,
    now: u64,
) -> Result<(), Error> {
    let parent = read.parent_grant_id.as_deref().map(GrantId::parse);
    ledger.check_grant(
        key,
        parent.transpose()?.as_ref(),
        unix(read.epoch)?,
        unix(now)?,
    )
}

fn deadline(granted: &Granted) -> Result<Deadline, Error> {
    Ok(Deadline {
        unix: u64::try_from(granted.lease.expires_at).map_err(|_| Error::Overflow)?,
        at: granted.asked + Duration::from_secs(granted.ttl),
    })
}

/// Each guarded value is replaced whole, so a poisoned lock is still valid.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
    pub(crate) fn start(
        books: Arc<Books>,
        clock: Arc<dyn Clock>,
        admitted: Admitted,
        stopped: CancellationToken,
    ) -> Result<Arc<Self>, Refusal> {
        let session = Arc::new(Self {
            books,
            clock,
            deadline: Mutex::new(deadline(&admitted.granted)?),
            read: admitted.read,
            key: admitted.key,
            cost: admitted.cost,
            reservation: admitted.reservation,
            lease: admitted.lease,
            spend: Mutex::new(Spend::None),
            outcome: Mutex::new(Completion::Disconnected),
            polled: Mutex::new(Instant::now()),
            origin: Mutex::default(),
            stopped,
            audit: NEXT_AUDIT.fetch_add(1, Ordering::Relaxed),
            _slot: admitted.slot,
        });
        tokio::spawn(keep_alive(Arc::downgrade(&session)));
        tracing::info!(
            audit = session.audit,
            bytes = session.cost,
            "private read admitted"
        );
        Ok(session)
    }

    pub(crate) fn read(&self) -> &VerifiedRead {
        &self.read
    }

    pub(crate) fn cost(&self) -> u64 {
        self.cost
    }

    /// True while bytes may leave. Checked immediately before each release.
    pub(crate) fn live(&self) -> bool {
        let deadline = *lock(&self.deadline);
        let now = self.clock.unix();
        !self.stopped.is_cancelled()
            && now < deadline.unix
            && now < self.read.expires_at
            && Instant::now() < deadline.at
    }

    pub(crate) fn reserved(&self) -> bool {
        matches!(*lock(&self.spend), Spend::Open)
    }

    /// Reserve the whole body once. Zero-cost responses hold no reservation.
    ///
    /// The blocking closure owns a reference, so if the client leaves while
    /// it runs, the row it creates is still settled when the session drops.
    pub(crate) async fn reserve(self: &Arc<Self>) -> bool {
        if self.cost == 0 || self.reserved() {
            return self.live();
        }
        let session = self.clone();
        let result = spawn_blocking(move || session.reserve_now()).await;
        match result {
            Ok(Ok(())) => self.live(),
            Ok(Err(error)) => {
                tracing::info!(
                    audit = self.audit,
                    decision = category(&error),
                    "private read refused"
                );
                false
            }
            Err(_) => false,
        }
    }

    fn reserve_now(&self) -> Result<(), Error> {
        self.books.with(|ledger| {
            if !self.live() {
                return Err(Error::LeaseExpired);
            }
            let now = self.clock.unix();
            check_grant(ledger, &self.key, &self.read, now)?;
            *lock(&self.spend) = Spend::Open;
            let result = ledger.reserve_attenuated(
                &Reserve {
                    key: self.key.clone(),
                    reservation_id: self.reservation.clone(),
                    bytes: unix(self.cost)?,
                    now: unix(now)?,
                },
                unix(self.read.budget)?,
            );
            // A storage error can follow a commit. Anything else wrote nothing.
            if matches!(&result, Err(error) if !matches!(error, Error::Unavailable(_))) {
                *lock(&self.spend) = Spend::None;
            }
            result.map(drop)
        })
    }

    fn renew_now(&self) -> Result<(), Error> {
        let granted = self.books.with(|ledger| {
            let now = self.clock.unix();
            let ttl = lease_ttl(now, self.read.expires_at);
            if ttl == 0 {
                return Err(Error::LeaseExpired);
            }
            check_grant(ledger, &self.key, &self.read, now)?;
            let asked = Instant::now();
            let lease = ledger.renew_lease(&LeaseRequest {
                now: unix(now)?,
                ttl_secs: unix(ttl)?,
                ..self.lease.clone()
            })?;
            Ok(Granted { lease, asked, ttl })
        })?;
        *lock(&self.deadline) = deadline(&granted)?;
        Ok(())
    }

    /// End the read now. Wakes a waiting body and closes the storage stream.
    fn stop(&self, reason: &'static str) {
        self.conclude(Completion::Ambiguous);
        self.stopped.cancel();
        if let Some(cell) = lock(&self.origin).upgrade() {
            lock(&cell).take();
        }
        tracing::info!(
            audit = self.audit,
            decision = reason,
            "private read stopped"
        );
    }

    /// The first conclusion stands. `Disconnected` is what a silent drop means.
    pub(crate) fn conclude(&self, completion: Completion) {
        let mut outcome = lock(&self.outcome);
        if *outcome == Completion::Disconnected {
            *outcome = completion;
        }
    }

    /// Tie a storage stream to this session.
    pub(crate) fn guard(self: &Arc<Self>, stream: BlobStream) -> BlobStream {
        let cell = Arc::new(Mutex::new(Some(stream)));
        *lock(&self.origin) = Arc::downgrade(&cell);
        Box::pin(Origin {
            cell,
            session: self.clone(),
        })
    }

    /// Release body chunks only under a live lease, and settle at the end.
    pub(crate) fn deliver(self: Arc<Self>, body: Body) -> Body {
        let session = self;
        let released: BlobStream = Box::pin(async_stream::try_stream! {
            let mut remaining = session.cost;
            let mut body = body.into_data_stream();
            loop {
                *lock(&session.polled) = Instant::now();
                let next = tokio::select! {
                    biased;
                    () = session.stopped.cancelled() => None,
                    next = body.next() => next,
                };
                let chunk: Bytes = match next {
                    Some(Ok(chunk)) if session.live() && chunk.len() as u64 <= remaining => chunk,
                    // Lost authority, a failed origin, or a body of the wrong size.
                    _ => {
                        session.conclude(Completion::Ambiguous);
                        Err(std::io::Error::other("private read ended early"))?
                    }
                };
                remaining -= chunk.len() as u64;
                if remaining == 0 {
                    session.conclude(Completion::Delivered);
                    drop(body);
                    drop(session);
                    yield chunk;
                    break;
                }
                yield chunk;
            }
        });
        Body::from_stream(released)
    }
}

impl Drop for Session {
    /// Charges the whole reservation, whatever was delivered. If this cannot
    /// run, the row stays outstanding and still counts against every ceiling.
    fn drop(&mut self) {
        if !self.reserved() {
            return;
        }
        let books = self.books.clone();
        let reservation = self.reservation.clone();
        let completion = *lock(&self.outcome);
        let now = i64::try_from(self.clock.unix()).unwrap_or(i64::MAX);
        let (audit, bytes) = (self.audit, self.cost);
        let settle = move || {
            match books.with(|ledger| ledger.settle(&reservation, completion, now)) {
                Ok(_) => tracing::info!(audit, bytes, ?completion, "private read settled"),
                // The uncertain reserve had written nothing.
                Err(Error::ReservationMissing) => {}
                Err(error) => {
                    tracing::error!(audit, bytes, reason = category(&error), "settle failed")
                }
            }
        };
        match Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn_blocking(settle)),
            Err(_) => settle(),
        }
    }
}

struct Origin {
    cell: Arc<OriginCell>,
    session: Arc<Session>,
}

impl Stream for Origin {
    type Item = std::io::Result<Bytes>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let mut cell = lock(&self.cell);
        match cell.as_mut() {
            Some(stream) if !self.session.stopped.is_cancelled() => stream.as_mut().poll_next(cx),
            _ => Poll::Ready(Some(Err(std::io::Error::other("private read stopped")))),
        }
    }
}

/// Renew on a timer, independent of the client and of storage progress.
async fn keep_alive(session: Weak<Session>) {
    let mut tick = interval_at(Instant::now() + RENEW_EVERY, RENEW_EVERY);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let Some(session) = session.upgrade() else {
            return;
        };
        if session.stopped.is_cancelled() {
            return;
        }
        if lock(&session.polled).elapsed() >= STALL_LIMIT {
            return session.stop("client stalled");
        }
        let ends = lock(&session.deadline).at;
        let renewing = session.clone();
        let renewal = spawn_blocking(move || renewing.renew_now());
        match timeout_at(ends, renewal).await {
            // An outage is survivable only for the rest of the current lease.
            Ok(Ok(Ok(()) | Err(Error::Unavailable(_)))) if session.live() => {}
            Ok(Ok(Err(error))) => return session.stop(category(&error)),
            _ => return session.stop("lease ran out"),
        }
    }
}
