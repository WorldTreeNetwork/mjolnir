# mjolnir-blob-sink

Durable sparse output and resume for `bao-g16-v1` range downloads. It takes
windows decoded by `mjolnir-blob-transfer`, records which ones are safely on
disk, and moves the file to its destination once all of it hashes to the
pinned root.

Own workspace, MIT OR Apache-2.0, no network code. Linux and macOS.

## API

| Call | Effect |
|---|---|
| `SparseSink::open(dest, pin, opts)` | Start or resume. Reads back and checks all recorded bytes first |
| `missing(start, end, limit)` | One page of unverified extents, with `next` if there are more |
| `receive(start, end, body)` | Decode one proof body and commit it |
| `begin(start, end)`, then `Window::finish(result)` | The same with your own `decode_range` call |
| `read_range(start, end, out)` | Copy verified bytes out, checking each group again |
| `reverify()` | Check all recorded bytes again |
| `publish()` | Hash the whole file, then rename it into place |
| `discard()` | Delete the working files |
| `verify_file(path, pin)` | Is this existing file the pinned object? |

Calls block, so run them off an async executor. `SparseSink` is `Send + Sync`,
and a `Window` is `'static`.

An empty `missing` page for a sub-range means that range is complete. Only
`publish` speaks for the object.

### What to do with an error

| Error | Next step |
|---|---|
| `Decode`, `Coverage` | Nothing was recorded. Fetch the window again, perhaps elsewhere |
| `Io` | The window is not confirmed. Fix the cause, then call `missing` |
| `Mutated` | Local bytes changed. Call `missing`, fetch, publish again |
| `RootMismatch` | Progress was dropped. Check the pin before starting over |
| `DestinationExists` | Nothing was replaced. `verify_file` tells whether an earlier run finished |
| `PublishedNotDurable` | The file is in place and verified, but the directory sync failed |
| `Busy` | Another sink has this download |

If the device returns read errors during `publish`, call `reverify`. It drops
the unreadable groups so they can be fetched again.

## How it works

Two hidden files sit beside the destination: `.mjolnir-blob-{id}.part` and
`.mjolnir-blob-{id}.journal`. The id hashes the destination name, root, length
and profile, so different downloads never share state.

The journal has one 32-byte record per 16 KiB group: a keyed hash of the
group's index and bytes, or zero. A record counts only if the bytes on disk
still match it. A torn record matches nothing. File length is never evidence.

A window stays in memory until the caller hands over a successful
`decode_range` result and the groups cover it exactly. Rollback drops the
buffer. Commit then does, in order: write data, sync data, write records,
sync records. macOS syncs use `F_FULLFSYNC`.

`publish` requires every record, hashes the file from disk, checks that it did
not change meanwhile, syncs it, and uses an exclusive rename. If the
filesystem has none, it uses `link`, which also refuses an existing name.

Files are opened relative to one directory handle and final symlinks are never
followed. Working files that are hard-linked, owned by another user or
writable by others are refused. Symlinks in the parent path are resolved once,
at open. A file lock keeps other processes out.

## Limits

- **The journal is not a proof.** It detects changes, crashes and bad disks.
  A process running as the same user can forge both files, and `read_range`
  would then return forged bytes. `publish` still catches it, because it
  hashes against the root. Keeping parent hashes would close this gap, but
  `GroupSink` does not receive them.
- A same-user process can also swap or edit files around the final rename.
- The caller vouches for the decode. `receive` leaves no room for a mistake.
- Resume and publish each read the data once. For 1 TiB at the rate below,
  expect roughly 17 and 12 minutes.
- The journal takes 1/512 of the object: 2 GiB for 1 TiB.
- The filesystem needs sparse files and working locks. Network filesystems are
  untested. ext4 caps a file at 16 TiB.
- Free space is not reserved up front.
- `publish_mode` is applied as given. The umask is not consulted.
- Moving the destination to another name starts a new download. Old working
  files stay until `discard`.

## Measured

2026-12-23, Apple silicon laptop, APFS on internal SSD, release build,
synthetic object, one window at a time. Peak RSS is the downloading process
from `/usr/bin/time -l`; the proof generator ran in another process.

| Object | Window | Peak RSS | Fetch, less generator | Reopen | Publish |
|---:|---:|---:|---:|---:|---:|
| 1 GiB | 16 MiB | 20.3 MB | 4.1 s | 1.0 s | 0.7 s |
| 4 GiB | 16 MiB | 19.3 MB | 13.9 s | 3.9 s | 2.8 s |
| 1 GiB | 1 MiB | 5.6 MB | 15.2 s | 0.9 s | 0.7 s |

Budget `max_window * max_windows` plus a few MiB. Small windows cost two device
syncs each, which is why 1 MiB is slower. Reopen and publish probably read from
a warm page cache, so a cold disk will be slower.

Offsets are tested on a 3 TiB object with windows just past 1 TiB and at the
end. Both working files stay under 64 MiB on disk.

```sh
cargo run --release --example measure -- fetch DIR 4294967296 16777216
```

## Tests

```sh
cargo test --locked --manifest-path native/mjolnir_blob_sink/Cargo.toml
```

Covered: a killed process at eight steps, simulated power loss with each subset
of unsynced writes lost, `ENOSPC` and `EIO` at each write and sync, torn
writes, mutation, symlink and hard-link plants, and racing opens.

`MJ_SINK_TEST_DIR` moves the tests to another filesystem. A real full disk
needs a small one:

```sh
MJ_SINK_SMALL_FS=/mnt/small cargo test --test sink -- --ignored
```
