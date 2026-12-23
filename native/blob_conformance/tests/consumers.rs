//! Shared `bao-g16-v1` vectors against Recrypt, Hydrate, and API Proxy.
//!
//! What actually runs:
//! - Hydrate's `hash` command, built from the sibling checkout, calls
//!   `hash::hash_path`. That prints the root and the outboard length. It does
//!   not print outboard bytes (`obao` is skipped by serde).
//! - `outboard_post_order` from bao-tree 0.16.1, the crate Hydrate's lock uses
//!   and the same function Recrypt calls, checked against recorded bao-tree
//!   0.16.0 bytes (Recrypt's lock). This is the library call, not `recrypt-core`.
//! - `preorder_index` and `adapt_iroh` in this crate. iroh-blobs 0.103.1 stores
//!   a preorder outboard and reads an 8-byte little-endian size before the
//!   body. API Proxy is a separate consumer and is not linked here.

use std::path::{Path, PathBuf};
use std::process::Command;

use bao_tree::io::sync::outboard_post_order;
use bao_tree::{BaoTree, BlockSize};
use mjolnir_blob_conformance::{
    adapt_iroh, decode_proof, derive, effective_interval, encode_proof, iroh_prefixed,
    object_bytes, positive_vectors, preorder_index, DecodeFailure, IntervalError, GROUP,
};

const LENGTHS: &[usize] = &[0, 1, 16_383, 16_384, 16_385, 32_769, 49_153, 100_000];

fn hydrate_bin() -> PathBuf {
    std::env::var_os("HYDRATE_BIN")
        .expect("set HYDRATE_BIN")
        .into()
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/consumers/fixtures/bao-tree-0.16.0")
        .join(name)
}

fn b58_decode(text: &str) -> [u8; 32] {
    bs58::decode(text).into_vec().unwrap().try_into().unwrap()
}

fn hydrate_hash(path: &Path, range: Option<&str>) -> serde_json::Value {
    let bin = hydrate_bin();
    let mut cmd = Command::new(&bin);
    cmd.arg("hash").arg(path);
    if let Some(range) = range {
        cmd.args(["--range", range]);
    }
    let out = cmd.output().unwrap_or_else(|err| {
        panic!(
            "run {} (set HYDRATE_BIN, or cargo build --bin hydrate in the hydrate checkout): {err}",
            bin.display()
        )
    });
    assert!(
        out.status.success(),
        "hydrate hash failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
#[ignore = "requires HYDRATE_BIN from a Hydrate checkout"]
fn hydrate_hash_path_matches_root_and_index_length() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    for &len in LENGTHS {
        let bytes = object_bytes(len);
        let derived = derive(&bytes);
        let path = dir.join(format!("{len}.bin"));
        std::fs::write(&path, &bytes).unwrap();
        let body = hydrate_hash(&path, None);
        assert_eq!(body["size"], len as u64, "{body}");
        assert_eq!(body["obao_bytes"], derived.index.len() as u64, "{body}");
        assert_eq!(
            b58_decode(body["b3"].as_str().unwrap()),
            derived.root,
            "{body}"
        );
    }
}

#[test]
#[ignore = "requires HYDRATE_BIN from a Hydrate checkout"]
fn hydrate_range_groups_are_plain_blake3_not_the_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let bytes = object_bytes(16_385);
    let path = dir.join("16385.bin");
    std::fs::write(&path, &bytes).unwrap();
    let body = hydrate_hash(&path, Some("0,16384"));
    let root = body["b3"].as_str().unwrap();
    let group = body["groups"][0]["b3"].as_str().expect("range group");
    let plain = *blake3::hash(&bytes[..16_384]).as_bytes();
    assert_eq!(b58_decode(group), plain);
    assert_ne!(b58_decode(root), plain);
    assert_ne!(plain, derive(&bytes).root);
}

#[test]
fn postorder_outboard_matches_0160_fixtures_and_0161_call() {
    for &len in LENGTHS {
        let bytes = object_bytes(len);
        let derived = derive(&bytes);
        let recorded_root = std::fs::read(fixture(&format!("{len}.root"))).unwrap();
        let recorded_index = std::fs::read(fixture(&format!("{len}.obao"))).unwrap();
        assert_eq!(recorded_root, derived.root);
        assert_eq!(recorded_index, derived.index);

        let tree = BaoTree::new(len as u64, BlockSize::from_chunk_log(4));
        let mut obao = Vec::new();
        let root = outboard_post_order(std::io::Cursor::new(&bytes), tree, &mut obao).unwrap();
        if (len as u64) <= GROUP {
            obao.clear();
        }
        assert_eq!(root.as_bytes(), &derived.root);
        assert_eq!(obao, derived.index);
    }
}

#[test]
fn iroh_preorder_is_not_the_stored_index_past_two_groups() {
    let two = object_bytes(16_385);
    assert_eq!(
        preorder_index(&two),
        derive(&two).index,
        "one parent, same bytes"
    );
    let three = object_bytes(32_769);
    let post = derive(&three).index;
    let pre = preorder_index(&three);
    assert_eq!(pre.len(), post.len());
    assert_ne!(pre, post);
}

#[test]
fn iroh_length_prefix_strips_to_the_profile_body() {
    let bytes = object_bytes(32_769);
    let proof = encode_proof(&bytes, 16_384, 32_768).unwrap();
    let prefixed = iroh_prefixed(proof.len, &proof.body);
    assert!(decode_proof(&proof.root, proof.len, 16_384, 32_768, &prefixed).is_err());
    let body = adapt_iroh(proof.len, &prefixed).unwrap();
    assert_eq!(body, proof.body.as_slice());
    assert!(adapt_iroh(proof.len - 1, &prefixed).is_none());
    let released = decode_proof(&proof.root, proof.len, 16_384, 32_768, body).unwrap();
    let joined: Vec<u8> = released.into_iter().flat_map(|(_, p)| p).collect();
    assert_eq!(joined, bytes[16_384..32_768]);
    // A wrong root still releases nothing after the prefix is removed.
    let mut bad = proof.root;
    bad[0] ^= 1;
    assert_eq!(
        decode_proof(&bad, proof.len, 16_384, 32_768, body),
        Err(DecodeFailure::Hash)
    );
}

/// Transcription of `ReadScope::normalize` in API Proxy `auth.rs`.
/// Not a call into that crate.
fn api_proxy_normalizes(start: u64, end: u64, length: u64) -> (u64, u64) {
    let start = start / 16_384 * 16_384;
    let end = end.div_ceil(16_384).saturating_mul(16_384).min(length);
    (start, end)
}

#[test]
fn api_proxy_grant_rounding_is_wider_than_this_profile() {
    let (start, end) = api_proxy_normalizes(1, 100, 50_000);
    assert_eq!((start, end), (0, 16_384));
    assert_eq!(
        effective_interval(50_000, 1, 100),
        Err(IntervalError::MisalignedStart)
    );
    let aligned = positive_vectors()
        .iter()
        .find(|v| v.name == "three-groups-middle")
        .unwrap();
    assert_eq!(
        api_proxy_normalizes(aligned.start, aligned.end, aligned.len as u64),
        (aligned.start, aligned.end)
    );
}

#[test]
fn preorder_and_postorder_sources_encode_identical_range_bodies() {
    use bao_tree::{
        io::{outboard::PreOrderMemOutboard, sync::encode_ranges_validated},
        ChunkNum, ChunkRanges,
    };
    for v in positive_vectors().iter().filter(|v| v.len > 0) {
        let data = object_bytes(v.len);
        let proof = encode_proof(&data, v.start, v.end).unwrap();
        let index = PreOrderMemOutboard::create(data.as_slice(), BlockSize::from_chunk_log(4));
        let ranges =
            ChunkRanges::from(ChunkNum(proof.start / 1024)..ChunkNum(proof.end.div_ceil(1024)));
        let mut encoded = Vec::new();
        encode_ranges_validated(data.as_slice(), &index, &ranges, &mut encoded).unwrap();
        assert_eq!(encoded, proof.body, "{}", v.name);
    }
}
