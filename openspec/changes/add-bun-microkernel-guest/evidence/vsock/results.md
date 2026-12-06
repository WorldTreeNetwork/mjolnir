# Guest environment delivery over vsock

The experimental receiver runs in the child of guest PID 1 immediately before
it execs Bun. It connects to the host CID on port 5100. The existing boot agent
continues to serve readiness on port 5000 and does not inherit the value.
Each guest receives a fresh synthetic 256-bit value. The test service returns
only its SHA-256 digest. No operator or tenant credentials were used.

## Findings

Vsock passed the 2% median paired readiness-cost gate in all three runs.
In the independent 96-round repeat it was **5.48% faster than virtio-blk**
(95% block-bootstrap interval 1.12–8.39% faster). Its median paired cost
against a guest receiving no environment was −0.85%, with an interval from
−5.16% to +3.31%. The timing evidence supports a speedup over the device.
It cannot establish a hard 2% overhead ceiling across boots or hosts.

| Local KVM run | Paired rounds | Vsock vs no payload | Virtio-blk vs no payload | Vsock vs virtio-blk |
| --- | ---: | ---: | ---: | ---: |
| Default scheduling | 24 | +0.33% | +13.72% | −14.06% |
| Controlled | 48 | −1.96% | +3.82% | −7.34% |
| Independent controlled repeat | 96 | −0.85% | +4.95% | −5.48% |

Percentages are paired readiness-time changes. The repeat's unpaired
medians were 225.33 ms for the reference, 220.33 ms for vsock and 240.38 ms
for virtio-blk. The A/A reference comparison returned +0.35% in the repeat.
The unchanged reference varied substantially between individual boots.
All measurements and the block-bootstrap analysis are included here.

## Security checks on local KVM

| Check | Observed outcome |
| --- | --- |
| Same-UID process connects first on the host | SO_PEERCRED PID/UID check rejected the connection without sending any bytes. The intended Cloud Hypervisor process then received the frame. |
| Two guests start simultaneously with the same vsock CID | Each app returned the digest of its own independent fixture through its own TAP. Each host endpoint belonged to a private per-launch directory. |
| Missing endpoint, stalled sender, truncated frame, wrong length or invalid value | The bootstrap child exited with status 78 before executing Bun in all five cases. |
| Repeat delivery | The host closed and unlinked the listener before sending the first frame. The harness checked that the endpoint was gone. |
| Plaintext exposure | The vsock path creates no per-boot plaintext environment file or block device. The harness checked the VMM command line and guest serial output for the fixture value. |

The host still needs authorized access to durable escrow at each restart.
The app and privileged processes in its guest can still read the app environment.
The experiment covers a single bounded synthetic field. A production implementation
needs a bounded multi-key format, a trusted association between the VM's current
systemd scope and its live VMM process, and cleanup on cancellation or controller
restart. The prototype checks the PID of a directly launched child. This test
does not establish security equivalence for a production controller.

## Benchmark method

Time starts immediately before host transport setup and ends after a boot-agent
pong and a verified HTTP response from Bun. The unchanged reference, its A/A
repeat, vsock, and read-only virtio-blk all use the same guest image, service,
one vCPU, 128 MiB, TAP setup and boot-agent settings. Each four-round block
rotates the mode order so every mode occupies each position once. Reference
boots carry no environment payload. The 2% budget applies to the median of
paired percentage changes, rather than the ratio of separate medians.

The first experiment used normal scheduling and neighbor discovery. A follow-up
fixed the VMM's CPU affinity and seeded each TAP's neighbor entry outside the
timed interval to reduce variation common to all four modes. Both use synthetic
memory-resident data in the host harness, so they exclude production escrow
lookup time. Neither run upgrades the local controller.

## Reproduce

From this directory, with the guest checkout and its built ext4 image:

```sh
src=/path/to/bun-microkernel
work=$(mktemp -d)
bash build-image.sh "$src" "$work"
sudo unshare -n python3 measure.py "$src" "$work"
sudo cat "$work/samples.json" > samples-default.json
sudo env SPIKE_STATIC_NEIGHBOR=1 SPIKE_VMM_CPUS=4,6,8 SPIKE_BLOCKS=12 \
  unshare -n python3 measure.py "$src" "$work"
sudo cat "$work/samples.json" > samples-controlled.json
sudo env SPIKE_STATIC_NEIGHBOR=1 SPIKE_VMM_CPUS=4,6,8 SPIKE_BLOCKS=24 SPIKE_SEED=81 \
  unshare -n python3 measure.py "$src" "$work"
sudo cat "$work/samples.json" > samples-repeat.json
python3 summarize.py samples-*.json
```

Cloud Hypervisor v53.0. Guest source checkout `9fba95d` with local guest changes.
Source ext4 SHA-256 `9e2938be619c417e341d826eab78b4ec432a86ddfe8b81af93f23df5e9e47eed`.
