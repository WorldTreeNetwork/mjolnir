# Should Edgebox store coded ciphertext?

**Keep B2 canonical.** Use replicas for small, frequently accessed objects.
The next experiment worth running is 4-of-6 coding for large, cold objects
on six independently powered nodes. A measured storage saving does not
establish availability, repair reliability or a safe retention policy.

## Equal loss tolerance

Both layouts below tolerate loss of any two independent participants.
Three full replicas provide that guarantee. Four full replicas tolerate
another loss and would exaggerate the storage saving. The comparisons count
stored payload including padding. They exclude signed metadata and indexes.
Read sizes include encoded Bao proof pairs and group expansion on healthy
sources, with one read of each selected group. They exclude transport headers,
local index access, retries and CPU cost. These are actual encoded body sizes
inside the test process. No external network or B2 operations were measured.

### 4-of-6, 8 MiB ciphertext

Each stripe holds four 16 KiB data pieces. Losing both of the first two
shards left two data and two parity shards for the read and repair tests.

| Operation | Coded | Three replicas |
| --- | ---: | ---: |
| Storage | 12 MiB | 24 MiB |
| Read 16 KiB at offset 4 MiB | 67,328 B | 16,960 B |
| Read 64 KiB at offset 4 MiB | 67,328 B | 66,176 B |
| Read 1 MiB at offset 4 MiB | 1,053,184 B | 1,052,800 B |
| Payload read to repair one loss | 8 MiB | 8 MiB |
| Payload written to replace one loss | 2 MiB | 8 MiB |

This implementation reconstructs the full stripe even when a systematic
piece is present. Direct reads of a healthy systematic shard could improve
the 16 KiB result. The 1 MiB read costs only 384 extra bytes in the model.

### 2-of-4, 49,252 bytes

The fixture pads to 65,536 bytes. Each 8 KiB piece is half a verification
group. A one-stripe read needs two 16 KiB shard groups plus both proofs.

| Operation | Coded | Three replicas |
| --- | ---: | ---: |
| Storage | 131,072 B | 147,756 B |
| Read 16 KiB at offset 16 KiB | 32,896 B | 16,512 B |
| Read final 100 B | 32,896 B | 228 B |
| Read whole object | 65,664 B | 49,444 B |
| Payload read to repair one loss | 65,536 B | 49,252 B |

The original index occupies 192 bytes. Coding additionally retains 64 bytes
of index per shard. Treat these as separate storage costs. A failed shard
attempt can require extra reads. The in-memory API cannot measure remote
timeouts or the bytes transferred before a provider fails.

## Reproduce

Run `cargo test --locked --offline -- --nocapture` here. The 8 MiB test
prints both read sizes. The small comparison checks the committed JSON.
Use `UPDATE_ERASURE_EVIDENCE=1` to regenerate after reviewing a change.

All ten tests passed on macOS. Coverage includes every small loss mask,
corruption outside the requested group, repair, wrong owner, malformed
manifest, padding, placement collisions and rebalance. Range reconstruction
allocates only the covering stripes, with a 16 MiB request cap. The fixture
still stores the entire dataset in memory. Encoding and whole-shard repair
are not streaming services. Removing entries from the fixture simulates
loss, not durable deletion or a secure wipe. Placement fields are assertions,
not independent proof of failure domains. No authority to retire B2 follows
from this experiment.
