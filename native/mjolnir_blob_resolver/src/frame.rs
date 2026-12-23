//! Strict framing for one resolve response.
//!
//! The body is a canonical dCBOR array of three byte strings: the authority,
//! head and release envelopes, in that order. Nothing else is accepted.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use mjolnir_blob_publication::MAX_ENVELOPE_BYTES;

use crate::Error;

/// Largest `resolve` body: a three-element array and three definite byte
/// strings, each at most one envelope, using the shortest CBOR length headers
/// that can express that size.
pub const MAX_RESOLVE_BODY: usize = 1 + 3 * (5 + MAX_ENVELOPE_BYTES);

/// A release route returns one envelope and nothing else.
pub const MAX_RELEASE_BODY: usize = MAX_ENVELOPE_BYTES;

pub(crate) fn decode_resolve(data: &[u8]) -> Result<[Vec<u8>; 3], Error> {
    if data.len() > MAX_RESOLVE_BODY {
        return Err(Error::OverLimit);
    }
    let mut rest = data;
    let tag = take(&mut rest).ok_or(Error::Framing)?;
    if tag != 0x83 {
        return Err(Error::Framing);
    }
    let first = byte_string(&mut rest)?;
    let second = byte_string(&mut rest)?;
    let third = byte_string(&mut rest)?;
    if !rest.is_empty() {
        return Err(Error::Framing);
    }
    Ok([first, second, third])
}

fn byte_string(rest: &mut &[u8]) -> Result<Vec<u8>, Error> {
    let head = take(rest).ok_or(Error::Framing)?;
    let major = head >> 5;
    let info = head & 31;
    if major != 2 {
        return Err(Error::Framing);
    }
    let (width, shortest) = match info {
        0..=23 => (0usize, 0u64),
        24 => (1, 24),
        25 => (2, 0x100),
        26 => (4, 0x1_0000),
        27 => (8, 0x1_0000_0000),
        _ => return Err(Error::Framing),
    };
    let argument = rest.get(..width).ok_or(Error::Framing)?;
    let value = argument
        .iter()
        .fold(0u64, |n, byte| (n << 8) | u64::from(*byte));
    if width > 0 && value < shortest {
        return Err(Error::Framing);
    }
    *rest = rest.get(width..).ok_or(Error::Framing)?;
    let length = usize::try_from(if width == 0 { u64::from(info) } else { value })
        .map_err(|_| Error::OverLimit)?;
    if length > MAX_ENVELOPE_BYTES {
        return Err(Error::OverLimit);
    }
    let bytes = rest.get(..length).ok_or(Error::Framing)?.to_vec();
    *rest = &rest[length..];
    Ok(bytes)
}

fn take(rest: &mut &[u8]) -> Option<u8> {
    let (first, tail) = rest.split_first()?;
    *rest = tail;
    Some(*first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_shape_and_size_before_an_envelope_would_matter() {
        assert!(matches!(decode_resolve(&[]), Err(Error::Framing)));
        assert!(matches!(decode_resolve(&[0x82]), Err(Error::Framing)));
        assert!(matches!(
            decode_resolve(&[0x83, 0x61, b'a', 0x40, 0x40]),
            Err(Error::Framing)
        ));
        let mut trailing = vec![0x83, 0x40, 0x40, 0x40, 0xff];
        assert!(matches!(decode_resolve(&trailing), Err(Error::Framing)));
        trailing = vec![0x83, 0x58, 0x01, 0x00, 0x40, 0x40];
        assert!(matches!(decode_resolve(&trailing), Err(Error::Framing)));
        let huge = vec![0x83, 0x5a, 0x00, 0x01, 0x01, 0x01];
        assert!(matches!(decode_resolve(&huge), Err(Error::OverLimit)));
    }
}
