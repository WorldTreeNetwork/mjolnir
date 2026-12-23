# Index build evidence, 2026-12-23

Scope: `mjolnir-weew.2`, `native/mjolnir_blob_door/src/proof.rs` and
`tests/index_build.rs`. Everything here is local. No B2 request was made and
nothing ran on Linux.

Host: Apple M1 Max, 32 GiB, macOS 27.0.1, APFS, rustc 1.96.0. The machine was
busy with other work, so elapsed times are not a benchmark.

## Behaviour

- Reservation writes `64 * (G - 1)` zero bytes to the scratch file before any
  hashing. The index then overwrites them. A build whose output is not exactly
  that long fails before upload.
- Repair does `HEAD`, reserves, then opens the object body. This adds one `HEAD`
  per repair. A full disk or an oversize object costs no body read.
- `PUT` still uses `try_acquire`. Reservation runs in the background task, so
  the response waits for neither a permit nor scratch.
- Dropping a build ends its origin stream and stops its blocking task at the
  next read or 64 KiB reservation step. The scratch file is unlinked before the
  permit is released.

## Measured: faults

| Case | Test | Result |
|---|---|---|
| Real `ENOSPC` during reservation | `full_volume_accepts_the_object_without_an_index` | `PUT` 201, object readable, index absent, scratch gone. Repair failed with no body read, then succeeded once space was freed |
| Index write refused, or stored at half length | `failed_index_writes_leave_the_object_accepted_and_unproven` | Object readable, proof `Unavailable`, scratch gone, repair works |
| `SIGKILL` after 201, before the index write | `killed_between_object_and_index` | A new process swept the scratch and read the object from the store. Proof unavailable until repair. Neither a read nor a duplicate `PUT` repaired it |
| Six identical `PUT`s that all missed | `racing_identical_puts_write_identical_indexes_and_bounded_scratch` | All 201 while both builders were held. Two scratch files of exact index size. Two index versions, both equal to the independent derivation |
| Repair cancelled on a stalled origin, and during the index write | `cancelled_repairs_release_scratch_origin_and_builders` | Scratch gone, origin streams dropped, both permits reusable. A third repair was refused without a file or an origin read |

The disk-full run used a 200 MiB HFS+ image, a 64 MiB object and a 262,080-byte
index, with room for the body and half the index. Both ingest and repair
reported `scratch reservation: No space left on device (os error 28)`.

The four tests that run by default passed 40 times in a row in release and,
before a change to the fake origin only, 40 times in debug. In a scratch copy,
three edits to `proof.rs` were each caught: no reservation and waiting for a
permit both failed assertions. Without stream cancellation, the run hung on the
leaked builder and had to be killed.

## Measured: memory

Each row is three runs, one process per run, release build. Growth is sampled
RSS over the value just before the build, about every 9 ms. Maximum RSS is
the kernel's figure from `/usr/bin/time -l` and does not miss short peaks. It
covers the whole process, including fixture generation.

| Mode | Object | Index | Sampled growth, KiB | Maximum RSS, bytes |
|---|---:|---:|---:|---:|
| One repair | 1 MiB | 4,032 | 240 to 336 | 8,634,368 to 8,732,672 |
| One repair | 1 GiB | 4,194,240 | 448 to 496 | 8,830,976 to 8,896,512 |
| Two repairs at once | 1 MiB | 4,032 | 608 to 672 | 8,994,816 to 9,093,120 |
| Two repairs at once | 1 GiB | 4,194,240 | 816 to 896 | 9,224,192 to 9,306,112 |
| `PUT` and ingest | 1 MiB | 4,032 | 288 to 368 | 8,667,136 to 8,798,208 |
| `PUT` and ingest | 1 GiB | 4,194,240 | 432 to 576 | 8,798,208 to 8,945,664 |

One builder grew by at most 496 KiB on a 1 GiB object, against a budget of 8 MiB.
The maximum RSS of the 1 GiB runs exceeds that of the 1 MiB runs by less than
320 KiB in every mode. Each 1 GiB index had the exact size, and its final group
decoded with the independent decoder.

The origin is a local directory that copies files without buffering them. These
figures therefore exclude the S3 client. An earlier round is discarded: the fake
origin held the whole index in memory twice and dominated the result, and its
writes were not atomic, so concurrent repairs failed.

## Modelled, not measured

| Item | Value | Basis |
|---|---|---|
| Scratch for a 1 TiB object | 4 GiB less 64 bytes | `index_len`, arithmetic only |
| Maximum index scratch in one process | 8 GiB less 128 bytes | Two builders at 1 TiB |
| Bytes written to scratch per build | Up to twice the index size | Zero fill, then the index |
| Index upload buffer above 16 GiB objects | 64 KiB file read buffer | Integration replaced whole-part allocation with an exact streamed file segment. Tested offsets, short input and chunk size locally. SDK and network overhead are unmeasured. |

## Reservation limits and an optional dependency

Zero fill claims blocks only where overwrites stay in place. That is expected
on ext4 and XFS. It is not a guarantee on Btrfs, ZFS, or a compressed volume,
where the overwrite can still hit `ENOSPC`. The build then fails and removes
its scratch, but late. The production cache filesystem was not checked.

No dependency is required for the behaviour tested here. For a guarantee on
Btrfs and to avoid the double write, the parent would add this to
`native/mjolnir_blob_door/Cargo.toml` under `[dependencies]`:

```toml
rustix = { version = "1.1.3", default-features = false, features = ["std", "fs"] }
```

`rustix` 1.1.3 is already in `native/Cargo.lock`. `Scratch::reserve` would call
`rustix::fs::fallocate(&file, FallocateFlags::empty(), 0, len)`, skip a zero
length, and fall back to zero fill on `EOPNOTSUPP`. None of this was compiled.

## Gaps

- No Linux run of any test or memory figure. Docker was not running.
- No B2 run. Memory, atomic replacement and upload cancellation against the
  real client are unqualified. The integration adds a best-effort abort on
  cancellation or failure. Process death can still leave an unfinished upload.
  Configure a bucket lifecycle rule to reclaim incomplete multipart writes.
- Reservation has no headroom rule and is not counted in the cache budget. It
  can take space that a concurrent `PUT` then needs, which would return 507.
- An origin that stalls without closing holds a repair and its permit until the
  caller cancels. An index upload that never returns holds an ingest permit.
- A build refused because both permits are taken is only logged. There is no
  queue, so that object needs a manual repair.
- Concurrent first `PUT`s can each write the canonical object. This is existing
  `put_file` behaviour and was not changed.
- If a build is cancelled while `create_incoming` is still opening its file, an
  empty file may stay until restart. Fixing that means changing `cache.rs`.
- The disk-full and memory tests are ignored by default and need the commands
  below. CI will not run them unless it is told to.

## Reproduce

From `native/`:

```bash
cargo test --locked -p mjolnir-blob-door --lib --test index_build

# Disk full. Use an empty volume between 80 and 512 MiB.
hdiutil create -size 200m -fs HFS+ -volname bdsmall small.dmg
mkdir -p vol && hdiutil attach -nobrowse -mountpoint "$PWD/vol" small.dmg
BLOB_DOOR_SMALL_VOLUME="$PWD/vol" cargo test --locked --release \
  -p mjolnir-blob-door --test index_build full_volume -- --ignored --nocapture
hdiutil detach vol

# Memory. Modes are repair, repair2 and put. Needs about 4 GiB free.
cargo test --locked --release -p mjolnir-blob-door --test index_build --no-run
BLOB_DOOR_RSS_MODE=repair BLOB_DOOR_RSS_BYTES=1073741824 /usr/bin/time -l \
  target/release/deps/index_build-<hash> --exact builder_memory --ignored --nocapture
```

## Linux rerun

On 2026-12-23 the four default index build tests and the 1 GiB repair
case passed on aarch64 Linux in an offline container. Rust 1.95 debug test
profile with debug symbols disabled, generated source, 4,194,240 index
bytes. The process baseline was 5,648 KiB and the sampled peak was 6,204 KiB
(556 KiB growth over 1,428 samples). The repair took 10.482 seconds.
Live B2, multipart transfer memory and production disk reservation remain
unmeasured.
