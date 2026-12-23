// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Response slots, counted from admission until the body is gone.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

const TOTAL: usize = 32;
const PER_HOLDER: usize = 4;

#[derive(Clone, Default)]
pub(crate) struct Slots(Arc<Mutex<HashMap<String, usize>>>);

pub(crate) struct Slot {
    slots: Slots,
    holder: String,
}

impl Slots {
    pub(crate) fn acquire(&self, holder: String) -> Option<Slot> {
        let mut held = self.lock();
        let total: usize = held.values().sum();
        let own = held.get(&holder).copied().unwrap_or(0);
        if total >= TOTAL || own >= PER_HOLDER {
            return None;
        }
        held.insert(holder.clone(), own + 1);
        drop(held);
        Some(Slot {
            slots: self.clone(),
            holder,
        })
    }

    /// Every update is a single map operation, so a poisoned map is intact.
    fn lock(&self) -> MutexGuard<'_, HashMap<String, usize>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut held = self.slots.lock();
        if let Some(count) = held.get_mut(&self.holder) {
            *count -= 1;
            if *count == 0 {
                held.remove(&self.holder);
            }
        }
    }
}
