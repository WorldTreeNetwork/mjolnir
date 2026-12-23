//! Every mutation and sync goes through [`Disk`], so tests can fail, tear or
//! kill any one of them. Outside `cfg(test)` it adds nothing.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    HeaderWrite,
    HeaderSync,
    DataWrite,
    DataSync,
    JournalWrite,
    JournalSync,
    PartSync,
    Rename,
    DirSync,
    JournalUnlink,
}

#[cfg(not(test))]
#[derive(Debug, Clone, Default)]
pub(crate) struct Disk {}

#[cfg(not(test))]
impl Disk {
    pub(crate) fn write(&self, _: Step, file: &File, buf: &[u8], at: u64) -> io::Result<()> {
        file.write_all_at(buf, at)
    }

    /// Reaches stable storage. On macOS the standard library uses
    /// `F_FULLFSYNC`, not plain `fsync`.
    pub(crate) fn sync(&self, step: Step, file: &File) -> io::Result<()> {
        match step {
            Step::DataSync | Step::JournalSync => file.sync_data(),
            _ => file.sync_all(),
        }
    }

    pub(crate) fn gate(&self, _: Step) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
pub(crate) use faulty::{Disk, Fault};

#[cfg(test)]
mod faulty {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Debug, Clone, Copy)]
    pub(crate) enum Fault {
        /// Fail with this errno before doing anything.
        Error(i32),
        /// Write half the buffer, then fail with this errno.
        Torn(i32),
        /// Write half the buffer, then abort the process.
        Abort,
    }

    /// A write that no successful sync has covered yet.
    #[derive(Debug)]
    pub(crate) struct Unsynced {
        pub file: File,
        pub at: u64,
        pub old: Vec<u8>,
    }

    #[derive(Debug, Default)]
    struct State {
        plan: Vec<(Step, usize, Fault)>,
        trace: Vec<Step>,
        unsynced: Vec<Unsynced>,
    }

    #[derive(Debug, Clone, Default)]
    pub(crate) struct Disk(Arc<Mutex<State>>);

    impl Disk {
        /// Fire `fault` on the `skip + 1`th time `step` is reached from now.
        pub(crate) fn arm(&self, step: Step, skip: usize, fault: Fault) {
            self.0.lock().unwrap().plan.push((step, skip, fault));
        }

        pub(crate) fn take_trace(&self) -> Vec<Step> {
            std::mem::take(&mut self.0.lock().unwrap().trace)
        }

        /// Undo unsynced writes for which `lost` is true, newest first.
        pub(crate) fn power_cut(&self, lost: impl Fn(usize) -> bool) {
            let writes = std::mem::take(&mut self.0.lock().unwrap().unsynced);
            for (i, w) in writes.iter().enumerate().rev() {
                if lost(i) {
                    w.file.write_all_at(&w.old, w.at).unwrap();
                }
            }
        }

        fn hit(&self, step: Step) -> Option<Fault> {
            let mut s = self.0.lock().unwrap();
            s.trace.push(step);
            let i = s.plan.iter().position(|p| p.0 == step)?;
            if s.plan[i].1 > 0 {
                s.plan[i].1 -= 1;
                return None;
            }
            Some(s.plan.remove(i).2)
        }

        fn remember(&self, file: &File, len: usize, at: u64) {
            let mut old = vec![0; len];
            let n = file.read_at(&mut old, at).unwrap();
            old[n..].fill(0);
            let file = file.try_clone().unwrap();
            self.0
                .lock()
                .unwrap()
                .unsynced
                .push(Unsynced { file, at, old });
        }

        pub(crate) fn write(&self, step: Step, f: &File, buf: &[u8], at: u64) -> io::Result<()> {
            let fault = self.hit(step);
            if let Some(Fault::Error(e)) = fault {
                return Err(io::Error::from_raw_os_error(e));
            }
            self.remember(f, buf.len(), at);
            // An odd split, so records tear too.
            let half = buf.len() / 2 + 5;
            match fault {
                Some(Fault::Torn(e)) => {
                    f.write_all_at(&buf[..half.min(buf.len())], at)?;
                    Err(io::Error::from_raw_os_error(e))
                }
                Some(Fault::Abort) => {
                    f.write_all_at(&buf[..half.min(buf.len())], at)?;
                    std::process::abort()
                }
                _ => f.write_all_at(buf, at),
            }
        }

        pub(crate) fn sync(&self, step: Step, file: &File) -> io::Result<()> {
            self.gate(step)?;
            file.sync_all()?;
            use std::os::unix::fs::MetadataExt;
            let ino = file.metadata()?.ino();
            self.0
                .lock()
                .unwrap()
                .unsynced
                .retain(|w| w.file.metadata().unwrap().ino() != ino);
            Ok(())
        }

        pub(crate) fn gate(&self, step: Step) -> io::Result<()> {
            match self.hit(step) {
                None => Ok(()),
                Some(Fault::Abort) => std::process::abort(),
                Some(Fault::Error(e) | Fault::Torn(e)) => Err(io::Error::from_raw_os_error(e)),
            }
        }
    }
}
