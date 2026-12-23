//! One wire ledger for every provider in a transfer.
//!
//! A reservation counts against the ceiling before the read. Commit moves the
//! actual byte count into the charged total and releases the unused
//! reservation. Abort releases the reservation without charging. Concurrent
//! providers share this ledger.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetError {
    /// `charged + reserved + request` would pass the ceiling, or the
    /// arithmetic overflows.
    Exhausted,
    /// The reservation id is unknown or was already finished.
    Unknown,
    /// A commit tried to charge more than its reservation.
    OverCharge,
}

#[derive(Debug)]
struct Hold {
    id: u64,
    bytes: u64,
}

// Reservation identities cannot collide between concurrent ledgers.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct Inner {
    ceiling: u64,
    charged: u64,
    reserved: u64,
    holds: Vec<Hold>,
}

/// Cumulative byte budget. Proofs, framing, payload and retries all charge
/// the same counter.
pub struct WireBudget {
    inner: Mutex<Inner>,
}

/// Opaque reservation. Drop does not release it; call [`WireBudget::commit`]
/// or [`WireBudget::abort`] so a forgotten hold stays visible in tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reservation {
    id: u64,
    bytes: u64,
}

impl WireBudget {
    pub fn new(ceiling: u64) -> Self {
        Self {
            inner: Mutex::new(Inner {
                ceiling,
                charged: 0,
                reserved: 0,
                holds: Vec::new(),
            }),
        }
    }

    pub fn charged(&self) -> u64 {
        self.inner.lock().expect("budget").charged
    }

    pub fn reserved(&self) -> u64 {
        self.inner.lock().expect("budget").reserved
    }

    /// Reserve `bytes` against the shared ceiling. Fails before any read
    /// when the remaining room is short.
    pub fn reserve(&self, bytes: u64) -> Result<Reservation, BudgetError> {
        let mut inner = self.inner.lock().expect("budget");
        let used = inner
            .charged
            .checked_add(inner.reserved)
            .ok_or(BudgetError::Exhausted)?;
        let next = used.checked_add(bytes).ok_or(BudgetError::Exhausted)?;
        if next > inner.ceiling {
            return Err(BudgetError::Exhausted);
        }
        let id = NEXT_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| BudgetError::Exhausted)?;
        inner.reserved = inner
            .reserved
            .checked_add(bytes)
            .ok_or(BudgetError::Exhausted)?;

        inner.holds.push(Hold { id, bytes });
        Ok(Reservation { id, bytes })
    }

    /// Charge `actual` and release the rest of the reservation.
    pub fn commit(&self, reservation: Reservation, actual: u64) -> Result<(), BudgetError> {
        if actual > reservation.bytes {
            return Err(BudgetError::OverCharge);
        }
        let mut inner = self.inner.lock().expect("budget");
        let pos = inner
            .holds
            .iter()
            .position(|hold| hold.id == reservation.id && hold.bytes == reservation.bytes)
            .ok_or(BudgetError::Unknown)?;
        inner.holds.swap_remove(pos);
        inner.reserved = inner
            .reserved
            .checked_sub(reservation.bytes)
            .ok_or(BudgetError::Exhausted)?;
        inner.charged = inner
            .charged
            .checked_add(actual)
            .ok_or(BudgetError::Exhausted)?;
        if inner.charged > inner.ceiling {
            return Err(BudgetError::Exhausted);
        }
        Ok(())
    }

    /// Release a reservation without charging. Used when a provider fails
    /// before any byte is accepted. Bytes already read must be `commit`ted.
    pub fn abort(&self, reservation: Reservation) -> Result<(), BudgetError> {
        let mut inner = self.inner.lock().expect("budget");
        let pos = inner
            .holds
            .iter()
            .position(|hold| hold.id == reservation.id && hold.bytes == reservation.bytes)
            .ok_or(BudgetError::Unknown)?;
        inner.holds.swap_remove(pos);
        inner.reserved = inner
            .reserved
            .checked_sub(reservation.bytes)
            .ok_or(BudgetError::Exhausted)?;
        Ok(())
    }
}
