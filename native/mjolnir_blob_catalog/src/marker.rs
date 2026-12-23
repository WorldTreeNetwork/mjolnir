// SPDX-License-Identifier: AGPL-3.0-or-later

//! Canonical commit markers.
//!
//! ```text
//! marker = dCBOR({"v": 1, "kind": "commit", "ns", "index", "prev"?,
//!                 "envelope", "record", "authority", "accepted"})
//! ```
//!
//! Digests and IDs are 32-byte strings. `prev` is absent only at index 1.
//! Markers are not signed. They are trusted for order and acceptance time
//! because only this service writes the managed bucket.

use std::collections::BTreeMap;

use dcbor::{Map, CBOR};
use mjolnir_blob_publication::{BlobRoot, NamespaceId, RecordId};

/// A marker is under 300 bytes.
pub const MAX_MARKER_BYTES: usize = 512;

const VERSION: u64 = 1;
const KIND: &str = "commit";

/// One entry of a namespace journal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    pub ns: NamespaceId,
    /// Starts at 1.
    pub index: u64,
    /// BLAKE3 of the preceding marker's bytes.
    pub prev: Option<BlobRoot>,
    /// BLAKE3 of the exact envelope bytes, so the signature is fixed too.
    pub envelope: BlobRoot,
    pub record: RecordId,
    /// The authority in force when the record was accepted. The first authority
    /// names itself, and a later one names the authority it replaces.
    pub authority: RecordId,
    /// Epoch seconds.
    pub accepted: u64,
}

pub(crate) fn digest(bytes: &[u8]) -> BlobRoot {
    BlobRoot::from_bytes(*blake3::hash(bytes).as_bytes())
}

impl Marker {
    pub fn encode(&self) -> Vec<u8> {
        let bytes = |b: &[u8; 32]| CBOR::to_byte_string(b);
        let mut map = Map::new();
        map.insert("v", VERSION);
        map.insert("kind", KIND);
        map.insert("ns", bytes(self.ns.as_bytes()));
        map.insert("index", self.index);
        if let Some(prev) = &self.prev {
            map.insert("prev", bytes(prev.as_bytes()));
        }
        map.insert("envelope", bytes(self.envelope.as_bytes()));
        map.insert("record", bytes(self.record.as_bytes()));
        map.insert("authority", bytes(self.authority.as_bytes()));
        map.insert("accepted", self.accepted);
        CBOR::from(map).to_cbor_data()
    }

    /// `None` unless `bytes` is exactly what [`encode`](Self::encode) produces.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_MARKER_BYTES {
            return None;
        }
        let fields = flat_map(bytes)?;
        let uint = |name| match fields.get(name)? {
            Value::Uint(value) => Some(*value),
            Value::Bytes(_) => None,
        };
        let bytes32 = |name| match fields.get(name)? {
            Value::Bytes(data) => <[u8; 32]>::try_from(*data).ok(),
            Value::Uint(_) => None,
        };
        let marker = Self {
            ns: NamespaceId::from_bytes(bytes32("ns")?),
            index: uint("index")?,
            prev: bytes32("prev").map(BlobRoot::from_bytes),
            envelope: BlobRoot::from_bytes(bytes32("envelope")?),
            record: RecordId::from_bytes(bytes32("record")?),
            authority: RecordId::from_bytes(bytes32("authority")?),
            accepted: uint("accepted")?,
        };
        let linked = marker.index >= 1 && (marker.index == 1) == marker.prev.is_none();
        // Encoding again covers the version, the kind, unknown fields, wrong
        // types and every canonical-form rule.
        (linked && marker.encode() == bytes).then_some(marker)
    }
}

enum Value<'a> {
    Uint(u64),
    /// Byte or text string.
    Bytes(&'a [u8]),
}

/// Read a CBOR map without nesting. `dcbor` recurses once per level, and even
/// 512 bytes of nested arrays can exhaust a thread's stack.
fn flat_map(bytes: &[u8]) -> Option<BTreeMap<&str, Value<'_>>> {
    let mut rest = bytes;
    let (MAP, entries) = head(&mut rest)? else {
        return None;
    };
    let mut fields = BTreeMap::new();
    for _ in 0..entries {
        let (TEXT, length) = head(&mut rest)? else {
            return None;
        };
        let key = std::str::from_utf8(split(&mut rest, length)?).ok()?;
        let value = match head(&mut rest)? {
            (UINT, value) => Value::Uint(value),
            (BYTES | TEXT, length) => Value::Bytes(split(&mut rest, length)?),
            _ => return None,
        };
        fields.insert(key, value);
    }
    Some(fields)
}

const UINT: u8 = 0;
const BYTES: u8 = 2;
const TEXT: u8 = 3;
const MAP: u8 = 5;

/// Major type and argument of the next item.
fn head(rest: &mut &[u8]) -> Option<(u8, u64)> {
    let first = split(rest, 1)?[0];
    let info = first & 31;
    let value = match info {
        0..=23 => u64::from(info),
        24..=27 => split(rest, 1 << (info - 24))?
            .iter()
            .fold(0, |n, byte| n << 8 | u64::from(*byte)),
        _ => return None,
    };
    Some((first >> 5, value))
}

fn split<'a>(rest: &mut &'a [u8], length: u64) -> Option<&'a [u8]> {
    let (taken, tail) = rest.split_at_checked(usize::try_from(length).ok()?)?;
    *rest = tail;
    Some(taken)
}

#[cfg(test)]
mod tests {
    use dcbor::CBORCase;

    use super::*;

    fn marker() -> Marker {
        Marker {
            ns: NamespaceId::from_bytes([1; 32]),
            index: 2,
            prev: Some(BlobRoot::from_bytes([2; 32])),
            envelope: BlobRoot::from_bytes([3; 32]),
            record: RecordId::from_bytes([4; 32]),
            authority: RecordId::from_bytes([5; 32]),
            accepted: 1_800_000_000,
        }
    }

    #[test]
    fn only_its_own_encoding_decodes() {
        let bytes = marker().encode();
        assert!(bytes.len() <= MAX_MARKER_BYTES);
        assert_eq!(Marker::decode(&bytes), Some(marker()));

        let mut trailing = bytes.clone();
        trailing.push(0);
        assert_eq!(Marker::decode(&trailing), None);
        assert_eq!(Marker::decode(&bytes[..bytes.len() - 1]), None);
        assert_eq!(Marker::decode(&[0x81; MAX_MARKER_BYTES]), None);

        let CBORCase::Map(map) = CBOR::try_from_data(&bytes).unwrap().into_case() else {
            panic!("a marker is a map");
        };
        for (key, value) in [("extra", 1u64), ("v", 2), ("kind", 0)] {
            let mut changed = map.clone();
            changed.insert(key, value);
            assert_eq!(Marker::decode(&CBOR::from(changed).to_cbor_data()), None);
        }
    }

    #[test]
    fn the_first_marker_and_only_the_first_has_no_predecessor() {
        let first = Marker {
            index: 1,
            prev: None,
            ..marker()
        };
        assert_eq!(Marker::decode(&first.encode()), Some(first.clone()));
        for bad in [
            Marker {
                index: 2,
                ..first.clone()
            },
            Marker {
                index: 1,
                ..marker()
            },
            Marker { index: 0, ..first },
        ] {
            assert_eq!(Marker::decode(&bad.encode()), None);
        }
    }
}
