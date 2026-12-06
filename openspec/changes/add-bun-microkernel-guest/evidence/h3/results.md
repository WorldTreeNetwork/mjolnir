# Reference service launch-to-ready on local KVM

H3 is inconclusive for the integrated deployment. The real service reached the
250 ms target on typical direct launches and missed it in both series. The
proposal does not specify a percentile. These tests exercise the guest, without
the Mjolnir deploy builder, durable escrow or production handoff.

| Fresh TAP configuration | Under 250 ms | Median | p95 | Maximum |
| --- | ---: | ---: | ---: | ---: |
| Normal neighbor discovery | 24/30 | 205.36 ms | 1146.91 ms | 1204.09 ms |
| Static MAC entry before launch | 28/30 | 203.48 ms | 252.38 ms | 594.61 ms |

Every measured boot returned a boot-agent pong and a successful HTTP response
from the compiled deploy-hello service identifying the Bun microkernel and PID 1
as its parent. Time starts immediately before launching Cloud Hypervisor and
ends on the first successful TCP connection after the pong. HTTP verification
finishes afterward. All trials count, including the first. The p95 is nearest
rank. The series ran consecutively rather than interleaved, so the tail
difference alone does not establish the cause. In the slowest preset trial
even the handoff took 519 ms.

Cloud Hypervisor v53.0, one vCPU, 256 MiB per the reference manifest; dedicated
network namespace, fresh TAP for every boot, and an active core-scheduling
cookie. The second series preinstalled the known guest MAC in the host neighbor
table. Both used the earlier vsock spike's synthetic fixed-size frame. Actual
`mj deploy` acceptance with the reviewed production protocol remains open.

To reproduce, use a private copy of the vsock spike's ext4 image. Create
`/app/dist` and `/app/public` in that copy, and write the reference app's
`dist/server.js` and `public/hello.txt` there. The measured bundle SHA-256 was
`261b2b9a7dcbebb33d9fb7dcce82e63f0ba48d232d75d24d21b7773624515923`.
Run `sudo unshare -n python3 measure.py BUN_CHECKOUT PRIVATE_IMAGE_DIR` and
repeat with `H3_PRESET_NEIGHBOR=1` in the privileged environment. The TCP
connect probe uses a 10 ms per-attempt timeout. The diagnostic series used
a separate one-second read timeout for the subsequent HTTP identity check.

Measurements: [normal discovery](cold.jsonl) and [preset neighbor](preset.jsonl).
