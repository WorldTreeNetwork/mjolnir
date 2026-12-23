// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

//! Canonical CBOR on top of `dcbor`, with a nesting bound.
//!
//! Both `dcbor` and `identikey-auth` recurse once per nesting level. A header
//! full of nested arrays could exhaust the stack, so [`bounded`] runs first.

use dcbor::{CBORCase, CBOR};

/// The deepest input is manifest > members > member > intervals > pair.
const MAX_DEPTH: usize = 6;

pub(crate) fn bytes(data: &[u8]) -> CBOR {
    CBOR::to_byte_string(data)
}

pub(crate) fn array(items: Vec<CBOR>) -> CBOR {
    CBORCase::Array(items).into()
}

/// True when `data` is one definite-length item within the depth bound.
/// Canonical form is left to the decoder.
pub(crate) fn bounded(data: &[u8]) -> bool {
    scan(data).is_some()
}

fn scan(data: &[u8]) -> Option<()> {
    let mut rest = data;
    // Items still expected in each open container, starting with the top item.
    let mut open = vec![1u64];
    while let Some(left) = open.last_mut() {
        if *left == 0 {
            open.pop();
            continue;
        }
        *left -= 1;
        let (&head, tail) = rest.split_first()?;
        let (major, info) = (head >> 5, head & 31);
        let width = match info {
            0..=23 => 0,
            24..=27 => 1usize << (info - 24),
            _ => return None,
        };
        let (argument, tail) = tail.split_at_checked(width)?;
        let value = if width == 0 {
            u64::from(info)
        } else {
            argument.iter().fold(0, |n, b| n << 8 | u64::from(*b))
        };
        rest = tail;
        match major {
            0 => {}
            2 | 3 => rest = rest.get(usize::try_from(value).ok()?..)?,
            4 | 5 => {
                if open.len() > MAX_DEPTH {
                    return None;
                }
                open.push(value.checked_mul(u64::from(major) - 3)?);
            }
            // Negative numbers, tags, floats and simple values.
            _ => return None,
        }
    }
    rest.is_empty().then_some(())
}

pub(crate) fn decode(data: &[u8]) -> Option<CBOR> {
    scan(data)?;
    CBOR::try_from_data(data).ok()
}

pub(crate) fn as_array(value: CBOR) -> Option<Vec<CBOR>> {
    match value.into_case() {
        CBORCase::Array(items) => Some(items),
        _ => None,
    }
}

pub(crate) fn as_bytes(value: CBOR) -> Option<Vec<u8>> {
    match value.into_case() {
        CBORCase::ByteString(data) => Some(data.to_vec()),
        _ => None,
    }
}

pub(crate) fn as_uint(value: CBOR) -> Option<u64> {
    match value.into_case() {
        CBORCase::Unsigned(value) => Some(value),
        _ => None,
    }
}

pub(crate) fn as_text(value: CBOR) -> Option<String> {
    match value.into_case() {
        CBORCase::Text(value) => Some(value),
        _ => None,
    }
}

/// `dcbor` normalizes text while encoding. A name that would change could make
/// two peers sign different bytes, so configuration refuses it.
pub(crate) fn text_is_stable(value: &str) -> bool {
    decode(&CBOR::from(value).to_cbor_data())
        .and_then(as_text)
        .is_some_and(|decoded| decoded == value)
}
