#[allow(dead_code)]
#[path = "hydrate_hash.rs"]
mod hydrate;
use mjolnir_blob_conformance::{derive, object_bytes, positive_vectors};
use recrypt_core::{pre::backends::MockBackend, HybridEncryptor, PreBackend};
#[tokio::main]
async fn main() {
    let enc = HybridEncryptor::new(MockBackend);
    let kp = enc.backend().generate_keypair().unwrap();
    for v in positive_vectors() {
        let bytes = object_bytes(v.len);
        let expected = derive(&bytes);
        let temp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(temp.path(), &bytes).unwrap();
        let h = hydrate::hash_path(temp.path()).unwrap();
        assert_eq!(h.b3, bs58::encode(expected.root).into_string());
        assert_eq!(h.obao, expected.index);
        let mut ct = vec![];
        let result = enc
            .encrypt_streaming(&kp.public, bytes.as_slice(), &mut ct)
            .await
            .unwrap();
        let reference = derive(&ct);
        assert_eq!(result.bao_hash, reference.root);
        assert_eq!(result.outboard, reference.index);
        let proof = mjolnir_blob_conformance::encode_proof(&ct, v.start, v.end).unwrap();
        let mut decoded = Vec::new();
        let authorized = proof.start..proof.end;
        let requested = if authorized.end - authorized.start > 2 {
            authorized.start + 1..authorized.end - 1
        } else {
            authorized.clone()
        };
        enc.decrypt_proof_window(
            &kp.secret,
            &result.wrapped_key,
            &recrypt_core::StoredRootTrust::ExternallyVerified {
                bao_hash: result.bao_hash,
                ciphertext_len: ct.len() as u64,
            },
            proof.body.as_slice(),
            recrypt_core::ProofWindow {
                authorized,
                requested: requested.clone(),
            },
            &mut decoded,
        )
        .await
        .unwrap();
        assert_eq!(
            decoded,
            &bytes[requested.start as usize..requested.end as usize]
        );
        println!("{} {} {}", v.name, ct.len(), reference.index.len());
    }
}
