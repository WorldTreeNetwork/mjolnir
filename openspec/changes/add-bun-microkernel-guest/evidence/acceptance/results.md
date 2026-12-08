# Hardware acceptance on local KVM

All three acceptance checks pass on the Framework laptop's own Mjolnir install
(`/opt/mjolnir`, release `c5811e27`), with the reference app
`bun-microkernel/examples/deploy-hello` on pin `bun-microkernel-1.4.5-20261208`.
Integrated readiness meets the H3 gate (median under 250 ms; p95 tracked).

| Check | Result | Transcript |
| --- | --- | --- |
| `sh test.sh deploy bun-microkernel` | all checks passed | [deploy-plain.txt](deploy-plain.txt) |
| `CHECK_SECRET=1 sh test.sh deploy bun-microkernel` | all checks passed, `APP_SECRET` seen by the app | [deploy-secret.txt](deploy-secret.txt) |
| `mj spawn --base bun-microkernel … --env APP_SECRET=…` then `check.ts … --secret` | all checks passed | [spawn.txt](spawn.txt) |

Each run reports `kind: "bun-microkernel"`, Bun 1.4.5, PID 1 `init` and a pmem
root, serves `public/hello.txt` from the image, and writes `/tmp`. The secret's
value was searched for and found in none of: these transcripts, VM state under
`/var/lib/mjolnir/state`, `/run/mjolnir`, deploy failure diagnostics, or the
controller journal.

## Readiness

| Path | Samples | Median | p95 | Maximum | Under 250 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| `mj deploy` redeploy, `service VM ready in` (Deploy.Runtime around `VM.spawn`) | 20 | 224 ms | 290 ms | 305 ms | 18 |
| Same redeploys, VM boot only (escrow through TCP ready) | 20 | 199.6 ms | 262.9 ms | 281.1 ms | 18 |
| `mj spawn`, VM boot only | 30 | 242.4 ms | 291.3 ms | 387.8 ms | 18 |

Raw samples: [deploy-ready.txt](deploy-ready.txt), [deploy-phases.txt](deploy-phases.txt),
[spawn-phases.txt](spawn-phases.txt). Unlike H3, the clock starts before host
preparation, so escrow, TAP creation and VMM launch are included. The deploy
series includes the old VM's cutover. The p95 is nearest rank. The laptop was
otherwise in use, and the series ran consecutively rather than interleaved.

Three defects found here held readiness at 0.6–27 s before they were fixed:

1. The boot agent pushes a `boot_status` (`agent_ready`) frame on every new vsock
   connection before it reads the ping. `Vsock.Protocol.read_json_response`
   returned it as the response, so pings failed until timing favoured the pong.
   It is now skipped like other unsolicited frames (`c5811e27`).
2. `wait_for_socket` slept 50 ms between checks for the VMM API socket. It now
   polls every 5 ms, which every guest kind benefits from.
3. Escrow (snapshot plus durable record, two fsyncs, about 18 ms) ran before TAP
   and VMM launch. It now runs beside them and is awaited before the listener
   binds, so the snapshot is still durable before bind. The KVM integration
   suite (7 tests: delivery, redaction, concurrent VMs, restart with rotation,
   adoption without re-arm, retry with the same snapshot, fail-fast) passes on
   this path.

[Before the escrow overlap](spawn-phases-before-escrow-overlap.txt) the spawn
median was 274.85 ms with no sample under 250 ms.

## Fixed during acceptance, outside the boot path

- `release_control.py` probed every live guest with `exec` during a controller
  cutover, which a microkernel guest refuses, so any controller deploy failed
  while a microkernel service ran. It now checks the guest's state and app port
  (`f16435c2`). A controller deploy with a live microkernel service then kept
  that guest running across the restart (uptime unbroken).
- The manifest's auto-prepended `mise install` installed nothing on
  `ubuntu-24.04`, because the app has no mise config. It now pins the declared
  runtime with `mise use -g` and links its binaries into `/usr/local/bin`.
- This laptop's `@base/ubuntu-24.04` predated mise and was rebuilt from the
  current recipe (old tree kept as `@snapshots/ubuntu-24.04-pre-rebuild-20261208`).
  The reference manifest now names `base_image = "ubuntu-24.04"`, because the
  build default `deploy-node-bun` is retired (mjolnir-b0gb.2) and absent here.

## Not covered here

- The deploy URL is `http://<guest_ip>:<port>`, which only the host can reach.
  The guest runs no Iroh, so there is no gateway ticket. Public routing is a
  follow-on.
- The core-scheduling cookie holder starts with the application, but the
  kernel-entry delay of a first launch was not measured.
- Production server acceptance (`45.76.77.97`) was not run.
