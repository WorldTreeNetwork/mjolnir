// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Isolated prototype for ADR 0023 step 7: k-of-n erasure over opaque
//! ciphertext, compared with full replication.
//!
//! This crate does not accept objects, talk to nodes, or replace Backblaze B2.
//! A signed manifest records `b2_canonical: true`. [`decision`] is No-Go for
//! retiring that copy.
//!
//! Shards are Reed-Solomon shares from the `reed-solomon-erasure` crate.
//! The owner signature is an IdentiKey classical signature over a versioned
//! canonical manifest. Each shard root and the original ciphertext root are
//! bao-tree `bao-g16-v1` roots. Range checks use the retained original outboard.

mod coding;
mod manifest;
mod prove;

pub use coding::{Placement, ShardBlob};
pub use manifest::{Manifest, SignedManifest, MANIFEST_CONTEXT};

/// Open a signed manifest and require `owner`.
pub fn open_manifest(envelope: &[u8], owner: &ClassicalPublicKey) -> Result<Manifest, Error> {
    SignedManifest::parse(envelope, owner)
}

use identikey_auth::{ClassicalPublicKey, Signer};

/// Leaf group of bao-g16-v1. Range ends are this size, or the original length.
pub const GROUP: u64 = 16_384;

/// Profile string stored in the manifest. The implementation is the
/// `reed-solomon-erasure` 6.0 GF(2^8) codec, not a new code.
pub const CODEC: &str = "reed-solomon-erasure-galois8-v1";

/// B2 remains the only copy that may satisfy acceptance. This prototype does
/// not clear the flag and has no path that reports an object accepted.
pub const B2_REMAINS_CANONICAL: bool = true;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Do not retire or demote the B2 canonical copy.
    NoGo,
}

/// Durability recommendation for this evidence run.
pub fn decision() -> Decision {
    Decision::NoGo
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("k-of-n must satisfy 1 <= k < n <= 255")]
    BadParameters,
    #[error("piece length must be non-zero and at most 65536")]
    BadPiece,
    #[error("placement must list n distinct nodes in distinct failure domains")]
    Placement,
    #[error("signer is not the trusted owner")]
    UntrustedSigner,
    #[error("manifest signature failed")]
    BadSignature,
    #[error("manifest bytes are not the canonical record")]
    BadManifest,
    #[error("shard root does not match the manifest")]
    BadShard,
    #[error("fewer than k authentic shards")]
    Insufficient,
    #[error("reconstructed range does not match the original Bao root")]
    BaoMismatch,
    #[error("range is empty, inverted, or not bao-g16 aligned")]
    BadRange,
    #[error("node is not in the manifest")]
    UnknownNode,
    #[error("rebalance target reuses a node id or a failure domain")]
    RebalanceCollision,
    #[error("codec rejected the stripe")]
    Codec,
}

/// One encoded object held in memory. Shard bytes are the untrusted copies.
/// The outboard is owner-side material for checking rebuilt ranges.
#[derive(Clone)]
pub struct Object {
    signed: SignedManifest,
    shards: Vec<Vec<u8>>,
    outboard: Vec<u8>,
    shard_indexes: Vec<Vec<u8>>,
}

impl std::fmt::Debug for Object {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Object")
            .field("version", &self.signed.manifest.version)
            .field("original_len", &self.signed.manifest.original_len)
            .finish_non_exhaustive()
    }
}

impl Object {
    pub fn manifest(&self) -> &Manifest {
        &self.signed.manifest
    }

    pub fn envelope(&self) -> &[u8] {
        &self.signed.envelope
    }

    pub fn shard(&self, index: usize) -> Option<&[u8]> {
        self.shards.get(index).map(Vec::as_slice)
    }

    pub fn shards(&self) -> &[Vec<u8>] {
        &self.shards
    }
}

/// Encode `ciphertext` onto `placement` (length n). The signer must be the
/// trusted owner. `ciphertext` is opaque and is never inspected as plaintext.
pub fn encode(
    ciphertext: &[u8],
    k: usize,
    placement: &[Placement],
    piece_len: usize,
    signer: &dyn Signer,
    trusted_owner: &ClassicalPublicKey,
) -> Result<Object, Error> {
    if signer_key(signer) != *trusted_owner {
        return Err(Error::UntrustedSigner);
    }
    let n = placement.len();
    check_params(k, n, piece_len)?;
    check_placement(placement)?;
    let built = coding::split(ciphertext, k, n, piece_len)?;
    let mut manifest = Manifest::from_parts(
        k,
        n,
        piece_len,
        ciphertext.len() as u64,
        built.padded_len,
        &built.roots,
        placement,
    );
    manifest.set_original_root(built.original_root);
    let signed = SignedManifest::sign(&manifest, signer)?;
    // Refuse a manifest that does not open back to the same owner.
    signed.open_trusted(trusted_owner)?;
    Ok(Object {
        signed,
        shard_indexes: built.shards.iter().map(|s| prove::outboard(s)).collect(),
        shards: built.shards,
        outboard: built.outboard,
    })
}

/// Replace one node's placement. Shard bytes and roots stay put. The new
/// manifest version is `old + 1` and is signed by the trusted owner.
pub fn rebalance(
    object: &Object,
    from_node: &str,
    to: Placement,
    signer: &dyn Signer,
    trusted_owner: &ClassicalPublicKey,
) -> Result<Object, Error> {
    if signer_key(signer) != *trusted_owner {
        return Err(Error::UntrustedSigner);
    }
    let current = object.signed.open_trusted(trusted_owner)?;
    let index = current
        .shards
        .iter()
        .find(|s| s.node == from_node)
        .map(|s| s.index)
        .ok_or(Error::UnknownNode)?;
    if current
        .shards
        .iter()
        .any(|s| s.node == to.node && s.index != index)
    {
        return Err(Error::RebalanceCollision);
    }
    if current
        .shards
        .iter()
        .any(|s| s.domain == to.domain && s.index != index)
    {
        return Err(Error::RebalanceCollision);
    }
    let mut next = current.clone();
    next.version = current.version.checked_add(1).ok_or(Error::BadManifest)?;
    let slot = next
        .shards
        .iter_mut()
        .find(|s| s.index == index)
        .ok_or(Error::UnknownNode)?;
    slot.node = to.node;
    slot.domain = to.domain;
    let signed = SignedManifest::sign(&next, signer)?;
    signed.open_trusted(trusted_owner)?;
    Ok(Object {
        signed,
        shard_indexes: object.shard_indexes.clone(),
        shards: object.shards.clone(),
        outboard: object.outboard.clone(),
    })
}

/// Shards whose bytes match the signed root. A present body with the wrong
/// root is omitted, same as a missing node. `Err(BadShard)` is reserved for
/// a rebuilt body that does not match the manifest.
pub fn authentic_indices(
    object: &Object,
    present: &[Option<Vec<u8>>],
) -> Result<Vec<usize>, Error> {
    let manifest = object.signed.manifest_checked()?;
    if present.len() != manifest.n {
        return Err(Error::BadParameters);
    }
    let mut ok = Vec::new();
    for (i, slot) in present.iter().enumerate() {
        if let Some(bytes) = slot {
            if prove::root(bytes) == manifest.shards[i].root && manifest.shards[i].index == i {
                ok.push(i);
            }
        }
    }
    Ok(ok)
}

/// Rebuild one missing shard from any k authentic survivors. The rebuilt
/// bytes must match the manifest root.
pub fn repair(
    object: &Object,
    present: &[Option<Vec<u8>>],
    missing: usize,
) -> Result<Vec<u8>, Error> {
    let manifest = object.signed.manifest_checked()?;
    if missing >= manifest.n || present.get(missing).and_then(|s| s.as_ref()).is_some() {
        return Err(Error::BadParameters);
    }
    if present.len() != manifest.n {
        return Err(Error::BadParameters);
    }
    let have: Vec<_> = present
        .iter()
        .enumerate()
        .filter_map(|(i, slot)| {
            let bytes = slot.as_ref()?;
            (bytes.len() == manifest.stripes * manifest.piece_len
                && prove::root(bytes) == manifest.shards[i].root)
                .then_some(i)
        })
        .take(manifest.k)
        .collect();
    if have.len() < manifest.k {
        return Err(Error::Insufficient);
    }
    let rebuilt = coding::rebuild_shard(&manifest, present, &have[..manifest.k], missing)?;
    if prove::root(&rebuilt) != manifest.shards[missing].root {
        return Err(Error::BadShard);
    }
    Ok(rebuilt)
}

/// Reconstruct `[start, end)` of the original ciphertext from the first k
/// authentic shards and check it against the retained Bao outboard.
pub fn read_range(
    object: &Object,
    present: &[Option<Vec<u8>>],
    start: u64,
    end: u64,
) -> Result<Read, Error> {
    let manifest = object.signed.manifest_checked()?;
    let (start, end) = clip(manifest.original_len, start, end)?;
    if present.len() != manifest.n || end - start > 16 * 1024 * 1024 {
        return Err(Error::BadRange);
    }
    if manifest.original_len == 0 {
        prove::check_range(&manifest.original_root, 0, &object.outboard, &[], 0, 0)?;
        return Ok(Read {
            bytes: Vec::new(),
            fetched: 0,
            stripes: 0,
            sources: vec![],
            wire_bytes: 0,
            original_proof_bytes: 0,
        });
    }
    let stripe = manifest.piece_len * manifest.k;
    let first = start as usize / stripe;
    let last = (end as usize - 1) / stripe;
    let stripes = last - first + 1;
    let shard_len = (manifest.stripes * manifest.piece_len) as u64;
    let lo = (first * manifest.piece_len) as u64 / GROUP * GROUP;
    let hi = (((last + 1) * manifest.piece_len) as u64)
        .div_ceil(GROUP)
        .saturating_mul(GROUP)
        .min(shard_len);
    let mut sources = Vec::new();
    let mut wire_bytes = 0;
    for (i, slot) in present.iter().enumerate() {
        let Some(bytes) = slot else {
            continue;
        };
        if bytes.len() as u64 != shard_len {
            continue;
        }
        let window = &bytes[lo as usize..hi as usize];
        match prove::check_range(
            &manifest.shards[i].root,
            shard_len,
            &object.shard_indexes[i],
            window,
            lo,
            hi,
        ) {
            Ok(size) => {
                wire_bytes += size;
                sources.push(i);
            }
            Err(_) => {
                wire_bytes += hi - lo;
                continue;
            }
        }
        if sources.len() == manifest.k {
            break;
        }
    }
    if sources.len() < manifest.k {
        return Err(Error::Insufficient);
    }
    let padded = coding::rebuild_range(&manifest, present, &sources, start, end)?;
    let off = start as usize - first * stripe;
    let bytes = padded[off..off + (end - start) as usize].to_vec();
    let original_proof_bytes = prove::check_range(
        &manifest.original_root,
        manifest.original_len,
        &object.outboard,
        &bytes,
        start,
        end,
    )?;
    let fetched = (stripes * stripe) as u64;
    Ok(Read {
        bytes,
        fetched,
        stripes,
        sources,
        wire_bytes,
        original_proof_bytes,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    pub bytes: Vec<u8>,
    /// Encoded bodies for successful shard proofs plus data inspected for rejected shards.
    pub wire_bytes: u64,
    /// Size of a verified direct read from an intact replica.
    pub original_proof_bytes: u64,
    /// Stripe payload used by the codec, excluding group expansion and proof overhead.
    pub fetched: u64,
    pub stripes: usize,
    pub sources: Vec<usize>,
}

/// Full replication of `copies` complete ciphertext blobs, versus this object's
/// erasure layout. Repair of one lost replica reads one full copy. Repair of
/// one lost erasure shard reads `k` shard bodies.
pub fn compare(object: &Object, copies: usize) -> Compare {
    let m = &object.signed.manifest;
    let erasure_stored: u64 = object.shards.iter().map(|s| s.len() as u64).sum();
    let replication_stored = (copies as u64).saturating_mul(m.original_len);
    let shard_len = object.shards.first().map(|s| s.len()).unwrap_or(0) as u64;
    Compare {
        original_len: m.original_len,
        padded_len: m.padded_len,
        k: m.k,
        n: m.n,
        copies,
        erasure_stored,
        replication_stored,
        erasure_repair_read: (m.k as u64).saturating_mul(shard_len),
        replication_repair_read: m.original_len,
        erasure_storage_num: m.n as u64,
        erasure_storage_den: m.k as u64,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Compare {
    pub original_len: u64,
    pub padded_len: u64,
    pub k: usize,
    pub n: usize,
    pub copies: usize,
    pub erasure_stored: u64,
    pub replication_stored: u64,
    /// Bytes read to rebuild one shard (`k` survivors).
    pub erasure_repair_read: u64,
    /// Bytes read to rebuild one full replica.
    pub replication_repair_read: u64,
    pub erasure_storage_num: u64,
    pub erasure_storage_den: u64,
}

impl Compare {
    /// `fetched / useful`, in thousandths, for a read that pulled `fetched`
    /// shard bytes to return `useful` ciphertext bytes.
    pub fn amplification_millis(fetched: u64, useful: u64) -> u64 {
        if useful == 0 {
            return 0;
        }
        fetched.saturating_mul(1000) / useful
    }
}

/// Deterministic ciphertext. Byte `i` depends only on `i`.
pub fn synthetic(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| {
            let x = i as u64;
            let mixed = x.wrapping_mul(0x9E37_79B1).rotate_left((x % 17) as u32)
                ^ (x / GROUP).wrapping_mul(0x85EB_CA77);
            mixed as u8
        })
        .collect()
}

pub fn placements(n: usize) -> Vec<Placement> {
    (0..n)
        .map(|i| Placement {
            node: format!("node-{i}"),
            domain: format!("domain-{i}"),
        })
        .collect()
}

fn signer_key(signer: &dyn Signer) -> ClassicalPublicKey {
    signer.classical_public_key()
}

fn check_params(k: usize, n: usize, piece_len: usize) -> Result<(), Error> {
    if k == 0 || k >= n || n > 255 {
        return Err(Error::BadParameters);
    }
    if piece_len == 0 || piece_len > 65_536 {
        return Err(Error::BadPiece);
    }
    Ok(())
}

fn check_placement(placement: &[Placement]) -> Result<(), Error> {
    let mut nodes = Vec::new();
    let mut domains = Vec::new();
    for p in placement {
        if p.node.is_empty() || p.domain.is_empty() || p.node.len() > 128 || p.domain.len() > 128 {
            return Err(Error::Placement);
        }
        if nodes.contains(&p.node.as_str()) || domains.contains(&p.domain.as_str()) {
            return Err(Error::Placement);
        }
        nodes.push(p.node.as_str());
        domains.push(p.domain.as_str());
    }
    Ok(())
}

fn clip(len: u64, start: u64, end: u64) -> Result<(u64, u64), Error> {
    if len == 0 {
        return if start == 0 && end == 0 {
            Ok((0, 0))
        } else {
            Err(Error::BadRange)
        };
    }
    if !start.is_multiple_of(GROUP) {
        return Err(Error::BadRange);
    }
    if end != len && !end.is_multiple_of(GROUP) {
        return Err(Error::BadRange);
    }
    if start >= len {
        return Err(Error::BadRange);
    }
    let end = end.min(len);
    if start >= end {
        return Err(Error::BadRange);
    }
    Ok((start, end))
}
