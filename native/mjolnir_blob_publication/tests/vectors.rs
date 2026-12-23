//! The Rust codec against vectors written by `interop/vectors.py`.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0

mod common;

use common::*;
use mjolnir_blob_publication::*;
use serde_json::Value;

fn vectors() -> Value {
    serde_json::from_str(include_str!("vectors/v1.json")).unwrap()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap()
}

fn unhex(value: &Value, key: &str) -> Vec<u8> {
    hex::decode(text(value, key)).unwrap()
}

fn compare<R: Record>(vector: &Value, record: R) {
    let label = text(vector, "name");
    let signer = SoftwareSigner::from_ed25519_seed(unhex(vector, "seed").try_into().unwrap());
    let envelope = unhex(vector, "envelope");

    let signed = sign(&record, &signer);
    assert_eq!(signed.envelope(), envelope, "{label}: envelope");
    assert_eq!(
        hex::encode(signed.id().as_bytes()),
        text(vector, "id"),
        "{label}: ID"
    );
    let payload = unhex(vector, "payload");
    assert_eq!(
        blake3::hash(&payload).as_bytes(),
        signed.id().as_bytes(),
        "{label}: payload"
    );
    assert_eq!(R::KIND.tag(), text(vector, "kind"), "{label}: kind");

    let opened = Signed::<R>::open(&envelope).unwrap();
    assert_eq!(opened.record(), &record, "{label}: decoded fields");
    assert_eq!(opened, signed, "{label}");
    assert_eq!(Signed::from_text(&signed.to_text()).unwrap(), signed);
    assert_eq!(AnySigned::open(&envelope).unwrap().kind(), R::KIND);
}

#[test]
fn both_implementations_produce_the_same_bytes() {
    let vectors = vectors();
    let valid = vectors["valid"].as_array().unwrap();
    for vector in valid {
        match text(vector, "name") {
            "authority" => compare(vector, authority()),
            "authority-2-removes-delegate" => compare(vector, authority_2()),
            "release" => compare(vector, release()),
            "release-restricted" => compare(vector, restricted()),
            "head" => compare(vector, head()),
            "head-2" => compare(vector, head_2()),
            "withdrawal" => compare(vector, withdrawal()),
            "upload" => compare(vector, upload()),
            other => panic!("no typed record for vector {other}"),
        }
    }
    assert_eq!(valid.len(), 8);
}

#[test]
fn both_implementations_agree_on_namespaces() {
    for entry in vectors()["keys"].as_array().unwrap() {
        let signer = SoftwareSigner::from_ed25519_seed(unhex(entry, "seed").try_into().unwrap());
        let key = public(&signer);
        assert_eq!(hex::encode(key.as_bytes()), text(entry, "public"));
        assert_eq!(
            hex::encode(key.namespace().as_bytes()),
            text(entry, "namespace")
        );
    }
}

fn open(kind: &str, envelope: &[u8]) -> Result<(), EnvelopeError> {
    match kind {
        "authority" => Signed::<Authority>::open(envelope).map(drop),
        "release" => Signed::<Release>::open(envelope).map(drop),
        "head" => Signed::<Head>::open(envelope).map(drop),
        "withdrawal" => Signed::<Withdrawal>::open(envelope).map(drop),
        "upload" => Signed::<UploadIntent>::open(envelope).map(drop),
        other => panic!("unknown kind {other}"),
    }
}

#[test]
fn malformed_and_forged_envelopes_are_refused_for_the_stated_reason() {
    let vectors = vectors();
    let rejected = vectors["rejected"].as_array().unwrap();
    let mut failures = Vec::new();
    for vector in rejected {
        let envelope = unhex(vector, "envelope");
        let result = open(text(vector, "open_as"), &envelope);
        let variant = match &result {
            Ok(()) => "accepted".to_owned(),
            Err(error) => {
                let debug = format!("{error:?}");
                debug.split('(').next().unwrap().to_owned()
            }
        };
        if variant != text(vector, "error") {
            failures.push(format!("{}: {result:?}", text(vector, "name")));
        }
        // Dispatch by kind must not be a way around a check.
        if variant != "KindMismatch" {
            assert!(
                AnySigned::open(&envelope).is_err(),
                "{}",
                text(vector, "name")
            );
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    assert!(rejected.len() > 80);
}
