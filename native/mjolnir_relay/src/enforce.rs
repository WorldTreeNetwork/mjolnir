//! Owner-book enforcement for phase `owner_book`. Default off.
//!
//! One [`OwnerBook`] and one [`PermitIssuer`] per process. WebTransport and Iroh
//! share them:
//!
//! - Setup: [`Enforcer::open`] takes the owner session slot and one root lease
//!   before SETUP OK. The returned hold releases both exactly once when it drops.
//!   WebTransport moves it into `supervise`. Iroh keeps it for `run`.
//! - Payload and pulls: each admitted session gets a stats session whose account
//!   is a [`Enforcer::handle`]. The runtime calls [`Reserve`] with that handle.
//!   A `None` reserve or a refused pull is handled by the runtime: it aborts only
//!   the offending session, or ends only that request with `Unauthorized`.
//!
//! The handle is opaque. Its high half is the book account for the full 32-byte
//! owner. Its low half names the verified root in a per-owner table of at most
//! [`ROOT_SLOTS`] digests, so a reserve charges the root that session was granted.
//! Two live rooms of one owner do not credit each other. A name the table could
//! not keep charges the owner and the retained aggregate (collapsed).
//!
//! Receipts map through a fixed table of [`LIVE_RECEIPTS_PROCESS`] rows. A row
//! keeps a front cursor (settled prefix) and an end that moves back when the
//! writer releases bytes it never took. Park takes exactly what is between.
//! No row grows, and a row is freed when the book receipt is gone.
//!
//! Not here: snapshot export, restart generations, operator enable.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use moq_net::stats::{Flow, IssuerId, Notice, Permit, PermitIssuer, Reserve};
use moq_relay::{AdmitFail, AdmitRoot, SetupHold};
use sha2::{Digest, Sha256};

use crate::admission::{owner_of_root, BookCaps, Limits, Mode};
use crate::owner_book::{
    Direction, OwnerBook, RootBytes, RootHandle, RootOpen, Totals, LIVE_RECEIPTS_PROCESS, ROOT_BYTES,
    ROOT_SLOTS,
};

const SLOT_BITS: u32 = 13;
const SLOT_MASK: u32 = (1 << SLOT_BITS) - 1;
const EPOCH_MASK: u32 = u32::MAX >> SLOT_BITS;
const _: () = assert!(LIVE_RECEIPTS_PROCESS == 1 << SLOT_BITS);

/// What the process does for phase `owner_book`.
pub enum Enforcement {
    /// Flag off, or `mint_iroh`, or another phase. Behaviour is unchanged.
    Baseline,
    /// Phase `owner_book` was named and cannot run: every new session is refused.
    Closed,
    /// Phase `owner_book` with a valid configuration.
    Book(Arc<Enforcer>),
}

impl Enforcement {
    pub fn from_limits(limits: &Limits) -> Self {
        if limits.mode == Mode::OwnerBook {
            return match Enforcer::start(limits) {
                Some(enforcer) => Self::Book(enforcer),
                None => Self::Closed,
            };
        }
        if limits.owner_book_closed {
            return Self::Closed;
        }
        Self::Baseline
    }

    /// Setup callback that refuses every session. Used for [`Self::Closed`].
    pub fn refuse_all() -> AdmitRoot {
        Arc::new(|_root: &str| Err(AdmitFail::Other))
    }
}

#[derive(Clone, Copy)]
struct Bridge {
    used: bool,
    epoch: u32,
    /// The session handle stamped on the receipt.
    handle: u64,
    account: u64,
    book_id: u64,
    generation: u64,
    flow: Flow,
    start: u64,
    /// Length the permit was issued with.
    len: u64,
    /// Settled through here.
    cursor: u64,
    /// Original end less every tail already released.
    end: u64,
}

impl Bridge {
    const EMPTY: Self = Self {
        used: false,
        epoch: 0,
        handle: 0,
        account: 0,
        book_id: 0,
        generation: 0,
        flow: Flow::Ingress,
        start: 0,
        len: 0,
        cursor: 0,
        end: 0,
    };
}

struct Name {
    serial: u32,
    digest: [u8; 32],
    /// One entry per live setup hold that got a lease on this root.
    leases: Vec<RootHandle>,
    /// Live setup holds whose open collapsed.
    collapsed: u32,
}

impl Name {
    fn idle(&self) -> bool {
        self.leases.is_empty() && self.collapsed == 0
    }
}

#[derive(Default)]
struct Owner {
    owner: Option<[u8; 32]>,
    sessions: u32,
    pulls: u32,
    next_serial: u32,
    names: Vec<Name>,
}

struct State {
    bridges: Box<[Bridge]>,
    free: Vec<u32>,
    /// Indexed by book account. Accounts are `1..=max_owners` within a generation.
    owners: Box<[Owner]>,
}

pub struct Enforcer {
    book: OwnerBook,
    issuer: PermitIssuer,
    caps: BookCaps,
    max_sessions: u32,
    generation: u64,
    started: Instant,
    #[cfg(test)]
    clock: Mutex<Option<u64>>,
    state: Mutex<State>,
}

/// Read-only counters for one owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerView {
    pub sessions: u32,
    pub pulls: u32,
    pub totals: Totals,
    pub ingress_residue: u64,
    pub egress_residue: u64,
    pub retained: RootBytes,
    pub rooms_collapsed: u64,
}

impl Enforcer {
    /// `None` unless `limits` is a valid phase `owner_book`. A caller that named
    /// that phase treats `None` as closed, never as off.
    pub fn start(limits: &Limits) -> Option<Arc<Self>> {
        if limits.mode != Mode::OwnerBook {
            return None;
        }
        let caps = limits.owner_book?;
        let max_sessions = u32::try_from(limits.max_sessions).ok().filter(|n| (1..=64).contains(n))?;
        if caps.max_pulls == 0 || u32::try_from(caps.max_pulls).is_err() {
            return None;
        }
        let book = OwnerBook::with_owner_cap(limits.max_owners, 1).ok()?;
        book.set_enforcing(true).ok()?;
        let generation = book.generation().ok()?;
        let mut owners = Vec::with_capacity(limits.max_owners + 1);
        owners.resize_with(limits.max_owners + 1, Owner::default);
        Some(Arc::new(Self {
            book,
            issuer: PermitIssuer::new(),
            caps,
            max_sessions,
            generation,
            started: Instant::now(),
            #[cfg(test)]
            clock: Mutex::new(None),
            state: Mutex::new(State {
                bridges: vec![Bridge::EMPTY; LIVE_RECEIPTS_PROCESS].into_boxed_slice(),
                free: (0..LIVE_RECEIPTS_PROCESS as u32).rev().collect(),
                owners: owners.into_boxed_slice(),
            }),
        }))
    }

    /// Process-wide WebTransport hooks: the payload observer and the verified
    /// root map. Call once, before the relay accepts. Setup goes through
    /// [`Self::admit_root`] on the cluster, and Iroh takes this enforcer itself.
    pub fn install_runtime(self: &Arc<Self>) {
        moq_relay::install_observer(Arc::clone(self) as Arc<dyn Reserve>);
        moq_relay::set_account_of(self.account_of());
    }

    pub fn account_of(self: &Arc<Self>) -> Arc<dyn Fn(&str) -> Option<u64> + Send + Sync> {
        let enforcer = Arc::clone(self);
        Arc::new(move |root: &str| enforcer.handle(root))
    }

    pub fn admit_root(self: &Arc<Self>) -> AdmitRoot {
        let enforcer = Arc::clone(self);
        Arc::new(move |root: &str| enforcer.open(root))
    }

    /// A stats session that reserves through this book for the verified `root`.
    /// `None` refuses the session: no synthetic account is invented.
    pub fn stats_session(self: &Arc<Self>, root: &str) -> Option<moq_net::stats::Session> {
        let handle = self.handle(root)?;
        Some(moq_net::stats::Session::observer_account(Arc::clone(self) as Arc<dyn Reserve>, handle))
    }

    fn now(&self) -> u64 {
        #[cfg(test)]
        if let Some(now) = *self.clock.lock().unwrap_or_else(std::sync::PoisonError::into_inner) {
            return now;
        }
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    #[cfg(test)]
    fn set_now(&self, now_ms: u64) {
        *self.clock.lock().unwrap() = Some(now_ms);
    }

    /// A poisoned table fails closed: no reserve, no pull, no new session.
    fn state(&self) -> Option<MutexGuard<'_, State>> {
        self.state.lock().ok()
    }

    /// The book account for a verified root, admitting the owner and setting its
    /// rates once. Called with the state lock held.
    fn ensure_owner(&self, state: &mut State, owner: [u8; 32]) -> Option<u64> {
        let account = self.book.admit(&owner).ok()?;
        let row = state.owners.get_mut(usize::try_from(account).ok()?)?;
        if row.owner.is_none() {
            let now = self.now();
            self.book
                .set_rate(account, Direction::Ingress, now, self.caps.ingress_bps, self.caps.ingress_capacity)
                .ok()?;
            self.book
                .set_rate(account, Direction::Egress, now, self.caps.egress_bps, self.caps.egress_capacity)
                .ok()?;
            row.owner = Some(owner);
        } else if row.owner != Some(owner) {
            return None;
        }
        Some(account)
    }

    /// Serial for `digest` in this owner's name table, or 0 when the table is
    /// full of names with live sessions. Serials are not reused.
    fn intern(row: &mut Owner, digest: [u8; 32]) -> u32 {
        if let Some(name) = row.names.iter().find(|name| name.digest == digest) {
            return name.serial;
        }
        let Some(serial) = row.next_serial.checked_add(1) else {
            return 0;
        };
        let fresh = Name { serial, digest, leases: Vec::new(), collapsed: 0 };
        if row.names.len() < ROOT_SLOTS {
            row.names.push(fresh);
        } else if let Some(idle) = row.names.iter().position(Name::idle) {
            row.names[idle] = fresh;
        } else {
            return 0;
        }
        row.next_serial = serial;
        serial
    }

    /// Opaque session account for a verified root. See the module docs.
    pub fn handle(&self, root: &str) -> Option<u64> {
        let owner = verified_owner(root)?;
        let mut state = self.state()?;
        let account = self.ensure_owner(&mut state, owner)?;
        let row = state.owners.get_mut(usize::try_from(account).ok()?)?;
        let serial = Self::intern(row, digest(root));
        Some((account << 32) | u64::from(serial))
    }

    /// Session slot and root lease for a verified root. The hold's drop releases
    /// both. No payload is reserved here.
    pub fn open(self: &Arc<Self>, root: &str) -> Result<Box<dyn SetupHold>, AdmitFail> {
        let owner = verified_owner(root).ok_or(AdmitFail::Other)?;
        let mut state = self.state().ok_or(AdmitFail::Other)?;
        let account = self.ensure_owner(&mut state, owner).ok_or(AdmitFail::Other)?;
        let index = usize::try_from(account).map_err(|_| AdmitFail::Other)?;
        if state.owners.get(index).ok_or(AdmitFail::Other)?.sessions >= self.max_sessions {
            return Err(AdmitFail::SessionsFull);
        }
        self.book.open_session(account).map_err(|_| AdmitFail::SessionsFull)?;
        let opened = match self.book.open_root(account, root.as_bytes()) {
            Ok(opened) => opened,
            Err(_) => {
                let _ = self.book.close_session(account);
                return Err(AdmitFail::Other);
            }
        };
        let name = digest(root);
        let row = &mut state.owners[index];
        let serial = Self::intern(row, name);
        if let Some(entry) = row.names.iter_mut().find(|entry| serial != 0 && entry.serial == serial) {
            match opened {
                RootOpen::Lease(handle) => entry.leases.push(handle),
                RootOpen::Collapsed { .. } => entry.collapsed += 1,
            }
        }
        row.sessions += 1;
        drop(state);
        Ok(Box::new(SessionHold {
            enforcer: Arc::clone(self),
            account,
            name,
            opened: Some(opened),
        }))
    }

    /// Read-only counters for `owner` (base58 text). `None` before its first session.
    pub fn owner_view(&self, owner: &str) -> Option<OwnerView> {
        let bytes: [u8; 32] = bs58::decode(owner).into_vec().ok()?.try_into().ok()?;
        let state = self.state()?;
        let account = state.owners.iter().position(|row| row.owner == Some(bytes))?;
        let row = &state.owners[account];
        let account = account as u64;
        Some(OwnerView {
            sessions: row.sessions,
            pulls: row.pulls,
            totals: self.book.totals(account).ok()?,
            ingress_residue: self.book.residue(account, Direction::Ingress).ok()?,
            egress_residue: self.book.residue(account, Direction::Egress).ok()?,
            retained: self.book.retained_bytes(account).ok()?,
            rooms_collapsed: self.book.rooms_collapsed(account).ok()?,
        })
    }

    /// Completed bytes for one remembered root, or `None` if it has no slot.
    pub fn root_bytes(&self, root: &str) -> Option<RootBytes> {
        let account = self.known_account(root)?;
        self.book.root_bytes(account, root.as_bytes()).ok()?
    }

    /// Live leases on one remembered root.
    pub fn root_sessions(&self, root: &str) -> Option<u32> {
        let account = self.known_account(root)?;
        self.book.root_sessions(account, root.as_bytes()).ok()?
    }

    fn known_account(&self, root: &str) -> Option<u64> {
        let owner = verified_owner(root)?;
        let state = self.state()?;
        state.owners.iter().position(|row| row.owner == Some(owner)).map(|n| n as u64)
    }

    /// Book account and the charge for one session handle. A name without a live
    /// lease, or serial 0, charges the owner and the retained aggregate.
    fn charge(&self, state: &State, handle: u64) -> Option<(u64, RootOpen)> {
        let account = handle >> 32;
        let serial = (handle & u64::from(u32::MAX)) as u32;
        let row = state.owners.get(usize::try_from(account).ok()?)?;
        row.owner?;
        let collapsed = RootOpen::Collapsed { process_generation: self.generation, account };
        let open = row
            .names
            .iter()
            .find(|name| serial != 0 && name.serial == serial)
            .and_then(|name| name.leases.first().copied())
            .map_or(collapsed, RootOpen::Lease);
        Some((account, open))
    }

    fn free_bridge(state: &mut State, index: usize) {
        let bridge = &mut state.bridges[index];
        bridge.used = false;
        bridge.epoch = bridge.epoch.wrapping_add(1) & EPOCH_MASK;
        state.free.push(index as u32);
    }

    /// Apply one notice. A notice that does not match its row is dropped: it does
    /// not settle, refund, or park anything.
    fn observe(&self, notice: Notice, kind: Kind) {
        let receipt = notice.receipt();
        if receipt.issuer() != self.issuer.id() {
            return;
        }
        let amount = notice.amount();
        let packed = receipt.slot();
        let index = (packed & SLOT_MASK) as usize;
        let epoch = packed >> SLOT_BITS;
        let Some(mut state) = self.state() else {
            return;
        };
        let Some(bridge) = state.bridges.get(index).copied() else {
            return;
        };
        if !bridge.used
            || bridge.epoch != epoch
            || receipt.account() != bridge.handle
            || receipt.generation() != bridge.generation
            || receipt.range() != bridge.start
            || receipt.len() != bridge.len
            || receipt.flow() != bridge.flow
        {
            return;
        }
        let open = bridge.end - bridge.cursor;
        if amount == 0 || amount > open {
            return;
        }
        let now = self.now();
        let (account, id, generation) = (bridge.account, bridge.book_id, bridge.generation);
        let done = match kind {
            Kind::Settle => {
                if self.book.settle(account, id, generation, bridge.cursor, amount).is_err() {
                    return;
                }
                state.bridges[index].cursor += amount;
                amount == open
            }
            Kind::Release => {
                if self.book.release_tail(account, id, generation, amount, now).is_err() {
                    return;
                }
                state.bridges[index].end -= amount;
                amount == open
            }
            Kind::Park => {
                if amount != open || self.book.retire(account, id, generation, bridge.cursor, amount).is_err() {
                    return;
                }
                true
            }
        };
        if done {
            Self::free_bridge(&mut state, index);
        }
    }
}

enum Kind {
    Settle,
    Release,
    Park,
}

struct SessionHold {
    enforcer: Arc<Enforcer>,
    account: u64,
    name: [u8; 32],
    /// Taken on drop, so the lease and the session slot close once.
    opened: Option<RootOpen>,
}

impl SetupHold for SessionHold {}

impl Drop for SessionHold {
    fn drop(&mut self) {
        let Some(opened) = self.opened.take() else {
            return;
        };
        let enforcer = &self.enforcer;
        let mut state = match enforcer.state.lock() {
            Ok(state) => state,
            Err(poisoned) => poisoned.into_inner(),
        };
        let _ = enforcer.book.close_session(self.account);
        if let RootOpen::Lease(handle) = opened {
            let _ = enforcer.book.close_root(handle);
        }
        let Some(row) = usize::try_from(self.account).ok().and_then(|n| state.owners.get_mut(n)) else {
            return;
        };
        row.sessions = row.sessions.saturating_sub(1);
        if let Some(name) = row.names.iter_mut().find(|name| name.digest == self.name) {
            match opened {
                RootOpen::Lease(handle) => {
                    if let Some(pos) = name.leases.iter().position(|lease| *lease == handle) {
                        name.leases.remove(pos);
                    }
                }
                RootOpen::Collapsed { .. } => name.collapsed = name.collapsed.saturating_sub(1),
            }
        }
    }
}

impl Reserve for Enforcer {
    fn issuer(&self) -> IssuerId {
        self.issuer.id()
    }

    fn reserve(&self, handle: u64, range: u64, len: u64, flow: Flow) -> Option<Permit> {
        if len == 0 {
            return None;
        }
        let direction = match flow {
            Flow::Ingress | Flow::DatagramIngress => Direction::Ingress,
            Flow::Egress | Flow::DatagramEgress => Direction::Egress,
        };
        let end = range.checked_add(len)?;
        let mut state = self.state()?;
        let (account, open) = self.charge(&state, handle)?;
        // Claim the translation row first. A full table refuses before the book
        // holds anything, so no book receipt is left without a row.
        let index = state.free.pop()? as usize;
        let book_id = match self.book.reserve_root(account, direction, range, len, self.now(), open) {
            Ok(id) => id,
            Err(_) => {
                state.free.push(index as u32);
                return None;
            }
        };
        let epoch = state.bridges[index].epoch;
        state.bridges[index] = Bridge {
            used: true,
            epoch,
            handle,
            account,
            book_id,
            generation: self.generation,
            flow,
            start: range,
            len,
            cursor: range,
            end,
        };
        let packed = (epoch << SLOT_BITS) | index as u32;
        Some(self.issuer.issue(packed, self.generation, handle, range, len, flow))
    }

    fn commit(&self, notice: Notice) {
        self.observe(notice, Kind::Settle);
    }

    fn settle(&self, notice: Notice) {
        self.observe(notice, Kind::Settle);
    }

    fn release(&self, notice: Notice) {
        self.observe(notice, Kind::Release);
    }

    fn park(&self, notice: Notice) {
        self.observe(notice, Kind::Park);
    }

    fn begin_pull(&self, handle: u64) -> bool {
        let Some(mut state) = self.state() else {
            return false;
        };
        let Some(row) = usize::try_from(handle >> 32).ok().and_then(|n| state.owners.get_mut(n)) else {
            return false;
        };
        if row.owner.is_none() || row.pulls as usize >= self.caps.max_pulls {
            return false;
        }
        row.pulls += 1;
        true
    }

    fn end_pull(&self, handle: u64) {
        let mut state = match self.state.lock() {
            Ok(state) => state,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(row) = usize::try_from(handle >> 32).ok().and_then(|n| state.owners.get_mut(n)) {
            row.pulls = row.pulls.saturating_sub(1);
        }
    }
}

/// The canonical 32-byte owner of a verified root, or `None`. The root must be
/// `t/<owner>` or below it, non-empty, and at most [`ROOT_BYTES`].
fn verified_owner(root: &str) -> Option<[u8; 32]> {
    if root.is_empty() || root.len() > ROOT_BYTES {
        return None;
    }
    let (owner, _kind) = owner_of_root(root).ok()?;
    bs58::decode(owner).into_vec().ok()?.try_into().ok()
}

fn digest(root: &str) -> [u8; 32] {
    Sha256::digest(root.as_bytes()).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owner_book::FlowBytes;

    fn limits(sessions: &str, pulls: &str, owners: &str) -> Limits {
        Limits::owner_book_from(&[
            ("MJOLNIR_RELAY_MINT_PER_MIN", "120"),
            ("MJOLNIR_RELAY_MINT_FAIL_PER_MIN", "60"),
            ("MJOLNIR_RELAY_MINT_FAIL_BURST", "10"),
            ("MJOLNIR_RELAY_MINT_INFLIGHT", "4"),
            ("MJOLNIR_RELAY_MINT_INFLIGHT_GLOBAL", "32"),
            ("MJOLNIR_RELAY_MAX_OWNERS", owners),
            ("MJOLNIR_RELAY_MAX_SESSIONS", sessions),
            ("MJOLNIR_RELAY_MAX_PULLS", pulls),
            // 1000 bytes per second, 8000 byte burst.
            ("MJOLNIR_RELAY_INGRESS_BPS", "8000"),
            ("MJOLNIR_RELAY_EGRESS_BPS", "8000"),
            ("MJOLNIR_RELAY_BURST_MS", "8000"),
            ("MJOLNIR_RELAY_ROOM_BREAKOUT", "64"),
        ])
    }

    fn owner(byte: u8) -> String {
        bs58::encode([byte; 32]).into_string()
    }

    fn root(byte: u8, name: &str) -> String {
        format!("t/{}/{}", owner(byte), name)
    }

    fn enforcer(sessions: &str) -> Arc<Enforcer> {
        let enforcer = Enforcer::start(&limits(sessions, "2", "16")).expect("phase");
        enforcer.set_now(0);
        enforcer
    }

    fn notice(permit: &mut Permit, len: u64) -> Notice {
        permit.notice(len).expect("notice")
    }

    fn totals(enforcer: &Enforcer, byte: u8) -> Totals {
        enforcer.owner_view(&owner(byte)).unwrap().totals
    }

    #[test]
    fn ingress_commit_and_egress_prefix_then_tail() {
        let enforcer = enforcer("2");
        let room = root(1, "room");
        let hold = enforcer.open(&room).unwrap();
        let handle = enforcer.handle(&room).unwrap();
        let mut ingress = enforcer.reserve(handle, 0, 100, Flow::Ingress).unwrap();
        enforcer.commit(notice(&mut ingress, 100));
        let mut egress = enforcer.reserve(handle, 10, 100, Flow::Egress).unwrap();
        enforcer.settle(notice(&mut egress, 40));
        enforcer.release(notice(&mut egress, 60));
        let totals = totals(&enforcer, 1);
        assert!(totals.conserved());
        assert_eq!((totals.settled, totals.terminally_released, totals.live_outstanding), (140, 60, 0));
        let bytes = enforcer.root_bytes(&room).unwrap();
        assert_eq!(bytes.ingress, FlowBytes { settled: 100, released: 0, parked: 0 });
        assert_eq!(bytes.egress, FlowBytes { settled: 40, released: 60, parked: 0 });
        drop(hold);
        assert_eq!(enforcer.root_sessions(&room), Some(0));
        assert_eq!(enforcer.state().unwrap().free.len(), LIVE_RECEIPTS_PROCESS);
    }

    /// `Writer::drop` order: delivered prefix, unwritten tail, written middle parked.
    #[test]
    fn cancelled_writer_releases_the_tail_and_parks_the_middle() {
        let enforcer = enforcer("2");
        let room = root(1, "room");
        let _hold = enforcer.open(&room).unwrap();
        let handle = enforcer.handle(&room).unwrap();
        let mut permit = enforcer.reserve(handle, 0, 100, Flow::Egress).unwrap();
        enforcer.settle(notice(&mut permit, 20));
        enforcer.release(notice(&mut permit, 50));
        let mid = totals(&enforcer, 1);
        assert!(mid.conserved());
        assert_eq!((mid.terminally_released, mid.live_outstanding), (50, 30));
        enforcer.settle(notice(&mut permit, 10));
        enforcer.park(notice(&mut permit, 20));
        let done = totals(&enforcer, 1);
        assert!(done.conserved());
        assert_eq!(
            (done.settled, done.terminally_released, done.parked_debt, done.live_outstanding),
            (30, 50, 20, 0)
        );
        assert_eq!(enforcer.root_bytes(&room).unwrap().egress, FlowBytes { settled: 30, released: 50, parked: 20 });
        assert_eq!(enforcer.state().unwrap().free.len(), LIVE_RECEIPTS_PROCESS);
    }

    #[test]
    fn foreign_stale_and_mismatched_notices_change_nothing() {
        let enforcer = enforcer("2");
        let room = root(1, "room");
        let _hold = enforcer.open(&room).unwrap();
        let handle = enforcer.handle(&room).unwrap();
        let mut permit = enforcer.reserve(handle, 0, 50, Flow::Egress).unwrap();
        let before = totals(&enforcer, 1);
        let foreign = PermitIssuer::new();
        let slot = permit.receipt().slot();
        let mut forged = foreign.issue(slot, enforcer.generation, handle, 0, 50, Flow::Egress);
        enforcer.settle(forged.notice(50).unwrap());
        let mut wrong_gen = enforcer.issuer.issue(slot, enforcer.generation + 1, handle, 0, 50, Flow::Egress);
        enforcer.settle(wrong_gen.notice(50).unwrap());
        let mut wrong_range = enforcer.issuer.issue(slot, enforcer.generation, handle, 1, 50, Flow::Egress);
        enforcer.settle(wrong_range.notice(50).unwrap());
        let mut wrong_flow = enforcer.issuer.issue(slot, enforcer.generation, handle, 0, 50, Flow::Ingress);
        enforcer.settle(wrong_flow.notice(50).unwrap());
        let mut wrong_epoch =
            enforcer.issuer.issue(slot + (1 << SLOT_BITS), enforcer.generation, handle, 0, 50, Flow::Egress);
        enforcer.settle(wrong_epoch.notice(50).unwrap());
        let mut wrong_handle = enforcer.issuer.issue(slot, enforcer.generation, handle + 1, 0, 50, Flow::Egress);
        enforcer.settle(wrong_handle.notice(50).unwrap());
        // Park must name exactly the open span.
        enforcer.park(notice(&mut permit, 10));
        assert_eq!(totals(&enforcer, 1), before);
        enforcer.settle(notice(&mut permit, 40));
        assert_eq!(totals(&enforcer, 1).settled, 40);
        assert_eq!(totals(&enforcer, 1).live_outstanding, 10);
        // A freed row's next epoch does not accept the old permit's notices.
        let mut done = enforcer.reserve(handle, 0, 5, Flow::Ingress).unwrap();
        enforcer.commit(notice(&mut done, 5));
        let mut reused = enforcer.reserve(handle, 0, 5, Flow::Ingress).unwrap();
        assert_eq!(reused.receipt().slot() & SLOT_MASK, done.receipt().slot() & SLOT_MASK);
        assert_ne!(reused.receipt().slot(), done.receipt().slot());
        enforcer.commit(notice(&mut reused, 5));
    }

    #[test]
    fn over_rate_refuses_only_that_owner_and_refills() {
        let enforcer = enforcer("2");
        let a = enforcer.open(&root(1, "room")).unwrap();
        let b = enforcer.open(&root(2, "room")).unwrap();
        let handle_a = enforcer.handle(&root(1, "room")).unwrap();
        let handle_b = enforcer.handle(&root(2, "room")).unwrap();
        let mut full = enforcer.reserve(handle_a, 0, 8_000, Flow::Ingress).unwrap();
        enforcer.commit(notice(&mut full, 8_000));
        assert!(enforcer.reserve(handle_a, 8_000, 1, Flow::Ingress).is_none());
        let mut other = enforcer.reserve(handle_b, 0, 4, Flow::Ingress).unwrap();
        enforcer.commit(notice(&mut other, 4));
        assert_eq!(totals(&enforcer, 2).settled, 4);
        // 1000 bytes per second: 1.5 s refills 1500 bytes.
        enforcer.set_now(1_500);
        assert!(enforcer.reserve(handle_a, 8_000, 1_501, Flow::Ingress).is_none());
        let mut later = enforcer.reserve(handle_a, 8_000, 1_500, Flow::Ingress).unwrap();
        enforcer.commit(notice(&mut later, 1_500));
        assert!(totals(&enforcer, 1).conserved());
        drop(a);
        drop(b);
    }

    #[test]
    fn session_cap_is_per_owner_and_reconnect_reuses_the_account() {
        let enforcer = enforcer("1");
        let first = enforcer.open(&root(1, "room")).unwrap();
        assert!(matches!(enforcer.open(&root(1, "other")), Err(AdmitFail::SessionsFull)));
        assert_eq!(enforcer.owner_view(&owner(1)).unwrap().totals.reserved, 0);
        let other_owner = enforcer.open(&root(2, "room")).unwrap();
        let handle = enforcer.handle(&root(1, "room")).unwrap();
        drop(first);
        assert_eq!(enforcer.owner_view(&owner(1)).unwrap().sessions, 0);
        let again = enforcer.open(&root(1, "room")).unwrap();
        assert_eq!(enforcer.handle(&root(1, "room")).unwrap(), handle);
        assert_eq!(enforcer.root_sessions(&root(1, "room")), Some(1));
        drop(again);
        drop(other_owner);
        assert_eq!(enforcer.root_sessions(&root(1, "room")), Some(0));
    }

    #[test]
    fn owner_cap_and_unverified_roots_fail_closed() {
        let enforcer = Enforcer::start(&limits("4", "2", "1")).unwrap();
        assert!(enforcer.open(&root(1, "room")).is_ok());
        assert!(matches!(enforcer.open(&root(2, "room")), Err(AdmitFail::Other)));
        assert!(enforcer.handle(&root(2, "room")).is_none());
        for bad in ["", "t", "x/abc", "t/notbase58!/room", "t/abc/room", "t//room"] {
            assert!(enforcer.handle(bad).is_none(), "{bad}");
            assert!(enforcer.open(bad).is_err(), "{bad}");
        }
        let long = format!("t/{}/{}", owner(1), "a".repeat(ROOT_BYTES));
        assert!(enforcer.handle(&long).is_none());
        // A handle naming no admitted owner reserves and pulls nothing.
        assert!(enforcer.reserve(5 << 32, 0, 1, Flow::Ingress).is_none());
        assert!(!enforcer.begin_pull(5 << 32));
        assert!(!enforcer.begin_pull(0));
    }

    #[test]
    fn pull_cap_counts_per_owner() {
        let enforcer = enforcer("2");
        let _hold = enforcer.open(&root(1, "room")).unwrap();
        let handle = enforcer.handle(&root(1, "room")).unwrap();
        let other = enforcer.handle(&root(2, "room")).unwrap();
        assert!(enforcer.begin_pull(handle));
        assert!(enforcer.begin_pull(handle));
        assert!(!enforcer.begin_pull(handle));
        assert!(enforcer.begin_pull(other));
        enforcer.end_pull(handle);
        assert!(enforcer.begin_pull(handle));
        assert_eq!(enforcer.owner_view(&owner(1)).unwrap().pulls, 2);
    }

    #[test]
    fn concurrent_rooms_charge_their_own_root() {
        let enforcer = enforcer("2");
        let (room_a, room_b) = (root(1, "a"), root(1, "b"));
        let hold_a = enforcer.open(&room_a).unwrap();
        let hold_b = enforcer.open(&room_b).unwrap();
        let handle_a = enforcer.handle(&room_a).unwrap();
        let handle_b = enforcer.handle(&room_b).unwrap();
        assert_ne!(handle_a, handle_b);
        assert_eq!(handle_a >> 32, handle_b >> 32);
        let mut a = enforcer.reserve(handle_a, 0, 30, Flow::Ingress).unwrap();
        let mut b = enforcer.reserve(handle_b, 0, 7, Flow::Ingress).unwrap();
        enforcer.commit(notice(&mut a, 30));
        enforcer.commit(notice(&mut b, 7));
        assert_eq!(enforcer.root_bytes(&room_a).unwrap().ingress.settled, 30);
        assert_eq!(enforcer.root_bytes(&room_b).unwrap().ingress.settled, 7);
        assert_eq!(enforcer.owner_view(&owner(1)).unwrap().retained, RootBytes::default());
        assert_eq!(totals(&enforcer, 1).settled, 37);
        // After both close, a late receipt for room A charges the owner and the
        // retained aggregate, not a sibling or a replacement.
        let mut late = enforcer.reserve(handle_a, 30, 9, Flow::Ingress).unwrap();
        drop(hold_a);
        drop(hold_b);
        enforcer.commit(notice(&mut late, 9));
        assert_eq!(enforcer.root_bytes(&room_a).unwrap().ingress.settled, 39);
        let mut after = enforcer.reserve(handle_a, 39, 4, Flow::Ingress).unwrap();
        enforcer.commit(notice(&mut after, 4));
        assert_eq!(enforcer.root_bytes(&room_a).unwrap().ingress.settled, 39);
        assert_eq!(enforcer.owner_view(&owner(1)).unwrap().retained.ingress.settled, 4);
        assert_eq!(totals(&enforcer, 1).settled, 50);
    }

    #[test]
    fn replaced_root_routes_late_receipts_to_retained() {
        let enforcer = Enforcer::start(&limits("64", "2", "4")).unwrap();
        enforcer.set_now(0);
        let first = root(1, "r0");
        let hold = enforcer.open(&first).unwrap();
        let handle = enforcer.handle(&first).unwrap();
        let mut late = enforcer.reserve(handle, 0, 10, Flow::Egress).unwrap();
        drop(hold);
        // 64 other rooms fill the slots; the idle first room is replaced.
        let mut holds = Vec::new();
        for n in 1..=64 {
            holds.push(enforcer.open(&root(1, &format!("r{n}"))).unwrap());
        }
        assert!(enforcer.root_bytes(&first).is_none());
        enforcer.settle(notice(&mut late, 10));
        let view = enforcer.owner_view(&owner(1)).unwrap();
        assert_eq!(view.retained.egress.settled, 10);
        assert!(view.totals.conserved());
        assert_eq!(view.rooms_collapsed, 1);
        assert!(matches!(enforcer.open(&root(1, "extra")), Err(AdmitFail::SessionsFull)));
        drop(holds);
        assert_eq!(enforcer.owner_view(&owner(1)).unwrap().sessions, 0);
    }

    /// The name table holds 64 roots per owner. An idle name is replaced, its
    /// serial is never handed out again, and a late callback from the retired
    /// session charges the owner and the retained aggregate, never the room
    /// that took its place.
    #[test]
    fn name_handles_are_bounded_and_late_callbacks_never_reach_a_successor() {
        let enforcer = Enforcer::start(&limits("64", "2", "4")).unwrap();
        enforcer.set_now(0);
        let retired = root(1, "r0");
        let hold = enforcer.open(&retired).unwrap();
        let old = enforcer.handle(&retired).unwrap();
        let mut late = enforcer.reserve(old, 0, 10, Flow::Egress).unwrap();
        drop(hold);
        let mut serials = vec![old & 0xffff_ffff];
        let mut holds = Vec::new();
        for n in 1..=64 {
            let room = root(1, &format!("r{n}"));
            let handle = enforcer.handle(&room).unwrap();
            serials.push(handle & 0xffff_ffff);
            holds.push(enforcer.open(&room).unwrap());
        }
        let mut sorted = serials.clone();
        sorted.dedup();
        assert_eq!(sorted.len(), 65, "a serial was reused: {serials:?}");
        assert!(serials.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(enforcer.state().unwrap().owners[1].names.len(), ROOT_SLOTS);
        // Every name is live now, so a 66th root gets the unattributed serial.
        assert_eq!(enforcer.handle(&retired).unwrap() & 0xffff_ffff, 0);
        // The successor r64 took r0's book slot and its name slot.
        let successor = root(1, "r64");
        assert!(enforcer.root_bytes(&retired).is_none());
        enforcer.settle(notice(&mut late, 10));
        let mut stale = enforcer.reserve(old, 0, 7, Flow::Ingress).unwrap();
        enforcer.commit(notice(&mut stale, 7));
        assert_eq!(enforcer.root_bytes(&successor).unwrap(), RootBytes::default());
        let view = enforcer.owner_view(&owner(1)).unwrap();
        assert_eq!(view.retained.egress.settled, 10);
        assert_eq!(view.retained.ingress.settled, 7);
        assert_eq!(view.totals.settled, 17);
        assert!(view.totals.conserved());
        drop(holds);
        assert_eq!(enforcer.owner_view(&owner(1)).unwrap().sessions, 0);
        assert!(enforcer.state().unwrap().owners[1].names.iter().all(Name::idle));
    }

    /// Two rooms for each of four owners, one thread per room, interleaved
    /// prefix, tail, and middle notices. Each root gets exactly its own bytes.
    #[test]
    fn concurrent_rooms_on_threads_conserve_exactly() {
        let enforcer = enforcer("4");
        let rooms: Vec<String> =
            (1..=4u8).flat_map(|o| [root(o, "left"), root(o, "right")]).collect();
        let holds: Vec<_> = rooms.iter().map(|room| enforcer.open(room).unwrap()).collect();
        std::thread::scope(|scope| {
            for room in &rooms {
                let enforcer = &enforcer;
                scope.spawn(move || {
                    let handle = enforcer.handle(room).unwrap();
                    for k in 0..200u64 {
                        let mut permit = enforcer.reserve(handle, k * 10, 10, Flow::Egress).expect("fits");
                        enforcer.settle(notice(&mut permit, 4));
                        enforcer.release(notice(&mut permit, 3));
                        enforcer.settle(notice(&mut permit, 3));
                    }
                });
            }
        });
        for room in &rooms {
            assert_eq!(
                enforcer.root_bytes(room).unwrap().egress,
                FlowBytes { settled: 1_400, released: 600, parked: 0 },
                "{room}"
            );
        }
        for o in 1..=4u8 {
            let view = enforcer.owner_view(&owner(o)).unwrap();
            assert!(view.totals.conserved());
            assert_eq!((view.totals.settled, view.totals.terminally_released), (2_800, 1_200));
            assert_eq!(view.retained, RootBytes::default());
        }
        assert_eq!(enforcer.state().unwrap().free.len(), LIVE_RECEIPTS_PROCESS);
        drop(holds);
    }

    #[test]
    fn bridge_table_full_refuses_without_a_book_receipt() {
        let enforcer = Enforcer::start(&limits("2", "2", "4096")).unwrap();
        enforcer.set_now(0);
        let mut holds = Vec::new();
        let mut permits = Vec::new();
        // 64 owners x 128 live receipts fill the 8192-row process table.
        for n in 0..64u8 {
            let room = root(n.wrapping_add(1), "room");
            holds.push(enforcer.open(&room).unwrap());
            let handle = enforcer.handle(&room).unwrap();
            for k in 0..128u64 {
                permits.push(enforcer.reserve(handle, k, 1, Flow::Ingress).expect("fits"));
            }
        }
        assert!(enforcer.state().unwrap().free.is_empty());
        let room = root(200, "room");
        holds.push(enforcer.open(&room).unwrap());
        let handle = enforcer.handle(&room).unwrap();
        assert!(enforcer.reserve(handle, 0, 1, Flow::Ingress).is_none());
        assert_eq!(totals(&enforcer, 200).reserved, 0);
        let mut first = permits.remove(0);
        enforcer.commit(notice(&mut first, 1));
        let mut next = enforcer.reserve(handle, 0, 1, Flow::Ingress).expect("row freed");
        enforcer.commit(notice(&mut next, 1));
        assert_eq!(totals(&enforcer, 200).settled, 1);
    }

    #[test]
    fn enforcement_phase_is_explicit() {
        assert!(matches!(Enforcement::from_limits(&Limits::off()), Enforcement::Baseline));
        let mint = Limits::from_values(Some("true"), Some("mint_iroh"), Some("64"), Some("16"));
        assert!(matches!(Enforcement::from_limits(&mint), Enforcement::Baseline));
        let other = Limits::from_values(Some("true"), Some("full"), Some("64"), Some("16"));
        assert!(matches!(Enforcement::from_limits(&other), Enforcement::Baseline));
        let bad = Limits::owner_book_from(&[("MJOLNIR_RELAY_MAX_SESSIONS", "2")]);
        assert!(matches!(Enforcement::from_limits(&bad), Enforcement::Closed));
        assert!(matches!(Enforcement::from_limits(&limits("2", "2", "16")), Enforcement::Book(_)));
        assert!((Enforcement::refuse_all())(&root(1, "room")).is_err());
    }
}
