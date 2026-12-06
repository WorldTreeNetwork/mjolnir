# Guest boot cost checks

H1 is **no-go** for the current read-only device and 2% readiness budget. H2
supports keeping the NIC and kernel IP configuration. H3 still needs a full
Mjolnir deploy of the reference service.

| Measurement | Reference median | Candidate median | Median paired change |
| --- | ---: | ---: | ---: |
| H1, launch to boot-agent pong and successful Bun HTTP response | 136.42 ms | 144.86 ms | +7.07 ms (+5.70%) |
| H2, launch to successful VM exit on the hello workload | 140.98 ms | 156.97 ms | +13.09 ms (+9.44%) |

Cloud Hypervisor v53.0 rejected the pmem option `readonly=on`. With
`discard_writes=on`, the synthetic environment record reached the guest,
but Linux BLKROGET on /dev/pmem1 returned 0. For virtio-blk with
`readonly=on`, BLKROGET on /dev/vda returned 1 in every measured boot.
Guest init opened the device, read and checked the synthetic record, set
the environment, and closed the device in a median 0.191 ms (max 0.330 ms).
The host verified the app saw the expected presence marker for each mode.

Both comparisons ran in isolated Linux network namespaces on this host,
one vCPU, 128 MiB, boot agent and vsock, a common private root image, and
the guest checkout's default initcall blacklist. The source root image
SHA-256 was `9e2938be619c417e341d826eab78b4ec432a86ddfe8b81af93f23df5e9e47eed`.
The test image added an init probe and a tiny Bun HTTP handler.
H1 used the same preconfigured TAP in both modes. H2 ran the same hello
workload with and without the TAP and static kernel IP configuration,
timed with pidfd exit notification. Each comparison alternated order,
discarded two warmup pairs and retained 18 pairs.

The isolated probe used the Bun project's median paired regression formula.
It did not run the full verified-improvement promotion suite or an A/A noise
calibration. These measurements cover this host and image. They do not
establish end-to-end deploy readiness. [Raw pairs](paired.csv)

The design's alternative is delivery over vsock before Bun starts. That
requires a guest-agent handoff and its own timing and correctness checks.
