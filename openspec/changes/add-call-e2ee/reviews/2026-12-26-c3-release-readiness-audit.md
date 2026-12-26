# C3 call page: release readiness audit

**Verdict: not ready to ask the owner for a deploy.** The six server findings (R1 to R6) and F1 to F5 are fixed in code and accepted. What is missing is mostly delivery: no script can put the accepted page on a host, the documented socket path cannot work under the shipped systemd unit, and enabling the page makes the next ordinary deploy fail. The browser-run review of 2026-12-26 is a send-back, and Linux socket custody has no committed run.

Audited at `45f1f72b` (origin/main, 2026-12-26), then corrected for `ba506c46`, which landed while this was being written. Read-only: no build, host, browser, deploy or tracker action.

Evidence labels used below:

- **[ran]** I ran it for this audit.
- **[read]** I read the current code or committed receipt.
- **[inferred]** Follows from the code or systemd semantics. Not executed.

Two numbering schemes collide. "R1 to R6" here means the **server review findings**. The runtime packet (`proposal-2026-12-07-c3-runtime-packet.md`) also has runs called R1, R2 and R3; these are written **run R1 (browser)**, **run R2 (Linux custody)** and **run R3 (gateway to Bandit)**.

## 1. Findings R1 to R6 and F1 to F5

| Finding | Status | Fix | Accepted by | What remains |
|---|---|---|---|---|
| R1 exact origin and ingress | **Code fixed, runtime evidence partial** | `1220e7a6`, `3763ccfb`, `ade36dca`; ingress `eeccd11c`, gateway `bafaf4aa`, `41f27f46`, `6c2c5b80`; normalization `ffd3c10c`; custody test `a4adf41e` | Architecture `d29b586e`; gateway `5c0ab311`; normalization `7436a0ee`; wire evidence `cc0dc9d6`; custody test `5edc8754` | Runs R2 and R3, below |
| R2 packaging | **Fixed in the build script, not reachable from a deploy** | `bf2c5c93`, `decfe476`, F1 `6a2c7d0d`, F2 `1b7619fb` | `0b5bcb53` | Section 2 |
| R3 page bound to the release | **Fixed** | `decfe476`, build id `840604b6` | 47dd4bcc review; custody limits in the 1577fcdf review | Accepted limit: the compile-time load trusts a private, stable builder tree |
| R4 provenance | **Fixed** | `bf2c5c93`, F3 `1b7619fb`, tests `99e2ba21` | `0b5bcb53` | Full production pins exist only for darwin-aarch64, so only an Apple silicon Mac can produce a releasable artifact |
| R5 closed asset graph | **Fixed** | `595c2ea0`, `d9eb06ca`, final F4 repair `18c13cda` | `16983248`; refreshed artifact `1bc47fb8` accepted by `f78cf1ad` | None for the artifact |
| R6 dev/prod response parity | **Fixed** | `b00ba285`, `b3fb5b42`, `47dd4bcc`, F5 `3dd984ed` | `0b5bcb53` | Accepted exclusions: Date, Connection, Keep-Alive, parser-native 400s, gzip |

F1, F2, F3 and F5 are closed by `2026-12-06-c3-1577fcdf-review.md`. F4 is closed by `16983248` after several send-backs. No F finding lacks an accepting review. One disclosed residue: the page typecheck does not cover `vite.config.ts` or `hosted-loaders.mjs`, and it identifies the compiler by version string only.

**Checked against current code.** The source digest computed at HEAD is `6fcc0d651808d39fbf72fe6f235baabbf9a25e214aa6686edbdb0d9c0d58d018`, equal to the one in the accepted artifact, so that artifact is still ingestible **[ran]**. Between `16983248` and `dc784196`, the page, call, ingress and build files are unchanged; only `scripts/release_control.py` moved (+11 lines) **[ran]**. The two later commits touch only a review, the runtime packet and the run R3 script **[ran]**. `scripts/test_build_release_call_page.py`: 13 tests, 4 passed (the F1 refusals) and 9 skipped because no artifact is present **[ran]**. I did not rerun the Elixir or Node suites; their results are from committed receipts.

### What remains on R1: the runtime evidence

| Run | State | Needed |
|---|---|---|
| R2 Linux custody | The harness exists (`scripts/c3/r2-linux-custody.sh`). **No committed receipt.** The 2026-12-15 README says only "R2 was not re-run in this session"; `ingress-custody-gid/README.md` says the run is "still owed" | Run it and commit the output |
| R3 gateway to Bandit | 6 passed, rc=0 on 2026-12-15, against gateway tree `d14eac00`. Main is `03a379bd`. Two things differ: `7748f64d` adds `X-Forwarded-For` to the first request, on the call route too, and the lockfile moves the TLS libraries (`rustls` 0.23.36 to 0.23.48, `aws-lc-rs` 1.17.0 to 1.20.0). No run R3 case checks the new header on the Unix route. The pins moved in `ac4ffa8a`, which itself says "moving a pin is not a review" | Rerun on the current gateway, then review it. **Attempted 2026-12-26, not run** (`logs/c3-runtime/2026-12-26-main-gateway/README.md`) |
| R1 browser | rc=0 in Chromium 158 and Firefox 157 on 2026-12-15. **Independently reviewed 2026-12-26: SEND-BACK** (`2026-12-26-c3-r1-harness-review.md`, `45f1f72b`) | Repair the harness, rerun, re-review |

**The run host is unavailable.** `ba506c46` records that the Framework laptop was unreachable on all three addresses and last seen eight days earlier. The staged page, browsers, relay harness and relay TLS pair for these runs exist only there. All three runs wait for it, or for another Linux host to be set up.

The browser review keeps the execution evidence: both AudioWorklets ran, on both pages, in both engines, under normal page and relay trust. It rejects the harness as a gate. A green exit can hide missing cases, alternative URLs and missing failure signals. The logs that show exit codes are ignored by `.gitignore` (`*.log`) and exist only in the main checkout on this Mac. No product defect was found in that review.

### Task list state

`tasks.md` is out of date. Its "Current gate" section is dated 2026-12-06. C2 is accepted at code stage only; its full media acceptance is still open and overlaps item 9 below. C3, C4, C5, H1, H2, I1, I3 to I5 and A1 to A3 are unchecked.

## 2. From accepted artifact to a serving host

Accepted artifact: build `6f148e2777fde335c73b`, 17 assets, produced from `16983248`.

- Tar sha256: `c28b39ab8c261e09113415baa22b5388158852052856a97561b9e8bca557bee5`
- Provenance sha256: `322beef265c35491540cabc87a156d3e3d3d6f7f8572f1f7d1888c5fd83b8474`

| Step | State today |
|---|---|
| 1. Produce the artifact | **Scripted.** `clients/call-crypto/scripts/produce-artifact.sh`, Apple silicon only. On a Mac, `TMPDIR` must contain no symlink |
| 2. Keep the bytes | **Missing.** The tar is not in the repo and no durable location is recorded. I found none on this Mac by filename. A staged copy was recorded at `/var/tmp/c3-r1/stage/call` on the Framework laptop (not checked). It was reproduced byte for byte on 2026-12-15, so it is recoverable |
| 3. Copy it to the host | **Missing.** `scripts/deploy.sh` never mentions the call page, and its rsync excludes `/priv/call` through `.gitignore` |
| 4. Give path and digest to the build | **Missing.** `deploy.sh:88` starts `build-release.sh` in a `systemd-run` unit with no call variables |
| 5. Verify before compile | **Scripted and accepted.** `build-release.sh:32-61` stages against the separately supplied provenance digest, runs `check-page.py --require`, compiles, then compares the digest again. It cannot be reached through `deploy.sh` |
| 6. Bind and release | **Scripted.** `mix compile` embeds the page; `release_control.py` activates it |
| 7. Turn it on | **Manual and undocumented as a procedure.** Edit `/etc/mjolnir/env`, restart, add a gateway route |

**Default-off holds.** Every existing deploy path builds a release with no page and no listener, and starts normally while the call variables are unset **[read]**.

### Blocking gaps found in this audit

**G1. The documented socket paths fail under the real unit [inferred from code and systemd semantics].**
`systemd/mjolnir.service` sets `ProtectSystem=strict` and makes only `/run/mjolnir` writable under `/run` (lines 27, 29, 50).

- `/run/mjolnir-call/ingress.sock` (runbook table): the controller must create a directory in a read-only `/run`. Startup fails.
- `/run/mjolnir/call-ingress.sock` (older runbook text and `GATEWAY-UNIX.md:11`): Postgres recursively chowns that directory to `mjolnir_pg` (`lib/mjolnir/postgres/server.ex:196`; `config/prod.exs:25`). The custody check requires the directory to belong to the controller and refuses with `dir_unsafe`.
- A subdirectory of `/run/mjolnir` fails as `untrusted_ancestor`.

Likely fix: `RuntimeDirectory=mjolnir mjolnir-call`. systemd would create it as root, mode 0750, which `custody.ex` accepts. Runs R2 and R3 do not use this unit, so passing them would not reveal this. It needs a test under the unit's sandbox.

**G2. After enablement, the next ordinary deploy fails [inferred from code].**
`deploy.sh` builds a release without a page. `/etc/mjolnir/env` still enables the call origin, so `CallPage.require_page!` raises at `application.ex:19`. `release_control.py` retries for up to 24 checks or 300 seconds, then rolls back. The control plane is down meanwhile; the hypervisor processes are separate. The build-time refusal added for F1 does not help, because the build unit does not load `/etc/mjolnir/env`.

**G3. Rollback can fail too [inferred from code].**
Rollback restores the symlink and unit, not `/etc/mjolnir/env`. If the previous release has no page, it also refuses to start. Safe order: deploy a page-bearing release with the feature off, deploy a second one so that "previous" also has the page, then enable. Otherwise, unset the variables before any rollback. A manual `systemctl restart` after editing the environment has no automatic rollback at all.

**G4. A bad relay list is silent [read].**
`CallPage.relays/0` returns `[]` for missing or invalid `MJOLNIR_CALL_RELAYS`. The page is then served with `connect-src 'none'`, and startup succeeds. The user sees "This call page has no usable relay configured."

**G5. The page has not been shown working against the installed relay [read].**
All browser runs used a test relay harness. `edge-gateway-rollout.md` records the live relay as binary `1178ab38…57d2` (read 2026-11-29). `native/mjolnir_relay` has changed many times since. No receipt pairs this page with that binary.

**Effect of fixes on the artifact.** `check-page.py` hashes `page/`, `call/`, the root `*.ts` files, `build-page.sh` and `check-page.py`. Fixing G1 to G4 in the unit, Elixir and `deploy.sh` does **not** invalidate the accepted artifact. Any edit under `page/` or `call/`, including user-visible text in `page/copy.ts`, **does**, and needs a new artifact and an artifact review **[read]**.

## 3. The capture worker

**Recommendation: keep it, with `worker-src 'self'` unchanged.**

The pinned moq source is not in this checkout. I read it from the local Cargo git checkout `~/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522`, whose HEAD equals the pin `4a6f522483168ace392718d68b58a402533c897d`. Files under `js/publish/src/video/`: `processor.ts`, `capture-worker.ts`, `capture.ts`, `types.ts`. All **[read]**.

**What it is for.** It reads raw camera or screen frames where `MediaStreamTrackProcessor` (MSTP) exists only inside a worker. `capture.ts:121` creates a track processor as soon as a camera or screen track is set. `processor.ts:14-26` then chooses:

| Engine | How video is captured | Is the worker constructed? |
|---|---|---|
| Chromium | MSTP on the main thread | Never |
| Firefox 157 | The worker starts and reports `supported: false`; the page stops it and uses a hidden `<video>` with `requestVideoFrameCallback` | Yes, its top-level code runs. Its frame loop does not |
| Safari 18 and later | MSTP inside the worker. The track is transferred and frames are pulled one at a time | Yes. This is the real capture path |

The Firefox and Chromium rows match the 2026-12-15 browser records. The Safari row is from the source and its comments; nothing was run in Safari.

**Why not remove it.** If the file is missing or `worker-src` is `'none'`, moq raises an error and does not fall back. The Firefox negatives show `video_unavailable`. Removal would therefore break **Firefox video**, not only Safari, unless the pinned moq code were also changed.

| Choice | CSP | Accepted hashes |
|---|---|---|
| Keep | No change | No change. The worker stays `b9973e7e…` |
| Set `worker-src 'none'` only | Tighter | Build id unchanged, but the source digest, manifest and provenance change. Breaks Firefox video |
| Remove and patch moq to use the `<video>` path | Tighter | App chunk, build id, closure rules, policy checks, vectors, tar and provenance all change. New review round. Safari loses its native path |

The benefit of removal is small. The worker is same-origin, hash-listed and already in the accepted closed graph. The AudioWorklets are governed by `script-src`, so they do not justify `worker-src` either way.

**Tests that would exercise it:**

1. **Frame loop, natural path:** real Safari 18 or later on macOS, using the browser run's capture case under the served policy. Assert `ready` with `supported: true`, then `frame` messages and `video_live`. Whether Safari can open this page's WebTransport session is unverified.
2. **Cheap supplement:** Chromium with `window.MediaStreamTrackProcessor` hidden before page scripts, using the actual hosted worker and its three negatives. The browser review asks for this probe or for the cell to stay open. It depends on Chromium transferring the track to a worker, which I did not verify, and it does not prove natural selection.

If Safari is not supported in the first release, the frame loop is a stated gap, not a blocker. Firefox already depends on the worker file loading.

## 4. Rollout checklist

| Item | Decision or value | Documented? |
|---|---|---|
| Public hostname | Owner choice. A name outside `*.vm.worldtree.network` avoids sharing a site with guest-hosted content; that wildcard already has DNS and a certificate | **Missing** |
| DNS | Record pointing at the gateway | **Missing** |
| Certificate | Under an apex with `fallthrough = "none"`, adding the route also adds the name to the ACME request; `[[cert]]` is the bring-your-own option | General: `systemd/gateway.toml.example`. For the call host: **missing** |
| Gateway version | Must contain `bafaf4aa` or later. `deploy.sh` without `--gateway` does not update it. The installed version was not checked | **Missing** |
| Gateway route | `[[route]]` with `backend = "unix:…"` and `require_tls = true` | Partly: `spikes/c3-ingress/GATEWAY-UNIX.md`, with the unusable path (G1). A bad Unix route rejects the **whole** gateway config: a reload keeps the old table, but a restart would stop all sites |
| `MJOLNIR_CALL_ORIGIN` | `https://<host>` | Yes: `docs/runbooks/call-page-ingress.md` |
| `MJOLNIR_CALL_TLS_INGRESS_SOCKET` | Must match the route | Documented with paths that fail (G1) |
| `MJOLNIR_CALL_TLS_INGRESS_OWNER`, `_GROUP` | `0`, and the gid from `getent group mjolnir` | Yes: same runbook |
| `MJOLNIR_CALL_RELAYS` | One to four `https://host:port`, port required. Likely `https://media-relay.worldtree.network:443` | **Missing from the runbook** |
| `MJOLNIR_CALL_INGRESS_PEERS` | Leave unset; proxy mode is unsupported | Yes |
| Relay policy | Use the live relay unchanged, after a compatibility check (G5). Its certificate was recorded as valid to 2027-02-20 with a renewal timer | Relay: `docs/runbooks/edge-relay.md`. Pairing with this page: **missing** |
| Token limits | At most 3600 seconds by default; the call ends at expiry. The owner runs `mj relay token <room> <label> --json` once per person | Relay runbook. Call-owner guide: **missing** |
| Artifact transfer and digest | Section 2 | **Missing** |
| Enable order | Gateway binary; page-bearing release, twice; environment and restart; then route | **Missing** |
| Rollback | Remove the route, unset the call variables, restart, and only then roll back the release | **Missing**. The generic `application-releases.md` does not cover G3 |
| Post-enable checks | `/call` and every asset return 200 with the expected build id and headers; plain HTTP gives the fixed 404; `/api/*` on the call host gives 404; the API host still works; a two-person call in each supported browser | **Missing** |
| Ongoing monitoring | Add the call URL to `/etc/mjolnir/release-checks.json` only **after** enabling. The probe treats any status change as a regression | Generic only |

The runbook banner ("Not ready for gateway-backed activation") describes the withdrawn header-based design. Its "required before activation … none exist yet" list is also partly out of date.

## 5. Ordered remaining work

Sizes are planning estimates of effort, not measurements. They exclude waiting for a decision, a reviewer or a machine.

### Blocks a first protected-room release

| # | Work | Size | Type |
|---|---|---|---|
| 1 | Decide what the first release promises: ship the work-in-progress encryption profile or wait for the finished one; supported browsers; and **no participant removal or key change** (C4). Without C4, removing someone means ending the call and starting a new one | hours | Owner decision |
| 2 | Settle the page text to match. The current note covers browser history and trust in the site, but not the profile or the missing removal. If the text changes, produce and review a new artifact **before** items 7 to 9 | hours to a day | Build, review |
| 3 | Fix the socket directory (G1), correct both documents, and test startup under the unit's sandbox | hours | Build |
| 4 | Add artifact delivery to `deploy.sh`: artifact directory plus separate digest, copy, and pass to the build unit. Refuse **before activation** if the host has the call page enabled and the candidate or rollback target has no page (G2, G3). Tests | a day | Build |
| 5 | Refuse startup when the call page is enabled with a missing or invalid relay list (G4) | hours | Build |
| 6 | Independent review of 3 to 5 | hours | Review |
| 7 | Execute run R2 and rerun run R3 on the current gateway; commit sanitized logs and complete receipts; review both, including the gateway delta. **Waits for the Framework laptop** | a day | Build, review |
| 8 | Repair the browser harness per the 2026-12-26 send-back, rerun in both browsers, re-review. The rerun **waits for the Framework laptop**; the repair does not | days | Build, review |
| 9 | Finish the C3 product checks: the 60-second leak scan with its deliberate-leak control, Chromium and Firefox profile inspection, and one call with real camera, microphone and separate networks. This also covers the open media acceptance on C2. Include the installed relay binary (G5); testing against the production relay needs owner approval | a day | Build, review |
| 10 | Store the accepted artifact durably, with its digest held separately | hours | Build; owner picks the place |
| 11 | Write the rollout, rollback and post-enable procedure; remove the stale banner; refresh `tasks.md` | hours | Build, review |
| 12 | Choose hostname, DNS and certificate route, and confirm the relay list | hours | Owner decision |

Items 3, 4, 5, 11 and 12 and the repair half of 8 can start now, in parallel. Bringing the Framework laptop back online is an owner action that unblocks 7 and the rest of 8. Item 1 comes first for anything that touches the page.

After item 12 the owner can be asked to approve a deploy. **The shortest useful next step is items 1 and 3 to 5:** they settle the promise and close the gaps that would cause an outage.

### Can follow the first release

| Work | Size | Type |
|---|---|---|
| C4 key change and participant removal, with I3 | days | Build, review |
| Safari support and the worker frame loop | a day, if WebTransport works there | Build, review |
| Chromium probe of the hosted worker | hours | Build |
| Full production pins for a Linux artifact producer | a day | Build, review |
| Typecheck coverage of the build config, and a compiler digest | hours | Build |
| Native client: H1, H2, I5 | days | Build, review |
| I1, I4, C5 and A1 repeats | days | Build, review |

**One judgement for the owner.** A2 and A3 repeat, on the product, the captures showing that the relay sees no media or names. The existing proof is from the development harness, in Chromium. I list them as a follow-up only if the first release is a limited trial. If the page is announced publicly as end-to-end encrypted, do A2 and A3 first (a day, build and review).

## 6. Limits of this audit

- G1, G2 and G3 were found by reading. Nobody has reproduced them; items 3 and 4 should start with a failing test.
- I did not check any host. The installed gateway version, relay binary, certificates and `/etc/mjolnir/env` are unknown beyond dated documents.
- I did not examine the artifact bytes, only their receipts and the matching source digest.
- Section 3 on Safari comes from source reading only.
