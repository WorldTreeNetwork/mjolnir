//! Positive and adversarial checks for profile `bao-g16-v1`.

use mjolnir_blob_conformance::{
    adapt_iroh, decode_proof, decode_under_claimed_length, derive, effective_interval, empty_root,
    encode_proof, index_len, iroh_prefixed, object_bytes, positive_vectors, preorder_index,
    DecodeFailure, IntervalError, GROUP, INTERIOR_CLAIMED_LENGTH, INTERIOR_END, INTERIOR_START,
    INTERIOR_WRONG_LENGTH, PROFILE,
};

#[test]
fn profile_name_is_stable() {
    assert_eq!(PROFILE, "bao-g16-v1");
    assert_eq!(GROUP, 16_384);
}

#[test]
fn positive_matrix_roots_indexes_and_bodies() {
    let mut seen = std::collections::BTreeMap::<usize, [u8; 32]>::new();
    for vector in positive_vectors() {
        let bytes = object_bytes(vector.len);
        let derived = derive(&bytes);
        assert_eq!(
            derived.index.len() as u64,
            vector.index_bytes,
            "{}",
            vector.name
        );
        assert_eq!(
            index_len(vector.len as u64),
            vector.index_bytes,
            "{}",
            vector.name
        );
        if vector.len <= GROUP as usize {
            assert!(derived.index.is_empty(), "{}", vector.name);
        }
        if let Some(prev) = seen.insert(vector.len, derived.root) {
            assert_eq!(prev, derived.root, "root drifted for {}", vector.name);
        }
        let proof = encode_proof(&bytes, vector.start, vector.end).unwrap();
        assert_eq!(
            proof.body.len() as u64,
            vector.encoded_bytes,
            "{}",
            vector.name
        );
        assert_eq!(proof.root, derived.root);
        let (start, end) = effective_interval(vector.len as u64, vector.start, vector.end).unwrap();
        let released = decode_proof(
            &proof.root,
            proof.len,
            vector.start,
            vector.end,
            &proof.body,
        )
        .unwrap_or_else(|err| panic!("{} decoded: {err:?}", vector.name));
        let joined: Vec<u8> = released.into_iter().flat_map(|(_, part)| part).collect();
        assert_eq!(
            joined,
            bytes[start as usize..end as usize],
            "{}",
            vector.name
        );
    }
}

#[test]
fn empty_object_is_the_blake3_of_nothing() {
    let derived = derive(&[]);
    assert_eq!(derived.root, empty_root());
    assert!(derived.index.is_empty());
    let proof = encode_proof(&[], 0, 0).unwrap();
    assert!(proof.body.is_empty());
    assert!(decode_proof(&derived.root, 0, 0, 0, b"")
        .unwrap()
        .is_empty());
}

#[test]
fn clip_matches_the_short_body() {
    let bytes = object_bytes(1);
    let wide = encode_proof(&bytes, 0, 16_384).unwrap();
    let tight = encode_proof(&bytes, 0, 1).unwrap();
    assert_eq!(wide.body, tight.body);
    assert_eq!(
        effective_interval(100_000, 98_304, 114_688).unwrap(),
        (98_304, 100_000)
    );
}

#[test]
fn wrong_root_releases_nothing() {
    let bytes = object_bytes(16_385);
    let proof = encode_proof(&bytes, 0, 16_384).unwrap();
    let mut root = proof.root;
    root[0] ^= 0x01;
    let err = decode_proof(&root, proof.len, proof.start, proof.end, &proof.body).unwrap_err();
    assert_eq!(err, DecodeFailure::Hash);
}

#[test]
fn wrong_root_on_empty_is_the_empty_comparison() {
    let mut root = empty_root();
    root[31] ^= 0xff;
    assert_eq!(
        decode_proof(&root, 0, 0, 0, b"").unwrap_err(),
        DecodeFailure::EmptyRoot
    );
}

#[test]
fn wrong_length_on_the_final_group_fails() {
    let bytes = object_bytes(16_385);
    let proof = encode_proof(&bytes, 16_384, 16_385).unwrap();
    for claimed in [proof.len - 1, proof.len + 1] {
        let err =
            decode_under_claimed_length(&proof.root, claimed, proof.start, proof.end, &proof.body)
                .unwrap_err();
        assert_eq!(err, DecodeFailure::Hash, "claimed {claimed}");
    }
}

#[test]
fn interior_wrong_length_decodes_and_does_not_prove_length() {
    let bytes = object_bytes(INTERIOR_WRONG_LENGTH);
    let proof = encode_proof(&bytes, INTERIOR_START, INTERIOR_END).unwrap();
    let released = decode_proof(
        &proof.root,
        INTERIOR_CLAIMED_LENGTH,
        INTERIOR_START,
        INTERIOR_END,
        &proof.body,
    )
    .expect("same path decodes");
    let joined: Vec<u8> = released.into_iter().flat_map(|(_, part)| part).collect();
    assert_eq!(
        joined,
        bytes[INTERIOR_START as usize..INTERIOR_END as usize]
    );
    assert_ne!(INTERIOR_CLAIMED_LENGTH, proof.len);
}

#[test]
fn right_body_at_the_wrong_offset_mismatches() {
    let bytes = object_bytes(32_769);
    assert_ne!(&bytes[..16], &bytes[16_384..16_400]);
    let left = encode_proof(&bytes, 0, 16_384).unwrap();
    let right = encode_proof(&bytes, 16_384, 32_768).unwrap();
    assert_ne!(left.body, right.body);
    let err = decode_proof(&left.root, left.len, 16_384, 32_768, &left.body).unwrap_err();
    assert_eq!(err, DecodeFailure::Hash);
}

#[test]
fn flipped_parent_and_flipped_leaf_withhold_the_group() {
    let bytes = object_bytes(32_769);
    let proof = encode_proof(&bytes, 16_384, 32_768).unwrap();
    assert!(proof.body.len() > 16_384);
    let mut parent = proof.body.clone();
    parent[0] ^= 0x01;
    assert_eq!(
        decode_proof(&proof.root, proof.len, proof.start, proof.end, &parent).unwrap_err(),
        DecodeFailure::Hash
    );
    let mut leaf = proof.body.clone();
    let leaf_at = proof.body.len() - 16_384;
    leaf[leaf_at] ^= 0x01;
    assert_eq!(
        decode_proof(&proof.root, proof.len, proof.start, proof.end, &leaf).unwrap_err(),
        DecodeFailure::Hash
    );
}

#[test]
fn short_and_long_bodies_fail() {
    let bytes = object_bytes(16_384);
    let proof = encode_proof(&bytes, 0, 16_384).unwrap();
    let short = &proof.body[..proof.body.len() - 1];
    assert_eq!(
        decode_proof(&proof.root, proof.len, 0, 16_384, short).unwrap_err(),
        DecodeFailure::Hash
    );
    let mut long = proof.body.clone();
    long.push(0x5a);
    assert_eq!(
        decode_proof(&proof.root, proof.len, 0, 16_384, &long).unwrap_err(),
        DecodeFailure::Trailing
    );
}

#[test]
fn length_prefix_left_in_place_fails_until_stripped() {
    let bytes = object_bytes(16_385);
    let proof = encode_proof(&bytes, 16_384, 16_385).unwrap();
    let prefixed = iroh_prefixed(proof.len, &proof.body);
    assert_eq!(
        decode_proof(&proof.root, proof.len, proof.start, proof.end, &prefixed).unwrap_err(),
        DecodeFailure::Hash
    );
    let adapted = adapt_iroh(proof.len, &prefixed).unwrap();
    assert_eq!(adapted, proof.body.as_slice());
    assert!(adapt_iroh(proof.len + 1, &prefixed).is_none());
    let released = decode_proof(&proof.root, proof.len, proof.start, proof.end, adapted).unwrap();
    let joined: Vec<u8> = released.into_iter().flat_map(|(_, part)| part).collect();
    assert_eq!(joined, bytes[16_384..]);
}

#[test]
fn preorder_index_is_not_the_postorder_index() {
    let bytes = object_bytes(49_153);
    let derived = derive(&bytes);
    let pre = preorder_index(&bytes);
    assert_eq!(pre.len(), derived.index.len());
    assert_ne!(pre, derived.index);
    // Two groups have one node, so both orders are the same bytes.
    let two = object_bytes(16_385);
    assert_eq!(preorder_index(&two), derive(&two).index);
}

#[test]
fn truncated_and_padded_indexes_are_the_wrong_size() {
    let bytes = object_bytes(100_000);
    let derived = derive(&bytes);
    assert_eq!(derived.index.len(), 384);
    assert_ne!(derived.index[..383].len() as u64, index_len(100_000));
    assert_ne!((derived.index.len() + 64) as u64, index_len(100_000));
}

#[test]
fn misaligned_and_empty_requests_are_refused() {
    let len = 100_000u64;
    assert_eq!(
        effective_interval(len, 1_000, 16_384),
        Err(IntervalError::MisalignedStart)
    );
    assert_eq!(
        effective_interval(len, 0, 20_000),
        Err(IntervalError::MisalignedEnd)
    );
    assert_eq!(
        effective_interval(len, 16_384, 16_384),
        Err(IntervalError::EmptyOrInverted)
    );
    assert_eq!(
        effective_interval(32_768, 32_768, 49_152),
        Err(IntervalError::StartAtOrPastEof)
    );
    assert_eq!(
        effective_interval(0, 0, 16_384),
        Err(IntervalError::NotTheEmptyInterval)
    );
    assert!(encode_proof(&object_bytes(100_000), 1_000, 16_384).is_err());
}
