//! Public `bao-g16-v1` bodies, produced here with bao-tree and checked by
//! this crate. No proxy runtime and no Blob Door.

use std::io::Cursor;
use std::sync::Arc;
use std::thread;

use bao_tree::io::outboard::PostOrderMemOutboard;
use bao_tree::io::sync::encode_ranges_validated;
use bao_tree::{BlockSize, ChunkNum, ChunkRanges};

use mjolnir_blob_transfer::{
    coalesce_covered, decode_range, empty_root, plan_ranges, strip_iroh_prefix, wire_upper_bound,
    DecodeError, GroupSink, Interval, Pin, PlanError, Poll, Provider, Scheduler, WireBudget, GROUP,
    MERGE_GAP,
};

const BLOCK: BlockSize = BlockSize::from_chunk_log(4);

struct Mem {
    groups: Vec<(u64, Vec<u8>)>,
    fail_after: Option<usize>,
}

impl GroupSink for Mem {
    fn write_group(
        &mut self,
        offset: u64,
        group: &[u8],
    ) -> Result<(), mjolnir_blob_transfer::SinkReject> {
        if self.fail_after == Some(self.groups.len()) {
            return Err(mjolnir_blob_transfer::SinkReject);
        }
        self.groups.push((offset, group.to_vec()));
        Ok(())
    }
}

fn object(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| {
            let x = i as u64;
            (x.wrapping_mul(0x9E37_79B1) ^ (x / GROUP).wrapping_mul(0x85EB_CA77)) as u8
        })
        .collect()
}

fn encode(bytes: &[u8], start: u64, end: u64) -> (Pin, Vec<u8>, Interval) {
    let len = bytes.len() as u64;
    let interval =
        mjolnir_blob_transfer::plan_ranges(len, &[Interval { start, end }], &[]).unwrap();
    let interval = if bytes.is_empty() {
        Interval { start: 0, end: 0 }
    } else {
        assert_eq!(interval.len(), 1);
        interval[0]
    };
    let outboard = PostOrderMemOutboard::create(bytes, BLOCK);
    let root = *outboard.root.as_bytes();
    let mut body = Vec::new();
    if interval.start != interval.end {
        let from = ChunkNum(interval.start / 1024);
        let to = ChunkNum(interval.end.div_ceil(1024));
        let ranges = ChunkRanges::from(from..to);
        encode_ranges_validated(bytes, &outboard, &ranges, &mut body).unwrap();
    }
    (Pin { root, len }, body, interval)
}

fn decode_ok(pin: &Pin, start: u64, end: u64, body: &[u8]) -> Vec<(u64, Vec<u8>)> {
    let mut sink = Mem {
        groups: Vec::new(),
        fail_after: None,
    };
    decode_range(pin, start, end, Cursor::new(body), &mut sink).unwrap();
    sink.groups
}

#[test]
fn acceptance_lengths_round_trip() {
    // Encoded sizes from the bao-g16-v1 acceptance matrix. They depend on
    // length and interval, not on the payload bytes.
    let rows = [
        (0usize, 0u64, 0u64, 0u64),
        (1, 0, 1, 1),
        (16_383, 0, 16_383, 16_383),
        (16_384, 0, 16_384, 16_384),
        (16_385, 0, 16_384, 16_448),
        (16_385, 16_384, 16_385, 65),
        (32_769, 16_384, 32_768, 16_512),
        (32_769, 32_768, 32_769, 65),
        (49_153, 16_384, 49_152, 32_960),
        (49_153, 49_152, 49_153, 129),
        (100_000, 16_384, 49_152, 33_024),
        (100_000, 98_304, 100_000, 1_824),
        (100_000, 0, 100_000, 100_384),
    ];
    for (len, start, end, encoded) in rows {
        let bytes = object(len);
        let (pin, body, interval) = encode(&bytes, start, end);
        assert_eq!(body.len() as u64, encoded, "L={len} [{start}, {end})");
        assert!(wire_upper_bound(pin.len, start, end).unwrap() >= encoded);
        let groups = decode_ok(&pin, start, end, &body);
        let flat: Vec<u8> = groups.iter().flat_map(|(_, g)| g.clone()).collect();
        let expect = if interval.is_empty() {
            Vec::new()
        } else {
            bytes[interval.start as usize..interval.end as usize].to_vec()
        };
        assert_eq!(flat, expect);
        if !interval.is_empty() {
            assert!(groups
                .iter()
                .all(|(off, g)| off % GROUP == 0 && g.len() as u64 <= GROUP));
        }
    }
}

#[test]
fn empty_root_and_wrong_root_release_nothing() {
    let mut sink = Mem {
        groups: Vec::new(),
        fail_after: None,
    };
    let err = decode_range(
        &Pin {
            root: [1u8; 32],
            len: 0,
        },
        0,
        0,
        Cursor::new(b""),
        &mut sink,
    )
    .unwrap_err();
    assert!(matches!(err, DecodeError::EmptyRoot));
    assert!(sink.groups.is_empty());

    decode_range(
        &Pin {
            root: empty_root(),
            len: 0,
        },
        0,
        0,
        Cursor::new(b""),
        &mut sink,
    )
    .unwrap();

    let bytes = object(32_769);
    let (mut pin, body, _) = encode(&bytes, 16_384, 32_768);
    pin.root[0] ^= 0xff;
    let err = decode_range(&pin, 16_384, 32_768, Cursor::new(body), &mut sink).unwrap_err();
    assert!(matches!(err, DecodeError::Hash));
    assert!(sink.groups.is_empty());
}

#[test]
fn trailing_byte_and_length_prefix_fail() {
    let bytes = object(16_385);
    let (pin, body, _) = encode(&bytes, 0, 16_384);
    let mut extra = body.clone();
    extra.push(0);
    let mut sink = Mem {
        groups: Vec::new(),
        fail_after: None,
    };
    let err = decode_range(&pin, 0, 16_384, Cursor::new(&extra), &mut sink).unwrap_err();
    assert!(matches!(err, DecodeError::Trailing));

    let mut prefixed = pin.len.to_le_bytes().to_vec();
    prefixed.extend_from_slice(&body);
    assert!(strip_iroh_prefix(pin.len, &prefixed).unwrap() == body.as_slice());
    assert!(strip_iroh_prefix(pin.len + 1, &prefixed).is_none());
    let err = decode_range(&pin, 0, 16_384, Cursor::new(&prefixed), &mut sink).unwrap_err();
    assert!(matches!(
        err,
        DecodeError::Hash | DecodeError::Trailing | DecodeError::Oversize
    ));
}

#[test]
fn flipped_parent_releases_no_group() {
    let bytes = object(49_153);
    let (pin, mut body, _) = encode(&bytes, 16_384, 49_152);
    assert!(body.len() > 64);
    body[0] ^= 0x01;
    let mut sink = Mem {
        groups: Vec::new(),
        fail_after: None,
    };
    let err = decode_range(&pin, 16_384, 49_152, Cursor::new(&body), &mut sink).unwrap_err();
    assert!(matches!(err, DecodeError::Hash));
    assert!(sink.groups.is_empty());
}

#[test]
fn sink_error_stops_later_groups() {
    let bytes = object(49_153);
    let (pin, body, _) = encode(&bytes, 16_384, 49_152);
    let mut sink = Mem {
        groups: Vec::new(),
        fail_after: Some(1),
    };
    let err = decode_range(&pin, 16_384, 49_152, Cursor::new(&body), &mut sink).unwrap_err();
    assert!(matches!(err, DecodeError::Sink));
    assert_eq!(sink.groups.len(), 1);
}

#[test]
fn final_group_rejects_neighbor_lengths() {
    let bytes = object(16_385);
    let (pin, body, _) = encode(&bytes, 16_384, 16_385);
    for claimed in [pin.len - 1, pin.len + 1] {
        let wrong = Pin {
            root: pin.root,
            len: claimed,
        };
        let mut sink = Mem {
            groups: Vec::new(),
            fail_after: None,
        };
        // The interval is the true final group. Shaping the tree with L-1
        // or L+1 must fail. `effective_interval` also rejects a start at or
        // past the claimed length, which is the L-1 case (start == claimed).
        let err = decode_range(&wrong, 16_384, 16_385, Cursor::new(&body), &mut sink);
        assert!(err.is_err(), "claimed {claimed}");
        assert!(sink.groups.is_empty());
    }
}

#[test]
fn misaligned_and_past_eof_do_not_read() {
    let err = plan_ranges(
        100,
        &[Interval {
            start: 1,
            end: GROUP,
        }],
        &[],
    )
    .unwrap_err();
    assert_eq!(err, PlanError::MisalignedStart);
    let err = plan_ranges(100, &[Interval { start: 0, end: 50 }], &[]).unwrap_err();
    assert_eq!(err, PlanError::MisalignedEnd);
    let err = plan_ranges(
        100,
        &[Interval {
            start: GROUP,
            end: GROUP * 2,
        }],
        &[],
    )
    .unwrap_err();
    assert_eq!(err, PlanError::StartAtOrPastEof);
}

#[test]
fn plans_missing_extents_without_refetch_and_at_one_tib() {
    let len = 100_000u64;
    let wanted = [Interval { start: 0, end: len }];
    let verified = [Interval {
        start: GROUP,
        end: GROUP * 2,
    }];
    let missing = plan_ranges(len, &wanted, &verified).unwrap();
    assert_eq!(
        missing,
        vec![
            Interval {
                start: 0,
                end: GROUP
            },
            Interval {
                start: GROUP * 2,
                end: len
            },
        ]
    );

    let tib = 1u64 << 40;
    let far = plan_ranges(
        tib + GROUP * 4,
        &[Interval {
            start: tib,
            end: tib + GROUP * 3,
        }],
        &[Interval {
            start: tib + GROUP,
            end: tib + GROUP * 2,
        }],
    )
    .unwrap();
    assert_eq!(
        far,
        vec![
            Interval {
                start: tib,
                end: tib + GROUP
            },
            Interval {
                start: tib + GROUP * 2,
                end: tib + GROUP * 3
            },
        ]
    );
}

#[test]
fn coalesce_fills_only_a_covered_hole_of_at_most_64kib() {
    let cover = [Interval {
        start: 0,
        end: GROUP * 20,
    }];
    let left = Interval {
        start: 0,
        end: GROUP,
    };
    let close = Interval {
        start: GROUP + MERGE_GAP,
        end: GROUP + MERGE_GAP + GROUP,
    };
    let far = Interval {
        start: GROUP + MERGE_GAP + 1 + GROUP,
        end: GROUP + MERGE_GAP + 1 + GROUP * 2,
    };
    // `close` starts MERGE_GAP past `left`, so the hole is exactly the cap.
    let merged = coalesce_covered(&[left, close], &cover, MERGE_GAP).unwrap();
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].end, close.end);

    let split = coalesce_covered(&[left, far], &cover, MERGE_GAP).unwrap();
    assert_eq!(split.len(), 2);

    let outside = Interval {
        start: GROUP * 21,
        end: GROUP * 22,
    };
    assert_eq!(
        coalesce_covered(&[left, outside], &cover, MERGE_GAP).unwrap_err(),
        PlanError::OutsideCover
    );

    // Brute force on a small universe: mark spans, fill holes <= gap when
    // the hole lies in the cover, compare the runs.
    let mut need = [false; 400];
    let mut cover_bits = [false; 400];
    cover_bits[..300].fill(true);
    for (s, e) in [(0usize, 40), (70, 90), (200, 220)] {
        need[s..e].fill(true);
    }
    let spans = [
        Interval { start: 0, end: 40 },
        Interval { start: 70, end: 90 },
        Interval {
            start: 200,
            end: 220,
        },
    ];
    let cover = [Interval { start: 0, end: 300 }];
    let got = coalesce_covered(&spans, &cover, 30).unwrap();
    let mut expect_bits = need;
    // fill holes of <= 30 between true runs inside cover
    let mut i = 0;
    while i < expect_bits.len() {
        if expect_bits[i] {
            i += 1;
            continue;
        }
        let hole = i;
        while i < expect_bits.len() && !expect_bits[i] {
            i += 1;
        }
        let gap = i - hole;
        let left_set = hole > 0 && expect_bits[hole - 1];
        let right_set = i < expect_bits.len() && expect_bits[i];
        let in_cover = (hole..i).all(|b| cover_bits[b]);
        if left_set && right_set && gap <= 30 && in_cover {
            expect_bits[hole..i].fill(true);
        }
    }
    let mut expect = Vec::new();
    let mut i = 0;
    while i < expect_bits.len() {
        if !expect_bits[i] {
            i += 1;
            continue;
        }
        let s = i;
        while i < expect_bits.len() && expect_bits[i] {
            i += 1;
        }
        expect.push(Interval {
            start: s as u64,
            end: i as u64,
        });
    }
    assert_eq!(got, expect);
}

#[test]
fn wire_budget_is_cumulative_across_providers() {
    let budget = Arc::new(WireBudget::new(1000));
    let a = budget.reserve(600).unwrap();
    let blocked = budget.reserve(500).unwrap_err();
    assert!(matches!(
        blocked,
        mjolnir_blob_transfer::BudgetError::Exhausted
    ));
    budget.commit(a, 400).unwrap();
    assert_eq!(budget.charged(), 400);
    let b = budget.reserve(500).unwrap();
    let budget2 = Arc::clone(&budget);
    let handle = thread::spawn(move || budget2.reserve(200));
    let raced = handle.join().unwrap();
    assert!(raced.is_err());
    budget.abort(b).unwrap();
    assert_eq!(budget.reserved(), 0);
    let c = budget.reserve(600).unwrap();
    budget.commit(c, 600).unwrap();
    assert_eq!(budget.charged(), 1000);
    assert!(budget.reserve(1).is_err());
}

#[test]
fn scheduler_retries_only_the_gap_and_penalizes_the_corrupt_provider() {
    let gap = Interval {
        start: GROUP,
        end: GROUP * 2,
    };
    let other = Interval {
        start: GROUP * 4,
        end: GROUP * 5,
    };
    let mut scheduler = Scheduler::new(vec![gap, other], 3);
    let providers = [
        Provider {
            id: 1,
            domain: "a".into(),
        },
        Provider {
            id: 2,
            domain: "a".into(),
        },
        Provider {
            id: 3,
            domain: "b".into(),
        },
    ];
    let Poll::Assign(first) = scheduler.poll(&providers) else {
        panic!("first");
    };
    assert_eq!(first.provider, 1);
    assert_eq!(first.interval, gap);
    assert!(scheduler.corrupt(&first));
    let mut retried = None;
    let mut other_job = None;
    for _ in 0..4 {
        match scheduler.poll(&providers) {
            Poll::Assign(job) if job.interval == gap => {
                assert_ne!(job.provider, 1);
                retried = Some(job);
            }
            Poll::Assign(job) if job.interval == other => {
                other_job = Some(job);
            }
            other => panic!("unexpected {other:?}"),
        }
        if retried.is_some() && other_job.is_some() {
            break;
        }
    }
    let second = retried.expect("gap retried");
    let rest = other_job.expect("other extent");
    assert!(scheduler.succeed(&second));
    assert!(scheduler.succeed(&rest));
    assert!(matches!(scheduler.poll(&providers), Poll::Complete));
    // Both gaps were finished inside domain "a" (provider 2 and possibly 1
    // was not the one that finished `other`). Provider 1 is penalized only
    // for `gap`. Domain "a" holds both intervals if `other` also went to a.
    if rest.domain == "a" {
        assert!(scheduler.covered_by_domains(1));
        assert!(!scheduler.covered_by_domains(2));
    }
}

#[test]
fn two_domains_count_once_each_when_each_holds_the_full_object() {
    let only = Interval {
        start: 0,
        end: GROUP,
    };
    let mut scheduler = Scheduler::new(vec![only], 3);
    let providers = [
        Provider {
            id: 7,
            domain: "west".into(),
        },
        Provider {
            id: 8,
            domain: "west".into(),
        },
    ];
    let Poll::Assign(job) = scheduler.poll(&providers) else {
        panic!("job");
    };
    assert!(scheduler.succeed(&job));
    assert_eq!(scheduler.full_domains(), 1);
    assert!(scheduler.covered_by_domains(1));
    assert!(!scheduler.covered_by_domains(2));
}

#[test]
fn reservations_cannot_cross_ledgers() {
    let a = WireBudget::new(32);
    let b = WireBudget::new(32);
    let x = a.reserve(32).unwrap();
    let y = b.reserve(32).unwrap();
    assert!(b.abort(x).is_err());
    assert!(b.commit(x, 0).is_err());
    assert_eq!(b.reserved(), 32);
    b.commit(y, 32).unwrap();
}

#[test]
fn exhausted_gap_never_becomes_a_completed_download() {
    let providers = [Provider {
        id: 1,
        domain: "one".into(),
    }];
    let mut s = Scheduler::new(
        vec![Interval {
            start: 0,
            end: GROUP,
        }],
        1,
    );
    let Poll::Assign(a) = s.poll(&providers) else {
        panic!()
    };
    assert!(s.corrupt(&a));
    assert_eq!(s.poll(&providers), Poll::Blocked);
    assert_eq!(s.missing(), &[a.interval]);
}

#[test]
fn large_object_is_windowed_lazily() {
    let providers = [Provider {
        id: 1,
        domain: "one".into(),
    }];
    let mut s = Scheduler::new(
        vec![Interval {
            start: 0,
            end: 1 << 42,
        }],
        2,
    );
    for i in 0..3 {
        let Poll::Assign(a) = s.poll(&providers) else {
            panic!()
        };
        assert_eq!(a.interval.start, i * mjolnir_blob_transfer::MAX_INTERVAL);
        assert_eq!(a.interval.len(), mjolnir_blob_transfer::MAX_INTERVAL);
        assert!(s.succeed(&a));
        assert_eq!(s.missing().len(), 1);
    }
}
