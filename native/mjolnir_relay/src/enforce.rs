//! Owner-book enforcement for phase `owner_book`. Default off.
//!
//! One [`OwnerBook`] and one [`PermitIssuer`] per process. WebTransport and Iroh
//! share them:
//!
//! - Setup: [`Enforcer::open`] takes the owner session slot and one root lease
//!   before SETUP OK. The returned hold releases both exactly once when it drops.
//!   WebTransport moves it into `supervise`. Iroh keeps it for `run`.
//! - Payload and pulls: the setup hold owns its session's observer account
//!   ([`SetupHold::account`]). WebTransport builds the session's stats from it in
//!   `connection::start` (carry `runtime-setup-account.patch`); Iroh does the same
//!   after `open`. The runtime calls [`Reserve`] with that account. A `None`
//!   reserve or a refused pull is handled by the runtime: it aborts only the
//!   offending session, or ends only that request with `Unauthorized`.
//!
//! The account is `book account << 51 | context slot << 45 | epoch`. Each owner
//! has at most `max_sessions` (≤ 64) context slots. `open` claims a free slot,
//! bumps its epoch, and stores the [`RootOpen`] the book returned for that hold:
//! the exact full-root slot generation, or the collapsed disposition. The hold's
//! drop clears the slot. A reserve charges that `RootOpen` only while the slot is
//! live at the same epoch; any later reserve on the account charges the owner and
//! the retained aggregate. Epochs are never reused: a slot whose epoch would pass
//! [`EPOCH_MAX`] is retired for good. The admission-time `account_of` value is a
//! verified-owner gate with epoch 0, which never names a context.
//!
//! Receipts map through a fixed table of [`LIVE_RECEIPTS_PROCESS`] rows. A row
//! keeps a front cursor (settled prefix) and an end that moves back when the
//! writer releases bytes it never took. Park takes exactly what is between.
//! No row grows, and a row is freed when the book receipt is gone.
//!
//! Export is `export.rs`. Not here: operator enable.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use moq_net::stats::{Flow, IssuerId, Notice, Permit, PermitIssuer, Reserve};
use moq_relay::{AdmitFail, AdmitRoot, SetupHold};

use crate::admission::{owner_of_root, BookCaps, Limits, Mode};
use crate::owner_book::{
    Direction, OwnerBook, RootBytes, RootOpen, Totals, LIVE_RECEIPTS_PROCESS, ROOT_BYTES,
};

const SLOT_BITS: u32 = 13;
const SLOT_MASK: u32 = (1 << SLOT_BITS) - 1;
const EPOCH_MASK: u32 = u32::MAX >> SLOT_BITS;
const _: () = assert!(LIVE_RECEIPTS_PROCESS == 1 << SLOT_BITS);

/// Book accounts are `1..=MAX_OWNERS` (4096) within a generation.
const ACCOUNT_BITS: u32 = 13;
/// Context slots per owner: the session cap is at most 64.
const CTX_BITS: u32 = 6;
const EPOCH_BITS: u32 = 64 - ACCOUNT_BITS - CTX_BITS;
const ACCOUNT_SHIFT: u32 = CTX_BITS + EPOCH_BITS;
/// Largest epoch a slot may carry. A slot that would pass it is retired.
pub const EPOCH_MAX: u64 = (1 << EPOCH_BITS) - 1;
const _: () = assert!(crate::owner_book::MAX_OWNERS < 1 << ACCOUNT_BITS);
const _: () = assert!(64 <= 1 << CTX_BITS);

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
        Self::from_limits_with_generation(limits, 1)
    }

    /// [`Self::from_limits`] with the process generation for the export.
    pub fn from_limits_with_generation(limits: &Limits, generation: u64) -> Self {
        if limits.mode == Mode::OwnerBook {
            return match Enforcer::start_with_generation(limits, generation) {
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

/// One setup context. Live exactly while its hold exists.
#[derive(Clone, Copy, Default)]
struct Ctx {
    /// Epoch of the latest claim. 0 before the first claim.
    epoch: u64,
    /// The hold's own book disposition while that hold lives.
    live: Option<RootOpen>,
    /// The epoch space is spent; never claimed again.
    retired: bool,
}

#[derive(Default)]
struct Owner {
    owner: Option<[u8; 32]>,
    sessions: u32,
    pulls: u32,
    /// At most `max_sessions` slots, created on demand and never removed.
    contexts: Vec<Ctx>,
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
        Self::start_with_generation(limits, 1)
    }

    /// [`Self::start`] with the process generation the export reports. A restart
    /// passes a new one ([`crate::export::next_process_generation`]).
    pub fn start_with_generation(limits: &Limits, generation: u64) -> Option<Arc<Self>> {
        if limits.mode != Mode::OwnerBook || generation == 0 {
            return None;
        }
        let caps = limits.owner_book?;
        let max_sessions = u32::try_from(limits.max_sessions).ok().filter(|n| (1..=64).contains(n))?;
        if caps.max_pulls == 0 || u32::try_from(caps.max_pulls).is_err() {
            return None;
        }
        let book = OwnerBook::with_owner_cap(limits.max_owners, generation).ok()?;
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
        Arc::new(move |root: &str| enforcer.owner_account(root))
    }

    pub fn admit_root(self: &Arc<Self>) -> AdmitRoot {
        let enforcer = Arc::clone(self);
        Arc::new(move |root: &str| enforcer.open(root))
    }

    /// The stats session for a setup this book admitted: the hold's own account.
    /// `None` (a hold from elsewhere) refuses the session.
    pub fn stats_session(self: &Arc<Self>, hold: &dyn SetupHold) -> Option<moq_net::stats::Session> {
        let account = hold.account()?;
        Some(moq_net::stats::Session::observer_account(Arc::clone(self) as Arc<dyn Reserve>, account))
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

    /// The admission gate for a verified root: admits the owner (bounded by the
    /// owner cap) and returns an account with epoch 0. No context is created and
    /// no reserve on this value charges a room.
    pub fn owner_account(&self, root: &str) -> Option<u64> {
        let owner = verified_owner(root)?;
        let mut state = self.state()?;
        let account = self.ensure_owner(&mut state, owner)?;
        (account < 1 << ACCOUNT_BITS).then_some(account << ACCOUNT_SHIFT)
    }

    /// Claim a context slot: the lowest slot that is not live and not retired,
    /// or a new one while fewer than `max_sessions` exist. Its epoch moves on.
    fn claim(row: &mut Owner, max_sessions: u32, open: RootOpen) -> Option<(usize, u64)> {
        let mut at = 0;
        loop {
            if at == row.contexts.len() {
                if row.contexts.len() >= max_sessions as usize {
                    return None;
                }
                row.contexts.push(Ctx::default());
            }
            let ctx = &mut row.contexts[at];
            if ctx.live.is_none() && !ctx.retired {
                if ctx.epoch >= EPOCH_MAX {
                    ctx.retired = true;
                } else {
                    ctx.epoch += 1;
                    ctx.live = Some(open);
                    return Some((at, ctx.epoch));
                }
            }
            at += 1;
        }
    }

    /// Session slot, root lease, and setup context for a verified root. The
    /// hold's drop releases all three once. No payload is reserved here.
    pub fn open(self: &Arc<Self>, root: &str) -> Result<Box<dyn SetupHold>, AdmitFail> {
        let owner = verified_owner(root).ok_or(AdmitFail::Other)?;
        let mut state = self.state().ok_or(AdmitFail::Other)?;
        let account = self.ensure_owner(&mut state, owner).ok_or(AdmitFail::Other)?;
        if account >= 1 << ACCOUNT_BITS {
            return Err(AdmitFail::Other);
        }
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
        let row = &mut state.owners[index];
        let Some((slot, epoch)) = Self::claim(row, self.max_sessions, opened) else {
            // Every slot is live or retired: fail closed and undo the book.
            if let RootOpen::Lease(handle) = opened {
                let _ = self.book.close_root(handle);
            }
            let _ = self.book.close_session(account);
            return Err(AdmitFail::SessionsFull);
        };
        row.sessions += 1;
        drop(state);
        Ok(Box::new(SessionHold {
            enforcer: Arc::clone(self),
            account,
            slot,
            epoch,
            opened: Some(opened),
        }))
    }

    /// The book, read-only for export. Export copies under its mutex and never
    /// changes counters, debt, or receipts.
    pub fn book(&self) -> &OwnerBook {
        &self.book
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

    /// Book account and the charge for one session account. The context's own
    /// disposition while it is live at that epoch; otherwise the owner and the
    /// retained aggregate.
    fn charge(&self, state: &State, handle: u64) -> Option<(u64, RootOpen)> {
        let account = handle >> ACCOUNT_SHIFT;
        let slot = ((handle >> EPOCH_BITS) & ((1 << CTX_BITS) - 1)) as usize;
        let epoch = handle & EPOCH_MAX;
        let row = state.owners.get(usize::try_from(account).ok()?)?;
        row.owner?;
        let collapsed = RootOpen::Collapsed { process_generation: self.generation, account };
        let open = row
            .contexts
            .get(slot)
            .filter(|ctx| epoch != 0 && ctx.epoch == epoch)
            .and_then(|ctx| ctx.live)
            .unwrap_or(collapsed);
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
    slot: usize,
    epoch: u64,
    /// Taken on drop, so the lease, the session slot, and the context close once.
    opened: Option<RootOpen>,
}

impl SetupHold for SessionHold {
    fn account(&self) -> Option<u64> {
        Some((self.account << ACCOUNT_SHIFT) | ((self.slot as u64) << EPOCH_BITS) | self.epoch)
    }
}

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
        if let Some(ctx) = row.contexts.get_mut(self.slot) {
            if ctx.epoch == self.epoch {
                ctx.live = None;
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
        let Some(row) = usize::try_from(handle >> ACCOUNT_SHIFT).ok().and_then(|n| state.owners.get_mut(n)) else {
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
        if let Some(row) = usize::try_from(handle >> ACCOUNT_SHIFT).ok().and_then(|n| state.owners.get_mut(n)) {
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

    /// The account the runtime gets from this hold (`SetupHold::account`).
    fn acct(hold: &Box<dyn SetupHold>) -> u64 {
        hold.account().expect("book holds own an account")
    }

    fn commit(enforcer: &Enforcer, account: u64, len: u64) {
        let mut permit = enforcer.reserve(account, 0, len, Flow::Ingress).expect("fits");
        enforcer.commit(notice(&mut permit, len));
    }

    #[test]
    fn ingress_commit_and_egress_prefix_then_tail() {
        let enforcer = enforcer("2");
        let room = root(1, "room");
        let hold = enforcer.open(&room).unwrap();
        let handle = acct(&hold);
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
        let hold = enforcer.open(&room).unwrap();
        let handle = acct(&hold);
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
        let hold = enforcer.open(&room).unwrap();
        let handle = acct(&hold);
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
        let (handle_a, handle_b) = (acct(&a), acct(&b));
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
        let handle = acct(&first);
        drop(first);
        assert_eq!(enforcer.owner_view(&owner(1)).unwrap().sessions, 0);
        let again = enforcer.open(&root(1, "room")).unwrap();
        // Same owner account; a new context epoch, so not the old account.
        assert_eq!(acct(&again) >> ACCOUNT_SHIFT, handle >> ACCOUNT_SHIFT);
        assert_ne!(acct(&again), handle);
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
        assert!(enforcer.owner_account(&root(2, "room")).is_none());
        for bad in ["", "t", "x/abc", "t/notbase58!/room", "t/abc/room", "t//room"] {
            assert!(enforcer.owner_account(bad).is_none(), "{bad}");
            assert!(enforcer.open(bad).is_err(), "{bad}");
        }
        let long = format!("t/{}/{}", owner(1), "a".repeat(ROOT_BYTES));
        assert!(enforcer.owner_account(&long).is_none());
        // An account naming no admitted owner reserves and pulls nothing.
        assert!(enforcer.reserve(5 << ACCOUNT_SHIFT, 0, 1, Flow::Ingress).is_none());
        assert!(!enforcer.begin_pull(5 << ACCOUNT_SHIFT));
        assert!(!enforcer.begin_pull(0));
    }

    #[test]
    fn pull_cap_counts_per_owner() {
        let enforcer = enforcer("2");
        let hold = enforcer.open(&root(1, "room")).unwrap();
        let handle = acct(&hold);
        let other = enforcer.owner_account(&root(2, "room")).unwrap();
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
        let (handle_a, handle_b) = (acct(&hold_a), acct(&hold_b));
        assert_ne!(handle_a, handle_b);
        assert_eq!(handle_a >> ACCOUNT_SHIFT, handle_b >> ACCOUNT_SHIFT);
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
        let handle = acct(&hold);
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

    fn live_contexts(enforcer: &Enforcer, account: usize) -> usize {
        enforcer.state().unwrap().owners[account].contexts.iter().filter(|ctx| ctx.live.is_some()).count()
    }

    fn slots(enforcer: &Enforcer, account: usize) -> usize {
        enforcer.state().unwrap().owners[account].contexts.len()
    }

    /// Review a4df047f interleaving, kept: 64 idle roots, a gate lookup for root
    /// 0, a competing gate lookup for root 64 that never opens, then root 0 opens
    /// and commits on its hold's account. Root 0 gets the bytes. The gate values
    /// never charge a room and leave no context.
    #[test]
    fn pending_setup_keeps_its_root_through_a_competing_resolve() {
        let enforcer = Enforcer::start(&limits("64", "2", "4")).unwrap();
        enforcer.set_now(0);
        let holds: Vec<_> = (0..64).map(|n| enforcer.open(&root(1, &format!("r{n}"))).unwrap()).collect();
        drop(holds);
        assert_eq!(live_contexts(&enforcer, 1), 0);
        let room = root(1, "r0");
        let gate = enforcer.owner_account(&room).unwrap();
        let abandoned = enforcer.owner_account(&root(1, "r64")).unwrap();
        assert_eq!(gate & EPOCH_MAX, 0, "a gate value carries no context epoch");
        assert_eq!(live_contexts(&enforcer, 1), 0, "a gate lookup allocates no context");
        let hold = enforcer.open(&room).unwrap();
        commit(&enforcer, acct(&hold), 10);
        assert_eq!(enforcer.root_bytes(&room).unwrap().ingress.settled, 10);
        assert_eq!(enforcer.owner_view(&owner(1)).unwrap().retained, RootBytes::default());
        // Neither gate value names the live context: owner and retained only.
        commit(&enforcer, gate, 2);
        commit(&enforcer, abandoned, 3);
        assert_eq!(enforcer.root_bytes(&room).unwrap().ingress.settled, 10);
        assert_eq!(enforcer.owner_view(&owner(1)).unwrap().retained.ingress.settled, 5);
        drop(hold);
        assert_eq!(live_contexts(&enforcer, 1), 0);
        assert!(slots(&enforcer, 1) <= 64);
    }

    /// At the session cap with every slot held, gate lookups allocate nothing, a
    /// 65th open is refused with nothing claimed, slot churn by other rooms
    /// leaves held rooms charged, and reconnect cycles reuse a bounded slot.
    #[test]
    fn held_setups_at_the_cap_survive_lookups_churn_and_reconnects() {
        let enforcer = Enforcer::start(&limits("64", "2", "4")).unwrap();
        enforcer.set_now(0);
        let rooms: Vec<String> = (0..64).map(|n| root(1, &format!("held{n}"))).collect();
        let mut holds: Vec<_> = rooms.iter().map(|room| enforcer.open(room).unwrap()).collect();
        let accounts: Vec<u64> = holds.iter().map(acct).collect();
        assert_eq!((live_contexts(&enforcer, 1), slots(&enforcer, 1)), (64, 64));
        for n in 0..1_000 {
            assert!(enforcer.owner_account(&root(1, &format!("extra{n}"))).is_some());
        }
        assert_eq!(slots(&enforcer, 1), 64, "lookups grew the table");
        assert!(matches!(enforcer.open(&root(1, "extra0")), Err(AdmitFail::SessionsFull)));
        assert_eq!(live_contexts(&enforcer, 1), 64, "a refused open claimed a context");
        for (room, account) in rooms.iter().zip(&accounts) {
            let mut permit = enforcer.reserve(*account, 0, 2, Flow::Egress).unwrap();
            enforcer.settle(notice(&mut permit, 2));
            assert_eq!(enforcer.root_bytes(room).unwrap().egress.settled, 2, "{room}");
        }
        holds.truncate(32);
        for n in 0..200 {
            drop(enforcer.open(&root(1, &format!("churn{n}"))).unwrap());
        }
        assert!(enforcer.owner_view(&owner(1)).unwrap().rooms_collapsed > 0);
        assert_eq!(live_contexts(&enforcer, 1), 32);
        for (room, account) in rooms.iter().zip(&accounts).take(32) {
            let mut permit = enforcer.reserve(*account, 2, 3, Flow::Egress).unwrap();
            enforcer.settle(notice(&mut permit, 3));
            assert_eq!(enforcer.root_bytes(room).unwrap().egress.settled, 5, "{room}");
        }
        for _ in 0..1_000 {
            let again = enforcer.open(&rooms[40]).unwrap();
            assert_eq!(live_contexts(&enforcer, 1), 33);
            drop(again);
        }
        assert_eq!(slots(&enforcer, 1), 64);
        drop(holds);
        assert_eq!(live_contexts(&enforcer, 1), 0);
        let view = enforcer.owner_view(&owner(1)).unwrap();
        assert_eq!(view.sessions, 0);
        assert!(view.totals.conserved());
        assert_eq!(enforcer.state().unwrap().free.len(), LIVE_RECEIPTS_PROCESS);
    }

    /// Review ecd6e4ab probe 1: A's account after A closed, while a different
    /// room B is live (B reuses A's context slot). B gets nothing.
    #[test]
    fn closed_room_account_never_charges_the_next_room_in_its_slot() {
        let enforcer = enforcer("4");
        let (room_a, room_b) = (root(1, "a"), root(1, "b"));
        let hold_a = enforcer.open(&room_a).unwrap();
        let old = acct(&hold_a);
        drop(hold_a);
        let hold_b = enforcer.open(&room_b).unwrap();
        assert_eq!((acct(&hold_b) >> EPOCH_BITS), (old >> EPOCH_BITS), "B took A's slot");
        commit(&enforcer, old, 10);
        assert_eq!(enforcer.root_bytes(&room_b).unwrap().ingress.settled, 0, "late A charged B");
        assert_eq!(enforcer.root_bytes(&room_a).unwrap().ingress.settled, 0);
        assert_eq!(enforcer.owner_view(&owner(1)).unwrap().retained.ingress.settled, 10);
        drop(hold_b);
    }

    /// Review ecd6e4ab probe 2: A and B live, B closes, B's account is used. The
    /// survivor A gets nothing.
    #[test]
    fn closed_sibling_account_never_charges_the_survivor() {
        let enforcer = enforcer("4");
        let (room_a, room_b) = (root(1, "a"), root(1, "b"));
        let hold_a = enforcer.open(&room_a).unwrap();
        let hold_b = enforcer.open(&room_b).unwrap();
        let old_b = acct(&hold_b);
        drop(hold_b);
        commit(&enforcer, old_b, 10);
        assert_eq!(enforcer.root_bytes(&room_a).unwrap().ingress.settled, 0, "late B charged A");
        assert_eq!(enforcer.owner_view(&owner(1)).unwrap().retained.ingress.settled, 10);
        commit(&enforcer, acct(&hold_a), 4);
        assert_eq!(enforcer.root_bytes(&room_a).unwrap().ingress.settled, 4);
        drop(hold_a);
    }

    /// Review ecd6e4ab probe 3: A's account, A closes, B and 64 others replace
    /// A's book slot, A reopens as a new generation. The old account does not
    /// charge the new generation. Same-root reopen with no replacement too.
    #[test]
    fn stale_account_never_charges_a_reopened_root() {
        let enforcer = Enforcer::start(&limits("64", "2", "4")).unwrap();
        enforcer.set_now(0);
        let room_a = root(1, "a");
        let hold = enforcer.open(&room_a).unwrap();
        let old = acct(&hold);
        drop(hold);
        drop(enforcer.open(&root(1, "b")).unwrap());
        for n in 0..64 {
            drop(enforcer.open(&root(1, &format!("b{n}"))).unwrap());
        }
        assert!(enforcer.root_bytes(&room_a).is_none(), "A's book slot was not replaced");
        let reopened = enforcer.open(&room_a).unwrap();
        commit(&enforcer, old, 10);
        assert_eq!(enforcer.root_bytes(&room_a).unwrap().ingress.settled, 0, "old account charged the new generation");
        commit(&enforcer, acct(&reopened), 6);
        assert_eq!(enforcer.root_bytes(&room_a).unwrap().ingress.settled, 6);
        // Same root, no replacement: close and reopen at once.
        let current = acct(&reopened);
        drop(reopened);
        let again = enforcer.open(&room_a).unwrap();
        commit(&enforcer, current, 5);
        assert_eq!(enforcer.root_bytes(&room_a).unwrap().ingress.settled, 6, "stale account charged the new hold");
        commit(&enforcer, acct(&again), 1);
        assert_eq!(enforcer.root_bytes(&room_a).unwrap().ingress.settled, 7);
        let view = enforcer.owner_view(&owner(1)).unwrap();
        assert_eq!(view.retained.ingress.settled, 15);
        assert!(view.totals.conserved());
        drop(again);
    }

    /// Same owner, two rooms. A receipt reserved while its room was live keeps
    /// that room's generation after the hold drops; a reserve after the drop
    /// goes to retained; the reopened room charges only its new account.
    #[test]
    fn late_callbacks_on_same_owner_rooms_never_reach_a_sibling() {
        let enforcer = enforcer("4");
        let (room_a, room_b) = (root(1, "a"), root(1, "b"));
        let hold_a = enforcer.open(&room_a).unwrap();
        let hold_b = enforcer.open(&room_b).unwrap();
        let (account_a, account_b) = (acct(&hold_a), acct(&hold_b));
        let mut early = enforcer.reserve(account_a, 0, 6, Flow::Egress).unwrap();
        drop(hold_a);
        enforcer.settle(notice(&mut early, 6));
        let mut late = enforcer.reserve(account_a, 6, 4, Flow::Egress).unwrap();
        enforcer.settle(notice(&mut late, 4));
        assert_eq!(enforcer.root_bytes(&room_a).unwrap().egress.settled, 6);
        assert_eq!(enforcer.root_bytes(&room_b).unwrap().egress.settled, 0);
        assert_eq!(enforcer.owner_view(&owner(1)).unwrap().retained.egress.settled, 4);
        let reopened = enforcer.open(&room_a).unwrap();
        let mut stale = enforcer.reserve(account_a, 10, 3, Flow::Egress).unwrap();
        enforcer.settle(notice(&mut stale, 3));
        let mut back = enforcer.reserve(acct(&reopened), 10, 5, Flow::Egress).unwrap();
        enforcer.settle(notice(&mut back, 5));
        assert_eq!(enforcer.root_bytes(&room_a).unwrap().egress.settled, 11);
        let mut sibling = enforcer.reserve(account_b, 0, 2, Flow::Egress).unwrap();
        enforcer.settle(notice(&mut sibling, 2));
        assert_eq!(enforcer.root_bytes(&room_b).unwrap().egress.settled, 2);
        assert_eq!(enforcer.owner_view(&owner(1)).unwrap().retained.egress.settled, 7);
        assert!(enforcer.owner_view(&owner(1)).unwrap().totals.conserved());
        drop((reopened, hold_b));
    }

    /// An exhausted epoch retires its slot for good: no account is ever reused,
    /// another slot takes over, and with every slot retired opens fail closed.
    #[test]
    fn exhausted_epochs_retire_slots_instead_of_wrapping() {
        let enforcer = enforcer("2");
        let room = root(1, "room");
        let hold = enforcer.open(&room).unwrap();
        let first = acct(&hold);
        drop(hold);
        {
            let mut state = enforcer.state().unwrap();
            state.owners[1].contexts[0].epoch = EPOCH_MAX - 1;
        }
        let last = enforcer.open(&room).unwrap();
        assert_eq!(acct(&last) & EPOCH_MAX, EPOCH_MAX);
        let top = acct(&last);
        drop(last);
        let moved = enforcer.open(&room).unwrap();
        assert_eq!((acct(&moved) >> EPOCH_BITS) & 63, 1, "slot 0 retired, slot 1 claimed");
        assert!(enforcer.state().unwrap().owners[1].contexts[0].retired);
        commit(&enforcer, top, 3);
        commit(&enforcer, first, 4);
        assert_eq!(enforcer.root_bytes(&room).unwrap().ingress.settled, 0);
        drop(moved);
        {
            let mut state = enforcer.state().unwrap();
            state.owners[1].contexts[1].epoch = EPOCH_MAX;
        }
        // Both slots spent, cap 2: the open fails closed and holds nothing.
        assert!(matches!(enforcer.open(&room), Err(AdmitFail::SessionsFull)));
        let view = enforcer.owner_view(&owner(1)).unwrap();
        assert_eq!(view.sessions, 0);
        assert_eq!(enforcer.root_sessions(&room), Some(0));
        assert!(view.totals.conserved());
    }

    /// Two rooms for each of four owners, one thread per room, interleaved
    /// prefix, tail, and middle notices. Each root gets exactly its own bytes.
    #[test]
    fn concurrent_rooms_on_threads_conserve_exactly() {
        let enforcer = enforcer("4");
        let rooms: Vec<String> =
            (1..=4u8).flat_map(|o| [root(o, "left"), root(o, "right")]).collect();
        let holds: Vec<_> = rooms.iter().map(|room| enforcer.open(room).unwrap()).collect();
        let accounts: Vec<u64> = holds.iter().map(acct).collect();
        std::thread::scope(|scope| {
            for &handle in &accounts {
                let enforcer = &enforcer;
                scope.spawn(move || {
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
            let handle = acct(holds.last().unwrap());
            for k in 0..128u64 {
                permits.push(enforcer.reserve(handle, k, 1, Flow::Ingress).expect("fits"));
            }
        }
        assert!(enforcer.state().unwrap().free.is_empty());
        let room = root(200, "room");
        holds.push(enforcer.open(&room).unwrap());
        let handle = acct(holds.last().unwrap());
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
