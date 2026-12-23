//! The journal: a fixed header, then one 32-byte record per 16 KiB group.
//!
//! A record is a keyed hash of the group's index and bytes, and zero means
//! absent. Records check themselves against the data file, so there is no log
//! to replay and a torn record is just a record that does not match. The
//! file is sparse and never loaded whole, so memory does not follow the
//! object length.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::ops::ControlFlow;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileExt;

use mjolnir_blob_transfer::{Pin, GROUP};
use rustix::fs::{seek, SeekFrom};
use rustix::io::Errno;

use crate::disk::{Disk, Step};

pub(crate) const HEADER: u64 = 4096;
pub(crate) const RECORD: usize = 32;
/// Records read at a time while scanning. 64 KiB.
const PAGE: u64 = 2048;
const PROFILE: &[u8] = b"bao-g16-v1";
const ABSENT: [u8; RECORD] = [0; RECORD];

pub(crate) type Record = [u8; RECORD];

/// What makes two downloads the same download.
pub(crate) struct Binding {
    header: Vec<u8>,
    key: [u8; 32],
}

impl Binding {
    pub(crate) fn new(name: &OsStr, pin: &Pin) -> Self {
        let mut header = Vec::with_capacity(HEADER as usize);
        header.extend_from_slice(b"MJBSINK\x01");
        header.extend_from_slice(&GROUP.to_le_bytes());
        header.extend_from_slice(&pin.len.to_le_bytes());
        header.extend_from_slice(&pin.root);
        header.extend_from_slice(blake3::hash(name.as_bytes()).as_bytes());
        header.extend_from_slice(PROFILE);
        header.resize(HEADER as usize, 0);
        let key = blake3::derive_key("mjolnir-blob-sink 2026-12-23 group record v1", &header);
        Self { header, key }
    }

    /// Base name of the working files. Fixed length, so a destination at the
    /// name limit still works.
    pub(crate) fn stem(&self) -> String {
        let id = blake3::hash(&self.header).to_hex();
        format!(".mjolnir-blob-{}", &id[..32])
    }

    pub(crate) fn record(&self, index: u64, group: &[u8]) -> Record {
        let mut h = blake3::Hasher::new_keyed(&self.key);
        h.update(&index.to_le_bytes());
        h.update(group);
        *h.finalize().as_bytes()
    }
}

/// A stretch of the journal.
pub(crate) enum Run<'a> {
    /// `(first, count)`: a hole in the file. All absent.
    Hole(u64, u64),
    /// `(first, records)`.
    Records(u64, &'a mut [Record]),
}

pub(crate) struct Journal {
    pub(crate) file: File,
    groups: u64,
}

impl Journal {
    /// Bytes the journal needs, or `None` past signed 64-bit offsets.
    pub(crate) fn size(groups: u64) -> Option<u64> {
        let size = groups.checked_mul(RECORD as u64)?.checked_add(HEADER)?;
        i64::try_from(size).ok().map(|_| size)
    }

    /// Adopt a locked journal file. A missing, torn or foreign header means
    /// nothing in it can be used, and it starts empty.
    pub(crate) fn adopt(file: File, groups: u64, bind: &Binding, disk: &Disk) -> io::Result<Self> {
        let journal = Self { file, groups };
        let mut found = vec![0; HEADER as usize];
        let intact = match journal.file.read_exact_at(&mut found, 0) {
            Ok(()) => found == bind.header,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => false,
            Err(e) => return Err(e),
        };
        if intact {
            let size = HEADER + groups * RECORD as u64;
            if journal.file.metadata()?.len() != size {
                journal.file.set_len(size)?;
            }
        } else {
            journal.reset(bind, disk)?;
        }
        Ok(journal)
    }

    /// Drop every record.
    pub(crate) fn reset(&self, bind: &Binding, disk: &Disk) -> io::Result<()> {
        self.file.set_len(0)?;
        self.file.set_len(HEADER + self.groups * RECORD as u64)?;
        disk.write(Step::HeaderWrite, &self.file, &bind.header, 0)?;
        disk.sync(Step::HeaderSync, &self.file)
    }

    fn at(index: u64) -> u64 {
        HEADER + index * RECORD as u64
    }

    pub(crate) fn read(&self, first: u64, out: &mut [Record]) -> io::Result<()> {
        self.file
            .read_exact_at(out.as_flattened_mut(), Self::at(first))
    }

    pub(crate) fn write(&self, first: u64, records: &[Record], disk: &Disk) -> io::Result<()> {
        let bytes = records.as_flattened();
        disk.write(Step::JournalWrite, &self.file, bytes, Self::at(first))
    }

    pub(crate) fn sync(&self, disk: &Disk) -> io::Result<()> {
        disk.sync(Step::JournalSync, &self.file)
    }

    /// First record at or after `index` that may be present. `None` when the
    /// rest is a hole. A filesystem without hole reporting returns `index`.
    /// A wrongly reported hole costs a refetch and never invents coverage.
    fn next_data(&self, index: u64) -> io::Result<Option<u64>> {
        match seek(&self.file, SeekFrom::Data(Self::at(index))) {
            Ok(off) => Ok(Some(
                (off.saturating_sub(HEADER) / RECORD as u64).max(index),
            )),
            Err(Errno::NXIO) => Ok(None),
            Err(Errno::INVAL | Errno::NOTSUP | Errno::NOTTY) => Ok(Some(index)),
            Err(e) => Err(e.into()),
        }
    }

    /// Walk `[first, end)` in order, one page at a time.
    pub(crate) fn scan<E: From<io::Error>>(
        &self,
        first: u64,
        end: u64,
        mut visit: impl FnMut(Run<'_>) -> Result<ControlFlow<()>, E>,
    ) -> Result<(), E> {
        let mut page = vec![ABSENT; PAGE.min(end.saturating_sub(first)) as usize];
        let mut at = first;
        while at < end {
            let data = self.next_data(at)?.unwrap_or(end).min(end);
            if data > at {
                if visit(Run::Hole(at, data - at))?.is_break() {
                    return Ok(());
                }
                at = data;
                continue;
            }
            let n = PAGE.min(end - at);
            let records = &mut page[..n as usize];
            self.read(at, records)?;
            if visit(Run::Records(at, records))?.is_break() {
                return Ok(());
            }
            at += n;
        }
        Ok(())
    }
}

pub(crate) fn absent(record: &Record) -> bool {
    *record == ABSENT
}
