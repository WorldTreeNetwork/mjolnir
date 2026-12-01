//! Production owner book. Default off.
//!
//! `mint_iroh` does not construct this book and does not read it. Phase
//! `owner_book` drives it through `enforce.rs`. Snapshot export is not started
//! here. The table is a fixed 4096 rows with no eviction and no growing map.
//! Receipt slots are fixed arrays.

use std::sync::Mutex;

pub const MAX_OWNERS: usize = 4096;
pub const LIVE_RECEIPTS_OWNER: usize = 128;
pub const LIVE_BYTES_OWNER: u64 = 8_000_000;
pub const LIVE_RECEIPTS_PROCESS: usize = 8_192;
pub const LIVE_BYTES_PROCESS: u64 = 67_108_864;
pub const PARKED_RECEIPTS_OWNER: usize = 128;
pub const PARKED_BYTES_OWNER: u64 = 8_000_000;
pub const PARKED_RECEIPTS_PROCESS: usize = 8_192;
pub const PARKED_BYTES_PROCESS: u64 = 268_435_456;
pub const ROOT_SLOTS: usize = 64;
pub const ROOT_BYTES: usize = 4096;
/// `bits/s * ms / 8000` is bytes. The remainder stays in the numerator.
const BYTE_DIVISOR: u128 = 8_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Ingress,
    Egress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BookError {
    Off,
    Full,
    Unknown,
    ClockBackward,
    Overflow,
    Stale,
    Range,
    Saturated,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Totals {
    pub reserved: u64,
    pub settled: u64,
    pub terminally_released: u64,
    pub live_outstanding: u64,
    pub parked_debt: u64,
}

impl Totals {
    pub fn conserved(self) -> bool {
        self.reserved
            == self
                .settled
                .saturating_add(self.terminally_released)
                .saturating_add(self.live_outstanding)
                .saturating_add(self.parked_debt)
            && self.reserved
                == self
                    .settled
                    .checked_add(self.terminally_released)
                    .and_then(|n| n.checked_add(self.live_outstanding))
                    .and_then(|n| n.checked_add(self.parked_debt))
                    .unwrap_or(u64::MAX)
    }
}

#[derive(Clone, Copy)]
struct Bucket {
    residue: u64,
    capacity: u64,
    rate_bps: u64,
    numer: u64,
    last_ms: u64,
}

impl Bucket {
    fn ingress() -> Self {
        Self { residue: LIVE_BYTES_OWNER, capacity: LIVE_BYTES_OWNER, rate_bps: 32_000_000, numer: 0, last_ms: 0 }
    }

    fn egress() -> Self {
        Self { residue: 16_000_000, capacity: 16_000_000, rate_bps: 64_000_000, numer: 0, last_ms: 0 }
    }

    fn refill(&mut self, now_ms: u64) -> Result<(), BookError> {
        if now_ms < self.last_ms {
            return Err(BookError::ClockBackward);
        }
        let elapsed = u128::from(now_ms - self.last_ms);
        let product = u128::from(self.rate_bps)
            .checked_mul(elapsed)
            .and_then(|n| n.checked_add(u128::from(self.numer)))
            .ok_or(BookError::Overflow)?;
        let whole = product / BYTE_DIVISOR;
        self.numer = u64::try_from(product % BYTE_DIVISOR).unwrap_or(0);
        if whole > 0 {
            let add = u64::try_from(whole).unwrap_or(u64::MAX);
            self.residue = self.residue.saturating_add(add).min(self.capacity);
        }
        self.last_ms = now_ms;
        Ok(())
    }

    fn refilled(self, now_ms: u64) -> Result<Self, BookError> {
        let mut next = self;
        next.refill(now_ms)?;
        Ok(next)
    }
}

#[derive(Clone, Copy)]
struct Live {
    used: bool,
    id: u64,
    generation: u64,
    start: u64,
    len: u64,
    outstanding: u64,
    settled_prefix: u64,
    direction: Direction,
    charge: Charge,
}

impl Live {
    const fn empty() -> Self {
        Self {
            used: false,
            id: 0,
            generation: 0,
            start: 0,
            len: 0,
            outstanding: 0,
            settled_prefix: 0,
            direction: Direction::Ingress,
            charge: Charge::Owner,
        }
    }
}

/// Where a receipt's bytes land besides the owner row. `Root` is the slot
/// generation captured at reserve. A later replacement does not match it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Charge {
    Owner,
    Root(u64),
    Collapsed,
}

enum Note {
    Settled,
    Released,
    Parked,
}

enum NoteTarget {
    None,
    Retained(FlowBytes),
    Slot(usize, FlowBytes),
}

/// One direction of completed root bytes. Live outstanding stays on the receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct FlowBytes {
    pub settled: u64,
    pub released: u64,
    pub parked: u64,
}

impl FlowBytes {
    fn checked_merge(self, other: Self) -> Result<Self, BookError> {
        Ok(Self {
            settled: self.settled.checked_add(other.settled).ok_or(BookError::Overflow)?,
            released: self.released.checked_add(other.released).ok_or(BookError::Overflow)?,
            parked: self.parked.checked_add(other.parked).ok_or(BookError::Overflow)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct RootBytes {
    pub ingress: FlowBytes,
    pub egress: FlowBytes,
}

/// One open of one root incarnation. Close consumes this lease once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RootHandle {
    pub process_generation: u64,
    pub account: u64,
    pub root_generation: u64,
    pub lease: u64,
}

/// A remembered root, or an explicit collapsed disposition with no slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootOpen {
    Lease(RootHandle),
    Collapsed { process_generation: u64, account: u64 },
}

const ROOT_LEASES: usize = 64;

struct RootSlot {
    used: bool,
    generation: u64,
    root: Vec<u8>,
    ingress: FlowBytes,
    egress: FlowBytes,
    next_lease: u64,
    leases: Vec<u64>,
}

impl RootSlot {
    fn empty() -> Self {
        Self {
            used: false,
            generation: 0,
            root: Vec::new(),
            ingress: FlowBytes::default(),
            egress: FlowBytes::default(),
            next_lease: 1,
            leases: Vec::new(),
        }
    }

    fn sessions(&self) -> u32 {
        self.leases.len() as u32
    }
}

struct Row {
    occupied: bool,
    owner: [u8; 32],
    account: u64,
    ingress: Bucket,
    egress: Bucket,
    reserved: u64,
    settled: u64,
    released: u64,
    parked_bytes: u64,
    parked_count: u32,
    park_blocked: bool,
    rooms_collapsed: u64,
    next_root_gen: u64,
    /// Bytes whose root slot was replaced or never assigned. One aggregate, not a history.
    retained: RootBytes,
    roots: [RootSlot; ROOT_SLOTS],
    live: [Live; LIVE_RECEIPTS_OWNER],
    sessions: u32,
}

impl Row {
    fn empty() -> Self {
        Self {
            occupied: false,
            owner: [0; 32],
            account: 0,
            ingress: Bucket::ingress(),
            egress: Bucket::egress(),
            reserved: 0,
            settled: 0,
            released: 0,
            parked_bytes: 0,
            parked_count: 0,
            park_blocked: false,
            rooms_collapsed: 0,
            next_root_gen: 1,
            retained: RootBytes::default(),
            roots: std::array::from_fn(|_| RootSlot::empty()),
            live: [Live::empty(); LIVE_RECEIPTS_OWNER],
            sessions: 0,
        }
    }

    fn bucket_mut(&mut self, direction: Direction) -> &mut Bucket {
        match direction {
            Direction::Ingress => &mut self.ingress,
            Direction::Egress => &mut self.egress,
        }
    }

    fn live_bytes(&self) -> u64 {
        self.live.iter().filter(|s| s.used).map(|s| s.outstanding).fold(0, u64::saturating_add)
    }

    fn totals(&self) -> Totals {
        Totals {
            reserved: self.reserved,
            settled: self.settled,
            terminally_released: self.released,
            live_outstanding: self.live_bytes(),
            parked_debt: self.parked_bytes,
        }
    }
}

struct Inner {
    generation: u64,
    rows: Box<[Row]>,
    max_owners: usize,
    next_account: u64,
    next_receipt: u64,
    live_receipts: usize,
    live_bytes: u64,
    parked_receipts: usize,
    parked_bytes: u64,
    enforcing: bool,
    global_park_blocked: bool,
}

impl Inner {
    fn new(max_owners: usize, generation: u64) -> Result<Self, BookError> {
        if !(1..=MAX_OWNERS).contains(&max_owners) {
            return Err(BookError::Full);
        }
        let mut rows = Vec::with_capacity(MAX_OWNERS);
        for _ in 0..MAX_OWNERS {
            rows.push(Row::empty());
        }
        Ok(Self {
            generation,
            rows: rows.into_boxed_slice(),
            max_owners,
            next_account: 1,
            next_receipt: 1,
            live_receipts: 0,
            live_bytes: 0,
            parked_receipts: 0,
            parked_bytes: 0,
            enforcing: false,
            global_park_blocked: false,
        })
    }

    fn find(&self, owner: &[u8; 32]) -> Option<usize> {
        self.rows.iter().position(|row| row.occupied && row.owner == *owner)
    }

    fn row_account(&self, account: u64) -> Result<usize, BookError> {
        self.rows
            .iter()
            .position(|row| row.occupied && row.account == account)
            .ok_or(BookError::Unknown)
    }

    fn admit(&mut self, owner: &[u8; 32]) -> Result<u64, BookError> {
        if let Some(index) = self.find(owner) {
            return Ok(self.rows[index].account);
        }
        let used = self.rows.iter().filter(|row| row.occupied).count();
        if used >= self.max_owners {
            return Err(BookError::Full);
        }
        let index = self.rows.iter().position(|row| !row.occupied).ok_or(BookError::Full)?;
        let account = self.next_account;
        self.next_account = self.next_account.checked_add(1).ok_or(BookError::Overflow)?;
        let row = &mut self.rows[index];
        *row = Row::empty();
        row.occupied = true;
        row.owner = *owner;
        row.account = account;
        Ok(account)
    }

    fn reserve(
        &mut self,
        account: u64,
        direction: Direction,
        start: u64,
        len: u64,
        now_ms: u64,
        root: Option<RootOpen>,
    ) -> Result<u64, BookError> {
        if !self.enforcing {
            return Err(BookError::Off);
        }
        if len == 0 {
            return Err(BookError::Range);
        }
        let index = self.row_account(account)?;
        if self.global_park_blocked || self.rows[index].park_blocked {
            return Err(BookError::Saturated);
        }
        let _ = start.checked_add(len).ok_or(BookError::Range)?;
        let owner_live = self.rows[index].live.iter().filter(|slot| slot.used).count();
        let owner_bytes = self.rows[index].live_bytes();
        if owner_live >= LIVE_RECEIPTS_OWNER || self.live_receipts >= LIVE_RECEIPTS_PROCESS {
            return Err(BookError::Saturated);
        }
        let next_owner = owner_bytes.checked_add(len).ok_or(BookError::Overflow)?;
        let next_process = self.live_bytes.checked_add(len).ok_or(BookError::Overflow)?;
        if next_owner > LIVE_BYTES_OWNER || next_process > LIVE_BYTES_PROCESS {
            return Err(BookError::Saturated);
        }
        let current = *self.rows[index].bucket_mut(direction);
        let refilled = current.refilled(now_ms)?;
        if len > refilled.residue {
            return Err(BookError::Saturated);
        }
        let reserved = self.rows[index].reserved.checked_add(len).ok_or(BookError::Overflow)?;
        let id = self.next_receipt.checked_add(1).ok_or(BookError::Overflow)?;
        let charge = self.bind_charge(index, account, root)?;
        let slot = self.rows[index].live.iter().position(|slot| !slot.used).ok_or(BookError::Saturated)?;
        let mut committed = refilled;
        committed.residue -= len;
        *self.rows[index].bucket_mut(direction) = committed;
        self.rows[index].reserved = reserved;
        self.next_receipt = id;
        self.rows[index].live[slot] = Live {
            used: true,
            id: id - 1,
            generation: self.generation,
            start,
            len,
            outstanding: len,
            settled_prefix: 0,
            direction,
            charge,
        };
        self.live_receipts += 1;
        self.live_bytes += len;
        Ok(id - 1)
    }

    fn locate(&self, account: u64, id: u64, generation: u64) -> Result<(usize, usize), BookError> {
        let index = self.row_account(account)?;
        if generation != self.generation {
            return Err(BookError::Stale);
        }
        let slot = self.rows[index]
            .live
            .iter()
            .position(|live| live.used && live.id == id)
            .ok_or(BookError::Stale)?;
        if self.rows[index].live[slot].generation != generation {
            return Err(BookError::Stale);
        }
        Ok((index, slot))
    }

    fn span_end(start: u64, len: u64) -> Result<u64, BookError> {
        if len == 0 {
            return Err(BookError::Range);
        }
        start.checked_add(len).ok_or(BookError::Range)
    }

    fn take_live(&mut self, index: usize, slot: usize) -> Live {
        let live = self.rows[index].live[slot];
        self.rows[index].live[slot] = Live::empty();
        self.live_receipts -= 1;
        self.live_bytes -= live.outstanding;
        live
    }

    fn settle(&mut self, account: u64, id: u64, generation: u64, start: u64, len: u64) -> Result<(), BookError> {
        let (index, slot) = self.locate(account, id, generation)?;
        let live = self.rows[index].live[slot];
        let end = Self::span_end(start, len)?;
        let origin_end = Self::span_end(live.start, live.len)?;
        let prefix_end = live.start + live.settled_prefix;
        if start == live.start && end <= prefix_end {
            return Ok(());
        }
        let delta = if start == live.start && end <= origin_end && end > prefix_end {
            end - prefix_end
        } else if start == prefix_end && end <= origin_end {
            len
        } else {
            return Err(BookError::Range);
        };
        let settled = self.rows[index].settled.checked_add(delta).ok_or(BookError::Overflow)?;
        let noted = self.prepare_note(index, live.charge, live.direction, Note::Settled, delta)?;
        self.rows[index].settled = settled;
        self.commit_note(index, live.direction, noted);
        self.rows[index].live[slot].settled_prefix += delta;
        self.rows[index].live[slot].outstanding -= delta;
        self.live_bytes -= delta;
        if self.rows[index].live[slot].outstanding == 0 {
            self.rows[index].live[slot] = Live::empty();
            self.live_receipts -= 1;
        }
        Ok(())
    }

    fn release(&mut self, account: u64, id: u64, generation: u64, start: u64, len: u64, now_ms: u64) -> Result<(), BookError> {
        let (index, slot) = self.locate(account, id, generation)?;
        let live = self.rows[index].live[slot];
        let end = Self::span_end(start, len)?;
        let origin_end = Self::span_end(live.start, live.len)?;
        let prefix_end = live.start + live.settled_prefix;
        if start != prefix_end || end != origin_end || len != live.outstanding {
            return Err(BookError::Range);
        }
        let direction = live.direction;
        let refilled = (*self.rows[index].bucket_mut(direction)).refilled(now_ms)?;
        let released = self.rows[index].released.checked_add(len).ok_or(BookError::Overflow)?;
        let noted = self.prepare_note(index, live.charge, direction, Note::Released, len)?;
        let mut bucket = refilled;
        bucket.residue = bucket.residue.saturating_add(len).min(bucket.capacity);
        *self.rows[index].bucket_mut(direction) = bucket;
        self.rows[index].released = released;
        self.commit_note(index, direction, noted);
        self.live_bytes -= len;
        self.rows[index].live[slot] = Live::empty();
        self.live_receipts -= 1;
        Ok(())
    }

    /// Terminal release of the last `len` bytes of a live receipt. The receipt
    /// shrinks to `start..end - len` and its unsettled middle stays live, so a
    /// later settle or retire still names it. Releasing the whole outstanding
    /// span is [`Self::release`]. Every sum is checked before any write.
    fn release_tail(&mut self, account: u64, id: u64, generation: u64, len: u64, now_ms: u64) -> Result<(), BookError> {
        let (index, slot) = self.locate(account, id, generation)?;
        let live = self.rows[index].live[slot];
        if len == 0 || len > live.outstanding {
            return Err(BookError::Range);
        }
        Self::span_end(live.start, live.len)?;
        if len == live.outstanding {
            let start = live.start + live.settled_prefix;
            return self.release(account, id, generation, start, len, now_ms);
        }
        let direction = live.direction;
        let refilled = (*self.rows[index].bucket_mut(direction)).refilled(now_ms)?;
        let released = self.rows[index].released.checked_add(len).ok_or(BookError::Overflow)?;
        let noted = self.prepare_note(index, live.charge, direction, Note::Released, len)?;
        let mut bucket = refilled;
        bucket.residue = bucket.residue.saturating_add(len).min(bucket.capacity);
        *self.rows[index].bucket_mut(direction) = bucket;
        self.rows[index].released = released;
        self.commit_note(index, direction, noted);
        self.rows[index].live[slot].len -= len;
        self.rows[index].live[slot].outstanding -= len;
        self.live_bytes -= len;
        Ok(())
    }

    fn retire(&mut self, account: u64, id: u64, generation: u64, start: u64, len: u64) -> Result<(), BookError> {
        let (index, slot) = self.locate(account, id, generation)?;
        let live = self.rows[index].live[slot];
        let end = Self::span_end(start, len)?;
        let prefix_end = live.start + live.settled_prefix;
        if start != prefix_end || len != live.outstanding || end != Self::span_end(live.start, live.len)? {
            return Err(BookError::Range);
        }
        let outstanding = self.rows[index].live[slot].outstanding;
        let owner_count = self.rows[index].parked_count as usize + 1;
        let owner_bytes = self.rows[index].parked_bytes.checked_add(outstanding).ok_or(BookError::Overflow)?;
        let noted = self.prepare_note(index, live.charge, live.direction, Note::Parked, outstanding)?;
        let process_count = self.parked_receipts + 1;
        let process_bytes = self.parked_bytes.checked_add(outstanding).ok_or(BookError::Overflow)?;
        if owner_count > PARKED_RECEIPTS_OWNER || owner_bytes > PARKED_BYTES_OWNER {
            self.rows[index].park_blocked = true;
            return Err(BookError::Saturated);
        }
        if process_count > PARKED_RECEIPTS_PROCESS || process_bytes > PARKED_BYTES_PROCESS {
            self.global_park_blocked = true;
            return Err(BookError::Saturated);
        }
        self.rows[index].parked_count += 1;
        self.rows[index].parked_bytes = owner_bytes;
        self.commit_note(index, live.direction, noted);
        self.parked_receipts = process_count;
        self.parked_bytes = process_bytes;
        self.take_live(index, slot);
        Ok(())
    }

    fn close_session(&mut self, account: u64) -> Result<(), BookError> {
        let index = self.row_account(account)?;
        if self.rows[index].sessions == 0 {
            return Err(BookError::Closed);
        }
        self.rows[index].sessions -= 1;
        Ok(())
    }

    fn open_session(&mut self, account: u64) -> Result<(), BookError> {
        let index = self.row_account(account)?;
        if self.rows[index].sessions >= 64 {
            return Err(BookError::Saturated);
        }
        self.rows[index].sessions += 1;
        Ok(())
    }

    fn bind_charge(&self, index: usize, account: u64, root: Option<RootOpen>) -> Result<Charge, BookError> {
        let Some(root) = root else {
            return Ok(Charge::Owner);
        };
        match root {
            RootOpen::Collapsed { process_generation, account: named } => {
                if process_generation != self.generation || named != account {
                    return Err(BookError::Stale);
                }
                Ok(Charge::Collapsed)
            }
            RootOpen::Lease(handle) => {
                if handle.process_generation != self.generation || handle.account != account {
                    return Err(BookError::Stale);
                }
                let slot = self.rows[index]
                    .roots
                    .iter()
                    .find(|slot| slot.used && slot.generation == handle.root_generation)
                    .ok_or(BookError::Stale)?;
                if !slot.leases.contains(&handle.lease) {
                    return Err(BookError::Stale);
                }
                Ok(Charge::Root(handle.root_generation))
            }
        }
    }

    fn prepare_note(
        &self,
        index: usize,
        charge: Charge,
        direction: Direction,
        note: Note,
        amount: u64,
    ) -> Result<NoteTarget, BookError> {
        let add = |flow: FlowBytes| -> Result<FlowBytes, BookError> {
            let mut next = flow;
            let field = match note {
                Note::Settled => &mut next.settled,
                Note::Released => &mut next.released,
                Note::Parked => &mut next.parked,
            };
            *field = field.checked_add(amount).ok_or(BookError::Overflow)?;
            Ok(next)
        };
        match charge {
            Charge::Owner => Ok(NoteTarget::None),
            Charge::Collapsed => Ok(NoteTarget::Retained(add(self.flow(index, None, direction))?)),
            Charge::Root(generation) => {
                if let Some(slot) = self.rows[index]
                    .roots
                    .iter()
                    .position(|slot| slot.used && slot.generation == generation)
                {
                    Ok(NoteTarget::Slot(slot, add(self.flow(index, Some(slot), direction))?))
                } else {
                    Ok(NoteTarget::Retained(add(self.flow(index, None, direction))?))
                }
            }
        }
    }

    fn flow(&self, index: usize, slot: Option<usize>, direction: Direction) -> FlowBytes {
        let bytes = match slot {
            Some(slot) => match direction {
                Direction::Ingress => self.rows[index].roots[slot].ingress,
                Direction::Egress => self.rows[index].roots[slot].egress,
            },
            None => match direction {
                Direction::Ingress => self.rows[index].retained.ingress,
                Direction::Egress => self.rows[index].retained.egress,
            },
        };
        bytes
    }

    fn commit_note(&mut self, index: usize, direction: Direction, target: NoteTarget) {
        match target {
            NoteTarget::None => {}
            NoteTarget::Retained(bytes) => match direction {
                Direction::Ingress => self.rows[index].retained.ingress = bytes,
                Direction::Egress => self.rows[index].retained.egress = bytes,
            },
            NoteTarget::Slot(slot, bytes) => match direction {
                Direction::Ingress => self.rows[index].roots[slot].ingress = bytes,
                Direction::Egress => self.rows[index].roots[slot].egress = bytes,
            },
        }
    }

    fn issue_lease(&mut self, index: usize, slot: usize) -> Result<RootHandle, BookError> {
        if self.rows[index].roots[slot].leases.len() >= ROOT_LEASES {
            return Err(BookError::Saturated);
        }
        let lease = self.rows[index].roots[slot].next_lease;
        let next = lease.checked_add(1).ok_or(BookError::Overflow)?;
        let generation = self.rows[index].roots[slot].generation;
        let account = self.rows[index].account;
        self.rows[index].roots[slot].next_lease = next;
        self.rows[index].roots[slot].leases.push(lease);
        Ok(RootHandle {
            process_generation: self.generation,
            account,
            root_generation: generation,
            lease,
        })
    }

    /// Remembers a full root in one of 64 slots. A full breakout replaces an
    /// inactive slot or counts a collapse. Either way the owner byte totals
    /// are unchanged: the root has no separate quota. Generation and the
    /// collapse counter are committed together, or neither is.
    fn open_root(&mut self, account: u64, root: &[u8]) -> Result<RootOpen, BookError> {
        if root.is_empty() || root.len() > ROOT_BYTES {
            return Err(BookError::Range);
        }
        let index = self.row_account(account)?;
        if let Some(slot) = self.rows[index].roots.iter().position(|slot| slot.used && slot.root == root) {
            let handle = self.issue_lease(index, slot)?;
            return Ok(RootOpen::Lease(handle));
        }
        let generation = self.rows[index].next_root_gen;
        let next_gen = generation.checked_add(1).ok_or(BookError::Overflow)?;
        let free = self.rows[index].roots.iter().position(|slot| !slot.used);
        let inactive = self.rows[index].roots.iter().position(|slot| slot.used && slot.sessions() == 0);
        let (slot, collapse) = match (free, inactive) {
            (Some(slot), _) => (Some(slot), false),
            (None, Some(slot)) => (Some(slot), true),
            (None, None) => (None, true),
        };
        let collapsed = if collapse {
            self.rows[index].rooms_collapsed.checked_add(1).ok_or(BookError::Overflow)?
        } else {
            self.rows[index].rooms_collapsed
        };
        if let Some(slot) = slot {
            // Preserve completed observations before reusing this generation.
            // Future observations of its live receipts also go to retained.
            // Preflight both directions before mutating any root state.
            let retained = RootBytes {
                ingress: self.rows[index].retained.ingress.checked_merge(self.rows[index].roots[slot].ingress)?,
                egress: self.rows[index].retained.egress.checked_merge(self.rows[index].roots[slot].egress)?,
            };
            self.rows[index].retained = retained;
            self.rows[index].next_root_gen = next_gen;
            self.rows[index].rooms_collapsed = collapsed;
            self.rows[index].roots[slot] = RootSlot {
                used: true,
                generation,
                root: root.to_vec(),
                ingress: FlowBytes::default(),
                egress: FlowBytes::default(),
                next_lease: 1,
                leases: Vec::new(),
            };
            let handle = self.issue_lease(index, slot)?;
            Ok(RootOpen::Lease(handle))
        } else {
            self.rows[index].rooms_collapsed = collapsed;
            Ok(RootOpen::Collapsed { process_generation: self.generation, account })
        }
    }

    fn close_root(&mut self, handle: RootHandle) -> Result<(), BookError> {
        if handle.process_generation != self.generation {
            return Err(BookError::Stale);
        }
        let index = self.row_account(handle.account)?;
        let Some(slot) = self.rows[index]
            .roots
            .iter()
            .position(|slot| slot.used && slot.generation == handle.root_generation)
        else {
            return Err(BookError::Stale);
        };
        if let Some(pos) = self.rows[index].roots[slot].leases.iter().position(|lease| *lease == handle.lease) {
            self.rows[index].roots[slot].leases.remove(pos);
            return Ok(());
        }
        if handle.lease < self.rows[index].roots[slot].next_lease {
            return Ok(());
        }
        Err(BookError::Stale)
    }

    fn restart(&mut self) {
        self.generation = self.generation.checked_add(1).unwrap_or(1);
        for row in self.rows.iter_mut() {
            *row = Row::empty();
        }
        self.next_account = 1;
        self.next_receipt = 1;
        self.live_receipts = 0;
        self.live_bytes = 0;
        self.parked_receipts = 0;
        self.parked_bytes = 0;
        self.global_park_blocked = false;
        self.enforcing = false;
    }
}

/// One owner row as copied for export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnerCopy {
    pub owner: [u8; 32],
    pub account: u64,
    pub totals: Totals,
    pub live_receipts: u32,
    pub parked_receipts: u32,
    /// Residue as of that bucket's last refill.
    pub ingress_residue: u64,
    pub egress_residue: u64,
    pub rooms_collapsed: u64,
    pub retained: RootBytes,
    pub sessions: u32,
    /// Occupied root slots, active or not.
    pub rooms: u32,
}

/// One occupied root slot as copied for export, active or inactive. `root` is a
/// range into [`BookCopy::roots`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomCopy {
    pub account: u64,
    pub slot: u32,
    pub generation: u64,
    pub root: std::ops::Range<u32>,
    pub bytes: RootBytes,
    pub sessions: u32,
}

/// A bounded copy of the book. See [`OwnerBook::copy_rows`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookCopy {
    pub generation: u64,
    pub max_owners: usize,
    pub owners: Vec<OwnerCopy>,
    pub rooms: Vec<RoomCopy>,
    /// Every copied root, back to back. Sized exactly before the copy.
    pub roots: Vec<u8>,
    pub rooms_omitted: u64,
    pub room_bytes_omitted: u64,
    pub live_receipts: u64,
    pub live_bytes: u64,
    pub parked_receipts: u64,
    pub parked_bytes: u64,
}

impl BookCopy {
    /// The root bytes of one copied room.
    pub fn root(&self, room: &RoomCopy) -> &[u8] {
        &self.roots[room.root.start as usize..room.root.end as usize]
    }

    /// Heap bytes this copy owns, from capacities, not lengths.
    pub fn allocated(&self) -> usize {
        self.owners.capacity() * std::mem::size_of::<OwnerCopy>()
            + self.rooms.capacity() * std::mem::size_of::<RoomCopy>()
            + self.roots.capacity()
    }
}

/// Process-local book. Enforcement starts false. Turning it on does not attach
/// an observer, admit a session, or write a snapshot.
pub struct OwnerBook {
    inner: Mutex<Inner>,
}

impl OwnerBook {
    pub fn new(generation: u64) -> Result<Self, BookError> {
        Self::with_owner_cap(MAX_OWNERS, generation)
    }

    pub fn with_owner_cap(max_owners: usize, generation: u64) -> Result<Self, BookError> {
        Ok(Self { inner: Mutex::new(Inner::new(max_owners, generation)?) })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Inner>, BookError> {
        self.inner.lock().map_err(|_| BookError::Closed)
    }

    pub fn set_enforcing(&self, on: bool) -> Result<(), BookError> {
        self.lock()?.enforcing = on;
        Ok(())
    }

    pub fn enforcing(&self) -> Result<bool, BookError> {
        Ok(self.lock()?.enforcing)
    }

    pub fn generation(&self) -> Result<u64, BookError> {
        Ok(self.lock()?.generation)
    }

    /// Opaque account. Not a prefix of the 32-byte owner. The same owner returns
    /// the same id. A full table refuses a new owner and does not clear a live row.
    pub fn admit(&self, owner: &[u8; 32]) -> Result<u64, BookError> {
        self.lock()?.admit(owner)
    }

    pub fn reserve(
        &self,
        account: u64,
        direction: Direction,
        start: u64,
        len: u64,
        now_ms: u64,
    ) -> Result<u64, BookError> {
        self.lock()?.reserve(account, direction, start, len, now_ms, None)
    }

    /// Reserve against a live root lease or an explicit collapsed disposition.
    /// The receipt keeps that generation. A later replacement does not receive
    /// the bytes.
    pub fn reserve_root(
        &self,
        account: u64,
        direction: Direction,
        start: u64,
        len: u64,
        now_ms: u64,
        root: RootOpen,
    ) -> Result<u64, BookError> {
        self.lock()?.reserve(account, direction, start, len, now_ms, Some(root))
    }

    pub fn settle(&self, account: u64, id: u64, generation: u64, start: u64, len: u64) -> Result<(), BookError> {
        self.lock()?.settle(account, id, generation, start, len)
    }

    pub fn release(
        &self,
        account: u64,
        id: u64,
        generation: u64,
        start: u64,
        len: u64,
        now_ms: u64,
    ) -> Result<(), BookError> {
        self.lock()?.release(account, id, generation, start, len, now_ms)
    }

    /// Terminal release of the last `len` bytes only. The settled prefix and the
    /// unsettled middle stay on the receipt. A writer that never took those bytes
    /// reports them here before it settles or parks the bytes it did take.
    pub fn release_tail(&self, account: u64, id: u64, generation: u64, len: u64, now_ms: u64) -> Result<(), BookError> {
        self.lock()?.release_tail(account, id, generation, len, now_ms)
    }

    /// Fold one unresolved receipt into parked debt. Failure leaves it live and
    /// refuses later reserves. It does not subtract debt from the byte burst.
    pub fn retire(&self, account: u64, id: u64, generation: u64, start: u64, len: u64) -> Result<(), BookError> {
        self.lock()?.retire(account, id, generation, start, len)
    }

    pub fn open_session(&self, account: u64) -> Result<(), BookError> {
        self.lock()?.open_session(account)
    }

    pub fn close_session(&self, account: u64) -> Result<(), BookError> {
        self.lock()?.close_session(account)
    }

    /// Record one full root. `Collapsed` means the 64 slots were all active.
    /// Each `Lease` is one live open. A second open of the same root is another
    /// lease on that generation. It does not change byte totals.
    pub fn open_root(&self, account: u64, root: &[u8]) -> Result<RootOpen, BookError> {
        self.lock()?.open_root(account, root)
    }

    /// Consume one lease. A repeated close of that lease is a no-op. A handle
    /// from an older process generation or a replaced slot does not change the
    /// live root.
    pub fn close_root(&self, handle: RootHandle) -> Result<(), BookError> {
        self.lock()?.close_root(handle)
    }

    pub fn root_bytes(&self, account: u64, root: &[u8]) -> Result<Option<RootBytes>, BookError> {
        let inner = self.lock()?;
        let index = inner.row_account(account)?;
        Ok(inner.rows[index].roots.iter().find(|slot| slot.used && slot.root == root).map(|slot| RootBytes {
            ingress: slot.ingress,
            egress: slot.egress,
        }))
    }

    pub fn retained_bytes(&self, account: u64) -> Result<RootBytes, BookError> {
        let inner = self.lock()?;
        let index = inner.row_account(account)?;
        Ok(inner.rows[index].retained)
    }

    pub fn root_sessions(&self, account: u64, root: &[u8]) -> Result<Option<u32>, BookError> {
        let inner = self.lock()?;
        let index = inner.row_account(account)?;
        Ok(inner.rows[index].roots.iter().find(|slot| slot.used && slot.root == root).map(|slot| slot.sessions()))
    }

    pub fn rooms_collapsed(&self, account: u64) -> Result<u64, BookError> {
        let inner = self.lock()?;
        let index = inner.row_account(account)?;
        Ok(inner.rows[index].rooms_collapsed)
    }

    pub fn set_rate(
        &self,
        account: u64,
        direction: Direction,
        now_ms: u64,
        rate_bps: u64,
        capacity: u64,
    ) -> Result<(), BookError> {
        let mut inner = self.lock()?;
        let index = inner.row_account(account)?;
        let bucket = inner.rows[index].bucket_mut(direction);
        bucket.refill(now_ms)?;
        bucket.rate_bps = rate_bps;
        bucket.capacity = capacity;
        bucket.residue = bucket.residue.min(capacity);
        Ok(())
    }

    pub fn residue(&self, account: u64, direction: Direction) -> Result<u64, BookError> {
        let inner = self.lock()?;
        let index = inner.row_account(account)?;
        Ok(match direction {
            Direction::Ingress => inner.rows[index].ingress.residue,
            Direction::Egress => inner.rows[index].egress.residue,
        })
    }

    pub fn totals(&self, account: u64) -> Result<Totals, BookError> {
        let inner = self.lock()?;
        let index = inner.row_account(account)?;
        Ok(inner.rows[index].totals())
    }

    /// Copy every occupied owner row, then room detail for the longest prefix of
    /// occupied slots that `admit_room(root length)` accepts, under one lock, so
    /// owner, room, and retained totals are from one instant. The first refused
    /// room ends detail: it and every later slot are counted, not copied.
    ///
    /// Allocation is exact and up front: a counting pass sizes the owner and
    /// room vectors and one byte arena for every copied root, then a second pass
    /// fills them without growth. Nothing in the book changes.
    pub fn copy_rows(&self, mut admit_room: impl FnMut(usize) -> bool) -> Result<BookCopy, BookError> {
        let inner = self.lock()?;
        let occupied = inner.rows.iter().filter(|row| row.occupied).count();
        let slots = || {
            inner
                .rows
                .iter()
                .filter(|row| row.occupied)
                .flat_map(|row| row.roots.iter().enumerate().filter(|(_, slot)| slot.used).map(move |(i, slot)| (row, i, slot)))
        };
        let (mut admitted, mut arena_len, mut refused) = (0usize, 0usize, false);
        let (mut rooms_omitted, mut room_bytes_omitted) = (0u64, 0u64);
        for (_, _, slot) in slots() {
            if !refused && admit_room(slot.root.len()) {
                admitted += 1;
                arena_len += slot.root.len();
            } else {
                refused = true;
                rooms_omitted += 1;
                room_bytes_omitted = room_bytes_omitted.saturating_add(slot.root.len() as u64);
            }
        }
        let mut owners = Vec::new();
        owners.try_reserve_exact(occupied).map_err(|_| BookError::Saturated)?;
        for row in inner.rows.iter().filter(|row| row.occupied) {
            owners.push(OwnerCopy {
                owner: row.owner,
                account: row.account,
                totals: row.totals(),
                live_receipts: row.live.iter().filter(|slot| slot.used).count() as u32,
                parked_receipts: row.parked_count,
                ingress_residue: row.ingress.residue,
                egress_residue: row.egress.residue,
                rooms_collapsed: row.rooms_collapsed,
                retained: row.retained,
                sessions: row.sessions,
                rooms: row.roots.iter().filter(|slot| slot.used).count() as u32,
            });
        }
        let mut rooms = Vec::new();
        rooms.try_reserve_exact(admitted).map_err(|_| BookError::Saturated)?;
        let mut roots = Vec::new();
        roots.try_reserve_exact(arena_len).map_err(|_| BookError::Saturated)?;
        for (row, index, slot) in slots().take(admitted) {
            let start = roots.len() as u32;
            roots.extend_from_slice(&slot.root);
            rooms.push(RoomCopy {
                account: row.account,
                slot: index as u32,
                generation: slot.generation,
                root: start..roots.len() as u32,
                bytes: RootBytes { ingress: slot.ingress, egress: slot.egress },
                sessions: slot.sessions(),
            });
        }
        Ok(BookCopy {
            generation: inner.generation,
            max_owners: inner.max_owners,
            owners,
            rooms,
            roots,
            rooms_omitted,
            room_bytes_omitted,
            live_receipts: inner.live_receipts as u64,
            live_bytes: inner.live_bytes,
            parked_receipts: inner.parked_receipts as u64,
            parked_bytes: inner.parked_bytes,
        })
    }

    /// New generation. Old receipt ids are rejected. Nothing is settled or refunded
    /// into the new rows.
    pub fn restart(&self) -> Result<u64, BookError> {
        let mut inner = self.lock()?;
        inner.restart();
        Ok(inner.generation)
    }

    #[cfg(test)]
    fn force_settled(&self, account: u64, settled: u64) -> Result<(), BookError> {
        let mut inner = self.lock()?;
        let index = inner.row_account(account)?;
        inner.rows[index].settled = settled;
        Ok(())
    }

    #[cfg(test)]
    fn force_counters(&self, account: u64, reserved: u64, settled: u64, next_receipt: u64) -> Result<(), BookError> {
        let mut inner = self.lock()?;
        let index = inner.row_account(account)?;
        inner.rows[index].reserved = reserved;
        inner.rows[index].settled = settled;
        inner.next_receipt = next_receipt;
        Ok(())
    }

    #[cfg(test)]
    fn force_ingress(&self, account: u64, residue: u64, last_ms: u64, rate_bps: u64) -> Result<(), BookError> {
        let mut inner = self.lock()?;
        let index = inner.row_account(account)?;
        inner.rows[index].ingress.residue = residue;
        inner.rows[index].ingress.last_ms = last_ms;
        inner.rows[index].ingress.rate_bps = rate_bps;
        Ok(())
    }

    #[cfg(test)]
    fn ingress_last_ms(&self, account: u64) -> Result<u64, BookError> {
        let inner = self.lock()?;
        let index = inner.row_account(account)?;
        Ok(inner.rows[index].ingress.last_ms)
    }

    #[cfg(test)]
    fn force_released(&self, account: u64, released: u64) -> Result<(), BookError> {
        let mut inner = self.lock()?;
        let index = inner.row_account(account)?;
        inner.rows[index].released = released;
        Ok(())
    }

    /// Process live and parked aggregates against the sum of every row.
    #[cfg(test)]
    fn process_matches_rows(&self) -> bool {
        let inner = self.lock().unwrap();
        let live: u64 = inner.rows.iter().map(Row::live_bytes).sum();
        let count: usize = inner.rows.iter().map(|row| row.live.iter().filter(|s| s.used).count()).sum();
        let parked: u64 = inner.rows.iter().map(|row| row.parked_bytes).sum();
        live == inner.live_bytes && count == inner.live_receipts && parked == inner.parked_bytes
    }

    /// Owner settled/released/parked equal the sum over root slots and retained.
    #[cfg(test)]
    fn roots_match_owner(&self, account: u64) -> bool {
        let inner = self.lock().unwrap();
        let row = &inner.rows[inner.row_account(account).unwrap()];
        let mut sum = FlowBytes::default();
        let flows = row
            .roots
            .iter()
            .filter(|slot| slot.used)
            .flat_map(|slot| [slot.ingress, slot.egress])
            .chain([row.retained.ingress, row.retained.egress]);
        for flow in flows {
            sum = sum.checked_merge(flow).unwrap();
        }
        sum.settled == row.settled && sum.released == row.released && sum.parked == row.parked_bytes
    }

    #[cfg(test)]
    fn force_next_root_gen(&self, account: u64, generation: u64) -> Result<(), BookError> {
        let mut inner = self.lock()?;
        let index = inner.row_account(account)?;
        inner.rows[index].next_root_gen = generation;
        Ok(())
    }

    #[cfg(test)]
    fn force_rooms_collapsed(&self, account: u64, collapsed: u64) -> Result<(), BookError> {
        let mut inner = self.lock()?;
        let index = inner.row_account(account)?;
        inner.rows[index].rooms_collapsed = collapsed;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    fn owner(byte: u8) -> [u8; 32] {
        let mut owner = [0u8; 32];
        owner[31] = byte;
        owner
    }

    fn book(cap: usize) -> OwnerBook {
        let book = OwnerBook::with_owner_cap(cap, 7).unwrap();
        book.set_enforcing(true).unwrap();
        book
    }

    #[test]
    fn default_is_off_and_mint_phase_is_not_this_book() {
        let book = OwnerBook::new(1).unwrap();
        assert!(!book.enforcing().unwrap());
        let account = book.admit(&owner(1)).unwrap();
        assert_eq!(
            book.reserve(account, Direction::Ingress, 0, 1, 0).unwrap_err(),
            BookError::Off
        );
        assert_eq!(
            crate::Limits::from_values(Some("true"), Some("owner_book"), Some("64"), Some("4096")).mode,
            crate::Mode::FailClosed
        );
    }

    #[test]
    fn owner_caps_one_and_4096_do_not_evict() {
        let one = book(1);
        let first = one.admit(&owner(1)).unwrap();
        assert_eq!(one.admit(&owner(2)).unwrap_err(), BookError::Full);
        assert_eq!(one.admit(&owner(1)).unwrap(), first);

        let full = book(4096);
        let mut ids = Vec::with_capacity(4096);
        for n in 0..4096u32 {
            let mut key = [0u8; 32];
            key[28..].copy_from_slice(&n.to_le_bytes());
            ids.push(full.admit(&key).unwrap());
        }
        let mut extra = [0u8; 32];
        extra[0] = 9;
        assert!(OwnerBook::with_owner_cap(0, 1).is_err());
        assert!(OwnerBook::with_owner_cap(4097, 1).is_err());
        assert_eq!(full.admit(&extra).unwrap_err(), BookError::Full);
        assert_eq!(full.admit(&owner_key(0)).unwrap(), ids[0]);
        assert_eq!(ids.iter().collect::<std::collections::BTreeSet<_>>().len(), 4096);
    }

    fn owner_key(n: u32) -> [u8; 32] {
        let mut key = [0u8; 32];
        key[28..].copy_from_slice(&n.to_le_bytes());
        key
    }

    #[test]
    fn account_ids_are_not_owner_prefixes() {
        let book = book(2);
        let mut key = [0x11u8; 32];
        key[..8].copy_from_slice(&7u64.to_le_bytes());
        let account = book.admit(&key).unwrap();
        assert_ne!(account, 7);
        assert_ne!(account, u64::from_le_bytes(key[..8].try_into().unwrap()));
        assert_ne!(book.admit(&[0x22; 32]).unwrap(), account);
    }

    #[test]
    fn refill_keeps_fraction_and_rejects_a_backward_clock() {
        let book = book(1);
        let account = book.admit(&owner(1)).unwrap();
        book.set_rate(account, Direction::Ingress, 0, 1, 10).unwrap();
        let drained = book.reserve(account, Direction::Ingress, 0, 10, 0).unwrap();
        book.retire(account, drained, book.generation().unwrap(), 0, 10).unwrap();
        assert_eq!(book.residue(account, Direction::Ingress).unwrap(), 0);
        book.set_rate(account, Direction::Ingress, 7_999, 1, 10).unwrap();
        assert_eq!(book.residue(account, Direction::Ingress).unwrap(), 0);
        book.set_rate(account, Direction::Ingress, 8_000, 1, 10).unwrap();
        assert_eq!(book.residue(account, Direction::Ingress).unwrap(), 1);
        assert_eq!(
            book.set_rate(account, Direction::Ingress, 7_000, 1, 10).unwrap_err(),
            BookError::ClockBackward
        );
        assert_eq!(book.residue(account, Direction::Ingress).unwrap(), 1);
    }

    #[test]
    fn rate_change_refills_at_the_old_rate_then_clamps() {
        let book = book(1);
        let account = book.admit(&owner(1)).unwrap();
        book.set_rate(account, Direction::Ingress, 0, 8_000, 100).unwrap();
        book.set_rate(account, Direction::Ingress, 1_000, 0, 3).unwrap();
        assert_eq!(book.residue(account, Direction::Ingress).unwrap(), 3);
    }

    #[test]
    fn reserve_release_settle_and_session_close_conserve() {
        let book = book(1);
        let account = book.admit(&owner(1)).unwrap();
        let generation = book.generation().unwrap();
        let id = book.reserve(account, Direction::Ingress, 4, 32, 0).unwrap();
        assert_eq!(
            book.settle(account, id, generation, 5, 32).unwrap_err(),
            BookError::Range
        );
        book.open_session(account).unwrap();
        book.close_session(account).unwrap();
        let after_slot = book.totals(account).unwrap();
        assert_eq!(after_slot.live_outstanding, 32);
        book.settle(account, id, generation, 4, 32).unwrap();
        assert_eq!(book.settle(account, id, generation, 4, 32).unwrap_err(), BookError::Stale);
        let settled = book.totals(account).unwrap();
        assert!(settled.conserved());
        assert_eq!(settled.settled, 32);
        assert_eq!(settled.live_outstanding, 0);
        assert_eq!(book.residue(account, Direction::Ingress).unwrap(), LIVE_BYTES_OWNER - 32);

        let other = book.reserve(account, Direction::Ingress, 0, 8, 0).unwrap();
        book.release(account, other, generation, 0, 8, 0).unwrap();
        let released = book.totals(account).unwrap();
        assert!(released.conserved());
        assert_eq!(released.terminally_released, 8);
        assert_eq!(book.residue(account, Direction::Ingress).unwrap(), LIVE_BYTES_OWNER - 32);
        assert_eq!(
            book.release(account, other, generation, 0, 8, 0).unwrap_err(),
            BookError::Stale
        );
        assert_eq!(
            book.settle(account, id, generation, 5, 32).unwrap_err(),
            BookError::Stale
        );
    }

    #[test]
    fn late_observation_does_not_refund_and_stale_generation_is_empty() {
        let book = book(1);
        let account = book.admit(&owner(1)).unwrap();
        let generation = book.generation().unwrap();
        let id = book.reserve(account, Direction::Ingress, 0, 16, 0).unwrap();
        book.settle(account, id, generation, 0, 16).unwrap();
        assert_eq!(book.residue(account, Direction::Ingress).unwrap(), LIVE_BYTES_OWNER - 16);
        let next = book.restart().unwrap();
        assert_ne!(next, generation);
        assert!(!book.enforcing().unwrap());
        book.set_enforcing(true).unwrap();
        let again = book.admit(&owner(1)).unwrap();
        assert_eq!(
            book.settle(again, id, generation, 0, 16).unwrap_err(),
            BookError::Stale
        );
        assert_eq!(book.totals(again).unwrap().reserved, 0);
        assert_eq!(book.residue(again, Direction::Ingress).unwrap(), LIVE_BYTES_OWNER);
    }

    #[test]
    fn live_and_parked_caps_saturate_without_dropping_other_owners() {
        let book = book(2);
        let account = book.admit(&owner(1)).unwrap();
        let other = book.admit(&owner(2)).unwrap();
        let generation = book.generation().unwrap();
        let mut ids = Vec::new();
        for n in 0..LIVE_RECEIPTS_OWNER {
            ids.push(book.reserve(account, Direction::Ingress, n as u64, 1, 0).unwrap());
        }
        assert_eq!(
            book.reserve(account, Direction::Ingress, 9_000, 1, 0).unwrap_err(),
            BookError::Saturated
        );
        for (n, id) in ids.iter().copied().enumerate() {
            book.retire(account, id, generation, n as u64, 1).unwrap();
        }
        let still = book.reserve(account, Direction::Ingress, 9, 1, 0).unwrap();
        assert_eq!(
            book.retire(account, still, generation, 9, 1).unwrap_err(),
            BookError::Saturated
        );
        assert_eq!(book.totals(account).unwrap().live_outstanding, 1);
        assert_eq!(book.totals(account).unwrap().parked_debt, LIVE_RECEIPTS_OWNER as u64);
        assert!(book.totals(account).unwrap().conserved());
        assert_eq!(
            book.reserve(account, Direction::Ingress, 10, 1, 0).unwrap_err(),
            BookError::Saturated
        );
        let other_id = book.reserve(other, Direction::Ingress, 0, 4, 0).unwrap();
        assert_eq!(book.totals(other).unwrap().live_outstanding, 4);
        book.settle(other, other_id, generation, 0, 4).unwrap();
        assert!(book.totals(other).unwrap().conserved());
    }

    #[test]
    fn byte_caps_and_checked_overflow_refuse() {
        let book = book(9);
        let generation = book.generation().unwrap();
        let mut held = Vec::new();
        for n in 0..8u8 {
            let account = book.admit(&owner(n)).unwrap();
            held.push((account, book.reserve(account, Direction::Ingress, 0, LIVE_BYTES_OWNER, 0).unwrap()));
        }
        let last = book.admit(&owner(9)).unwrap();
        let fit = LIVE_BYTES_PROCESS - 8 * LIVE_BYTES_OWNER;
        let id = book.reserve(last, Direction::Ingress, 0, fit, 0).unwrap();
        assert_eq!(
            book.reserve(last, Direction::Ingress, 1, 1, 0).unwrap_err(),
            BookError::Saturated
        );
        book.settle(last, id, generation, 0, fit).unwrap();
        book.force_settled(last, u64::MAX - 1).unwrap();
        let overflow = book.reserve(last, Direction::Ingress, 2, 2, 0).unwrap();
        assert_eq!(
            book.settle(last, overflow, generation, 2, 2).unwrap_err(),
            BookError::Overflow
        );
        assert_eq!(book.totals(last).unwrap().live_outstanding, 2);
        let _ = held;
    }

    #[test]
    fn concurrent_owners_do_not_share_reservations() {
        let book = Arc::new(book(2));
        let left = book.admit(&owner(1)).unwrap();
        let right = book.admit(&owner(2)).unwrap();
        let generation = book.generation().unwrap();
        let a = Arc::clone(&book);
        let b = Arc::clone(&book);
        let first = thread::spawn(move || a.reserve(left, Direction::Ingress, 0, 5, 0).unwrap());
        let second = thread::spawn(move || b.reserve(right, Direction::Egress, 3, 7, 0).unwrap());
        let left_id = first.join().unwrap();
        let right_id = second.join().unwrap();
        book.settle(left, left_id, generation, 0, 5).unwrap();
        book.release(right, right_id, generation, 3, 7, 0).unwrap();
        assert_eq!(book.totals(left).unwrap().settled, 5);
        assert_eq!(book.totals(right).unwrap().terminally_released, 7);
        assert!(book.totals(left).unwrap().conserved());
        assert!(book.totals(right).unwrap().conserved());
    }

    #[test]
    fn partial_prefix_then_tail_releases_once() {
        let book = book(1);
        let account = book.admit(&owner(1)).unwrap();
        let generation = book.generation().unwrap();
        let id = book.reserve(account, Direction::Ingress, 0, 100, 0).unwrap();
        book.settle(account, id, generation, 0, 40).unwrap();
        book.settle(account, id, generation, 0, 40).unwrap();
        book.settle(account, id, generation, 0, 20).unwrap();
        assert_eq!(
            book.settle(account, id, generation, 10, 20).unwrap_err(),
            BookError::Range
        );
        assert_eq!(book.totals(account).unwrap().live_outstanding, 60);
        assert_eq!(book.totals(account).unwrap().settled, 40);
        assert_eq!(book.settle(account, id, generation, 40, 0).unwrap_err(), BookError::Range);
        book.settle(account, id, generation, 0, 50).unwrap();
        assert_eq!(book.totals(account).unwrap().settled, 50);
        assert_eq!(book.totals(account).unwrap().live_outstanding, 50);
        assert_eq!(
            book.release(account, id, generation, 0, 100, 0).unwrap_err(),
            BookError::Range
        );
        assert_eq!(book.totals(account).unwrap().live_outstanding, 50);
        book.release(account, id, generation, 50, 50, 0).unwrap();
        assert_eq!(
            book.release(account, id, generation, 50, 50, 0).unwrap_err(),
            BookError::Stale
        );
        let totals = book.totals(account).unwrap();
        assert!(totals.conserved());
        assert_eq!(totals.settled, 50);
        assert_eq!(totals.terminally_released, 50);
        assert_eq!(totals.live_outstanding, 0);
        assert_eq!(book.residue(account, Direction::Ingress).unwrap(), LIVE_BYTES_OWNER - 50);

        let again = book.reserve(account, Direction::Ingress, 0, 100, 0).unwrap();
        assert_eq!(
            book.settle(again, again, generation, 0, 40).unwrap_err(),
            BookError::Unknown
        );
        book.settle(account, again, generation, 0, 40).unwrap();
        book.retire(account, again, generation, 40, 60).unwrap();
        assert_eq!(
            book.release(account, again, generation, 40, 60, 0).unwrap_err(),
            BookError::Stale
        );
        let parked = book.totals(account).unwrap();
        assert!(parked.conserved());
        assert_eq!(parked.settled, 90);
        assert_eq!(parked.parked_debt, 60);
        assert_eq!(parked.live_outstanding, 0);
    }

    /// Writer order on a cancelled stream: settle a delivered prefix, release
    /// the bytes the stream never took, then settle or park the written middle.
    #[test]
    fn unwritten_tail_releases_before_the_written_middle() {
        let book = book(1);
        let account = book.admit(&owner(1)).unwrap();
        let generation = book.generation().unwrap();
        let handle = match book.open_root(account, b"t/x/room").unwrap() {
            RootOpen::Lease(handle) => handle,
            RootOpen::Collapsed { .. } => panic!("slot"),
        };
        let id = book
            .reserve_root(account, Direction::Egress, 1_000, 100, 0, RootOpen::Lease(handle))
            .unwrap();
        book.settle(account, id, generation, 1_000, 20).unwrap();
        assert_eq!(book.release_tail(account, id, generation, 0, 0).unwrap_err(), BookError::Range);
        assert_eq!(book.release_tail(account, id, generation, 81, 0).unwrap_err(), BookError::Range);
        assert_eq!(book.release_tail(account, id, generation + 1, 10, 0).unwrap_err(), BookError::Stale);
        book.release_tail(account, id, generation, 50, 0).unwrap();
        let mid = book.totals(account).unwrap();
        assert!(mid.conserved());
        assert_eq!((mid.settled, mid.terminally_released, mid.live_outstanding), (20, 50, 30));
        assert_eq!(book.residue(account, Direction::Egress).unwrap(), 16_000_000 - 50);
        // The shrunk receipt no longer reaches the released bytes.
        assert_eq!(book.settle(account, id, generation, 1_020, 31).unwrap_err(), BookError::Range);
        assert_eq!(book.retire(account, id, generation, 1_020, 80).unwrap_err(), BookError::Range);
        book.settle(account, id, generation, 1_020, 10).unwrap();
        book.retire(account, id, generation, 1_030, 20).unwrap();
        assert_eq!(book.release_tail(account, id, generation, 1, 0).unwrap_err(), BookError::Stale);
        let done = book.totals(account).unwrap();
        assert!(done.conserved());
        assert_eq!(
            (done.reserved, done.settled, done.terminally_released, done.parked_debt, done.live_outstanding),
            (100, 30, 50, 20, 0)
        );
        let bytes = book.root_bytes(account, b"t/x/room").unwrap().unwrap();
        assert_eq!(bytes.egress, FlowBytes { settled: 30, released: 50, parked: 20 });

        // A tail equal to the whole outstanding is the terminal release.
        let all = book.reserve(account, Direction::Egress, 0, 40, 0).unwrap();
        book.settle(account, all, generation, 0, 15).unwrap();
        book.release_tail(account, all, generation, 25, 0).unwrap();
        assert_eq!(book.settle(account, all, generation, 15, 1).unwrap_err(), BookError::Stale);
        let whole = book.totals(account).unwrap();
        assert!(whole.conserved());
        assert_eq!((whole.terminally_released, whole.live_outstanding), (75, 0));
    }

    /// Tail release before any prefix settle, repeated and overlapping tails,
    /// stale generation, overflow preflight, and exact conservation across the
    /// owner, its roots plus retained, and the process aggregates.
    #[test]
    fn release_tail_edges_conserve_owner_roots_and_process() {
        let book = book(2);
        let account = book.admit(&owner(1)).unwrap();
        let other = book.admit(&owner(2)).unwrap();
        let generation = book.generation().unwrap();
        let lease = |account| match book.open_root(account, b"t/r").unwrap() {
            RootOpen::Lease(handle) => RootOpen::Lease(handle),
            RootOpen::Collapsed { .. } => panic!("slot"),
        };
        let (root_a, root_b) = (lease(account), lease(other));
        let check = |when: &str| {
            assert!(book.totals(account).unwrap().conserved(), "{when}");
            assert!(book.totals(other).unwrap().conserved(), "{when}");
            assert!(book.roots_match_owner(account), "{when}");
            assert!(book.roots_match_owner(other), "{when}");
            assert!(book.process_matches_rows(), "{when}");
        };

        // Tail first, then the prefix in two settles, then nothing left.
        let a = book.reserve_root(account, Direction::Egress, 0, 100, 0, root_a).unwrap();
        book.release_tail(account, a, generation, 30, 0).unwrap();
        check("tail first");
        // A second tail is the next bytes back from the new end, not the same ones.
        book.release_tail(account, a, generation, 10, 0).unwrap();
        assert_eq!(book.totals(account).unwrap().live_outstanding, 60);
        // The released span is gone: a settle reaching it overlaps.
        assert_eq!(book.settle(account, a, generation, 0, 61).unwrap_err(), BookError::Range);
        book.settle(account, a, generation, 0, 25).unwrap();
        // A repeated prefix is a no-op; an overlap that is not the prefix is refused.
        book.settle(account, a, generation, 0, 25).unwrap();
        assert_eq!(book.settle(account, a, generation, 10, 30).unwrap_err(), BookError::Range);
        assert_eq!(book.release_tail(account, a, generation, 36, 0).unwrap_err(), BookError::Range);
        book.settle(account, a, generation, 25, 35).unwrap();
        assert_eq!(book.release_tail(account, a, generation, 1, 0).unwrap_err(), BookError::Stale);
        check("prefix after tails");
        let t = book.totals(account).unwrap();
        assert_eq!((t.settled, t.terminally_released, t.live_outstanding), (60, 40, 0));

        // Tail, then park of the whole middle with no settle at all.
        let b = book.reserve_root(account, Direction::Ingress, 7, 50, 0, root_a).unwrap();
        book.release_tail(account, b, generation, 20, 0).unwrap();
        assert_eq!(book.retire(account, b, generation, 7, 50).unwrap_err(), BookError::Range);
        book.retire(account, b, generation, 7, 30).unwrap();
        assert_eq!(book.release_tail(account, b, generation, 1, 0).unwrap_err(), BookError::Stale);
        check("tail then park");

        // Stale generation and foreign account change nothing.
        let c = book.reserve_root(other, Direction::Egress, 0, 40, 0, root_b).unwrap();
        let before = (book.totals(other).unwrap(), book.residue(other, Direction::Egress).unwrap());
        assert_eq!(book.release_tail(other, c, generation + 1, 10, 0).unwrap_err(), BookError::Stale);
        assert_eq!(book.release_tail(account, c, generation, 10, 0).unwrap_err(), BookError::Stale);
        assert_eq!((book.totals(other).unwrap(), book.residue(other, Direction::Egress).unwrap()), before);

        // Overflow of the released counter is refused before any write.
        book.force_released(other, u64::MAX - 5).unwrap();
        let seeded = (
            book.totals(other).unwrap(),
            book.residue(other, Direction::Egress).unwrap(),
            book.root_bytes(other, b"t/r").unwrap(),
        );
        assert_eq!(book.release_tail(other, c, generation, 10, 0).unwrap_err(), BookError::Overflow);
        assert_eq!(
            (
                book.totals(other).unwrap(),
                book.residue(other, Direction::Egress).unwrap(),
                book.root_bytes(other, b"t/r").unwrap()
            ),
            seeded
        );
        assert!(book.process_matches_rows());
        book.force_released(other, 0).unwrap();
        book.release_tail(other, c, generation, 10, 0).unwrap();
        book.settle(other, c, generation, 0, 30).unwrap();
        check("other owner");
        let owner_a = book.root_bytes(account, b"t/r").unwrap().unwrap();
        assert_eq!(owner_a.egress, FlowBytes { settled: 60, released: 40, parked: 0 });
        assert_eq!(owner_a.ingress, FlowBytes { settled: 0, released: 20, parked: 30 });
        assert_eq!(book.root_bytes(other, b"t/r").unwrap().unwrap().egress, FlowBytes { settled: 30, released: 10, parked: 0 });
    }

    #[test]
    fn overflow_preflight_leaves_residue_and_ids() {
        let book = book(1);
        let account = book.admit(&owner(1)).unwrap();
        assert_eq!(
            book.reserve(account, Direction::Ingress, u64::MAX, 2, 0).unwrap_err(),
            BookError::Range
        );
        assert_eq!(book.residue(account, Direction::Ingress).unwrap(), LIVE_BYTES_OWNER);
        assert_eq!(book.totals(account).unwrap().reserved, 0);

        book.force_ingress(account, 0, 0, 8_000).unwrap();
        book.force_counters(account, u64::MAX, u64::MAX, 1).unwrap();
        assert_eq!(
            book.reserve(account, Direction::Ingress, 0, 1, 8_000).unwrap_err(),
            BookError::Overflow
        );
        assert_eq!(book.residue(account, Direction::Ingress).unwrap(), 0);
        assert_eq!(book.ingress_last_ms(account).unwrap(), 0);
        assert_eq!(book.totals(account).unwrap().reserved, u64::MAX);
        assert_eq!(book.totals(account).unwrap().live_outstanding, 0);

        book.force_ingress(account, LIVE_BYTES_OWNER, 8_000, 0).unwrap();
        book.force_counters(account, 0, 0, u64::MAX).unwrap();
        assert_eq!(
            book.reserve(account, Direction::Ingress, 0, 1, 8_000).unwrap_err(),
            BookError::Overflow
        );
        assert_eq!(book.residue(account, Direction::Ingress).unwrap(), LIVE_BYTES_OWNER);
        assert_eq!(book.totals(account).unwrap().reserved, 0);
        assert_eq!(book.totals(account).unwrap().live_outstanding, 0);
    }

    fn lease(open: RootOpen) -> RootHandle {
        match open {
            RootOpen::Lease(handle) => handle,
            RootOpen::Collapsed { .. } => panic!("expected a root lease"),
        }
    }

    #[test]
    fn full_roots_collapse_without_a_byte_bypass() {
        let off = OwnerBook::new(1).unwrap();
        let quiet = off.admit(&owner(9)).unwrap();
        let quiet_open = off.open_root(quiet, b"t/owner/room").unwrap();
        assert_eq!(lease(quiet_open).root_generation, 1);
        assert_eq!(off.reserve(quiet, Direction::Ingress, 0, 1, 0).unwrap_err(), BookError::Off);

        let book = book(2);
        let account = book.admit(&owner(1)).unwrap();
        let other = book.admit(&owner(2)).unwrap();
        let held = book.reserve(account, Direction::Ingress, 0, 10, 0).unwrap();
        let mut handles = Vec::new();
        for n in 0..ROOT_SLOTS {
            let root = format!("t/owner/room-{n}");
            let handle = lease(book.open_root(account, root.as_bytes()).unwrap());
            assert_eq!(handle.root_generation, (n as u64) + 1);
            handles.push(handle);
        }
        assert_eq!(book.rooms_collapsed(account).unwrap(), 0);
        assert!(matches!(book.open_root(account, b"t/owner/extra").unwrap(), RootOpen::Collapsed { .. }));
        assert_eq!(book.rooms_collapsed(account).unwrap(), 1);
        assert_eq!(book.totals(account).unwrap().reserved, 10);
        assert_eq!(book.totals(account).unwrap().live_outstanding, 10);
        let again = lease(book.open_root(account, b"t/owner/room-0").unwrap());
        assert_eq!(again.root_generation, handles[0].root_generation);
        assert_ne!(again.lease, handles[0].lease);
        assert_eq!(book.rooms_collapsed(account).unwrap(), 1);
        book.close_root(handles[0]).unwrap();
        book.close_root(handles[0]).unwrap();
        assert_eq!(book.root_sessions(account, b"t/owner/room-0").unwrap(), Some(1));
        book.close_root(again).unwrap();
        let replaced = lease(book.open_root(account, b"t/owner/~open/next").unwrap());
        assert_eq!(replaced.root_generation, ROOT_SLOTS as u64 + 1);
        assert_eq!(book.rooms_collapsed(account).unwrap(), 2);
        assert_eq!(book.close_root(handles[0]).unwrap_err(), BookError::Stale);
        assert_eq!(book.root_sessions(account, b"t/owner/~open/next").unwrap(), Some(1));
        assert_eq!(book.open_root(account, b"").unwrap_err(), BookError::Range);
        book.force_next_root_gen(account, u64::MAX).unwrap();
        book.force_rooms_collapsed(account, u64::MAX).unwrap();
        assert_eq!(book.open_root(account, b"t/owner/overflow").unwrap_err(), BookError::Overflow);
        assert_eq!(book.rooms_collapsed(account).unwrap(), u64::MAX);
        book.close_root(replaced).unwrap();
        let long = vec![b'a'; ROOT_BYTES + 1];
        assert_eq!(book.open_root(account, &long).unwrap_err(), BookError::Range);
        assert_eq!(book.rooms_collapsed(account).unwrap(), u64::MAX);
        assert_eq!(book.totals(account).unwrap().live_outstanding, 10);

        let other_open = lease(book.open_root(other, b"t/other/room").unwrap());
        assert_eq!(other_open.root_generation, 1);
        let other_id = book.reserve(other, Direction::Ingress, 0, 4, 0).unwrap();
        book.settle(other, other_id, book.generation().unwrap(), 0, 4).unwrap();
        assert!(book.totals(other).unwrap().conserved());
        assert_eq!(book.totals(other).unwrap().settled, 4);
        book.settle(account, held, book.generation().unwrap(), 0, 10).unwrap();
        assert!(book.totals(account).unwrap().conserved());

        book.force_next_root_gen(other, u64::MAX).unwrap();
        book.force_rooms_collapsed(other, u64::MAX).unwrap();
        assert_eq!(book.open_root(other, b"t/other/fresh").unwrap_err(), BookError::Overflow);
        assert_eq!(book.rooms_collapsed(other).unwrap(), u64::MAX);
        book.close_root(other_open).unwrap();
        assert_eq!(book.open_root(other, b"t/other/fresh").unwrap_err(), BookError::Overflow);
        assert_eq!(book.rooms_collapsed(other).unwrap(), u64::MAX);
        assert_eq!(book.root_sessions(other, b"t/other/room").unwrap(), Some(0));
    }

    #[test]
    fn replacement_retains_completed_release_and_parked_totals() {
        let book = book(1);
        let account = book.admit(&owner(1)).unwrap();
        let generation = book.generation().unwrap();
        let old = lease(book.open_root(account, b"t/owner/old").unwrap());
        let released = book.reserve_root(account, Direction::Ingress, 0, 12, 0, RootOpen::Lease(old)).unwrap();
        book.release(account, released, generation, 0, 12, 0).unwrap();
        let parked = book.reserve_root(account, Direction::Egress, 0, 9, 0, RootOpen::Lease(old)).unwrap();
        book.retire(account, parked, generation, 0, 9).unwrap();
        for n in 0..ROOT_SLOTS - 1 {
            book.open_root(account, format!("t/owner/fill-{n}").as_bytes()).unwrap();
        }
        book.close_root(old).unwrap();
        let replacement = book.open_root(account, b"t/owner/new").unwrap();
        let retained = book.retained_bytes(account).unwrap();
        assert_eq!(retained.ingress.released, 12);
        assert_eq!(retained.egress.parked, 9);
        assert_eq!(book.root_bytes(account, b"t/owner/new").unwrap(), Some(RootBytes::default()));
        assert!(book.totals(account).unwrap().conserved());
        book.close_root(lease(replacement)).unwrap();
        book.open_root(account, b"t/owner/newer").unwrap();
        assert_eq!(book.retained_bytes(account).unwrap(), retained);
    }

    #[test]
    fn root_bytes_stay_on_the_capturing_generation() {
        let book = book(2);
        let account = book.admit(&owner(1)).unwrap();
        let generation = book.generation().unwrap();
        let first = lease(book.open_root(account, b"t/owner/a").unwrap());
        let second = lease(book.open_root(account, b"t/owner/a").unwrap());
        let other = lease(book.open_root(account, b"t/owner/b").unwrap());
        let id = book.reserve_root(account, Direction::Ingress, 0, 100, 0, RootOpen::Lease(first)).unwrap();
        book.settle(account, id, generation, 0, 40).unwrap();
        book.settle(account, id, generation, 0, 40).unwrap();
        book.release(account, id, generation, 40, 60, 0).unwrap();
        let root = book.root_bytes(account, b"t/owner/a").unwrap().unwrap();
        assert_eq!(root.ingress.settled, 40);
        assert_eq!(root.ingress.released, 60);
        assert_eq!(root.ingress.parked, 0);
        assert_eq!(book.root_bytes(account, b"t/owner/b").unwrap().unwrap(), RootBytes::default());
        assert_eq!(book.retained_bytes(account).unwrap(), RootBytes::default());
        let totals = book.totals(account).unwrap();
        assert_eq!(totals.settled, 40);
        assert_eq!(totals.terminally_released, 60);
        assert!(totals.conserved());
        book.close_root(first).unwrap();
        book.close_root(first).unwrap();
        assert_eq!(book.root_sessions(account, b"t/owner/a").unwrap(), Some(1));
        book.close_root(second).unwrap();

        let mut fillers = Vec::new();
        for n in 0..ROOT_SLOTS - 2 {
            let name = format!("t/owner/fill-{n}");
            fillers.push(lease(book.open_root(account, name.as_bytes()).unwrap()));
        }
        let old = lease(book.open_root(account, b"t/owner/old").unwrap());
        let late = book.reserve_root(account, Direction::Ingress, 0, 100, 0, RootOpen::Lease(old)).unwrap();
        book.settle(account, late, generation, 0, 40).unwrap();
        book.close_root(old).unwrap();
        let replacement = lease(book.open_root(account, b"t/owner/new").unwrap());
        assert_ne!(replacement.root_generation, old.root_generation);
        book.settle(account, late, generation, 0, 40).unwrap();
        book.release(account, late, generation, 40, 60, 0).unwrap();
        assert_eq!(book.root_bytes(account, b"t/owner/new").unwrap().unwrap(), RootBytes::default());
        assert!(book.root_bytes(account, b"t/owner/old").unwrap().is_none());
        let retained = book.retained_bytes(account).unwrap();
        assert_eq!(retained.ingress.settled, 80);
        assert_eq!(retained.ingress.released, 120);
        assert_eq!(book.totals(account).unwrap().settled, 80);
        assert_eq!(book.totals(account).unwrap().terminally_released, 120);
        assert!(book.totals(account).unwrap().conserved());
        assert_eq!(book.close_root(old).unwrap_err(), BookError::Stale);
        book.close_root(replacement).unwrap();
        book.close_root(replacement).unwrap();
        assert_eq!(book.root_sessions(account, b"t/owner/new").unwrap(), Some(0));

        let stale = RootHandle {
            process_generation: generation,
            account,
            root_generation: old.root_generation,
            lease: old.lease,
        };
        assert_eq!(book.close_root(stale).unwrap_err(), BookError::Stale);
        let reopened = lease(book.open_root(account, b"t/owner/old").unwrap());
        assert_ne!(reopened.root_generation, old.root_generation);
        assert_eq!(book.close_root(old).unwrap_err(), BookError::Stale);
        assert_eq!(book.root_sessions(account, b"t/owner/old").unwrap(), Some(1));

        let collapsed = book.open_root(account, b"t/owner/overflow").unwrap();
        assert!(matches!(collapsed, RootOpen::Collapsed { .. }));
        assert_eq!(book.rooms_collapsed(account).unwrap(), 4);
        let collapsed_id = book.reserve_root(account, Direction::Egress, 0, 9, 0, collapsed).unwrap();
        book.retire(account, collapsed_id, generation, 0, 9).unwrap();
        assert_eq!(book.retained_bytes(account).unwrap().egress.parked, 9);
        assert_eq!(book.totals(account).unwrap().parked_debt, 9);
        assert_eq!(book.root_bytes(account, b"t/owner/b").unwrap().unwrap(), RootBytes::default());

        let restarted = book.restart().unwrap();
        assert_ne!(restarted, generation);
        book.set_enforcing(true).unwrap();
        let again_account = book.admit(&owner(1)).unwrap();
        assert_eq!(book.close_root(reopened).unwrap_err(), BookError::Stale);
        assert_eq!(book.root_bytes(again_account, b"t/owner/old").unwrap(), None);
        let _ = (other, fillers);
    }
}
