//! Proof bodies for real and for mostly imaginary objects.
//!
//! Written against `blake3::hazmat`, not bao-tree, so the decoder is not
//! checked against its own encoder. Groups outside `real` get an invented
//! chaining value. The root over them is a valid commitment whose preimage
//! is unknown there, which is all a proof past 1 TiB needs.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(dead_code)]

use std::ops::Range;

use blake3::hazmat::{merge_subtrees_non_root, merge_subtrees_root, HasherExt, Mode};
use mjolnir_blob_transfer::{Pin, GROUP};

type Cv = [u8; 32];

pub struct Object {
    pub len: u64,
    pub seed: u64,
    /// Group indexes that have content.
    real: Vec<Range<u64>>,
    /// Chaining values of `real[0]`, when it covers the whole object.
    leaves: Vec<Cv>,
}

impl Object {
    pub fn new(len: u64, seed: u64) -> Self {
        let all = 0..len.div_ceil(GROUP);
        let mut o = Self::sparse(len, seed, vec![all.clone()]);
        o.leaves = all.map(|g| o.leaf(g)).collect();
        o
    }

    pub fn sparse(len: u64, seed: u64, real: Vec<Range<u64>>) -> Self {
        Self {
            len,
            seed,
            real,
            leaves: Vec::new(),
        }
    }

    pub fn groups(&self) -> u64 {
        self.len.div_ceil(GROUP).max(1)
    }

    pub fn group(&self, index: u64) -> Vec<u8> {
        let start = index * GROUP;
        let n = GROUP.min(self.len - start) as usize;
        let mut out = Vec::with_capacity(n + 8);
        let mut x = (index + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ self.seed;
        while out.len() < n {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            out.extend_from_slice(&x.to_le_bytes());
        }
        out.truncate(n);
        out
    }

    pub fn bytes(&self, start: u64, end: u64) -> Vec<u8> {
        let mut out = Vec::new();
        for g in start / GROUP..end.div_ceil(GROUP) {
            out.extend(self.group(g));
        }
        let skip = (start % GROUP) as usize;
        out[skip..skip + (end - start) as usize].to_vec()
    }

    fn leaf(&self, g: u64) -> Cv {
        let mut h = blake3::Hasher::new();
        h.set_input_offset(g * GROUP);
        h.update(&self.group(g));
        h.finalize_non_root()
    }

    fn cv(&self, r: &Range<u64>) -> Cv {
        if !self.real.iter().any(|x| x.start < r.end && r.start < x.end) {
            let mut h = blake3::Hasher::new();
            h.update(b"imaginary");
            h.update(&r.start.to_le_bytes());
            h.update(&r.end.to_le_bytes());
            return *h.finalize().as_bytes();
        }
        if r.end - r.start == 1 {
            return match self.leaves.get(r.start as usize) {
                Some(cv) => *cv,
                None => self.leaf(r.start),
            };
        }
        let (a, b) = halves(r);
        merge_subtrees_non_root(&self.cv(&a), &self.cv(&b), Mode::Hash)
    }

    pub fn pin(&self) -> Pin {
        let all = 0..self.groups();
        let root = if all.end == 1 {
            let whole = if self.len == 0 { vec![] } else { self.group(0) };
            *blake3::hash(&whole).as_bytes()
        } else {
            let (a, b) = halves(&all);
            *merge_subtrees_root(&self.cv(&a), &self.cv(&b), Mode::Hash).as_bytes()
        };
        Pin {
            root,
            len: self.len,
        }
    }

    /// The `bao-g16-v1` body for `[start, end)`.
    pub fn body(&self, start: u64, end: u64) -> Vec<u8> {
        let mut out = Vec::new();
        if self.len > 0 {
            let want = start / GROUP..end.min(self.len).div_ceil(GROUP);
            self.emit(&(0..self.groups()), &want, &mut out);
        }
        out
    }

    fn emit(&self, r: &Range<u64>, want: &Range<u64>, out: &mut Vec<u8>) {
        if r.start >= want.end || want.start >= r.end {
            return;
        }
        if r.end - r.start == 1 {
            out.extend(self.group(r.start));
            return;
        }
        let (a, b) = halves(r);
        out.extend(self.cv(&a));
        out.extend(self.cv(&b));
        self.emit(&a, want, out);
        self.emit(&b, want, out);
    }
}

fn halves(r: &Range<u64>) -> (Range<u64>, Range<u64>) {
    let n = r.end - r.start;
    let left = n.next_power_of_two() / 2;
    (r.start..r.start + left, r.start + left..r.end)
}

/// A private directory removed on drop.
pub struct Temp(pub std::path::PathBuf);

impl Temp {
    pub fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let base = std::env::var_os("MJ_SINK_TEST_DIR")
            .map(Into::into)
            .unwrap_or_else(std::env::temp_dir);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!("mjolnir-blob-sink-{}-{n}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    pub fn join(&self, name: &str) -> std::path::PathBuf {
        self.0.join(name)
    }

    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// The working file with this suffix.
    pub fn working(&self, suffix: &str) -> std::path::PathBuf {
        let name = self.names().into_iter().find(|n| n.ends_with(suffix));
        self.join(&name.unwrap())
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
