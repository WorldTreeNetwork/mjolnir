// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! D6 scope values and their canonical digests.

use std::ops::Range;

use dcbor::CBOR;

use crate::{cbor, MAX_ITEMS};

const MANIFEST: &str = "mjolnir/blob-manifest/v1";
const SCOPE: &str = "mjolnir/blob-scope/v1";
/// Biscuit integers are signed.
const MAX_INT: u64 = i64::MAX as u64;
/// Above the largest valid manifest: 128 members and 128 intervals.
const MAX_MANIFEST_BYTES: usize = 16 * 1024;

/// One stored object and the half-open intervals a grant covers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    root: [u8; 32],
    length: u64,
    intervals: Vec<Range<u64>>,
}

impl Member {
    /// Intervals must be sorted, disjoint and nonadjacent. An empty object has
    /// exactly `0..0`.
    pub fn new(root: [u8; 32], length: u64, intervals: Vec<Range<u64>>) -> Option<Self> {
        let valid = if length == 0 {
            matches!(intervals.as_slice(), [Range { start: 0, end: 0 }])
        } else {
            (1..=MAX_ITEMS).contains(&intervals.len())
                && length <= MAX_INT
                && intervals.iter().all(|r| r.start < r.end && r.end <= length)
                && intervals.windows(2).all(|pair| pair[0].end < pair[1].start)
        };
        valid.then_some(Self {
            root,
            length,
            intervals,
        })
    }

    pub fn root(&self) -> &[u8; 32] {
        &self.root
    }

    pub fn length(&self) -> u64 {
        self.length
    }

    pub fn intervals(&self) -> &[Range<u64>] {
        &self.intervals
    }

    /// Never rounds. `0..0` is covered only by an empty object.
    pub(crate) fn covers(&self, wanted: &Range<u64>) -> bool {
        (wanted.start < wanted.end || self.length == 0)
            && self
                .intervals
                .iter()
                .any(|r| r.start <= wanted.start && wanted.end <= r.end)
    }

    /// `None` when nothing remains.
    pub(crate) fn intersect(&self, limit: &Range<u64>) -> Option<Self> {
        let intervals = if self.length == 0 {
            (limit.start == 0).then_some(0..0).into_iter().collect()
        } else {
            self.intervals
                .iter()
                .map(|r| r.start.max(limit.start)..r.end.min(limit.end))
                .filter(|r| r.start < r.end)
                .collect()
        };
        Self::new(self.root, self.length, intervals)
    }

    fn to_cbor(&self) -> CBOR {
        let intervals = self
            .intervals
            .iter()
            .map(|r| cbor::array(vec![r.start.into(), r.end.into()]))
            .collect();
        cbor::array(vec![
            cbor::bytes(&self.root),
            self.length.into(),
            cbor::array(intervals),
        ])
    }

    fn from_cbor(value: CBOR) -> Option<Self> {
        let [root, length, intervals]: [_; 3] = cbor::as_array(value)?.try_into().ok()?;
        let intervals = cbor::as_array(intervals)?
            .into_iter()
            .map(|pair| {
                let [start, end]: [_; 2] = cbor::as_array(pair)?.try_into().ok()?;
                Some(cbor::as_uint(start)?..cbor::as_uint(end)?)
            })
            .collect::<Option<_>>()?;
        Self::new(
            cbor::as_bytes(root)?.try_into().ok()?,
            cbor::as_uint(length)?,
            intervals,
        )
    }
}

/// A finite snapshot. Its digest is what the issuer signs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    members: Vec<Member>,
}

impl Manifest {
    /// Members must be unique and sorted by digest bytes.
    pub fn new(members: Vec<Member>) -> Option<Self> {
        let intervals: usize = members.iter().map(|m| m.intervals.len()).sum();
        ((1..=MAX_ITEMS).contains(&members.len())
            && intervals <= MAX_ITEMS
            && members.windows(2).all(|pair| pair[0].root < pair[1].root))
        .then_some(Self { members })
    }

    pub fn from_bytes(data: &[u8]) -> Option<Self> {
        if data.len() > MAX_MANIFEST_BYTES {
            return None;
        }
        let [tag, members]: [_; 2] = cbor::as_array(cbor::decode(data)?)?.try_into().ok()?;
        if cbor::as_text(tag)? != MANIFEST {
            return None;
        }
        Self::new(
            cbor::as_array(members)?
                .into_iter()
                .map(Member::from_cbor)
                .collect::<Option<_>>()?,
        )
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let members = self.members.iter().map(Member::to_cbor).collect();
        cbor::array(vec![MANIFEST.into(), cbor::array(members)]).to_cbor_data()
    }

    pub fn digest(&self) -> [u8; 32] {
        *blake3::hash(&self.to_bytes()).as_bytes()
    }

    pub fn members(&self) -> &[Member] {
        &self.members
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resource {
    Object(Member),
    Manifest(Manifest),
}

impl Resource {
    pub(crate) fn members(&self) -> &[Member] {
        match self {
            Self::Object(member) => std::slice::from_ref(member),
            Self::Manifest(manifest) => manifest.members(),
        }
    }

    /// Apply `keep` to each member. A manifest stays a manifest, so its digest
    /// changes only when something was removed.
    pub(crate) fn narrow(&self, keep: impl Fn(&Member) -> Option<Member>) -> Option<Self> {
        match self {
            Self::Object(member) => keep(member).map(Self::Object),
            Self::Manifest(manifest) => {
                Manifest::new(manifest.members.iter().filter_map(keep).collect())
                    .map(Self::Manifest)
            }
        }
    }

    fn to_cbor(&self) -> CBOR {
        match self {
            Self::Object(member) => cbor::array(vec![0u64.into(), member.to_cbor()]),
            Self::Manifest(manifest) => {
                cbor::array(vec![1u64.into(), cbor::bytes(&manifest.digest())])
            }
        }
    }
}

/// The effective scope, after every attenuation. A client computes the same
/// value to sign its digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub service_id: String,
    pub namespace: String,
    pub resource: Resource,
    pub budget: u64,
    pub epoch: u64,
    pub expires_at: u64,
    pub may_delegate: bool,
}

impl Scope {
    pub fn to_bytes(&self) -> Vec<u8> {
        cbor::array(vec![
            SCOPE.into(),
            self.service_id.as_str().into(),
            self.namespace.as_str().into(),
            self.resource.to_cbor(),
            self.budget.into(),
            self.epoch.into(),
            self.expires_at.into(),
            self.may_delegate.into(),
        ])
        .to_cbor_data()
    }

    pub fn digest(&self) -> [u8; 32] {
        *blake3::hash(&self.to_bytes()).as_bytes()
    }
}
