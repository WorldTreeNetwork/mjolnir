// SPDX-License-Identifier: AGPL-3.0-or-later

//! Named points between durable effects. A test can kill the process at one.
//! Outside `cfg(test)` a step does nothing.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// The quota row is committed and no file exists yet.
    Reserved,
    /// One verified window is in the sink.
    WindowStored,
    /// The object has its final name but no receipt.
    Published,
    /// The proof index has its final name but no receipt.
    IndexRenamed,
    /// The receipt is committed.
    Sealed,
    /// One verified window overwrote damaged bytes.
    WindowHealed,
    /// The row says `deleting` and every file is still there.
    DeleteMarked,
    /// The object file is gone, the row is not.
    ObjectUnlinked,
    /// The row is gone, the node's epoch has not advanced.
    Erased,
}

#[cfg(not(test))]
pub(crate) fn step(_: Step) {}

#[cfg(test)]
pub(crate) use armed::{arm, step};

#[cfg(test)]
mod armed {
    use super::Step;
    use std::cell::Cell;

    thread_local!(static ARMED: Cell<Option<Step>> = const { Cell::new(None) });

    pub(crate) fn arm(step: Step) {
        ARMED.set(Some(step));
    }

    pub(crate) fn step(step: Step) {
        if ARMED.get() == Some(step) {
            std::process::abort();
        }
    }
}
