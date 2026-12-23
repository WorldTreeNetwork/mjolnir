//! The records of `interop/vectors.py`, built from typed values.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(dead_code)]

use std::collections::BTreeSet;

use mjolnir_blob_publication::*;

pub const NOW: u64 = 1_800_000_000;
pub const DAY: u64 = 86_400;
pub const AUDIENCE: &str = "https://ingest.example/v1";

/// Public test seeds, the same as in the vectors.
pub fn key(byte: u8) -> SoftwareSigner {
    SoftwareSigner::from_ed25519_seed([byte; 32])
}

pub fn owner() -> SoftwareSigner {
    key(1)
}

pub fn ci() -> SoftwareSigner {
    key(2)
}

pub fn stranger() -> SoftwareSigner {
    key(3)
}

pub fn public(signer: &SoftwareSigner) -> PublicKey {
    PublicKey::from_identikey(&signer.classical_public_key()).unwrap()
}

pub fn ns() -> NamespaceId {
    public(&owner()).namespace()
}

pub fn name(text: &str) -> PublicationName {
    PublicationName::new(text).unwrap()
}

pub fn image_name() -> PublicationName {
    name("edgebox-image")
}

pub fn sign<R: Record>(record: &R, signer: &SoftwareSigner) -> Signed<R> {
    Signed::sign(record, signer).unwrap()
}

pub fn delegate() -> Delegate {
    Delegate {
        key: public(&ci()),
        names: BTreeSet::from([image_name(), name("edgebox-tools")]),
        ops: BTreeSet::from([Operation::Upload, Operation::Release, Operation::Head]),
        nbf: NOW - DAY,
        exp: NOW + 200 * DAY,
    }
}

pub fn authority() -> Authority {
    Authority::first(
        &public(&owner()),
        NOW - DAY,
        NOW + 300 * DAY,
        vec![delegate()],
    )
}

/// The owner removes every delegate.
pub fn authority_2() -> Authority {
    let first = sign(&authority(), &owner());
    Authority::following(&first, NOW, NOW + 300 * DAY, vec![]).unwrap()
}

/// SHA-256 values are fixed text, so the crate needs no SHA-256 dependency.
fn artifact(role: &str, data: &[u8], sha256: &str, media: &str, filename: &str) -> Artifact {
    let mut digest = [0; 32];
    hex::decode_to_slice(sha256, &mut digest).unwrap();
    Artifact {
        role: Role::new(role).unwrap(),
        root: BlobRoot::from_bytes(*blake3::hash(data).as_bytes()),
        length: data.len() as u64,
        sha256: Sha256Digest::from_bytes(digest),
        media: MediaType::new(media).unwrap(),
        filename: FileName::new(filename).unwrap(),
        encryption: None,
    }
}

pub fn image() -> Artifact {
    artifact(
        "image",
        b"image bytes",
        "de7030234493a8bea844dbe1d8676e68a2c1a4b014c721f0425a22b6df66faec",
        "application/octet-stream",
        "edgebox.img.xz",
    )
}

pub fn release() -> Release {
    Release {
        ns: ns(),
        name: image_name(),
        version: ReleaseVersion::new("2027.01.15+pi5").unwrap(),
        build: 41,
        created: NOW - 600,
        commit: Some("000102030405060708090a0b0c0d0e0f10111213".parse().unwrap()),
        visibility: Visibility::Public,
        retain_until: NOW + 30 * DAY,
        artifacts: vec![
            image(),
            artifact(
                "checksum",
                b"checksum\n",
                "6015a3a7eab257d3d87424cb91827d58b7af7a089147ce9b4f8ea3c5fc1ebbd2",
                "text/plain",
                "edgebox.img.xz.sha256",
            ),
        ],
    }
}

pub fn restricted() -> Release {
    let mut archive = artifact(
        "archive",
        b"",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        "application/vnd.example+cbor",
        "notes.bin",
    );
    archive.encryption = Some(Encryption {
        scheme: EncryptionScheme::new("recrypt/v1").unwrap(),
        params: Some(vec![1, 2]),
    });
    Release {
        name: name("guild-notes"),
        build: 0,
        commit: None,
        visibility: Visibility::Restricted,
        artifacts: vec![archive],
        ..release()
    }
}

pub fn head() -> Head {
    Head::first(&sign(&release(), &ci()), NOW - 300, NOW + 60 * DAY)
}

pub fn head_2() -> Head {
    let current = sign(&head(), &ci());
    Head::following(&current, &sign(&release(), &ci()), NOW, NOW + 60 * DAY).unwrap()
}

pub fn withdrawal() -> Withdrawal {
    Withdrawal {
        ns: ns(),
        name: image_name(),
        release: sign(&release(), &ci()).id(),
        issued: NOW,
        reason: Reason::new("Image does not boot.").unwrap(),
    }
}

pub fn upload() -> UploadIntent {
    UploadIntent {
        ns: ns(),
        name: image_name(),
        aud: Audience::new(AUDIENCE).unwrap(),
        nonce: Nonce::from_bytes([0xa5; 32]),
        root: image().root,
        length: image().length,
        expires: NOW + 300,
    }
}

pub fn verifier() -> Verifier {
    Verifier::new(ns(), Policy::default())
}

/// `record` signed by the owner and accepted at `NOW`.
pub fn current(record: &Authority) -> CurrentAuthority {
    verifier().authority(sign(record, &owner()), NOW).unwrap()
}
