//! Production owner book. Default off.
//!
//! `mint_iroh` does not construct this book and does not read it. Payload
//! enforcement and snapshot export are not started here. The table is a fixed
//! 4096 rows with no eviction and no growing map. Receipt slots are fixed arrays.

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
}

#[derive(Clone, Copy)]
struct Live {
    used: bool,
    id: u64,
    generation: u64,
    start: u64,
    len: u64,
    outstanding: u64,
    direction: Direction,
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
            direction: Direction::Ingress,
        }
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
        self.rows[index].bucket_mut(direction).refill(now_ms)?;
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
        let bucket = self.rows[index].bucket_mut(direction);
        if len > bucket.residue {
            return Err(BookError::Saturated);
        }
        bucket.residue -= len;
        let reserved = self.rows[index].reserved.checked_add(len).ok_or(BookError::Overflow)?;
        self.rows[index].reserved = reserved;
        let id = self.next_receipt;
        self.next_receipt = self.next_receipt.checked_add(1).ok_or(BookError::Overflow)?;
        let slot = self.rows[index].live.iter_mut().find(|slot| !slot.used).ok_or(BookError::Saturated)?;
        *slot = Live {
            used: true,
            id,
            generation: self.generation,
            start,
            len,
            outstanding: len,
            direction,
        };
        self.live_receipts += 1;
        self.live_bytes += len;
        Ok(id)
    }

    fn locate(&self, account: u64, id: u64, generation: u64, start: u64, len: u64) -> Result<(usize, usize), BookError> {
        let index = self.row_account(account)?;
        if generation != self.generation {
            return Err(BookError::Stale);
        }
        let slot = self.rows[index]
            .live
            .iter()
            .position(|live| live.used && live.id == id)
            .ok_or(BookError::Stale)?;
        let live = self.rows[index].live[slot];
        if live.generation != generation || live.start != start || live.len != len {
            return Err(BookError::Range);
        }
        Ok((index, slot))
    }

    fn take_live(&mut self, index: usize, slot: usize) -> Live {
        let live = self.rows[index].live[slot];
        self.rows[index].live[slot] = Live::empty();
        self.live_receipts -= 1;
        self.live_bytes -= live.outstanding;
        live
    }

    fn settle(&mut self, account: u64, id: u64, generation: u64, start: u64, len: u64) -> Result<(), BookError> {
        let (index, slot) = self.locate(account, id, generation, start, len)?;
        let outstanding = self.rows[index].live[slot].outstanding;
        let settled = self.rows[index].settled.checked_add(outstanding).ok_or(BookError::Overflow)?;
        self.rows[index].settled = settled;
        self.take_live(index, slot);
        Ok(())
    }

    fn release(&mut self, account: u64, id: u64, generation: u64, start: u64, len: u64, now_ms: u64) -> Result<(), BookError> {
        let (index, slot) = self.locate(account, id, generation, start, len)?;
        let direction = self.rows[index].live[slot].direction;
        self.rows[index].bucket_mut(direction).refill(now_ms)?;
        let outstanding = self.rows[index].live[slot].outstanding;
        let released = self.rows[index].released.checked_add(outstanding).ok_or(BookError::Overflow)?;
        self.rows[index].released = released;
        let bucket = self.rows[index].bucket_mut(direction);
        bucket.residue = bucket.residue.saturating_add(outstanding).min(bucket.capacity);
        self.take_live(index, slot);
        Ok(())
    }

    fn retire(&mut self, account: u64, id: u64, generation: u64, start: u64, len: u64) -> Result<(), BookError> {
        let (index, slot) = self.locate(account, id, generation, start, len)?;
        let outstanding = self.rows[index].live[slot].outstanding;
        let owner_count = self.rows[index].parked_count as usize + 1;
        let owner_bytes = self.rows[index].parked_bytes.checked_add(outstanding).ok_or(BookError::Overflow)?;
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
        self.lock()?.reserve(account, direction, start, len, now_ms)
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
}
