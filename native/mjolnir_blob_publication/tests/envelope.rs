//! Envelope and value handling that vectors cannot express.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

mod common;

use common::*;
use identikey_auth::{AuthError, ClassicalPublicKey, ClassicalSignature};
use mjolnir_blob_publication::*;

#[test]
fn every_single_bit_flip_is_refused() {
    let signed = sign(&head(), &ci());
    for index in 0..signed.envelope().len() {
        for bit in 0..8 {
            let mut envelope = signed.envelope().to_vec();
            envelope[index] ^= 1 << bit;
            assert!(
                Signed::<Head>::open(&envelope).is_err(),
                "byte {index} bit {bit}"
            );
        }
    }
}

#[test]
fn every_truncation_is_refused() {
    let signed = sign(&release(), &ci());
    for length in 0..signed.envelope().len() {
        assert!(Signed::<Release>::open(&signed.envelope()[..length]).is_err());
    }
}

#[test]
fn deep_nesting_is_refused_on_a_small_stack() {
    let check = || {
        for (byte, open) in [(0x81, "array"), (0xa1, "map")] {
            let data = vec![byte; MAX_ENVELOPE_BYTES];
            let result = AnySigned::open(&data);
            assert_eq!(result, Err(EnvelopeError::TooDeep), "{open}");
        }
    };
    std::thread::Builder::new()
        .stack_size(128 * 1024)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn oversize_input_is_refused_before_decoding() {
    let data = vec![0; MAX_ENVELOPE_BYTES + 1];
    assert_eq!(AnySigned::open(&data), Err(EnvelopeError::TooLarge));
    let text = format!("b64:{}", "A".repeat(MAX_ENVELOPE_BYTES * 2));
    assert_eq!(
        Signed::<Head>::from_text(&text),
        Err(EnvelopeError::TooLarge)
    );
}

#[test]
fn the_largest_valid_records_fit() {
    let mut authority = authority();
    authority.delegates = (0..MAX_DELEGATES as u8)
        .map(|i| Delegate {
            key: public(&key(100 + i)),
            names: (0..MAX_DELEGATE_NAMES)
                .map(|n| name(&format!("{n:064}")))
                .collect(),
            ops: [
                Operation::Upload,
                Operation::Release,
                Operation::Head,
                Operation::Withdraw,
            ]
            .into(),
            nbf: 0,
            exp: u64::MAX,
        })
        .collect();
    sign(&authority, &owner());

    let mut release = restricted();
    release.artifacts = (0..MAX_ARTIFACTS)
        .map(|i| Artifact {
            role: Role::new(format!("{i:064}")).unwrap(),
            filename: FileName::new(format!("{i:0120}")).unwrap(),
            media: MediaType::new(format!("{}/{}", "a".repeat(127), "b".repeat(127))).unwrap(),
            length: u64::MAX,
            root: BlobRoot::from_bytes([i as u8; 32]),
            encryption: Some(Encryption {
                scheme: EncryptionScheme::new("x".repeat(64)).unwrap(),
                params: Some(vec![0xff; MAX_ENCRYPTION_PARAMS]),
            }),
            ..image()
        })
        .collect();
    sign(&release, &owner());
}

#[test]
fn header_text_has_one_spelling() {
    let signed = sign(&upload(), &ci());
    let text = signed.to_text();
    let body = text.strip_prefix("b64:").unwrap();
    for bad in [
        body.to_owned(),
        format!("B64:{body}"),
        format!("b58:{body}"),
        format!("b64: {body}"),
        format!("{text}\n"),
        format!("{text}="),
        text.trim_end_matches('=').to_owned() + "*",
    ] {
        assert_eq!(
            Signed::<UploadIntent>::from_text(&bad),
            Err(EnvelopeError::TextForm)
        );
    }
}

#[test]
fn ids_round_trip_as_base58_with_leading_zeros() {
    let id = RecordId::from_bytes([0; 32]);
    assert_eq!(id.to_string(), "1".repeat(32));
    assert_eq!(id.to_string().parse::<RecordId>().unwrap(), id);

    let mut bytes = [0xff; 32];
    bytes[0] = 0;
    let root = BlobRoot::from_bytes(bytes);
    assert_eq!(root.to_string().parse::<BlobRoot>().unwrap(), root);

    for bad in [
        "",
        "0",
        "1",
        &"1".repeat(33),
        &"z".repeat(44),
        &"1".repeat(9999),
    ] {
        assert!(bad.parse::<RecordId>().is_err());
    }
}

#[test]
fn a_namespace_is_the_identikey_fingerprint() {
    let key = owner().classical_public_key();
    assert_eq!(ns().as_bytes(), key.fingerprint().as_bytes());
    assert_ne!(ns().as_bytes(), blake3::hash(&key.bytes).as_bytes());
}

#[test]
fn commits_are_full_lowercase_hex() {
    let hex = "00ff".repeat(10);
    assert_eq!(hex.parse::<SourceCommit>().unwrap().to_string(), hex);
    for bad in [
        "",
        "unknown",
        &hex[..39],
        &hex.to_uppercase(),
        &"é".repeat(20),
    ] {
        assert!(bad.parse::<SourceCommit>().is_err(), "{bad}");
    }
}

#[test]
fn signing_refuses_invalid_records_and_wrong_keys() {
    let mut bad = head();
    bad.seq = 0;
    assert!(matches!(
        Signed::sign(&bad, &owner()),
        Err(SignError::Value(_))
    ));
    assert!(matches!(
        Signed::sign(&head(), &SoftwareSigner::from_p256_seed([1; 32]).unwrap()),
        Err(SignError::UnsupportedAlgorithm)
    ));
    assert!(matches!(
        Signed::sign(&authority(), &ci()),
        Err(SignError::Rejected(EnvelopeError::NotOwner))
    ));
}

/// Reports one key and signs with another.
struct Faulty;

impl Signer for Faulty {
    fn classical_public_key(&self) -> ClassicalPublicKey {
        owner().classical_public_key()
    }

    fn sign_classical(&self, payload: &[u8]) -> Result<ClassicalSignature, AuthError> {
        ci().sign_classical(payload)
    }
}

#[test]
fn a_faulty_signer_never_yields_an_envelope() {
    assert!(matches!(
        Signed::sign(&head(), &Faulty),
        Err(SignError::Rejected(EnvelopeError::BadSignature))
    ));
}

#[test]
fn debug_output_hides_the_nonce() {
    let signed = sign(&upload(), &ci());
    let debug = format!("{signed:?} {signed:#?}");
    assert!(debug.contains("redacted"));
    assert!(!debug.contains("a5a5") && !debug.contains("165, 165"));
}
