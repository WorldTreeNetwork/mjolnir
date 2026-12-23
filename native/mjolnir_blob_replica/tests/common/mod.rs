// SPDX-License-Identifier: AGPL-3.0-or-later
#![allow(dead_code)]

//! Simulated nodes in one temporary directory, a controllable clock, and
//! in-process sources. Nothing here opens a socket.

use std::cell::{Cell, RefCell};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use bao_tree::io::outboard::PostOrderOutboard;
use bao_tree::io::sync::{encode_ranges_validated, outboard_post_order};
use bao_tree::{BaoTree, BlockSize, ChunkNum, ChunkRanges};
use mjolnir_blob_replica::*;

pub const AUTHORITY: AuthorityId = AuthorityId([7; 32]);
pub const CANON: MemberId = MemberId([200; 32]);
pub const WINDOW: u64 = 64 * 1024;

pub fn id(n: u8) -> MemberId {
    MemberId([n; 32])
}

/// Pseudorandom bytes, standing in for ciphertext.
pub fn bytes(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.extend_from_slice(&x.to_le_bytes());
    }
    out.truncate(len);
    out
}

pub fn pin_of(data: &[u8]) -> Pin {
    Pin {
        root: *blake3::hash(data).as_bytes(),
        len: data.len() as u64,
    }
}

pub fn policy_limits() -> PolicyLimits {
    PolicyLimits {
        max_object_bytes: 1 << 30,
        max_objects: 1000,
        max_pinned_bytes: 1 << 40,
    }
}

pub fn roomy() -> NodeConfig {
    NodeConfig {
        quota_bytes: 1 << 30,
        min_free_bytes: 0,
    }
}

pub fn fleet_limits() -> FleetLimits {
    FleetLimits {
        window_bytes: WINDOW,
        attempts_per_window: 4,
        wire_bytes: 1 << 30,
    }
}

/// Policy, clock and directories. A fleet borrows it.
pub struct Lab {
    pub tmp: tempfile::TempDir,
    pub policy: PolicyStore,
    pub now: Cell<u64>,
}

impl Lab {
    /// One node per listed domain, with ids 1, 2, ... and one canonical source.
    pub fn new(domains: &[&str]) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let policy =
            PolicyStore::create(tmp.path().join("policy.db"), AUTHORITY, policy_limits()).unwrap();
        for (i, domain) in domains.iter().enumerate() {
            policy.approve(id(i as u8 + 1), Kind::Node, domain).unwrap();
        }
        policy.approve(CANON, Kind::Source, "canonical").unwrap();
        Self {
            tmp,
            policy,
            now: Cell::new(1000),
        }
    }

    pub fn dir(&self, n: u8) -> PathBuf {
        self.tmp.path().join(format!("node-{n}"))
    }

    pub fn object(&self, n: u8, pin: &Pin) -> PathBuf {
        self.dir(n)
            .join("blob/b3")
            .join(bs58::encode(pin.root).into_string())
    }

    pub fn index(&self, n: u8, pin: &Pin) -> PathBuf {
        self.dir(n)
            .join("proof/b3")
            .join(bs58::encode(pin.root).into_string())
    }

    pub fn create(&self, n: u8) -> Node {
        Node::create(self.dir(n), id(n), AUTHORITY, roomy()).unwrap()
    }

    pub fn open(&self, n: u8) -> Node {
        Node::open(self.dir(n), id(n), roomy()).unwrap()
    }
}

/// Every file below a directory, so leftovers cannot hide.
pub fn files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_dir() {
            out.extend(files(&e.path()));
        } else {
            out.push(e.file_name().into_string().unwrap());
        }
    }
    out.retain(|n| !n.starts_with("node.db"));
    out.sort();
    out
}

pub fn flip(path: &Path, at: usize) {
    let mut data = std::fs::read(path).unwrap();
    data[at] ^= 1;
    std::fs::write(path, data).unwrap();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    None,
    /// Alters one byte of every body.
    Corrupt,
    /// Ends every body early.
    Short,
    /// Never answers.
    Down,
    /// Sends an endless body.
    Endless,
}

/// Gets the number of the call.
pub type Hook = Box<dyn FnMut(usize)>;

pub struct Memory {
    pub id: MemberId,
    pub objects: RefCell<Vec<Vec<u8>>>,
    pub fault: Cell<Fault>,
    pub calls: RefCell<Vec<Interval>>,
    /// Runs before each body is returned.
    pub before: RefCell<Option<Hook>>,
}

/// A source whose state the test keeps hold of.
#[derive(Clone)]
pub struct Shared(pub Rc<Memory>);

impl Shared {
    pub fn new(id: MemberId, objects: &[&[u8]]) -> Self {
        Self(Rc::new(Memory {
            id,
            objects: RefCell::new(objects.iter().map(|o| o.to_vec()).collect()),
            fault: Cell::new(Fault::None),
            calls: RefCell::default(),
            before: RefCell::new(None),
        }))
    }

    pub fn calls(&self) -> usize {
        self.0.calls.borrow().len()
    }

    pub fn boxed(&self) -> Box<dyn Source> {
        Box::new(self.clone())
    }
}

impl Source for Shared {
    fn id(&self) -> MemberId {
        self.0.id
    }

    fn proof_body<'a>(
        &'a self,
        pin: &Pin,
        at: Interval,
    ) -> Result<Box<dyn Read + 'a>, SourceError> {
        self.0.calls.borrow_mut().push(at);
        let calls = self.calls();
        if let Some(before) = self.0.before.borrow_mut().as_mut() {
            before(calls);
        }
        if self.0.fault.get() == Fault::Down {
            return Err(SourceError("down".into()));
        }
        let objects = self.0.objects.borrow();
        let data = objects
            .iter()
            .find(|o| pin_of(o) == *pin)
            .ok_or_else(|| SourceError("absent".into()))?;
        let mut body = encode(data, pin, at);
        match self.0.fault.get() {
            Fault::Corrupt => *body.last_mut().unwrap() ^= 1,
            Fault::Short => body.truncate(body.len() / 2),
            Fault::Endless => return Ok(Box::new(Cursor::new(body).chain(std::io::repeat(0)))),
            _ => {}
        }
        Ok(Box::new(Cursor::new(body)))
    }
}

pub fn encode(data: &[u8], pin: &Pin, at: Interval) -> Vec<u8> {
    let tree = BaoTree::new(pin.len, BlockSize::from_chunk_log(4));
    let mut index = Vec::new();
    let root = outboard_post_order(data, tree, &mut index).unwrap();
    let outboard = PostOrderOutboard {
        root,
        tree,
        data: index,
    };
    let mut out = Vec::new();
    if pin.len > 0 {
        let chunks = ChunkNum(at.start / 1024)..ChunkNum(at.end.div_ceil(1024));
        encode_ranges_validated(data, outboard, &ChunkRanges::from(chunks), &mut out).unwrap();
    }
    out
}

/// A policy link that can be cut.
pub struct Link<'a> {
    pub policy: &'a PolicyStore,
    pub up: Cell<bool>,
}

impl<'a> Link<'a> {
    pub fn new(policy: &'a PolicyStore) -> Self {
        Self {
            policy,
            up: Cell::new(true),
        }
    }

    fn get(&self) -> Result<&PolicyStore, AuthorityError> {
        if self.up.get() {
            Ok(self.policy)
        } else {
            Err(AuthorityError::Unreachable)
        }
    }
}

impl Authority for Link<'_> {
    fn id(&self) -> Result<AuthorityId, AuthorityError> {
        self.get()?.id()
    }
    fn epoch(&self) -> Result<u64, AuthorityError> {
        self.get()?.epoch()
    }
    fn member(&self, id: MemberId) -> Result<Option<Member>, AuthorityError> {
        self.get()?.member(id)
    }
    fn object(&self, root: &[u8; 32]) -> Result<ObjectRule, AuthorityError> {
        self.get()?.object(root)
    }
    fn deleted_after(&self, epoch: u64, limit: u32) -> Result<Vec<Tombstone>, AuthorityError> {
        self.get()?.deleted_after(epoch, limit)
    }
    fn live_after(&self, after: Option<[u8; 32]>, limit: u32) -> Result<Vec<Pin>, AuthorityError> {
        self.get()?.live_after(after, limit)
    }
}

/// Read a whole object from one node through verified proof bodies.
pub fn read_back(node: &Node, pin: &Pin, now: u64) -> Result<Vec<u8>, Error> {
    struct Out(Vec<u8>);
    impl mjolnir_blob_transfer::GroupSink for Out {
        fn write_group(
            &mut self,
            _: u64,
            g: &[u8],
        ) -> Result<(), mjolnir_blob_transfer::SinkReject> {
            self.0.extend_from_slice(g);
            Ok(())
        }
    }
    let mut out = Out(Vec::new());
    let mut start = 0;
    while start < pin.len {
        let end = pin.len.min(start + WINDOW);
        let body = node.proof_body(pin, Interval { start, end }, now)?;
        mjolnir_blob_transfer::decode_range(pin, start, end, body.as_slice(), &mut out).unwrap();
        start = end;
    }
    Ok(out.0)
}
