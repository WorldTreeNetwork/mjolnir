# Tasks

- [x] Host TAP checkout, fallback and refill: shipped in `ed251339`; host-only timings in [evidence/host-tap.md](evidence/host-tap.md).

- [x] Measure H1 and H2 on local KVM. See [guest boot evidence](evidence/guest-boot/results.md).
- [x] Test the vsock alternative on local KVM under the original 2% budget. See the [security checks and paired boot measurements](evidence/vsock/results.md).
- [ ] Reconcile the production transport contract with the vsock findings before implementation, including VMM identity across controller restart and bounded multi-key delivery.
- [ ] bun-microkernel `/init`: copy `/proc/net/pnp` to a regular `/etc/resolv.conf` when present; ship `/etc/hosts` with `localhost`; validate the vsock frame in the bootstrap child before execing Bun (in that repo, through its loop)
- [ ] Recipe `scripts/build-bun-microkernel.sh` and `just build-bun-microkernel`: pinned bun-microkernel commit, a hand-edited list of Bun releases with SHA-256 (one pin per version), `/init` and boot agent from source; writes `@base/bun-microkernel-<bun>-<date>` and `guest.json`; moves the alias; never overwrites a pin
- [ ] Amend ADR 0009: declared name `bun-microkernel`; catalog entries may declare a guest kind in `guest.json`
- [ ] Catalog listing (`mj bases`): show each base's kind, and the alias → pin for `bun-microkernel`
- [ ] Kind resolution: `guest.json` kind, else `linux`; `--kind bun-microkernel` with a base of another kind is an error
- [ ] `Deploy.Manifest`: parse `[guest]` (`base`, `files`) and the same keys in `[targets.<name>]`; a base not in the host catalog and a `start_command` outside `bun <file>` and `bun run <file>` are errors before the build
- [ ] `Deploy.BuildPlan`: carry the guest base and files
- [ ] `Deploy.Builder`: resolve alias → pin; after the last step copy the entry and `files` out of `/app`; pack the image; store it by hash over pin and files; record the pin on the release; report pin and size; reuse on a hash hit
- [ ] Pin selection by `runtime`: newest pin with that exact Bun version; no such pin fails listing the host's versions; an explicit pin with a different Bun fails naming both; `bun@latest` and ranges are refused
- [ ] `mj spawn`: `--runtime`, `--files` (repeatable), `--port`, `--env K=V` (repeatable) and `--path` for a base of kind `bun-microkernel`, packing from the local directory; `--target` reads `base`, `runtime`, `files`, `command`, `port`, `memory_mb`, `env`; `--dry-run` prints the image contents and command line. MCP `spawn_vm` takes the same fields
- [ ] `VM`: boot path for kind `bun_microkernel` beside `do_boot_unikernel`: pmem root with `discard_writes`, the pin's command line, `ip=` with the allocated address and the host's DNS servers, vsock with the one-shot environment listener
- [ ] Memory: default 128 MB and floor 64 MB for this kind on deploy, targets and spawn
- [ ] `VM.wait_for_agent`: accept `"agent":"boot"` as final for this kind; readiness also needs a TCP connect to the app port
- [ ] Secrets: implement the reviewed VMM identity, frame, escrow and single-use delivery contract; test cancellation, controller restart and redaction
- [ ] Restart: a microkernel service whose guest powers off is restarted by the existing policy; a crash loop backs off
- [ ] Core-scheduling cookie holder started with the application; test that a guest launch after it shows no extra kernel-entry delay
- [ ] Tests: catalog kind resolution; manifest, target and spawn parsing and refusals; builder packing, pinning and reuse; boot command line; vsock handoff lifecycle; readiness; Linux deploys and spawns unchanged
- [ ] Acceptance on Mjolnir host hardware: `bun-microkernel/examples/deploy-hello/test.sh deploy bun-microkernel` passes with and without `CHECK_SECRET=1`, and the same app reached through `mj spawn --base bun-microkernel`; transcript in `evidence/`
- [ ] Docs: a "Bun microkernel" section in the deploy docs, with the option table and the app constraints (single bundled entry, no shell, no exec, no persistent writes, glibc-only native code)

## Architecture review before implementation

- [x] Resolve the catalog exception, build-cache hit behavior, input validation and restart/secrets contracts in the [architecture review](reviews/2026-12-05-advise.md) (mjolnir-yzgm).
- [x] Fresh advise after preparation (original boot contract).
- [ ] Fresh advise after preparation (production vsock transport).
