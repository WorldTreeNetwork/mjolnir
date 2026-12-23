// SPDX-License-Identifier: AGPL-3.0-or-later

//! `measure DIR BYTES WINDOW`: two simulated nodes on this machine's disk.
//! Run it under `/usr/bin/time -l` (macOS) or `-v` (Linux) for peak RSS.
//! Needs about three times BYTES. Creates DIR and leaves it behind.

use std::fs::File;
use std::io::{BufWriter, Cursor, Read, Write};
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::time::Instant;

use bao_tree::io::outboard::PostOrderOutboard;
use bao_tree::io::sync::{encode_ranges_validated, outboard_post_order};
use bao_tree::{BaoTree, BlockSize, ChunkNum, ChunkRanges};
use mjolnir_blob_replica::*;

const SOURCE: MemberId = MemberId([9; 32]);

/// Streams from a file, one window at a time.
struct Origin {
    data: File,
    index: File,
}

impl Source for Origin {
    fn id(&self) -> MemberId {
        SOURCE
    }
    fn proof_body<'a>(
        &'a self,
        pin: &Pin,
        at: Interval,
    ) -> Result<Box<dyn Read + 'a>, SourceError> {
        let outboard = PostOrderOutboard {
            root: pin.root.into(),
            tree: BaoTree::new(pin.len, BlockSize::from_chunk_log(4)),
            data: &self.index,
        };
        let chunks = ChunkNum(at.start / 1024)..ChunkNum(at.end.div_ceil(1024));
        let mut out = Vec::new();
        encode_ranges_validated(&self.data, outboard, &ChunkRanges::from(chunks), &mut out)
            .map_err(|e| SourceError(e.to_string()))?;
        Ok(Box::new(Cursor::new(out)))
    }
}

fn origin(dir: &Path, len: u64) -> (Origin, Pin) {
    let mut out = BufWriter::new(File::create(dir.join("origin")).unwrap());
    let (mut left, mut x, mut block) = (len, 1u64, Vec::new());
    while left > 0 {
        block.clear();
        while block.len() < 65_536 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            block.extend_from_slice(&x.to_le_bytes());
        }
        let n = left.min(65_536);
        out.write_all(&block[..n as usize]).unwrap();
        left -= n;
    }
    out.flush().unwrap();
    let data = File::open(dir.join("origin")).unwrap();
    let tree = BaoTree::new(len, BlockSize::from_chunk_log(4));
    let index = BufWriter::new(File::create(dir.join("origin.index")).unwrap());
    let root = outboard_post_order(&data, tree, index).unwrap();
    let index = File::open(dir.join("origin.index")).unwrap();
    let pin = Pin {
        root: *root.as_bytes(),
        len,
    };
    (Origin { data, index }, pin)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, dir, len, window] = args.as_slice() else {
        panic!("usage: measure DIR BYTES WINDOW");
    };
    let (dir, len, window) = (
        Path::new(dir),
        len.parse().unwrap(),
        window.parse().unwrap(),
    );
    std::fs::create_dir(dir).unwrap();
    let (source, pin) = origin(dir, len);

    let authority = AuthorityId([1; 32]);
    let limits = PolicyLimits {
        max_object_bytes: len,
        max_objects: 1,
        max_pinned_bytes: 2 * len,
    };
    let policy = PolicyStore::create(dir.join("policy.db"), authority, limits).unwrap();
    policy.approve(SOURCE, Kind::Source, "origin").unwrap();
    let config = NodeConfig {
        quota_bytes: 2 * len,
        min_free_bytes: 1 << 30,
    };
    let start = Instant::now();
    let clock = || start.elapsed().as_secs();
    let limits = FleetLimits {
        window_bytes: window,
        wire_bytes: 4 * len,
        ..FleetLimits::default()
    };
    let mut fleet = Fleet::new(&policy, &clock, limits).unwrap();
    for n in [1, 2] {
        let id = MemberId([n; 32]);
        policy
            .approve(id, Kind::Node, &format!("simulated-{n}"))
            .unwrap();
        let path = dir.join(format!("node-{n}"));
        fleet
            .attach(Node::create(path, id, authority, config).unwrap())
            .unwrap();
    }
    fleet.add_source(Box::new(source)).unwrap();

    policy.pin(pin, 2).unwrap();
    let t = Instant::now();
    let out = fleet.reconcile(&pin.root).unwrap();
    assert!(out.coverage.satisfied(), "{:?}", out.failures);
    println!("two copies: {:.1?}, wire {}", t.elapsed(), out.wire_bytes);

    let node = fleet.node(MemberId([1; 32])).unwrap();
    let t = Instant::now();
    assert!(node.scrub(1, u64::MAX).unwrap().damaged.is_empty());
    println!("scrub one copy: {:.1?}", t.elapsed());

    let name = bs58::encode(pin.root).into_string();
    let object = dir.join("node-1/blob/b3").join(name);
    let file = File::options().read(true).write(true).open(object).unwrap();
    let mut byte = [0];
    file.read_exact_at(&mut byte, len / 2).unwrap();
    file.write_all_at(&[byte[0] ^ 1], len / 2).unwrap();
    assert_eq!(node.scrub(1, u64::MAX).unwrap().damaged.len(), 1);
    let t = Instant::now();
    let out = fleet.reconcile(&pin.root).unwrap();
    assert!(out.coverage.satisfied(), "{:?}", out.failures);
    println!(
        "repair one bad byte: {:.1?}, wire {}",
        t.elapsed(),
        out.wire_bytes
    );
}
