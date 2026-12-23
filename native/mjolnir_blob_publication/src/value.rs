//! Validated field values.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::fmt;
use std::str::FromStr;

use identikey_auth::{ClassicalAlg, ClassicalPublicKey};

use crate::error::InvalidValue;

macro_rules! bytes32 {
    ($(#[$doc:meta])* $name:ident, $field:literal) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name([u8; 32]);

        impl $name {
            pub const fn from_bytes(bytes: [u8; 32]) -> Self {
                Self(bytes)
            }

            pub const fn as_bytes(&self) -> &[u8; 32] {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&bs58::encode(self.0).into_string())
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($name), "({})"), self)
            }
        }

        impl FromStr for $name {
            type Err = InvalidValue;

            /// Base58, Bitcoin alphabet, exactly 32 bytes.
            fn from_str(text: &str) -> Result<Self, InvalidValue> {
                let bad = InvalidValue::new($field, "must be base58 of 32 bytes");
                // 32 bytes never need more than 44 digits. Base58 is quadratic.
                if text.len() > 44 {
                    return Err(bad);
                }
                let bytes = bs58::decode(text).into_vec().map_err(|_| bad)?;
                Ok(Self(bytes.try_into().map_err(|_| bad)?))
            }
        }
    };
}

bytes32!(
    /// Namespace: the `identikey-auth` fingerprint of the owner key.
    ///
    /// This is BLAKE3 of the canonical `{alg, key}` map. It is not BLAKE3 of the
    /// bare 32-byte key, which Sites uses.
    NamespaceId,
    "namespace"
);
bytes32!(
    /// BLAKE3 of a record's signed payload. Excludes the signature.
    RecordId,
    "record ID"
);
bytes32!(
    /// BLAKE3 root of an object's stored bytes.
    BlobRoot,
    "root"
);
bytes32!(
    /// Raw Ed25519 public key. v1 has no other algorithm.
    PublicKey,
    "public key"
);

impl PublicKey {
    /// The namespace this key owns.
    pub fn namespace(&self) -> NamespaceId {
        NamespaceId(*self.to_identikey().fingerprint().as_bytes())
    }

    pub fn to_identikey(self) -> ClassicalPublicKey {
        ClassicalPublicKey {
            alg: ClassicalAlg::Ed25519,
            bytes: self.0.to_vec(),
        }
    }

    /// `None` unless `key` is a 32-byte Ed25519 key.
    pub fn from_identikey(key: &ClassicalPublicKey) -> Option<Self> {
        match key.alg {
            ClassicalAlg::Ed25519 => key.bytes.as_slice().try_into().ok().map(Self),
            ClassicalAlg::P256 => None,
        }
    }
}

macro_rules! hex32 {
    ($(#[$doc:meta])* $name:ident, $show:expr) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name([u8; 32]);

        impl $name {
            pub const fn from_bytes(bytes: [u8; 32]) -> Self {
                Self(bytes)
            }

            pub const fn as_bytes(&self) -> &[u8; 32] {
                &self.0
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let show: fn(&[u8]) -> String = $show;
                write!(f, concat!(stringify!($name), "({})"), show(&self.0))
            }
        }
    };
}

hex32!(
    /// SHA-256 of an object's stored bytes.
    Sha256Digest,
    to_hex
);
hex32!(
    /// Single-use value issued by the ingest service. `Debug` hides it, because
    /// logs must omit nonces.
    Nonce,
    |_| "redacted".to_owned()
);

impl fmt::Display for Sha256Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&to_hex(&self.0))
    }
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Git object ID of the source: 20 bytes (SHA-1) or 32 bytes (SHA-256).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SourceCommit(Vec<u8>);

impl SourceCommit {
    const RULE: InvalidValue =
        InvalidValue::new("commit", "must be a full 20 or 32 byte object ID");

    pub fn from_bytes(bytes: impl Into<Vec<u8>>) -> Result<Self, InvalidValue> {
        let bytes = bytes.into();
        match bytes.len() {
            20 | 32 => Ok(Self(bytes)),
            _ => Err(Self::RULE),
        }
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl FromStr for SourceCommit {
    type Err = InvalidValue;

    /// Lowercase hex, as `git rev-parse HEAD` prints it.
    fn from_str(text: &str) -> Result<Self, InvalidValue> {
        if !matches!(text.len(), 40 | 64) {
            return Err(Self::RULE);
        }
        let digit = |b: u8| match b {
            b'0'..=b'9' => Ok(b - b'0'),
            b'a'..=b'f' => Ok(b - b'a' + 10),
            _ => Err(Self::RULE),
        };
        text.as_bytes()
            .chunks_exact(2)
            .map(|pair| Ok(digit(pair[0])? << 4 | digit(pair[1])?))
            .collect::<Result<Vec<u8>, _>>()
            .map(Self)
    }
}

impl fmt::Display for SourceCommit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&to_hex(&self.0))
    }
}

impl fmt::Debug for SourceCommit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SourceCommit({self})")
    }
}

macro_rules! text {
    ($(#[$doc:meta])* $name:ident, $field:literal, $rule:literal, $check:expr) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            pub fn new(text: impl Into<String>) -> Result<Self, InvalidValue> {
                let text = text.into();
                let check: fn(&[u8]) -> bool = $check;
                if check(text.as_bytes()) {
                    Ok(Self(text))
                } else {
                    Err(InvalidValue::new($field, $rule))
                }
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl FromStr for $name {
            type Err = InvalidValue;

            fn from_str(text: &str) -> Result<Self, InvalidValue> {
                Self::new(text)
            }
        }
    };
}

fn shaped(text: &[u8], max: usize, first: fn(u8) -> bool, rest: fn(u8) -> bool) -> bool {
    match text.split_first() {
        Some((head, tail)) => text.len() <= max && first(*head) && tail.iter().all(|b| rest(*b)),
        None => false,
    }
}

fn lower(b: u8) -> bool {
    b.is_ascii_lowercase() || b.is_ascii_digit()
}

fn slug(text: &[u8]) -> bool {
    shaped(text, 64, lower, |b| lower(b) || b == b'-')
}

fn media_half(text: &[u8]) -> bool {
    shaped(text, 127, lower, |b| lower(b) || b"!#$&-^_.+".contains(&b))
}

text!(
    /// Publication name. Delegates list exact names; there are no patterns.
    PublicationName,
    "name",
    "must match [a-z0-9][a-z0-9-]{0,63}",
    slug
);
text!(
    /// What an artifact is for, such as `image` or `checksum`.
    Role,
    "role",
    "must match [a-z0-9][a-z0-9-]{0,63}",
    slug
);
text!(
    /// Attachment filename. Cannot contain a separator, quote or leading dot.
    FileName,
    "filename",
    "must match [A-Za-z0-9_-][A-Za-z0-9._-]{0,119}",
    |t| shaped(
        t,
        120,
        |b| b.is_ascii_alphanumeric() || b"_-".contains(&b),
        |b| b.is_ascii_alphanumeric() || b"._-".contains(&b),
    )
);
text!(
    /// Lowercase `type/subtype` without parameters.
    MediaType,
    "media",
    "must be a lowercase type/subtype without parameters",
    |t| {
        let mut halves = t.split(|b| *b == b'/');
        matches!((halves.next(), halves.next(), halves.next()),
            (Some(a), Some(b), None) if media_half(a) && media_half(b))
    }
);
text!(
    /// Human-readable release version.
    ReleaseVersion,
    "version",
    "must match [A-Za-z0-9][A-Za-z0-9._+-]{0,63}",
    |t| shaped(
        t,
        64,
        |b| b.is_ascii_alphanumeric(),
        |b| b.is_ascii_alphanumeric() || b"._+-".contains(&b),
    )
);
text!(
    /// Identity of one ingest service.
    Audience,
    "aud",
    "must be 1 to 255 printable ASCII characters without spaces",
    |t| shaped(t, 255, |b| b.is_ascii_graphic(), |b| b.is_ascii_graphic())
);
text!(
    /// Public explanation of a withdrawal.
    Reason,
    "reason",
    "must be 1 to 256 printable ASCII characters and not start with a space",
    |t| shaped(t, 256, |b| b.is_ascii_graphic(), |b| {
        b.is_ascii_graphic() || b == b' '
    })
);
text!(
    /// Name of an encryption format.
    EncryptionScheme,
    "encryption scheme",
    "must match [a-z0-9][a-z0-9./-]{0,63}",
    |t| shaped(t, 64, lower, |b| lower(b) || b"./-".contains(&b))
);
