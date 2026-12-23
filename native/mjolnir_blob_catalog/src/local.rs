// SPDX-License-Identifier: AGPL-3.0-or-later

//! A directory that keeps the [`JournalStore`] rules, with programmable faults.
//!
//! For tests and local qualification. It is not durable storage off the host.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::store::{Created, JournalStore, StoreError, WriterEpoch};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Claim,
    Create,
    Read,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Refuse before any effect, and say so.
    Refuse,
    /// Lose the request: no effect, but the caller cannot tell.
    LoseRequest,
    /// Take effect, then lose the answer.
    LoseResponse,
    /// Creates only: no answer, and the write takes effect at
    /// [`LocalStore::land_delayed`] unless it is fenced by then.
    Delay,
}

#[derive(Debug)]
struct Planned {
    operation: Operation,
    key_part: String,
    fault: Fault,
}

struct Delayed {
    epoch: WriterEpoch,
    key: String,
    bytes: Vec<u8>,
}

/// Two handles on one directory act like two hosts on one bucket.
pub struct LocalStore {
    root: PathBuf,
    faults: Mutex<Vec<Planned>>,
    delayed: Mutex<Vec<Delayed>>,
    offline: Mutex<bool>,
}

static TEMP: AtomicU64 = AtomicU64::new(0);

fn hold<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn io_error(_: io::Error) -> StoreError {
    StoreError::Unavailable
}

impl LocalStore {
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        fs::create_dir_all(root.join("tmp"))?;
        fs::create_dir_all(root.join("objects"))?;
        Ok(Self {
            root,
            faults: Mutex::default(),
            delayed: Mutex::default(),
            offline: Mutex::default(),
        })
    }

    /// Apply `fault` once, to the next `operation` whose key contains `key_part`.
    pub fn inject(&self, operation: Operation, key_part: &str, fault: Fault) {
        hold(&self.faults).push(Planned {
            operation,
            key_part: key_part.to_owned(),
            fault,
        });
    }

    /// While offline, every call fails without effect and without proof of that.
    pub fn set_offline(&self, offline: bool) {
        *hold(&self.offline) = offline;
    }

    /// Faults that have not fired.
    pub fn unused_faults(&self) -> usize {
        hold(&self.faults).len()
    }

    /// Let delayed creates arrive now, under the epoch they were sent with.
    pub fn land_delayed(&self) -> Vec<Result<Created, StoreError>> {
        let delayed = std::mem::take(&mut *hold(&self.delayed));
        delayed
            .into_iter()
            .map(|write| self.create_now(write.epoch, &write.key, &write.bytes))
            .collect()
    }

    /// Where `key` is stored, so a test can damage it.
    pub fn path(&self, key: &str) -> Result<PathBuf, StoreError> {
        let safe = !key.is_empty()
            && key.split('/').all(|part| {
                !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            });
        if safe {
            Ok(self.root.join("objects").join(key))
        } else {
            Err(StoreError::NotWritten)
        }
    }

    /// Run one call with any planned fault. A lost response still has its effect.
    fn call<T>(
        &self,
        operation: Operation,
        key: &str,
        effect: impl FnOnce() -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        if *hold(&self.offline) {
            return Err(StoreError::Unavailable);
        }
        let fault = {
            let mut faults = hold(&self.faults);
            faults
                .iter()
                .position(|f| f.operation == operation && key.contains(&f.key_part))
                .map(|at| faults.remove(at).fault)
        };
        match fault {
            None => effect(),
            Some(Fault::Refuse) => Err(StoreError::NotWritten),
            Some(Fault::LoseRequest | Fault::Delay) => Err(StoreError::Unavailable),
            Some(Fault::LoseResponse) => {
                effect()?;
                Err(StoreError::Unavailable)
            }
        }
    }

    /// Hold the fence across the epoch check and the write.
    fn fence(&self) -> io::Result<(File, u64)> {
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.root.join("writer"))?;
        file.lock()?;
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        let epoch = if text.is_empty() {
            0
        } else {
            text.parse().map_err(io::Error::other)?
        };
        Ok((file, epoch))
    }

    fn create_now(
        &self,
        epoch: WriterEpoch,
        key: &str,
        bytes: &[u8],
    ) -> Result<Created, StoreError> {
        let path = self.path(key)?;
        let (_fence, current) = self.fence().map_err(io_error)?;
        if epoch.0 != current {
            return Err(StoreError::Fenced);
        }
        self.link_new(&path, bytes).map_err(io_error)
    }

    /// Write and sync a private file, then link it. The link is the atomic,
    /// create-only step.
    fn link_new(&self, path: &Path, bytes: &[u8]) -> io::Result<Created> {
        let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        create_synced(parent, &self.root)?;
        let temp = self.temp();
        let mut file = File::create_new(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        let linked = fs::hard_link(&temp, path);
        fs::remove_file(&temp)?;
        match linked {
            Ok(()) => {
                sync_dir(parent)?;
                Ok(Created::New)
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(Created::Exists),
            Err(error) => Err(error),
        }
    }

    fn temp(&self) -> PathBuf {
        let n = TEMP.fetch_add(1, Ordering::Relaxed);
        // The time part keeps a reused process ID from meeting a leftover file.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        self.root
            .join("tmp")
            .join(format!("{}-{nanos}-{n}", std::process::id()))
    }
}

fn sync_dir(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

fn create_synced(path: &Path, root: &Path) -> io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(path)?;
    for dir in path.ancestors().take_while(|dir| dir.starts_with(root)) {
        sync_dir(dir)?;
    }
    Ok(())
}

impl JournalStore for LocalStore {
    fn claim_writer(&self, held: Option<WriterEpoch>) -> Result<WriterEpoch, StoreError> {
        self.call(Operation::Claim, "", || {
            let (mut fence, current) = self.fence().map_err(io_error)?;
            if held.is_some_and(|held| held.0 != current) {
                return Err(StoreError::Fenced);
            }
            let next = current.checked_add(1).ok_or(StoreError::NotWritten)?;
            // In place, because a rename would detach the lock. The number never
            // gets shorter.
            fence
                .rewind()
                .and_then(|()| fence.write_all(next.to_string().as_bytes()))
                .and_then(|()| fence.sync_all())
                .map_err(io_error)?;
            Ok(WriterEpoch(next))
        })
    }

    fn create(&self, epoch: WriterEpoch, key: &str, bytes: &[u8]) -> Result<Created, StoreError> {
        let delay = {
            let faults = hold(&self.faults);
            faults
                .iter()
                .find(|f| f.operation == Operation::Create && key.contains(&f.key_part))
                .is_some_and(|f| f.fault == Fault::Delay)
        };
        if delay {
            hold(&self.delayed).push(Delayed {
                epoch,
                key: key.to_owned(),
                bytes: bytes.to_vec(),
            });
        }
        self.call(Operation::Create, key, || {
            self.create_now(epoch, key, bytes)
        })
    }

    fn read(&self, key: &str, limit: usize) -> Result<Option<Vec<u8>>, StoreError> {
        self.call(Operation::Read, key, || {
            let file = match File::open(self.path(key)?) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(io_error(error)),
            };
            let mut bytes = Vec::new();
            file.take(limit as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(io_error)?;
            if bytes.len() > limit {
                return Err(StoreError::Conflicting);
            }
            Ok(Some(bytes))
        })
    }

    fn list(
        &self,
        prefix: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<String>, StoreError> {
        self.call(Operation::List, prefix, || {
            let dir = self.path(prefix.strip_suffix('/').ok_or(StoreError::NotWritten)?)?;
            let entries = match fs::read_dir(dir) {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
                Err(error) => return Err(io_error(error)),
            };
            let mut keys = entries
                .map(|entry| {
                    let name = entry.map_err(io_error)?.file_name();
                    let name = name.to_str().ok_or(StoreError::Conflicting)?;
                    Ok(format!("{prefix}{name}"))
                })
                .collect::<Result<Vec<_>, StoreError>>()?;
            keys.retain(|key| after.is_none_or(|after| key.as_str() > after));
            keys.sort();
            keys.truncate(limit);
            Ok(keys)
        })
    }
}
