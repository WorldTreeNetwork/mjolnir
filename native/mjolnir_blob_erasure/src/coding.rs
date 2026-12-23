// SPDX-License-Identifier: AGPL-3.0-or-later

//! Stripe split and Reed-Solomon rebuild. The codec is `reed-solomon-erasure`.

use reed_solomon_erasure::galois_8::ReedSolomon;

use crate::manifest::Manifest;
use crate::prove;
use crate::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub node: String,
    pub domain: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardBlob {
    pub index: usize,
    pub bytes: Vec<u8>,
}

pub(crate) struct Split {
    pub shards: Vec<Vec<u8>>,
    pub roots: Vec<[u8; 32]>,
    pub padded_len: u64,
    pub original_root: [u8; 32],
    pub outboard: Vec<u8>,
}

pub(crate) fn split(
    ciphertext: &[u8],
    k: usize,
    n: usize,
    piece_len: usize,
) -> Result<Split, Error> {
    let rs = ReedSolomon::new(k, n - k).map_err(|_| Error::Codec)?;
    let stripe = k * piece_len;
    let padded_len = ciphertext.len().div_ceil(stripe) * stripe;
    let mut padded = vec![0u8; padded_len];
    padded[..ciphertext.len()].copy_from_slice(ciphertext);
    let stripes = padded_len / stripe;
    let mut shards = vec![vec![0u8; stripes * piece_len]; n];
    for s in 0..stripes {
        let mut pieces: Vec<Vec<u8>> = (0..k)
            .map(|i| {
                let at = s * stripe + i * piece_len;
                padded[at..at + piece_len].to_vec()
            })
            .chain((0..(n - k)).map(|_| vec![0u8; piece_len]))
            .collect();
        rs.encode(&mut pieces).map_err(|_| Error::Codec)?;
        for (node, piece) in pieces.iter().enumerate() {
            let at = s * piece_len;
            shards[node][at..at + piece_len].copy_from_slice(piece);
        }
    }
    let roots = shards.iter().map(|b| prove::root(b)).collect();
    let outboard = prove::outboard(ciphertext);
    Ok(Split {
        shards,
        roots,
        padded_len: padded_len as u64,
        original_root: prove::root(ciphertext),
        outboard,
    })
}

pub(crate) fn rebuild_shard(
    manifest: &Manifest,
    present: &[Option<Vec<u8>>],
    sources: &[usize],
    missing: usize,
) -> Result<Vec<u8>, Error> {
    let stripes = manifest.stripes;
    let piece = manifest.piece_len;
    let mut out = vec![0u8; stripes * piece];
    let rs = rs(manifest)?;
    for s in 0..stripes {
        let pieces = stripe_from(manifest, present, sources, s)?;
        let mut optioned: Vec<Option<Vec<u8>>> = (0..manifest.n).map(|_| None).collect();
        for (src, piece_bytes) in sources.iter().zip(pieces) {
            optioned[*src] = Some(piece_bytes);
        }
        rs.reconstruct(&mut optioned).map_err(|_| Error::Codec)?;
        let got = optioned[missing].as_ref().ok_or(Error::Codec)?;
        let at = s * piece;
        out[at..at + piece].copy_from_slice(got);
    }
    Ok(out)
}

/// Reconstruct only the covering stripes. Offset zero is the first selected stripe.
pub(crate) fn rebuild_range(
    manifest: &Manifest,
    present: &[Option<Vec<u8>>],
    sources: &[usize],
    start: u64,
    end: u64,
) -> Result<Vec<u8>, Error> {
    let stripe = manifest.piece_len * manifest.k;
    if manifest.original_len == 0 {
        return Ok(Vec::new());
    }
    let first = (start as usize) / stripe;
    let last = (end as usize - 1) / stripe;
    let mut padded = vec![0; (last - first + 1) * stripe];
    let rs = rs(manifest)?;
    for s in first..=last {
        let pieces = stripe_from(manifest, present, sources, s)?;
        let mut optioned: Vec<Option<Vec<u8>>> = (0..manifest.n).map(|_| None).collect();
        for (src, piece_bytes) in sources.iter().zip(pieces) {
            optioned[*src] = Some(piece_bytes);
        }
        rs.reconstruct_data(&mut optioned)
            .map_err(|_| Error::Codec)?;
        for (i, cell) in optioned.iter().take(manifest.k).enumerate() {
            let got = cell.as_ref().ok_or(Error::Codec)?;
            let at = (s - first) * stripe + i * manifest.piece_len;
            padded[at..at + manifest.piece_len].copy_from_slice(got);
        }
    }
    Ok(padded)
}

fn rs(manifest: &Manifest) -> Result<ReedSolomon, Error> {
    ReedSolomon::new(manifest.k, manifest.n - manifest.k).map_err(|_| Error::Codec)
}

fn stripe_from(
    manifest: &Manifest,
    present: &[Option<Vec<u8>>],
    sources: &[usize],
    stripe: usize,
) -> Result<Vec<Vec<u8>>, Error> {
    let piece = manifest.piece_len;
    let at = stripe * piece;
    let mut out = Vec::with_capacity(sources.len());
    for &src in sources {
        let blob = present
            .get(src)
            .and_then(|s| s.as_ref())
            .ok_or(Error::Insufficient)?;
        if blob.len() != manifest.stripes * piece {
            return Err(Error::BadShard);
        }
        out.push(blob[at..at + piece].to_vec());
    }
    Ok(out)
}
