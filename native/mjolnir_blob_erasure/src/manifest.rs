// SPDX-License-Identifier: AGPL-3.0-or-later

//! Versioned canonical manifest. The signature is identikey-auth over
//! `["mjolnir-blob-erasure/v1", record_bytes]`.

use dcbor::{CBORCase, Map, CBOR};
use identikey_auth::{
    verify_classical, ClassicalAlg, ClassicalPublicKey, ClassicalSignature, Signer,
};

use crate::coding::Placement;
use crate::{Error, B2_REMAINS_CANONICAL, CODEC};

pub const MANIFEST_CONTEXT: &str = "mjolnir-blob-erasure/v1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShardLoc {
    pub index: usize,
    pub node: String,
    pub domain: String,
    pub root: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub version: u64,
    pub k: usize,
    pub n: usize,
    pub piece_len: usize,
    pub original_len: u64,
    pub padded_len: u64,
    pub stripes: usize,
    pub original_root: [u8; 32],
    pub shards: Vec<ShardLoc>,
}

impl Manifest {
    pub(crate) fn from_parts(
        k: usize,
        n: usize,
        piece_len: usize,
        original_len: u64,
        padded_len: u64,
        roots: &[[u8; 32]],
        placement: &[Placement],
    ) -> Self {
        let stripe = k * piece_len;
        let stripes = padded_len as usize / stripe;
        let version = 1;
        let shards = (0..n)
            .map(|i| ShardLoc {
                index: i,
                node: placement[i].node.clone(),
                domain: placement[i].domain.clone(),
                root: roots[i],
            })
            .collect();
        Self {
            version,
            k,
            n,
            piece_len,
            original_len,
            padded_len,
            stripes,
            original_root: [0u8; 32],
            shards,
        }
    }

    pub(crate) fn set_original_root(&mut self, root: [u8; 32]) {
        self.original_root = root;
    }
}

#[derive(Clone)]
pub struct SignedManifest {
    pub manifest: Manifest,
    pub envelope: Vec<u8>,
    record: Vec<u8>,
    payload: Vec<u8>,
}

impl SignedManifest {
    pub fn sign(manifest: &Manifest, signer: &dyn Signer) -> Result<Self, Error> {
        let record = encode(manifest)?;
        let payload = payload_bytes(&record);
        let key = signer.classical_public_key();
        if key.alg != ClassicalAlg::Ed25519 {
            return Err(Error::UntrustedSigner);
        }
        let signature = signer
            .sign_classical(&payload)
            .map_err(|_| Error::BadSignature)?;
        let envelope = envelope_bytes(&key, &record, &signature);
        let signed = Self {
            manifest: manifest.clone(),
            envelope,
            record,
            payload,
        };
        signed.manifest_checked()?;
        Ok(signed)
    }

    pub fn manifest_checked(&self) -> Result<Manifest, Error> {
        let again = decode(&self.record)?;
        if encode(&again)? != self.record || again != self.manifest {
            return Err(Error::BadManifest);
        }
        if !again.b2_canonical_flag() {
            return Err(Error::BadManifest);
        }
        Ok(again)
    }

    pub fn parse(envelope: &[u8], owner: &ClassicalPublicKey) -> Result<Manifest, Error> {
        let (key, rec, sig) = split_envelope(envelope)?;
        if key != *owner {
            return Err(Error::UntrustedSigner);
        }
        if envelope_bytes(&key, &rec, &sig) != envelope {
            return Err(Error::BadManifest);
        }
        let payload = payload_bytes(&rec);
        verify_classical(&key, &payload, &sig).map_err(|_| Error::BadSignature)?;
        let manifest = decode(&rec)?;
        let again = encode(&manifest)?;
        if again != rec {
            return Err(Error::BadManifest);
        }
        Ok(manifest)
    }

    /// Signature must verify, and the public key must be the trusted owner.
    pub fn open_trusted(&self, owner: &ClassicalPublicKey) -> Result<Manifest, Error> {
        let (key, rec, sig) = split_envelope(&self.envelope)?;
        if rec != self.record || key != *owner {
            return Err(Error::UntrustedSigner);
        }
        let payload = payload_bytes(&rec);
        if payload != self.payload {
            return Err(Error::BadManifest);
        }
        verify_classical(&key, &payload, &sig).map_err(|_| Error::BadSignature)?;
        self.manifest_checked()
    }
}

impl Manifest {
    fn b2_canonical_flag(&self) -> bool {
        B2_REMAINS_CANONICAL && self.padded_len >= self.original_len
    }
}

fn payload_bytes(record: &[u8]) -> Vec<u8> {
    let array: CBOR =
        CBORCase::Array(vec![MANIFEST_CONTEXT.into(), CBOR::to_byte_string(record)]).into();
    array.to_cbor_data()
}

fn envelope_bytes(
    key: &ClassicalPublicKey,
    record: &[u8],
    signature: &ClassicalSignature,
) -> Vec<u8> {
    let mut map = Map::new();
    map.insert("pub", pub_bytes(key));
    map.insert("rec", CBOR::to_byte_string(record));
    map.insert("sig", sig_bytes(signature));
    let cbor: CBOR = map.into();
    cbor.to_cbor_data()
}

fn pub_bytes(key: &ClassicalPublicKey) -> CBOR {
    let mut map = Map::new();
    map.insert("alg", key.alg.tag());
    map.insert("key", CBOR::to_byte_string(&key.bytes));
    map.into()
}

fn sig_bytes(signature: &ClassicalSignature) -> CBOR {
    let mut map = Map::new();
    map.insert("alg", signature.alg.tag());
    map.insert("sig", CBOR::to_byte_string(&signature.bytes));
    map.into()
}

fn encode(manifest: &Manifest) -> Result<Vec<u8>, Error> {
    let mut map = Map::new();
    map.insert("b2_canonical", true);
    map.insert("codec", CODEC);
    map.insert("k", manifest.k as u64);
    map.insert("n", manifest.n as u64);
    map.insert("original_len", manifest.original_len);
    map.insert(
        "original_root",
        CBOR::to_byte_string(manifest.original_root),
    );
    map.insert("padded_len", manifest.padded_len);
    map.insert("piece_len", manifest.piece_len as u64);
    map.insert("shards", shard_array(manifest)?);
    map.insert("stripes", manifest.stripes as u64);
    map.insert("v", 1_u64);
    map.insert("version", manifest.version);
    let cbor: CBOR = map.into();
    let bytes = cbor.to_cbor_data();
    let back = decode(&bytes)?;
    if back != *manifest {
        return Err(Error::BadManifest);
    }
    Ok(bytes)
}

fn shard_array(manifest: &Manifest) -> Result<CBOR, Error> {
    let mut items = Vec::with_capacity(manifest.shards.len());
    for shard in &manifest.shards {
        if shard.index >= manifest.n {
            return Err(Error::BadManifest);
        }
        let mut map = Map::new();
        map.insert("domain", shard.domain.as_str());
        map.insert("index", shard.index as u64);
        map.insert("node", shard.node.as_str());
        map.insert("root", CBOR::to_byte_string(shard.root));
        items.push(CBOR::from(map));
    }
    Ok(CBORCase::Array(items).into())
}

fn decode(bytes: &[u8]) -> Result<Manifest, Error> {
    bounded(bytes)?;
    let cbor = CBOR::try_from_data(bytes).map_err(|_| Error::BadManifest)?;
    let map = cbor.as_map().ok_or(Error::BadManifest)?;
    if !expect_bool(map, "b2_canonical")? {
        return Err(Error::BadManifest);
    }
    if expect_text(map, "codec")? != CODEC || expect_u64(map, "v")? != 1 {
        return Err(Error::BadManifest);
    }
    let k = expect_u64(map, "k")? as usize;
    let n = expect_u64(map, "n")? as usize;
    let piece_len = expect_u64(map, "piece_len")? as usize;
    let original_len = expect_u64(map, "original_len")?;
    let padded_len = expect_u64(map, "padded_len")?;
    let stripes = expect_u64(map, "stripes")? as usize;
    let version = expect_u64(map, "version")?;
    let original_root = expect_bytes(map, "original_root")?;
    let shards_c: CBOR = map.get("shards").ok_or(Error::BadManifest)?;
    let arr = shards_c.as_array().ok_or(Error::BadManifest)?;
    if arr.len() != n || k == 0 || k >= n {
        return Err(Error::BadManifest);
    }
    let mut shards = Vec::with_capacity(n);
    for (expect, item) in arr.iter().enumerate() {
        let sm = item.as_map().ok_or(Error::BadManifest)?;
        let index = expect_u64(sm, "index")? as usize;
        if index != expect {
            return Err(Error::BadManifest);
        }
        shards.push(ShardLoc {
            index,
            node: expect_text(sm, "node")?,
            domain: expect_text(sm, "domain")?,
            root: expect_bytes(sm, "root")?,
        });
    }
    crate::check_params(k, n, piece_len)?;
    crate::check_placement(
        &shards
            .iter()
            .map(|s| Placement {
                node: s.node.clone(),
                domain: s.domain.clone(),
            })
            .collect::<Vec<_>>(),
    )?;
    let stripe = (k * piece_len) as u64;
    if version == 0
        || original_len.div_ceil(stripe) != stripes as u64
        || (stripes as u64).checked_mul(stripe) != Some(padded_len)
    {
        return Err(Error::BadManifest);
    }
    Ok(Manifest {
        version,
        k,
        n,
        piece_len,
        original_len,
        padded_len,
        stripes,
        original_root,
        shards,
    })
}

fn split_envelope(
    bytes: &[u8],
) -> Result<(ClassicalPublicKey, Vec<u8>, ClassicalSignature), Error> {
    bounded(bytes)?;
    let cbor = CBOR::try_from_data(bytes).map_err(|_| Error::BadSignature)?;
    let map = cbor.as_map().ok_or(Error::BadSignature)?;
    let pub_c: CBOR = map.get("pub").ok_or(Error::BadSignature)?;
    let sig_c: CBOR = map.get("sig").ok_or(Error::BadSignature)?;
    let rec_c: CBOR = map.get("rec").ok_or(Error::BadSignature)?;
    let pub_m = pub_c.as_map().ok_or(Error::BadSignature)?;
    let sig_m = sig_c.as_map().ok_or(Error::BadSignature)?;
    let rec = rec_c.as_byte_string().ok_or(Error::BadSignature)?.to_vec();
    let alg = expect_text(pub_m, "alg")?;
    if alg != ClassicalAlg::Ed25519.tag() {
        return Err(Error::BadSignature);
    }
    let key_bytes = expect_bytes_vec(pub_m, "key")?;
    let sig_alg = expect_text(sig_m, "alg")?;
    if sig_alg != alg {
        return Err(Error::BadSignature);
    }
    let sig_bytes = expect_bytes_vec(sig_m, "sig")?;
    Ok((
        ClassicalPublicKey {
            alg: ClassicalAlg::Ed25519,
            bytes: key_bytes,
        },
        rec,
        ClassicalSignature {
            alg: ClassicalAlg::Ed25519,
            bytes: sig_bytes,
        },
    ))
}

fn taken(map: &Map, key: &str) -> Result<CBOR, Error> {
    map.get(key).ok_or(Error::BadManifest)
}

fn expect_text(map: &Map, key: &str) -> Result<String, Error> {
    taken(map, key)?
        .as_text()
        .map(str::to_string)
        .ok_or(Error::BadManifest)
}

fn expect_u64(map: &Map, key: &str) -> Result<u64, Error> {
    match taken(map, key)?.as_case() {
        CBORCase::Unsigned(n) => Ok(*n),
        _ => Err(Error::BadManifest),
    }
}

fn expect_bool(map: &Map, key: &str) -> Result<bool, Error> {
    map.get(key).ok_or(Error::BadManifest)
}

fn expect_bytes(map: &Map, key: &str) -> Result<[u8; 32], Error> {
    let v = expect_bytes_vec(map, key)?;
    v.try_into().map_err(|_| Error::BadManifest)
}

fn expect_bytes_vec(map: &Map, key: &str) -> Result<Vec<u8>, Error> {
    taken(map, key)?
        .as_byte_string()
        .map(|b| b.to_vec())
        .ok_or(Error::BadManifest)
}

// Bound untrusted dCBOR depth before invoking the library's recursive decoder.
fn bounded(bytes: &[u8]) -> Result<(), Error> {
    if bytes.len() > 128 * 1024 {
        return Err(Error::BadManifest);
    }
    let mut rest = bytes;
    let mut stack = vec![1usize];
    while let Some(left) = stack.last_mut() {
        if *left == 0 {
            stack.pop();
            continue;
        }
        *left -= 1;
        let (&tag, tail) = rest.split_first().ok_or(Error::BadManifest)?;
        let info = tag & 31;
        let width = match info {
            0..=23 => 0,
            24..=27 => 1usize << (info - 24),
            _ => return Err(Error::BadManifest),
        };
        let (arg, tail) = tail.split_at_checked(width).ok_or(Error::BadManifest)?;
        let n = if width == 0 {
            u64::from(info)
        } else {
            arg.iter().fold(0u64, |v, b| v << 8 | u64::from(*b))
        };
        rest = tail;
        match tag >> 5 {
            0 => {}
            2 | 3 => {
                rest = rest
                    .get(usize::try_from(n).map_err(|_| Error::BadManifest)?..)
                    .ok_or(Error::BadManifest)?;
            }
            4 | 5 if stack.len() <= 6 && n <= 255 => {
                stack.push(n as usize * if tag >> 5 == 5 { 2 } else { 1 })
            }
            7 if tag == 0xf5 => {}
            _ => return Err(Error::BadManifest),
        }
    }
    if !rest.is_empty() {
        return Err(Error::BadManifest);
    }
    Ok(())
}
