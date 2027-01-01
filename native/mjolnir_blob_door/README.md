# mjolnir-blob-door

HTTP door for ADR 0003. Recrypt keys (`blob/b3/{base58}`) on Backblaze B2.
Callers never hold B2 credentials. **Not MinIO.**

Production bind is the guest overlay, not loopback:

`BLOB_DOOR_BIND=10.200.0.1:7222` plus `BLOB_DOOR_ALLOW_NONLOCAL=1`
(`:host_api_ip`, same dummy as tenant Postgres). TAP guests cannot
reach `127.0.0.1` on the host. Never `0.0.0.0`. Operator path:
[`docs/runbooks/blob-door.md`](../../docs/runbooks/blob-door.md).
Activated change: `add-blob-door-overlay`.

```
PUT/GET/HEAD /storage/blob/b3/{hash}
PUT/GET      /storage/blob/b3/{hash}.obao
GET          /health
```

Accepted = HeadObject/GET on B2 succeeded after a hash-checked write.
Re-PUT of the same bytes is a no-op (no extra version). No DELETE.

PUT/GET stream through a host-disk cache (`BLOB_DOOR_CACHE_DIR`,
default `/var/lib/mjolnir/blobs`, 64 GiB budget). That directory is
outside `btrfs_root` so snapshots cannot pin cache extents. Accept
is still HeadObject on B2. `BLOB_DOOR_MAX_BYTES` defaults to 1 TiB;
ENOSPC is 507. The cache is not the archive.

Tests: `cargo test -p mjolnir-blob-door` (MemoryStore + disk cache, no
B2). Live B2: source `/etc/mjolnir/blob-door.env` then
`BLOB_DOOR_B2_TEST=1 cargo test -p mjolnir-blob-door --test b2`.
Add `BLOB_DOOR_B2_LARGE=1` for the 65 MiB multipart case.

Build (Linux host for production; macOS is fine for `cargo test`):

```
cd native && cargo test -p mjolnir-blob-door
cargo build -p mjolnir-blob-door --release
```

Install `target/release/mjolnir-blob-door` as `/opt/mjolnir/bin/mjolnir-blob-door`
and `systemd/mjolnir-blob-door.service` with `systemd/blob-door.env.example`.
Enable B2 bucket versioning before first write. Do not restart Elixir
to install this unit.

`BLOB_DOOR_BACKEND=memory` is for tests only (loopback). Guests use
`http://10.200.0.1:7222` after `blob_door_url` is injected into
`/etc/mjolnir/vm.json`.

Local development stores objects on disk. With no environment the
binary is that door: loopback `127.0.0.1:7222`, archive under the
user data directory, cache beside it, 4 GiB cache budget. No B2
credentials. Production keeps `BLOB_DOOR_BACKEND=b2` in the unit env.

```
cargo run -p mjolnir-blob-door
```

| Variable | Default when unset |
| --- | --- |
| `BLOB_DOOR_BACKEND` | `fs` |
| `BLOB_DOOR_BIND` | `127.0.0.1:7222` |
| `BLOB_DOOR_FS_DIR` | `~/Library/Application Support/mjolnir/blob-door` on macOS, otherwise `$XDG_DATA_HOME/mjolnir/blob-door` or `~/.local/share/mjolnir/blob-door` |
| `BLOB_DOOR_CACHE_DIR` | `blob-door-cache` beside that directory |
| `BLOB_DOOR_CACHE_BYTES` | 4 GiB for `fs`, 64 GiB for `b2` |
| `BLOB_DOOR_MAX_BYTES` | 1 TiB |

Point Sites or a client at `http://127.0.0.1:7222`.
