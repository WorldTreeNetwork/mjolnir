//! Strict decoding on top of `dcbor`.
//!
//! `dcbor` checks canonical form but recurses once per nesting level with no
//! limit, so 64 KiB of nested arrays could exhaust a thread's stack. [`decode`]
//! runs an iterative scan first that bounds depth and refuses item types these
//! records never use: negative numbers, tags, floats, booleans and null.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeMap;

use dcbor::{CBORCase, Map, CBOR};

use crate::error::EnvelopeError;

/// The deepest record is authority > delegates > delegate > names > text.
const MAX_DEPTH: usize = 8;

pub(crate) fn bytes(data: &[u8]) -> CBOR {
    CBOR::to_byte_string(data)
}

pub(crate) fn map<'a>(entries: impl IntoIterator<Item = (&'a str, CBOR)>) -> CBOR {
    let mut out = Map::new();
    for (key, value) in entries {
        out.insert(key, value);
    }
    out.into()
}

pub(crate) fn array(items: Vec<CBOR>) -> CBOR {
    CBORCase::Array(items).into()
}

pub(crate) fn decode(data: &[u8]) -> Result<CBOR, EnvelopeError> {
    scan(data)?;
    CBOR::try_from_data(data).map_err(|error| match error {
        dcbor::Error::Underrun => EnvelopeError::Truncated,
        dcbor::Error::UnusedData(_) => EnvelopeError::TrailingBytes,
        dcbor::Error::NonCanonicalNumeric => EnvelopeError::NonMinimalInteger,
        dcbor::Error::MisorderedMapKey => EnvelopeError::MisorderedKey,
        dcbor::Error::DuplicateMapKey => EnvelopeError::DuplicateKey,
        dcbor::Error::NonCanonicalString
        | dcbor::Error::InvalidString(_)
        | dcbor::Error::InvalidUtf8(_) => EnvelopeError::InvalidText,
        _ => EnvelopeError::Malformed,
    })
}

fn scan(data: &[u8]) -> Result<(), EnvelopeError> {
    let mut rest = data;
    // Items still expected at each open container. The outer slot is the
    // single top-level item.
    let mut open = vec![1u64];
    while let Some(left) = open.last_mut() {
        if *left == 0 {
            open.pop();
            continue;
        }
        *left -= 1;

        let (&head, tail) = rest.split_first().ok_or(EnvelopeError::Truncated)?;
        let (major, info) = (head >> 5, head & 31);
        if !matches!(major, 0 | 2..=5) {
            return Err(EnvelopeError::UnsupportedItem);
        }
        let width = match info {
            0..=23 => 0,
            24..=27 => 1usize << (info - 24),
            // Reserved values and indefinite lengths.
            _ => return Err(EnvelopeError::UnsupportedItem),
        };
        let (argument, tail) = tail
            .split_at_checked(width)
            .ok_or(EnvelopeError::Truncated)?;
        let value = if width == 0 {
            u64::from(info)
        } else {
            argument.iter().fold(0, |n, b| n << 8 | u64::from(*b))
        };
        rest = tail;

        match major {
            2 | 3 => {
                let length = usize::try_from(value).map_err(|_| EnvelopeError::Truncated)?;
                rest = rest.get(length..).ok_or(EnvelopeError::Truncated)?;
            }
            4 | 5 => {
                if open.len() > MAX_DEPTH {
                    return Err(EnvelopeError::TooDeep);
                }
                let items = value.checked_mul(u64::from(major) - 3);
                open.push(items.ok_or(EnvelopeError::Truncated)?);
            }
            _ => {}
        }
    }
    if rest.is_empty() {
        Ok(())
    } else {
        Err(EnvelopeError::TrailingBytes)
    }
}

/// A decoded map whose fields must all be consumed.
///
/// `pub` only because the sealed codec trait names it. Not exported.
pub struct Fields(BTreeMap<String, CBOR>);

impl Fields {
    pub(crate) fn new(value: CBOR, what: &'static str) -> Result<Self, EnvelopeError> {
        let CBORCase::Map(map) = value.into_case() else {
            return Err(EnvelopeError::WrongType(what));
        };
        map.iter()
            .map(|(key, value)| match key.as_case() {
                CBORCase::Text(key) => Ok((key.clone(), value.clone())),
                _ => Err(EnvelopeError::UnknownField),
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }

    /// Fail if any field was not taken.
    pub(crate) fn finish(self) -> Result<(), EnvelopeError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(EnvelopeError::UnknownField)
        }
    }

    pub(crate) fn take_opt(&mut self, key: &'static str) -> Option<CBOR> {
        self.0.remove(key)
    }

    pub(crate) fn take(&mut self, key: &'static str) -> Result<CBOR, EnvelopeError> {
        self.take_opt(key).ok_or(EnvelopeError::MissingField(key))
    }

    pub(crate) fn uint(&mut self, key: &'static str) -> Result<u64, EnvelopeError> {
        match self.take(key)?.into_case() {
            CBORCase::Unsigned(value) => Ok(value),
            _ => Err(EnvelopeError::WrongType(key)),
        }
    }

    pub(crate) fn text(&mut self, key: &'static str) -> Result<String, EnvelopeError> {
        as_text(self.take(key)?, key)
    }

    pub(crate) fn bytes(&mut self, key: &'static str) -> Result<Vec<u8>, EnvelopeError> {
        as_bytes(self.take(key)?, key)
    }

    pub(crate) fn bytes32(&mut self, key: &'static str) -> Result<[u8; 32], EnvelopeError> {
        as_bytes32(self.take(key)?, key)
    }

    pub(crate) fn array(&mut self, key: &'static str) -> Result<Vec<CBOR>, EnvelopeError> {
        match self.take(key)?.into_case() {
            CBORCase::Array(items) => Ok(items),
            _ => Err(EnvelopeError::WrongType(key)),
        }
    }
}

pub(crate) fn as_text(value: CBOR, key: &'static str) -> Result<String, EnvelopeError> {
    match value.into_case() {
        CBORCase::Text(text) => Ok(text),
        _ => Err(EnvelopeError::WrongType(key)),
    }
}

pub(crate) fn as_bytes(value: CBOR, key: &'static str) -> Result<Vec<u8>, EnvelopeError> {
    match value.into_case() {
        CBORCase::ByteString(data) => Ok(data.to_vec()),
        _ => Err(EnvelopeError::WrongType(key)),
    }
}

pub(crate) fn as_bytes32(value: CBOR, key: &'static str) -> Result<[u8; 32], EnvelopeError> {
    as_bytes(value, key)?
        .try_into()
        .map_err(|_| EnvelopeError::WrongType(key))
}
