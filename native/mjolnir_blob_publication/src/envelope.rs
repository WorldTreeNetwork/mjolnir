//! Signing payload, envelope and record IDs.
//!
//! ```text
//! record_bytes = dCBOR map, with "v": 1 and "kind"
//! payload      = dCBOR(["mjolnir-blob-publication/v1", kind, record_bytes])
//! signature    = Ed25519(payload)
//! record_id    = BLAKE3(payload)
//! envelope     = dCBOR({"pub": {"alg","key"}, "rec": record_bytes, "sig": {"alg","sig"}})
//! ```
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

use std::fmt;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use identikey_auth::{verify_classical, ClassicalAlg, ClassicalSignature, Signer};

use crate::cbor::{array, bytes, decode, map, Fields};
use crate::error::{EnvelopeError, SignError};
use crate::record::{
    encode, from_fields, header, Authority, Head, Kind, Record, Release, UploadIntent, Withdrawal,
};
use crate::value::{PublicKey, RecordId};

/// Domain separation: a signature over anything else is never a record.
pub const CONTEXT: &str = "mjolnir-blob-publication/v1";
/// Limit on `record_bytes`.
pub const MAX_RECORD_BYTES: usize = 64 * 1024;
/// Limit on a whole envelope: a maximal record plus key, signature and framing.
pub const MAX_ENVELOPE_BYTES: usize = MAX_RECORD_BYTES + 256;

const TEXT_PREFIX: &str = "b64:";

/// A canonical, valid record whose signature matches the key in its envelope.
///
/// **That key is not yet trusted.** Pass the value to a
/// [`Verifier`](crate::Verifier) or [`CurrentAuthority`](crate::CurrentAuthority).
/// The only ways to make one are [`sign`](Self::sign) and [`open`](Self::open).
#[derive(Clone, PartialEq, Eq)]
pub struct Signed<R> {
    record: R,
    id: RecordId,
    signer: PublicKey,
    envelope: Vec<u8>,
}

/// Omits the envelope, which would expose an upload nonce in logs.
impl<R: fmt::Debug> fmt::Debug for Signed<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Signed")
            .field("record", &self.record)
            .field("id", &self.id)
            .field("signer", &self.signer)
            .finish_non_exhaustive()
    }
}

impl<R: Record> Signed<R> {
    /// Validate and sign `record`.
    ///
    /// The finished envelope goes through [`open`](Self::open) before it is
    /// returned, so a faulty signer or a non-owner signing an authority fails
    /// here. Whether a delegate holds the right is checked by the verifier.
    pub fn sign(record: &R, signer: &dyn Signer) -> Result<Self, SignError> {
        record.validate()?;
        let key = signer.classical_public_key();
        if key.alg != ClassicalAlg::Ed25519 {
            return Err(SignError::UnsupportedAlgorithm);
        }
        let record_bytes = encode(record);
        if record_bytes.len() > MAX_RECORD_BYTES {
            return Err(SignError::Rejected(EnvelopeError::TooLarge));
        }
        let signature = signer
            .sign_classical(&payload(R::KIND, &record_bytes))
            .map_err(SignError::Signer)?;
        let envelope = map([
            (
                "pub",
                map([("alg", key.alg.tag().into()), ("key", bytes(&key.bytes))]),
            ),
            ("rec", bytes(&record_bytes)),
            (
                "sig",
                map([
                    ("alg", signature.alg.tag().into()),
                    ("sig", bytes(&signature.bytes)),
                ]),
            ),
        ])
        .to_cbor_data();
        Self::open(&envelope).map_err(SignError::Rejected)
    }

    /// Strictly decode an envelope of this kind and check its signature over the
    /// received record bytes.
    pub fn open(envelope: &[u8]) -> Result<Self, EnvelopeError> {
        Parts::decode(envelope)?.open(envelope)
    }

    /// [`open`](Self::open) for the `b64:` header form.
    pub fn from_text(text: &str) -> Result<Self, EnvelopeError> {
        Self::open(&text_to_bytes(text)?)
    }
}

impl<R> Signed<R> {
    pub fn record(&self) -> &R {
        &self.record
    }

    /// BLAKE3 of the signed payload. It covers neither the signer nor the
    /// signature: one record signed by two keys has one ID. Compare
    /// [`envelope`](Self::envelope) to detect a replacement.
    pub fn id(&self) -> RecordId {
        self.id
    }

    /// The key that signed. Not evidence of any right.
    pub fn signer(&self) -> PublicKey {
        self.signer
    }

    /// The exact envelope bytes. Store and serve these.
    pub fn envelope(&self) -> &[u8] {
        &self.envelope
    }

    /// `b64:` form for an HTTP header.
    pub fn to_text(&self) -> String {
        format!("{TEXT_PREFIX}{}", STANDARD.encode(&self.envelope))
    }
}

/// An opened record of any kind, for an endpoint that accepts several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnySigned {
    Authority(Signed<Authority>),
    Release(Signed<Release>),
    Head(Signed<Head>),
    Withdrawal(Signed<Withdrawal>),
    Upload(Signed<UploadIntent>),
}

impl AnySigned {
    pub fn open(envelope: &[u8]) -> Result<Self, EnvelopeError> {
        let parts = Parts::decode(envelope)?;
        Ok(match parts.kind {
            Kind::Authority => Self::Authority(parts.open(envelope)?),
            Kind::Release => Self::Release(parts.open(envelope)?),
            Kind::Head => Self::Head(parts.open(envelope)?),
            Kind::Withdrawal => Self::Withdrawal(parts.open(envelope)?),
            Kind::Upload => Self::Upload(parts.open(envelope)?),
        })
    }

    pub fn kind(&self) -> Kind {
        match self {
            Self::Authority(_) => Kind::Authority,
            Self::Release(_) => Kind::Release,
            Self::Head(_) => Kind::Head,
            Self::Withdrawal(_) => Kind::Withdrawal,
            Self::Upload(_) => Kind::Upload,
        }
    }
}

struct Parts {
    signer: PublicKey,
    signature: ClassicalSignature,
    record_bytes: Vec<u8>,
    kind: Kind,
    fields: Fields,
}

impl Parts {
    fn decode(envelope: &[u8]) -> Result<Self, EnvelopeError> {
        if envelope.len() > MAX_ENVELOPE_BYTES {
            return Err(EnvelopeError::TooLarge);
        }
        let mut outer = Fields::new(decode(envelope)?, "envelope")?;
        let mut key = Fields::new(outer.take("pub")?, "pub")?;
        let mut sig = Fields::new(outer.take("sig")?, "sig")?;
        let record_bytes = outer.bytes("rec")?;
        outer.finish()?;

        for fields in [&mut key, &mut sig] {
            if fields.text("alg")? != ClassicalAlg::Ed25519.tag() {
                return Err(EnvelopeError::UnsupportedAlgorithm);
            }
        }
        let signer = PublicKey::from_bytes(key.bytes32("key")?);
        let signature = ClassicalSignature {
            alg: ClassicalAlg::Ed25519,
            bytes: sig.bytes("sig")?,
        };
        key.finish()?;
        sig.finish()?;

        if record_bytes.len() > MAX_RECORD_BYTES {
            return Err(EnvelopeError::TooLarge);
        }
        let (kind, fields) = header(decode(&record_bytes)?)?;
        Ok(Self {
            signer,
            signature,
            record_bytes,
            kind,
            fields,
        })
    }

    fn open<R: Record>(self, envelope: &[u8]) -> Result<Signed<R>, EnvelopeError> {
        if self.kind != R::KIND {
            return Err(EnvelopeError::KindMismatch(R::KIND));
        }
        let payload = payload(R::KIND, &self.record_bytes);
        verify_classical(&self.signer.to_identikey(), &payload, &self.signature)
            .map_err(|_| EnvelopeError::BadSignature)?;
        let record: R = from_fields(self.fields)?;
        record.check_signer(&self.signer)?;
        Ok(Signed {
            record,
            id: RecordId::from_bytes(*blake3::hash(&payload).as_bytes()),
            signer: self.signer,
            envelope: envelope.to_vec(),
        })
    }
}

fn payload(kind: Kind, record_bytes: &[u8]) -> Vec<u8> {
    array(vec![CONTEXT.into(), kind.tag().into(), bytes(record_bytes)]).to_cbor_data()
}

fn text_to_bytes(text: &str) -> Result<Vec<u8>, EnvelopeError> {
    let body = text
        .strip_prefix(TEXT_PREFIX)
        .ok_or(EnvelopeError::TextForm)?;
    if body.len() > MAX_ENVELOPE_BYTES.div_ceil(3) * 4 {
        return Err(EnvelopeError::TooLarge);
    }
    STANDARD.decode(body).map_err(|_| EnvelopeError::TextForm)
}
