# Live cold range qualification, 2026-12-23

One fresh x86_64 Linux process on the Blob Door host, using the live B2
configuration and the deterministic public v1 fixture. The process used
`S3RangeReader` directly with no access to the Door object cache. No
assertion is made about caches inside B2. The SDK retry policy was disabled.
The server-side planner still permits one retry per transient span.

Root `8PskhyoZXkQ6ersS3FWsQ7tYiNz3MFpZSjMCZYcZHe5p`.
The two approved keys are `blob/b3/{root}` (1,073,741,824 bytes)
and `proof/v1/b3/{root}.obao` (4,194,240 bytes). Both remain for reuse.
The two conditional PUT attempts returned HTTP 501 NotImplemented, including
with request checksum calculation set to WhenRequired. After a fresh typed
404 for each exact key, a standard PUT succeeded and HEAD confirmed length.
That procedure cannot fence a concurrent writer. Keep the managed publication
writer disabled until its own B2 compatibility is qualified.

| Read | Half-open byte intervals | Bytes received |
|---|---|---:|
| Index | 2097088..2228096, 2359104..2359168, 2621248..2621312, 3145536..3145600, 4194112..4194240 | 131,328 |
| Object | 536870912..537919488 | 1,048,576 |

Five index requests (limit six), one data request, no HEAD and no retries
during the measured read. The shared decoder verified 1,053,248 proof bytes
and compared all 1,048,576 payload bytes with the generator. Elapsed time
was 519.244 ms from preparing the proof through verification, excluding
independent pin generation and client setup. This is a single debug-build
sample. Linux VmRSS before client setup was 5,632 KiB, prior VmHWM 5,632 KiB,
and final VmHWM 14,572 KiB. The 8,940 KiB increase includes TLS, SDK, the
collected proof body and the consumer.

Repeat only the read with the service environment supplied securely. Run
from `native/` with the seed flag unset.

```sh
MJOLNIR_COLD_B2_READ=1 cargo test --locked -p mjolnir-blob-door --test cold_b2 read_cold_b2 -- --ignored --exact --nocapture
```
