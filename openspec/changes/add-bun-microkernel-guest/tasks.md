# Tasks

- [x] H3 gate decided 2026-12-08: median launch-to-ready under 250 ms gates acceptance; p95 is recorded and tracked, not gating. See [cold-boot measurements](evidence/h3/results.md).

- [x] Host TAP checkout, fallback and refill: shipped in `ed251339`; host-only timings in [evidence/host-tap.md](evidence/host-tap.md).

- [x] Measure H1 and H2 on local KVM. See [guest boot evidence](evidence/guest-boot/results.md).
- [x] Test the vsock alternative on local KVM under the original 2% budget. See the [security checks and paired boot measurements](evidence/vsock/results.md).
- [x] Reconcile the production transport contract with the vsock findings before implementation, including VMM identity across controller restart and bounded multi-key delivery.
- [x] bun-microkernel `/init`: copy `/proc/net/pnp` to a regular `/etc/resolv.conf` when present; ship `/etc/hosts` with `localhost`; validate the vsock frame in the bootstrap child before execing Bun (in that repo, through its loop)
- [x] Recipe `scripts/build-bun-microkernel.sh` and `just build-bun-microkernel`: pinned bun-microkernel commit, a hand-edited list of Bun releases with SHA-256 (one pin per version), `/init` and boot agent from source; writes `@base/bun-microkernel-<bun>-<date>` and `guest.json`; moves the alias; never overwrites a pin
- [x] Amend ADR 0009: declared name `bun-microkernel`; catalog entries may declare a guest kind in `guest.json`
- [x] Catalog listing (`mj bases`): show each base's kind, and the alias → pin for `bun-microkernel`
- [x] Kind resolution: `guest.json` kind, else `linux`; `--kind bun-microkernel` with a base of another kind is an error
- [x] `Deploy.Manifest`: parse `[guest]` (`base`, `files`) and the same keys in `[targets.<name>]`; a base not in the host catalog and a `start_command` outside `bun <file>` and `bun run <file>` are errors before the build
- [x] `Deploy.BuildPlan`: carry the guest base and files
- [x] `Deploy.Builder`: resolve alias → pin; after the last step copy the entry and `files` out of `/app`; pack the image; store it by hash over pin and files; record the pin on the release; report pin and size; reuse on a hash hit
- [x] Pin selection by `runtime`: newest pin with that exact Bun version; no such pin fails listing the host's versions; an explicit pin with a different Bun fails naming both; `bun@latest` and ranges are refused
- [x] `mj spawn`: `--runtime`, `--files` (repeatable), `--port`, `--env K=V` (repeatable) and `--path` for a base of kind `bun-microkernel`, packing from the local directory; `--target` reads `base`, `runtime`, `files`, `command`, `port`, `memory_mb`, `env`; `--dry-run` prints the image contents and command line. MCP `spawn_vm` takes the same fields
- [x] `VM`: boot path for kind `bun_microkernel` beside `do_boot_unikernel`: pmem root with `discard_writes`, the pin's command line, `ip=` with the allocated address and the host's DNS servers, vsock with the one-shot environment listener
- [x] Memory: default 128 MB and floor 64 MB for this kind on deploy, targets and spawn
- [x] `VM.wait_for_agent`: accept `"agent":"boot"` as final for this kind; readiness also needs a TCP connect to the app port
- [x] Secrets: implement the reviewed VMM identity, frame, escrow and single-use delivery contract; test cancellation, controller restart and redaction
- [x] Restart: a microkernel service whose guest powers off is restarted by the existing policy; a crash loop backs off
- [ ] Core-scheduling cookie holder started with the application; test that a guest launch after it shows no extra kernel-entry delay. Holder shipped in `c6efff1e`; the delay test is not done.
- [x] Tests: catalog kind resolution; manifest, target and spawn parsing and refusals; builder packing, pinning and reuse; boot command line; vsock handoff lifecycle; readiness; Linux deploys and spawns unchanged
- [x] Acceptance on Mjolnir host hardware: `bun-microkernel/examples/deploy-hello/test.sh deploy bun-microkernel` passes with and without `CHECK_SECRET=1`, and the same app reached through `mj spawn --base bun-microkernel`; transcript in `evidence/`. Passed on local KVM 2026-12-08, deploy readiness median 224 ms: [results](evidence/acceptance/results.md)
- [x] Docs: a "Bun microkernel" section in the deploy docs, with the option table and the app constraints (single bundled entry, no shell, no exec, no persistent writes, glibc-only native code)

## Architecture review before implementation

- [x] Resolve the catalog exception, build-cache hit behavior, input validation and restart/secrets contracts in the [architecture review](reviews/2026-12-05-advise.md) (mjolnir-yzgm).
- [x] Fresh advise after preparation (original boot contract).
- [x] Fresh advise after preparation (production vsock transport). Accepted at `fb9664e4` in `reviews/2026-12-06-vsock-v4-advise.md`. `reviews/2026-12-06-vsock-advise.md` is a send-back of `eedebb28`. `reviews/2026-12-06-vsock-readvise.md` is a send-back of `32fcd226`.
- [x] V1 Frame: In the `bun-microkernel-guest` delta, one wire layout. State whether the u16 count is inside the u32 body. Keep magic `MJE1`, body at most 65536, count 0–128, u16 key length, u32 value length, and rejection of a short or trailing body. Keys match `[A-Za-z_][A-Za-z0-9_]*`, are 1–128 bytes, and are distinct. Values are UTF-8 without NUL and may be empty or contain newlines and `=`. Name the reserved keys rejected before exec, including `BUN_APP`, `PATH`, `LD_PRELOAD`, `LD_LIBRARY_PATH`, and `LD_AUDIT`.
- [x] V2 Escrow: Before the listener is bound, persist the exact map for that boot (deploy secrets for the authorized owner and app, merged with target env, or the spawn `--env` map) in owner-scoped escrow outside `spawn_config` and outside the listener directory. Persist only the reference in spawn metadata. A cold retry reads that record. A missing, unreadable, or wrong-owner record fails the boot and does not send an empty frame unless the stored map is empty. Do not use `SecretEscrow`, `inject_secrets`, or `maybe_unlock_secrets/2`.
- [x] V3 Endpoint: Listen on `<vsock socket>_<port>`, the path Cloud Hypervisor dials for guest CID 2. A retry rebinds that path only after the previous VMM is confirmed dead, and unlinks a leftover socket only then. The new identity is a new pidfd of the API-socket peer (the `cloud-hypervisor` child in this instance's scope), not a free path, a new CID, or the scope MainPID. `VmmScope.wrapper/2` is bash.
- [x] V4 Freshness: In the `bun-microkernel-guest` delta, split an unfinished handoff from a new boot. A retry whose handoff did not finish reads the snapshot stored before that listener bind and does not re-resolve. A new boot, including a restart after the guest powers off and a redeploy, resolves the current authorized map into a new record before bind. Deploy's map is owner-and-app secrets with target env keys overriding. Spawn's map is the validated `--env` or target `env`, with no deploy-secrets merge. A missing, unreadable, or wrong-owner record still fails closed and still does not send the empty frame.

## Follow-on (not this change)

Tracked as beads, not boxes here: public URL through the gateway (`mjolnir-7gdm`) and
`bun-microkernel` as the default guest for Bun-compatible apps (`mjolnir-pzos`, requested
2026-12-08).
