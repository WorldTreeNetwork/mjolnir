use identikey_auth::{Signer, SoftwareSigner};
use mjolnir_blob_erasure::{
    authentic_indices, compare, decision, encode, open_manifest, placements, read_range, rebalance,
    repair, synthetic, Compare, Decision, Error, Placement, B2_REMAINS_CANONICAL, GROUP,
};

fn owner() -> SoftwareSigner {
    SoftwareSigner::from_ed25519_seed([17u8; 32])
}

fn keep(shards: &[Vec<u8>], mask: usize) -> Vec<Option<Vec<u8>>> {
    shards
        .iter()
        .enumerate()
        .map(|(i, s)| ((mask & (1 << i)) != 0).then(|| s.clone()))
        .collect()
}

#[test]
fn b2_stays_canonical() {
    const {
        assert!(B2_REMAINS_CANONICAL);
    }
    assert_eq!(decision(), Decision::NoGo);
}

#[test]
fn every_loss_pattern_on_two_of_four() {
    let k = 2;
    let n = 4;
    let signer = owner();
    let trusted = signer.classical_public_key();
    let body = synthetic(GROUP as usize);
    let object = encode(
        &body,
        k,
        &placements(n),
        (GROUP as usize) / k,
        &signer,
        &trusted,
    )
    .unwrap();
    for mask in 0..(1 << n) {
        let present = keep(object.shards(), mask);
        let survivors = mask.count_ones() as usize;
        let read = read_range(&object, &present, 0, GROUP);
        if survivors >= k {
            let got = read.unwrap();
            assert_eq!(got.bytes, body, "mask {mask:#b}");
            assert_eq!(got.fetched, GROUP);
            assert_eq!(
                Compare::amplification_millis(got.fetched, got.bytes.len() as u64),
                1000
            );
        } else {
            assert_eq!(read.unwrap_err(), Error::Insufficient, "mask {mask:#b}");
        }
    }
}

#[test]
fn repair_each_single_loss() {
    let signer = owner();
    let trusted = signer.classical_public_key();
    let body = synthetic(GROUP as usize);
    let object = encode(&body, 2, &placements(4), 8192, &signer, &trusted).unwrap();
    for missing in 0..4 {
        let mut present = keep(object.shards(), 0b1111);
        present[missing] = None;
        let rebuilt = repair(&object, &present, missing).unwrap();
        assert_eq!(rebuilt, object.shard(missing).unwrap());
        present[missing] = Some(rebuilt);
        let got = read_range(&object, &present, 0, GROUP).unwrap();
        assert_eq!(got.bytes, body);
    }
}

#[test]
fn corrupt_shard_is_skipped_and_two_corruptions_fail() {
    let signer = owner();
    let trusted = signer.classical_public_key();
    let body = synthetic(2 * GROUP as usize);
    let object = encode(&body, 2, &placements(3), 8192, &signer, &trusted).unwrap();
    let mut present = keep(object.shards(), 0b111);
    let mut bad = present[0].clone().unwrap();
    bad[10] ^= 0xff;
    present[0] = Some(bad);
    let ok = authentic_indices(&object, &present).unwrap();
    assert_eq!(ok, vec![1, 2]);
    let got = read_range(&object, &present, GROUP, 2 * GROUP).unwrap();
    assert_eq!(got.bytes, body[GROUP as usize..]);
    assert_eq!(got.stripes, 1);
    assert_eq!(got.fetched, GROUP);
    let mut worse = present.clone();
    let mut bad2 = worse[1].clone().unwrap();
    bad2[3] ^= 0x5a;
    worse[1] = Some(bad2);
    assert_eq!(
        read_range(&object, &worse, 0, GROUP).unwrap_err(),
        Error::Insufficient
    );
}

#[test]
fn padding_round_trip_and_range_proof() {
    let signer = owner();
    let trusted = signer.classical_public_key();
    let body = synthetic(100);
    let object = encode(&body, 2, &placements(3), 64, &signer, &trusted).unwrap();
    let m = object.manifest();
    assert_eq!(m.original_len, 100);
    assert!(m.padded_len > 100);
    assert_eq!(m.padded_len % (m.k * m.piece_len) as u64, 0);
    let present = keep(object.shards(), 0b111);
    let got = read_range(&object, &present, 0, 100).unwrap();
    assert_eq!(got.bytes, body);
    assert!(got.fetched > got.bytes.len() as u64);
}

#[test]
fn wrong_signer_and_bad_placement() {
    let owner = owner();
    let trusted = owner.classical_public_key();
    let other = SoftwareSigner::from_ed25519_seed([9u8; 32]);
    let body = synthetic(64);
    let err = encode(&body, 2, &placements(3), 32, &other, &trusted).unwrap_err();
    assert_eq!(err, Error::UntrustedSigner);
    let mut collided = placements(3);
    collided[2].domain = collided[0].domain.clone();
    let err = encode(&body, 2, &collided, 32, &owner, &trusted).unwrap_err();
    assert_eq!(err, Error::Placement);
    let object = encode(&body, 2, &placements(3), 32, &owner, &trusted).unwrap();
    assert!(open_manifest(object.envelope(), &trusted).is_ok());
    let err = open_manifest(object.envelope(), &other.classical_public_key()).unwrap_err();
    assert_eq!(err, Error::UntrustedSigner);
    let mut flipped = object.envelope().to_vec();
    let last = flipped.len() - 1;
    flipped[last] ^= 0x01;
    assert!(open_manifest(&flipped, &trusted).is_err());
}

#[test]
fn delete_and_rebalance_across_a_new_domain() {
    let signer = owner();
    let trusted = signer.classical_public_key();
    let body = synthetic(GROUP as usize);
    let object = encode(&body, 2, &placements(3), 8192, &signer, &trusted).unwrap();
    let present = keep(object.shards(), 0b110);
    assert_eq!(read_range(&object, &present, 0, GROUP).unwrap().bytes, body);
    assert_eq!(
        read_range(&object, &keep(object.shards(), 0b100), 0, GROUP).unwrap_err(),
        Error::Insufficient
    );
    let moved = rebalance(
        &object,
        "node-0",
        Placement {
            node: "node-9".into(),
            domain: "domain-9".into(),
        },
        &signer,
        &trusted,
    )
    .unwrap();
    assert_eq!(moved.manifest().version, 2);
    assert_eq!(moved.manifest().shards[0].node, "node-9");
    assert_eq!(moved.manifest().shards[0].domain, "domain-9");
    assert_ne!(moved.envelope(), object.envelope());
    assert_eq!(
        moved.manifest().original_root,
        object.manifest().original_root
    );
    let got = read_range(&moved, &keep(moved.shards(), 0b111), 0, GROUP).unwrap();
    assert_eq!(got.bytes, body);
    let clash = rebalance(
        &moved,
        "node-9",
        Placement {
            node: "node-1".into(),
            domain: "domain-fresh".into(),
        },
        &signer,
        &trusted,
    );
    assert_eq!(clash.unwrap_err(), Error::RebalanceCollision);
    let clash = rebalance(
        &moved,
        "node-9",
        Placement {
            node: "node-8".into(),
            domain: "domain-1".into(),
        },
        &signer,
        &trusted,
    );
    assert_eq!(clash.unwrap_err(), Error::RebalanceCollision);
}

#[test]
fn evidence_replication_versus_erasure() {
    let signer = owner();
    let trusted = signer.classical_public_key();
    let len = (3 * GROUP + 100) as usize;
    let body = synthetic(len);
    let k = 2;
    let n = 4;
    let piece = (GROUP as usize) / k;
    let object = encode(&body, k, &placements(n), piece, &signer, &trusted).unwrap();
    let present = keep(object.shards(), 0b1111);
    let one = read_range(&object, &present, GROUP, 2 * GROUP).unwrap();
    assert_eq!(one.bytes, body[GROUP as usize..2 * GROUP as usize]);
    let tail_end = body.len() as u64;
    let tail = read_range(&object, &present, 3 * GROUP, tail_end).unwrap();
    assert_eq!(tail.bytes, body[3 * GROUP as usize..]);
    let full = read_range(&object, &present, 0, tail_end).unwrap();
    assert_eq!(full.bytes, body);
    let cmp = compare(&object, n);
    let rep_range_amp =
        Compare::amplification_millis(one.bytes.len() as u64, one.bytes.len() as u64);
    let era_range_amp = Compare::amplification_millis(one.fetched, one.bytes.len() as u64);
    assert_eq!(rep_range_amp, 1000);
    assert_eq!(era_range_amp, 1000);
    assert!(cmp.erasure_stored < cmp.replication_stored);
    assert!(cmp.erasure_repair_read > cmp.replication_repair_read);
    let small_amp = Compare::amplification_millis(tail.fetched, tail.bytes.len() as u64);
    assert!(small_amp > 1000);

    let equivalent_copies = n - k + 1;
    let equivalent = compare(&object, equivalent_copies);
    assert_eq!(one.wire_bytes, 32896);
    assert_eq!(tail.wire_bytes, 32896);
    assert_eq!(one.original_proof_bytes, 16512);
    assert_eq!(tail.original_proof_bytes, 228);
    let report = serde_json::json!({
        "equal_loss_tolerance": n-k,
        "equal_tolerance_replica_count":equivalent_copies,
        "equal_tolerance_replica_bytes":equivalent.replication_stored,
        "aligned_shard_proof_bytes":one.wire_bytes,
        "aligned_replica_proof_bytes":one.original_proof_bytes,
        "tail_shard_proof_bytes":tail.wire_bytes,
        "tail_replica_proof_bytes":tail.original_proof_bytes,
        "full_shard_proof_bytes":full.wire_bytes,
        "full_replica_proof_bytes":full.original_proof_bytes,
        "fixture": "synthetic-bao-mix",
        "original_len": len,
        "k": k,
        "n": n,
        "piece_len": piece,
        "padded_len": object.manifest().padded_len,
        "pad_len": object.manifest().padded_len - len as u64,
        "erasure_stored": cmp.erasure_stored,
        "replication_stored_n_copies": cmp.replication_stored,
        "erasure_storage_ratio": format!("{}/{}", cmp.erasure_storage_num, cmp.erasure_storage_den),
        "replication_storage_ratio": n,
        "codec_aligned_amplification_millis": era_range_amp,
        "replica_payload_amplification_millis": rep_range_amp,
        "tail_read_useful": tail.bytes.len(),
        "codec_tail_bytes": tail.fetched,
        "codec_tail_amplification_millis": small_amp,
        "erasure_repair_read_one_shard": cmp.erasure_repair_read,
        "replication_repair_read_one_copy": cmp.replication_repair_read,
        "codec_full_bytes": full.fetched,
        "b2_canonical": B2_REMAINS_CANONICAL,
        "decision": "no-go",
        "decision_reason":"Keep B2 canonical. The in-memory fixture has no live placement or durable recovery evidence. Compare authenticated reads separately from codec payload."
    });
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/evidence/weew17.json");
    let expected = serde_json::to_vec_pretty(&report).unwrap();
    if std::env::var("UPDATE_ERASURE_EVIDENCE").as_deref() == Ok("1") {
        std::fs::write(path, &expected).unwrap();
    }
    assert_eq!(std::fs::read(path).unwrap(), expected);
}

#[test]
fn empty_and_unrelated_shard_groups() {
    let signer = owner();
    let trusted = signer.classical_public_key();
    let empty = encode(&[], 2, &placements(4), 8192, &signer, &trusted).unwrap();
    assert_eq!(
        read_range(&empty, &keep(empty.shards(), 0), 0, 0)
            .unwrap()
            .wire_bytes,
        0
    );
    let input = synthetic(8 * GROUP as usize);
    let obj = encode(&input, 2, &placements(4), 8192, &signer, &trusted).unwrap();
    let mut shards = keep(obj.shards(), 3);
    shards[0].as_mut().unwrap()[0] ^= 1;
    let tail = read_range(&obj, &shards, 7 * GROUP, 8 * GROUP).unwrap();
    assert_eq!(tail.bytes, &input[7 * GROUP as usize..]);
    assert!(tail.wire_bytes < 2 * obj.shard(0).unwrap().len() as u64);
    assert_eq!(
        read_range(&obj, &shards, 0, GROUP).unwrap_err(),
        Error::Insufficient
    );
    assert!(open_manifest(&[0x81; 4096], &trusted).is_err());
}

#[test]
fn aligned_four_of_six_on_eight_mib() {
    let signer = owner();
    let body = synthetic(8 * 1024 * 1024);
    let obj = encode(
        &body,
        4,
        &placements(6),
        GROUP as usize,
        &signer,
        &signer.classical_public_key(),
    )
    .unwrap();
    let cmp = compare(&obj, 3);
    assert_eq!(cmp.erasure_stored, 12 * 1024 * 1024);
    assert_eq!(cmp.replication_stored, 24 * 1024 * 1024);
    let lost = keep(obj.shards(), 0b111100);
    let start = 4 * 1024 * 1024;
    for size in [GROUP, 4 * GROUP, 64 * GROUP] {
        let response = read_range(&obj, &lost, start, start + size).unwrap();
        assert_eq!(
            response.bytes,
            body[start as usize..(start + size) as usize]
        );
        println!(
            "requested={size} erasure={} intact={}",
            response.wire_bytes, response.original_proof_bytes
        );
    }
    assert_eq!(repair(&obj, &lost, 0).unwrap(), obj.shard(0).unwrap());
}
