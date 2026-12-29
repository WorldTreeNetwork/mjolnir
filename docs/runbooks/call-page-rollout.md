# Call page rollout on the production host (manual, staged)

**Status: executed on production on 2026-12-26.** Stages 1 to 5 and Stage 6 steps 1 to 7 passed; the page has been
enabled at `https://call.worldtree.network/call` since 18:20 UTC. Stage 6 step 8 (the two-person call) has not passed:
see `clients/call-crypto/logs/prod-call/2026-12-26.md`. Section 1 describes the host as it was before the rollout.
Differences from the text as run: the first Stage 1 activation hit a `TimeoutError` in its guest check and passed on a
second attempt; the `fractal1` route and its release check were removed the same day; the open-transaction check in
Stage 4 did not run because of a quoting error in the operator's shell.
Gateway certificates changed on 2026-12-29. Sentences below that say a failed ACME order, or a name the certificate does not cover, makes the next `mjolnir-gateway` restart exit describe the binary from before that date. Current issuance, the pin, and rollback are in `docs/runbooks/application-releases.md`. The certificate table in section 1 is the host as read on 2026-12-26.

The host was only read (2026-12-26). This is a hand-run procedure for `call.worldtree.network`
on `root@45.76.77.97`. It adds no product code and no deploy automation: two automated delivery
paths were built and reverted (`c843c720`). Three helper scripts live in the appendices; each was
run against test cases, listed with its results.

Marks on commands:

- **[CHANGES PRODUCTION]** changes state on the host or in DNS or at the certificate authority.
- **[TRANSIENT]** starts a short-lived process on the host (a transient systemd unit) that binds
  nothing and writes nothing outside the private work directory.
- No mark: reads only, or writes only under `/root/call-rollout` on the host or `$TOOLS` on the Mac.

Evidence labels: **[read]** read from code, a file or a host journal; **[run]** a command run for
this document (locally, or read-only on the host); **[inferred]** follows from code or systemd
semantics and was not executed.

The goal, as the owner set it: get the page onto production so it can be tested for real, with
ordinary deploy risk accepted. The bar is that **no step can leave the controller or the gateway
down without a written way back**. Every stage names its way back, and appendix R works without
the API.

Related: `docs/runbooks/call-page-ingress.md` (contract; its socket paths are out of date, see
section 2), `docs/runbooks/application-releases.md`, `docs/runbooks/edge-relay.md`, the review
this revision answers (`openspec/changes/add-call-e2ee/reviews/2026-12-26-call-rollout-runbook-review.md`).

## 0. The review's 15 findings and where each is handled

| # | Finding | Handling | Where |
|---|---|---|---|
| 1 | Stages 1–3 and the downgrade need a recovery path that works without the API | **Fixed** | Appendix R (exact root commands). Each stage saves the physical tree path first (`save_once`, `record_release`, steps 1c, 2d, 3) |
| 2 | An exclusive window | **Fixed in part, rest accepted** | Section 4.7: package upgrades held (`upgrades_hold`), the activation lock held during stage 4, build units checked, gateway inputs hashed before and after validation. What cannot be frozen without code is risk A2 |
| 3 | Permanent hostname collision path | **Accepted risk** | Risk A1, with detection and recovery. The collision facts are in section 2.2 |
| 4 | The gateway helper approved unstartable merges | **Fixed** | Appendix A is replaced by `gw-loader-check.sh`, which asks the installed gateway binary. All of the reviewer's false passes now fail (appendix A, cases r1–r7b) |
| 5 | Route publish and restore | **Fixed** | Stage 5: `route_prepare`, `route_publish` (unused name, atomic link, fresh journal cursor, positive confirmation, automatic withdrawal on doubt), `withdraw-route.sh` (works with the gateway down), `route_gone` |
| 6 | The environment edit can strand or overwrite | **Fixed; one part accepted** | Stage 4: per-attempt directory, grammar check, mandatory `env_validate`, recompare before the atomic rename, `restore-env.sh` that compares before it restarts, optional timed restore. No automatic rollback remains: risk A4 |
| 7 | Unproved downgrade to `79bfc50e` | **Rule written; test not done (accepted)** | Section 2.6 (the rule), `downgrade_gate` (run read-only on the host today: allowed), section 7. No two-direction test: risk A3 |
| 8 | Checks that pass with a broken service | **Fixed** | `after_restart` (bounded, explicit failure, release stamp, no restart loop, Postgres required, VM set), `health` (operator socket only), `sites` (fails on any fetch error), bracketed socket probe in step 4f |
| 9 | Artifact path trusted too early | **Fixed** | `call_inputs` validates typed values before any path is built (4.4, 4.6); the transfer in step 2b is one chain with a fixed file list; the manual deploy appendix is removed |
| 10 | Lost rollback target | **Fixed** | `release-0-baseline`, `release-1`, `release-2`, `release-3` are written once each by `record_release` from the evidence directory the deploy printed, never from "the newest" |
| 11 | Later deploys not kept safe | **Fixed in part, rest accepted** | The forwarding change landed (`83ee570b`). Section 8 gives the one deploy procedure for an enabled host and the checks after it. Nothing enforces it: risk A5 |
| 12 | The verifier certified wrong evidence | **Fixed** | Appendix B is replaced. The reviewer's false passes now fail, also under `python3 -O` (cases r1–r4b) |
| 13 | A failed call would be misdiagnosed | **Fixed** | Step 6.8 follows the page's real admission flow; the relay list is checked against the browser parser (4.5) and the controller's parser (`env_validate`, step 4c) |
| 14 | Withdrawal leaves a different host | **Fixed** | Section 6 is feature withdrawal only and lists what remains. Section 7 is host restoration |
| 15 | Clean checkout procedure, narrower forwarding scope | **Fixed** | 4.2 and 4.5. `deploy.sh` at `83ee570b` validated the call variables for every operation; it now does so only when it builds the controller (4.2) |

## 1. What the host looks like today

Host `root@45.76.77.97`, read 2026-12-26 between 15:40 and 17:00 UTC.

| Fact | Value | Label |
|---|---|---|
| Active controller release | `/opt/mjolnir-releases/79bfc50e07cd-20261206T205410Z-3543440`; the last five activations are all `verified` | read |
| Controller source | `79bfc50e` is **not on `main`**. It is the tip of `origin/catalog-mount-prefixes`: `801958b5` plus one commit (`MJOLNIR_ALLOWED_MOUNT_PREFIXES`, 16 lines in `config/`). `main` is 288 commits ahead of `801958b5` (at `1dbd0c25`) and does not have that commit. The production release has no call code | run (`git merge-base --is-ancestor`, `git rev-list --count`) |
| Controller unit | Installed unit equals the active release's copy; no drop-ins; `RuntimeDirectory=mjolnir`; `Restart=always`, `RestartSec=5`, start limit 5 in 60 s; `EnvironmentFile=/etc/mjolnir/env` | read |
| `/etc/mjolnir/env` | `0600 root`, 40 lines, 18 assignments, all plain `NAME=value` (`env_grammar`'s rule matches every line), ends with a newline. No `MJOLNIR_CALL_*`, no `MJOLNIR_TAP_POOL_SIZE`. It sets `MJOLNIR_ALLOWED_MOUNT_PREFIXES` (two entries) | run (names and counts only) |
| Operator socket | `/run/mjolnir/operator.sock`, `srw------- root`. `/run/mjolnir` is `mjolnir_pg 0750`. `/run/mjolnir-call` does not exist | run |
| Guests | 27 state records, all `intent: running`; guest kind absent (24) or `linux` (3); no record and no registry entry carries a microkernel field. 27 hypervisor processes. One record uses `extra_mounts` | run (counts only) |
| Installed gateway | `/usr/local/bin/mjolnir-gateway`, sha256 `b98e4a9fdc9319e2aa3b59808b54941f9db8cd3332db3191534b5cd302b0b8d3`. The running process executes that file (same digest through `/proc/<pid>/exe`). Its source tree `03a379bd1005bb0a31867ccf8f5594f7ddb0d0c8` is the gateway tree on `main`. It has the Unix backend and no check-only command | run, read |
| Gateway service | Active since 2026-12-25 06:07:56 UTC, no restarts since. `User=mjolnir` (uid 999, gid 988). `ExecReload=/bin/kill -HUP $MAINPID`. `Restart=on-failure`, start limit 5 in 60 s. No `GATEWAY_CONFIG` or `GATEWAY_CONFIG_D` in its environment, so it reads the default paths in TOML mode | run |
| Gateway configuration | Base `/etc/mjolnir/gateway.toml` (7 routes, 1 alias, 25 `[[cert]]`) plus `/etc/mjolnir/gateway.d/{apps,catalog,dreamcatcher,iroh-relay}.toml` (15, 1, 1, 2 routes). Ten `apps.toml.bak-*` files are ignored (the extension is not `toml`). No hidden file, no link. Running table: 11 apexes, 26 routes. Reloads today at 01:23, 08:12, 08:19 and 17:00 UTC, each ending in a 26-route table; no failed reload in the 24 h read at 16:20 UTC | run |
| `worldtree.network` in the gateway | A `[[domain]]` with `fallthrough = "none"`. Routes under it: `catalog`, `conduit`, `edge`, `iroh-relay`, `mimir`. At least seven `[[cert]]` entries under it already (for example `conduit.worldtree.network`) | read |
| Certificates | `[acme].domains` is explicit: `*.vm.worldtree.network`, `vm.worldtree.network`, `worldtree.network`, `mimir.worldtree.network` (DNS-01, expires 2027-02-15). Every other name has a `[[cert]]` entry. `mjolnir-cert-renew.timer` runs daily near 00:03 UTC; at 00:10 today it re-issued one certificate, rewrote `gateway.toml` and reloaded | read |
| `call.worldtree.network` today | Resolves to `45.76.77.97`. `http://` and `https://…/call` answer `307` to `https://park.worldtree.network/?from=call.worldtree.network`. The certificate served is the primary one, which does not cover the name. `http://…/.well-known/acme-challenge/probe` answers `404` (the gateway serves the challenge path itself). No route, alias, certificate, app domain or site alias mentions `call` | run (from the Mac and on the host) |
| Relay | `mjolnir-relay` on UDP 443, `MJOLNIR_RELAY_HOST=media-relay.worldtree.network`, certificate to 2027-02-20, built from `ca61ceba3256`. Same moq pin as the page (`4a6f52248…`). Never run together with this page | read (earlier today) |
| Package upgrades | See section 2.7 | run |
| Headroom | 8 CPUs, load about 3; 14.6 GiB RAM available; **swap full (8191 of 8191 MiB)**; `/` 89% used, 23 GiB free; 21 release trees of about 290 MiB | run |
| Last deploy timing | 2026-12-06: build 2 min 11 s, activation 45 s; unit down 5 s, API away 13 s | read (journal) |
| Tools on the host | systemd 255, python 3.12.3, `tmux`, `flock`, `setpriv`, `systemd-run`, `curl`, `openssl`, `psql`, `pg_isready` | run |
| `/root/call-rollout` | **Already exists**: a `baseline/` directory (files `http`, `release`, `sha256`, `vmm-pids`) was created at 16:41 UTC today by someone following the previous version of this runbook. Step 4.6 moves it aside | run |

Consequences:

1. **No gateway deploy is needed.** The installed binary has the Unix backend and is the `main`
   gateway source. The one step that restarts every site is not part of this procedure.
2. **Stage 1 is a catch-up of about 290 commits**, not a call change, and it would silently drop a
   production setting unless the prerequisite in 4.2 is done first.
3. **The call name answers today** (a redirect to the parking site). That answer, recorded just
   before the route is published, is what "withdrawn" looks like afterwards. It is not a fixed 400.

## 2. Decisions built into this procedure

### 2.1 Hostname: `call.worldtree.network`

The owner created the record (`A` to `45.76.77.97`, DNS only) **[run: `dig`]**. Everything below is
written for this name. The route is `apex = "worldtree.network"`, `subdomain = "call"`. It is the
same browser site as all other `worldtree.network` content (risk A9).

### 2.2 Can anything else claim the name?

- The controller's route generator (`lib/mjolnir/gateway/routes.ex`) **can** emit a route for
  `(worldtree.network, call)`: `worldtree.network` is in `:gateway_apexes` (`config/config.exs`)
  **[read]**.
- It does so only when an app's **custom domain** is exactly `call.worldtree.network`. A custom
  domain is set by `X-Domain` on an app's first deploy or by `PUT /api/apps/:app/domain`, which
  needs the `vms:spawn` scope and ownership of that app. The compile-time list
  `:gateway_extra_domains` is the only other source **[read]**.
- An app merely **named** `call` cannot claim it. App names never become routes; app URLs are
  `https://<id>-<port>.vm.worldtree.network` **[read]**.
- Today nothing uses the label: no route, alias or certificate in the base file or any drop-in;
  none of the 21 registry entries has it as custom domain; the Sites alias index (six names) does
  not have it **[run]**.
- Nothing in code reserves it. If someone binds it later, the gateway's next reload fails and
  keeps the old table, later route changes are not applied, and the next gateway restart exits
  for every site. This is risk A1.

### 2.3 Certificate: a `[[cert]]` entry, issued by the existing named-host path

Adding a route does not add a certificate: `[acme].domains` is explicit **[read]**. Two ways exist.

| | `[[cert]]` through `Mjolnir.API.Certs.issue/2` (chosen) | Add the name to `[acme].domains` |
|---|---|---|
| Challenge | HTTP-01. The running gateway serves `/.well-known/acme-challenge/` on both listeners before routing, so it works before and after the route exists **[read: `main.rs` `try_serve_http01`; run: the probe answers 404 today]** | DNS-01 through Cloudflare, one order for all five names |
| What changes on disk | PEM files under `/etc/mjolnir/certs/call.worldtree.network/` (owner `mjolnir`, key `0600`), one `[[cert]]` block appended to the base `gateway.toml` (atomic write), then a reload **[read: `lib/mjolnir/gateway/certs.ex`]** | One string in `[acme].domains` |
| At **reload** | The per-name certificates are re-read and swapped (`cert.sni_reloaded`). A bad file is skipped with `cert.sni_skip`; nothing else is affected **[read: `main.rs:2236`, `build_extra_cert_map`]** | The primary certificate no longer covers the list, so a new order starts in a background task. On failure the old certificate keeps serving **[read: `acme.rs`]** |
| At **restart** | Per-name certificates load after the primary one; a bad one is skipped, never fatal **[read]** | Issuance is awaited before the listeners open. **If it fails, the gateway exits, for every site**, and systemd retries into the start limit and the authority's rate limits **[read: `main.rs`, `load_or_issue(...).await?`]** |
| If issuance fails | Nothing is installed. The call name keeps the wrong certificate; every other site is untouched | Every gateway restart depends on a successful five-name order until one succeeds |
| Renewal | The daily `mjolnir-cert-renew.timer` renews one due `[[cert]]` per day, 30 days before expiry **[read: `renew_due/1`]** | With the primary certificate |

**Chosen: `[[cert]]`.** Its worst case is confined to the call name. It is also what the host
already does for at least seven names under this apex. The public route `POST /api/certs/issue` refuses
this name (`name_not_found`: it is neither an app domain nor a site alias) **[read]**, so the
function is called through `rpc` (stage C). `domain: false` because `worldtree.network` is already
a `[[domain]]`.

### 2.4 Socket path, order, route file

**Socket path.** `/run/mjolnir-call/ingress.sock`. The unit line
`RuntimeDirectory=mjolnir mjolnir-call` landed as `a110390c` **[read]**. systemd creates
`/run/mjolnir-call` as `root:root 0750` before the controller starts and removes it when the unit
stops. Owner must be `0` and group `988`; any other owner stops the controller at start
(`dir_unsafe`) **[inferred from `custody.ex`]**. The unit file is replaced by every activation, so
a hand edit of the installed unit would be lost.

**Order.** Catch-up release; page-bearing release with the feature off; optionally a second one;
certificate; environment and restart; route. Why each way back works:

- Until the environment is edited, every release starts: the call surface is off by default.
- `79bfc50e` has no call code and ignores the call variables **[read: no `Mjolnir.CallPage` there]**.
- A release from `main` **without** a page refuses to start while the variables are set
  (`application.ex:19`, `Mjolnir.CallPage.require_page!/0`) **[read]**.

**Route file.** Its own drop-in, `/etc/mjolnir/gateway.d/call.toml`: the base file is rewritten by
certificate tooling and `apps.toml` is generated.

**Deploy flags.** `--app-only`: controller only. `just deploy` passes `--agent` and rebuilds the
guest agent (26 minutes warm, over an hour cold); do not use it here.

### 2.5 Route validation: the real loader, on a frozen copy

The installed gateway has no parse-only mode. `gw-loader-check.sh` (appendix A) copies the base
file and the whole drop-in directory to a private directory and starts **the installed binary** on
the copy in a transient unit: the gateway's user, an empty network namespace, no capabilities, and
`STATE_DIRECTORY=/dev/null`.

Why that is sound **[read: `native/mjolnir_gateway/src/main.rs`, startup order]**: the binary
parses its arguments, loads and validates the configuration (and exits 1 with
`config load failed` if it is rejected), logs `config.loaded`, `gateway.startup` and one
`route.configured` line per route, and only then calls `create_dir_all($STATE_DIRECTORY/acme)`.
With `/dev/null` that call fails (`Error: Os { code: 20, … NotADirectory }`) and the process
exits. Before that point it binds no listener, writes no file, does not read the Cloudflare token
and makes no network call. The script requires that exact stop line and refuses any log that
shows a listener, ACME or Iroh line.

**[run]** against a gateway built from the same source tree as the installed binary, on this Mac,
without systemd (`GW_RUNNER=direct`): 37 of 37 cases, including every false pass the reviewer
found. **[inferred, not run]**: the `systemd-run` branch. Its first run on the host is step 4.6c,
in `absent` mode, where it must reproduce the route and apex counts the running gateway logged.
It fails closed: a missing stop line, missing debug lines or any skipped drop-in is a FAIL.

What it does **not** prove: that listeners bind, that the ACME cache covers `[acme].domains`
(unchanged by this procedure), or that `[[cert]]` files load. Stage C checks the certificate
files separately.

### 2.6 When going back to `79bfc50e` is allowed

Compared with `801958b5`, `main` adds bun-microkernel guests (new record fields `kind`,
`image_path`, `guest_pin`, `boot_cmdline`; new registry fields `guest_kind`, `image_path`,
`image_digest`, `guest_pin`), the TAP pool, and the call configuration. There is no database
migration and `lib/mjolnir/state_store.ex` is unchanged **[run: `git diff`]**. The old release
treats a microkernel record as a rootfs guest: its reconcile takes the missing-rootfs failure
path and repeated failures can retire the guest **[read, as in the review]**.

**The rule.**

- Going back to `79bfc50e…` is **allowed** while `downgrade_gate` prints `OK`: no state record has
  a guest kind other than absent or `linux`, and no record or registry entry carries a
  microkernel field. Today it is allowed: 27 records, none of that kind **[run on the host,
  read-only]**.
- Once the gate prints `FAIL`, do **not** go back. Recover by staying on the newer release with
  calls off (section 6), or on another newer tree (appendix R).
- What makes it unsafe: anyone spawning or deploying a microkernel guest after stage 1. Nothing
  else in the diff writes state the old release misreads.
- The call variables do not matter to `79bfc50e`: it ignores them. Remove the route first anyway,
  because the old release has no listener and the page would answer 502.

No test in both directions on representative state was done (risk A3).

### 2.7 Package upgrades restart these services

Read from the host **[run]**:

- `unattended-upgrades` installs from the distribution, `-security` and the two ESM origins. No
  package is excluded. No automatic reboot is configured.
- `needrestart` 3.6 is hooked into `dpkg` (`DPkg::Post-Invoke`) with no override in
  `/etc/needrestart/conf.d/`. When an upgrade replaces a library a service has loaded, the
  service is restarted **[inferred from the hook and the timing below]**.
- `apt-daily-upgrade.timer`: `OnCalendar=*-*-* 6:00`, `RandomizedDelaySec=60m`, `Persistent=true`.
  Last run 2026-12-26 06:52 UTC, next 2026-12-27 06:08 UTC. `apt-daily.timer` only downloads.
- Observed: 2026-12-25 `libc6` was upgraded at 06:07:09–06:07:33 UTC; at 06:07:50–57 systemd
  restarted `mjolnir-blob-door`, `mjolnir-gateway`, `mjolnir-redis`, `mjolnir-relay` and `mjolnir`
  (controller down 5 s). Also 2026-12-10 06:33 and 2026-12-13 06:04 (gateway).
- `unattended-upgrades.service` is always running as an idle shutdown helper, so counting
  processes named `unattended-upgr…` can never give zero. The old precondition did that.

**Smallest hold for a stage:** `upgrades_hold` stops `apt-daily-upgrade.timer` after checking that
no upgrade run and no package tool is active. `upgrades_release` starts it again. Because the
timer is persistent, a run that was missed while it was stopped starts right at release
**[inferred]**; release it when a restart of these services is tolerable. A standing fix (a
needrestart override that excludes the `mjolnir*` units) is the owner's decision and not part of
this procedure.

## 3. Risks the owner accepts

Each is something this procedure does not remove, because removing it needs product code or
because it is ordinary deploy risk. Each has a way to notice it and a way back.

| | Risk, in plain words | How you notice | Way back |
|---|---|---|---|
| A1 | **The hostname is not reserved in code.** Anyone who owns an app and may deploy can bind `call.worldtree.network` as that app's custom domain. The gateway then refuses its next reload and keeps the old table; later route changes are silently not applied; **the next gateway restart, including an unattended one, takes every site down** | `gwlog --since -1d \| grep -c 'config reload failed'` is not 0 (run it daily and after any app deploy that binds a domain). `bash $W/gw-loader-check.sh present …` fails (run it before any planned gateway restart) | Gateway up: `PUT /api/apps/<app>/domain` away from the name, or withdraw the call route (section 6 step 1), then confirm with `gw-loader-check.sh`. Gateway down: appendix R.5 |
| A2 | **Some writers cannot be frozen.** The controller rewrites `apps.toml` on VM events, the certificate timer rewrites `gateway.toml` near 00:03 UTC, and other people can deploy apps. A stage can therefore race one of them | Stage 5 hashes every gateway input before and after validation and refuses to publish on a difference. `record_release` refuses evidence that is not this deploy's | Start a new attempt. Keep stage 5 away from 23:45–00:30 UTC |
| A3 | **Going back to `79bfc50e` was not tested** in both directions. The rule in 2.6 comes from reading the diff | `downgrade_gate` | If it fails: stay on the newer release with calls off |
| A4 | **Stage 4 has no automatic rollback.** If the controller does not start with the new environment, the API and tenant Postgres are down until the restore runs. VMs keep running. If the SSH session drops at that moment, they stay down until you reconnect, unless the timed restore (step 4d) was armed | `after_restart` prints FAIL within 150 s | `bash $ATT/restore-env.sh` (one command, absolute paths, valid after a reconnect) |
| A5 | **Nothing enforces page-bearing deploys while the page is enabled.** A controller deploy without the three variables builds a release that refuses to start; activation then waits up to 300 s and rolls back, with the API and tenant Postgres down meanwhile. `just restart` bypasses activation | The deploy output says `this release embeds no call page`; the deploy exits nonzero | Activation rolls back by itself. Use the procedure in section 8 |
| A6 | **Two mechanisms run on the host for the first time during the rollout:** the loader check's transient unit (step 4.6c) and the environment validation's transient unit (step 4c). Both were tested here without systemd | Both fail closed: without the exact expected last line they print FAIL and the stage stops | Nothing to undo: neither changes state |
| A7 | **The page has never met the installed relay.** Same moq pin on both sides is the only prior evidence | Step 6.8 | The page can stay on or be withdrawn; nothing else is affected |
| A8 | **Stage 1 is a large unrelated change**: about 290 commits, new guest and TAP-pool code that has never run on this host, sidecars from 2026-12-06 left as they are | Activation's own guest and site checks; `after_restart` | Automatic rollback; by hand, the guarded activation in step 1e or appendix R |
| A9 | **Same site as other `worldtree.network` content.** Content on a sibling name is same-site to the call page | — | Move to a separate domain before a public announcement |
| A10 | **Memory.** Swap is full and a build may use 4 GiB | `free -m` before each deploy | Postpone |
| A11 | **Evidence still owed** from the readiness audit: run R2 has no receipt; run R3 has none for the installed binary; the browser harness review is a send-back (section 9) | — | The owner's decision to deploy before them |
| A12 | **Already there before this work:** `/etc/mjolnir` and `/var/lib/mjolnir` are owned by `mjolnir`, the gateway's user. That user can replace files in them, including the controller's environment file and the artifact directory's parent | The build compares the artifact with a separately held digest; `env_install` compares the live file with the saved one | Outside the call work |
| A13 | **Certificate.** Issuance depends on Let's Encrypt reaching port 80. Renewal later rewrites the base gateway file once per period | Stage C checks; `cert.sni_skip` in the gateway journal | The call name shows a certificate error; nothing else is affected |
| A14 | **`/root/call-rollout` holds copies of the environment file** (secrets), mode `0600` in a `0700` directory | — | Remove the attempt directories when the rollout is settled (section 7) |

## 4. Inputs, prerequisites, preparation

### 4.1 Owner decisions

1. The relay list. One to four `https://name:port`, lowercase, port required, joined by commas,
   no spaces. Expected: `https://media-relay.worldtree.network:443`.
2. The artifact and its acceptance record (4.3): build id, provenance sha256, asset count.
3. Whether `79bfc50e` is merged into `main` before stage 1 (4.2).
4. Fresh protected backups of the tenant databases and `/etc/mjolnir`, with an off-host copy, as
   `docs/runbooks/application-releases.md` asks before a production controller restart. Write
   down who to call and where that copy is; appendix R ends there.
5. A window for each stage (4.7). Stages 1 to 3 and C can be days apart. Do 4, 5 and 6 in one
   sitting.
6. Tell anyone else who can deploy that controller deploys are closed during a stage.

### 4.2 Repository prerequisites

Landed on `main` **[read: `git log`]**:

- `0e0c8d9d` — `mint` 1.12.1, `plug` 1.21.0, `postgrex` 0.23.1. The dependency audit reports no
  finding with it **[run today: `MIX_ENV=prod mix deps.get --check-locked` rc 0, `mix hex.audit`
  rc 0, 0 SARIF results, Hex 2.6.0]**.
- `a110390c` — `RuntimeDirectory=mjolnir mjolnir-call`.
- `83ee570b` — `scripts/deploy.sh` hands `MJOLNIR_CALL_ARTIFACT`, `MJOLNIR_CALL_ARTIFACT_SHA256`
  and `MJOLNIR_REQUIRE_CALL_PAGE` to the build unit. `bash scripts/deploy_test.sh -v`: 27 tests
  pass **[run]**.

**Behaviour of `deploy.sh` to know.** It checks those three variables, before any connection,
only when the deploy builds the controller **[run: `scripts/deploy_test.sh`]**:

| Operation | Builds the controller | The three variables |
|---|---|---|
| no flag, `--app-only`, `--agent`, `--rootfs`, `--runner`, anything with `--full` | Yes | Checked: incomplete or invalid values are refused |
| `--gateway`, `--relay`, or both, without `--full` | No | Ignored |

`--runner` builds and activates the controller too, so on an enabled host it must carry the artifact.
At `83ee570b` the check ran for every operation, and gateway and relay deploys had to clear the
variables with `env -u`. That is no longer needed.

**Not landed, and needed before stage 1: `79bfc50e`.** Production runs a commit `main` does not
have. It makes `MJOLNIR_ALLOWED_MOUNT_PREFIXES` set `:allowed_mount_prefixes` at runtime. On
`main` that list is `[]` (`config/config.exs:219`) and the variable is ignored **[read]**. After
stage 1 without it:

- an API spawn with `extra_mounts` is refused (`extra_mounts disabled`) **[read: `router.ex`
  `validate_mount_path`]**;
- running VMs are not affected, and a resume does not re-check **[read]**. One running VM uses
  such mounts today **[run]**.

It merges into `main` without conflict **[run: `git merge-tree --write-tree HEAD 79bfc50e`]**.
The merge is the owner's to make; this document changes no code. If stage 1 is run without it,
that is a known regression, not a surprise.

Also new with `main`: `MJOLNIR_TAP_POOL_SIZE` is unset on the host, so the default of 4 applies
(a value outside 0–64 would stop the controller at start) **[read: `config/runtime.exs`]**.

### 4.3 The page artifact (parameter)

The artifact is a parameter of this runbook:

- `ART`: the directory `produce-artifact.sh` wrote. Exactly four files:
  `call-page-<build_id>.tar`, `provenance.json`, `node_modules.manifest.gz`, `SHA256SUMS`.
- From the artifact's **acceptance record** (the review that accepted it, in git), typed by hand
  and never read from the directory: the **build id**, the **sha256 of `provenance.json`** and the
  **asset count**.

The artifact is bound to the page sources: `artifact.py stage` refuses unless the provenance
source digest equals that of the tree being deployed. After a page source change only a new
artifact is accepted.

**The current build is recorded in `clients/call-crypto/logs/artifacts/`**, one file per build, named
by build id. Each record names the build it replaces; the current one is the record that no other
record replaces. Take the build id, the provenance sha256 and the asset count from that file. It also
says where the bytes are and whether the artifact was acceptance reviewed. This runbook does not
repeat the values, because they change with every page source change.

History: production was enabled on 2026-12-26 with build `97c932fb005241886828`. Earlier builds are
refused by the build step: `6f148e2777fde335c73b` since `66441396`, and
`f7f1e7c9cdaccb98af73` since `6fc6572a`.

Producing one (Apple silicon; no production change) is unchanged:

```sh
export TMPDIR=/private/tmp/call-producer.$$ && mkdir -m 700 "$TMPDIR"   # a real path, not a link
MOQ_GIT=<moq clone with 4a6f522483168ace392718d68b58a402533c897d> BUN_ZIP=<pinned bun zip> \
PRODUCER_CACHE=<persistent cache dir> MJOLNIR_REV=<commit to deploy> \
  clients/call-crypto/scripts/produce-artifact.sh <new, absent out dir>
```

Keep the bytes in three places: this Mac outside any temporary path, the host copy (stage 2) and
one private off-machine copy.

### 4.4 Tools and shell on the Mac

Use `bash` for every Mac block (`bash` at the prompt; the default shell is zsh). Work in a clean
checkout of `main`.

Extract the three helpers from this file and check their digests:

```sh
export TOOLS=$HOME/call-rollout-tools; mkdir -p "$TOOLS"
for f in gw-loader-check.sh verify-call-page.py call-rollout-lib.sh; do
  awk -v f="$f" '$0 == "<!-- file: " f " -->" {w = 1; next} w && /^```/ {if (o) exit; o = 1; next} o' \
    docs/runbooks/call-page-rollout.md > "$TOOLS/$f"
done
(cd "$TOOLS" && shasum -a 256 gw-loader-check.sh verify-call-page.py call-rollout-lib.sh)
```

Expected **[run: extracted from this file and compared with the tested scripts]**:

```
ae1be3267dc73284318d2f0910174f0a7efc7d43f8405968bbda08cf0e323ce3  gw-loader-check.sh
8305fb0d882c79b003603d3a15d94367ea4502661fb5741915425f482b1aff50  verify-call-page.py
4b69a8a4d2d8b032b89d5b178ff436e4f2f8ff1967a04e5e904a1f8fb704ce60  call-rollout-lib.sh
```

Then, in every Mac shell used for this rollout:

```sh
export HOST=root@45.76.77.97 TOOLS=$HOME/call-rollout-tools
export ART=/absolute/path/to/artifact-dir                       # owner input
. "$TOOLS/call-rollout-lib.sh"
call_inputs <build id> <provenance sha256> <asset count> https://media-relay.worldtree.network:443
```

`call_inputs` refuses anything but 16–64 lowercase hex digits for the build id, 64 for the digest,
a positive count and a plain relay list. Only then does it set `ART_BUILD`, `ART_SHA`,
`ART_ASSETS`, `CALL_RELAYS` and `ART_HOST=/var/lib/mjolnir/call-artifacts/<build id>`. Every
remote path below is built from those validated values. **Stop** if it prints `FAIL`.

### 4.5 Local checks on the Mac (no production change)

Before **each** deploy, in this order. Each line must succeed.

```sh
git fetch origin && test -z "$(git status --porcelain)" && \
  test "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" && echo CLEAN-AND-EQUAL
MIX_ENV=prod mix deps.get --check-locked                      # fetch what the lock names, first
MIX_ENV=prod mix hex.audit --format sarif --output "$TOOLS/audit.json"; echo "audit rc=$?"   # 0
python3 -c 'import json,sys; n=sum(len(r.get("results",[])) for r in json.load(open(sys.argv[1])).get("runs",[])); print("findings", n); sys.exit(n != 0)' "$TOOLS/audit.json"
bash scripts/deploy_test.sh -v                                # 29 tests, OK
grep -c 'RuntimeDirectory=mjolnir mjolnir-call' systemd/mjolnir.service    # 1
mix test                                                      # the full suite, pinned toolchain (.mise.toml)
mix test test/mjolnir/call_ingress_test.exs
```

`deploy.sh` copies the **working tree**, not `HEAD`; that is why the tree must be clean. The audit
needs the dependencies fetched first: in a fresh checkout it fails on missing packages, not on
findings **[read: review finding 15]**. `mix test` was not run for this document.

The artifact against its record and against this tree (from stage 2 on):

```sh
test "$(shasum -a 256 "$ART/provenance.json" | cut -d' ' -f1)" = "$ART_SHA" && echo PROVENANCE-IS-THE-ACCEPTED-ONE
(cd "$ART" && shasum -a 256 -c SHA256SUMS)
test "$(ls -A "$ART" | sort | tr '\n' ' ')" = \
  "SHA256SUMS call-page-$ART_BUILD.tar node_modules.manifest.gz provenance.json " && echo FOUR-FILES
test "$(python3 -c 'import json,sys; p=json.load(open(sys.argv[1])); print(p["page"]["build_id"], p["archive"]["name"], p["mjolnir"]["sources_sha256"])' "$ART/provenance.json")" = \
  "$ART_BUILD call-page-$ART_BUILD.tar $(python3 clients/call-crypto/scripts/check-page.py --sources .)" && echo MATCHES-RECORD-AND-TREE
```

The provenance file is trusted only after its digest matched the separately held one; the other
values are then read from it. The archive itself is checked against the provenance by the build
and again by `verify-call-page.py` in steps 4f and 6.1. All four lines passed for build
`f7f1e7c9cdaccb98af73` while it was the one on record **[run]**; with another build id the last one
refuses **[run on a synthetic provenance file]**.

The relay list against the **browser's** parser (the same file the page ships) **[run with node
26.3.0: prints `BROWSER-PARSER-OK` and exits 0 for the expected list and for a two-relay list;
exits 1 for `https://127.1:443`, a missing port, an empty list, an uppercase name (the browser
rewrites it) and a repeated relay]**:

```sh
node --input-type=module -e '
import { parseRelays } from "./clients/call-crypto/call/relay-config.ts";
const want = process.argv[1].split(",");
const got = parseRelays(want.join(" "));
const ok = got.ok && got.relays.length === want.length && got.relays.every((r, i) => r === want[i]);
console.log(ok ? "BROWSER-PARSER-OK" : "BROWSER-PARSER-REFUSES", JSON.stringify(got));
process.exit(ok ? 0 : 1);' "$CALL_RELAYS"
```

The controller's parser is checked in step 4c. The two differ: the controller accepts
`https://127.1:443`, the browser does not **[run, review finding 13]**. A list both accept
exactly is required.

DNS and reachability:

```sh
dig +short A call.worldtree.network @1.1.1.1                  # 45.76.77.97
curl -sS -o /dev/null -w '%{http_code}\n' http://call.worldtree.network/.well-known/acme-challenge/probe   # 404
mj doctor
```

### 4.6 Preparation on the host

**a. Copy the helpers** (writes only under `/root/call-rollout`). On the Mac:

```sh
ssh "$HOST" 'umask 077; mkdir -p /root/call-rollout' && \
scp -p "$TOOLS/gw-loader-check.sh" "$TOOLS/verify-call-page.py" "$TOOLS/call-rollout-lib.sh" "$HOST:/root/call-rollout/" && \
ssh "$HOST" 'cd /root/call-rollout && chmod 700 gw-loader-check.sh verify-call-page.py && sha256sum gw-loader-check.sh verify-call-page.py call-rollout-lib.sh'
```

The three digests must equal those in 4.4.

**b. A root shell on the host.** Use `tmux` so that a dropped connection does not stop a running
step. In every new shell:

```sh
tmux new -A -s call
. /root/call-rollout/call-rollout-lib.sh
call_inputs <build id> <provenance sha256> <asset count> https://media-relay.worldtree.network:443
```

For stage 1 the artifact values are not used yet; `call_inputs` can wait until stage 2.

The directory an earlier run left behind is moved aside, not deleted:

```sh
test -d $W/baseline && test ! -L $W/baseline && mv $W/baseline $W/baseline-earlier-procedure
```

**c. First run of the loader check [TRANSIENT].** It must agree with the running gateway.

```sh
bash $W/gw-loader-check.sh absent $W/gw-calibration-$(date -u +%Y%m%dT%H%M%SZ)
gwlog --since -26h | grep -E 'event="config\.(loaded|reloaded)"' | tail -1
```

Expected: `LOADED apex_count=11 route_count=26 alias_count=… unix_routes=0 warnings=…`, then
`OK absent: …`. The apex and route counts must equal those in the gateway's own last
`config.loaded` or `config.reloaded` line (11 and 26 today). **Stop** if it prints `FAIL` or the
counts differ: then the check does not see what the gateway sees, and stage 5 must not be run
until that is understood. A FAIL that names `config.dropin_read_error` or
`config.dropin_parse_error` means the live files already hold a drop-in the gateway skips; that
is a finding about the host, not about this procedure.

**d. Baseline and the first saved path.**

```sh
env_grammar /etc/mjolnir/env                 # OK … 18 assignments, plain grammar, call lines: 0
baseline_save                                # OK baseline …: 27 VMs, 22 URLs
cat $W/baseline/http                         # read it: every status must be one you can explain
cat $W/baseline/call-probe                   # today: certificate=NOT-VALID … status=307 location=https://park…
save_once release-0-baseline "$(readlink -f /opt/mjolnir)"
cat $W/release-0-baseline                    # /opt/mjolnir-releases/79bfc50e07cd-20261206T205410Z-3543440
downgrade_gate                               # OK 27 VM records, none of a kind the old release cannot manage
df -h / | tail -1; free -m | sed -n 2,3p; cat /proc/loadavg
```

**Stop** if any helper prints `FAIL`; if `/` has less than 5 GiB free; if available memory is
under 6 GiB. `baseline_save` refuses to write a baseline when a watched URL cannot be fetched or
when no hypervisor process is found. It never overwrites: a later run writes a new dated
directory and moves the `baseline` link.

### 4.7 The window for a stage

What is held, and what cannot be:

| Source of a concurrent change | Held how | Label |
|---|---|---|
| Package upgrades and the restarts they cause | `upgrades_hold` **[CHANGES PRODUCTION: stops one timer]** at the start of a stage, `upgrades_release` after its checks. It refuses while an upgrade run or `apt-get`/`dpkg` is active | run (stubbed), inferred on the host |
| Another controller activation | Stages 1–3: `release_control.py` takes `/var/lib/mjolnir/releases/activation.lock` itself and a second activation fails at once. Stage 4: hold it by hand (step 4a) | read (`fcntl.flock`, non-blocking) |
| A build or activation still running | `systemctl list-units --no-legend 'mjolnir-build-*' 'mjolnir-release-*' 'mjolnir-native-*' 'mjolnir-manual-*' \| wc -l` must print 0 | read |
| Certificate renewal (rewrites `gateway.toml`, reloads) | Not held. It runs near 00:03 UTC: keep stage C and stage 5 out of 23:45–00:30 UTC. Stage 5 detects it by hash | read |
| The controller's route reconciler (rewrites `apps.toml` on VM events and after a controller start) | **Cannot be held without code.** Stage 5 detects it by hash and refuses to publish. Do not run stage 5 within 5 minutes of a controller restart | read; risk A2 |
| Other people's deploys | Announce the window (4.1 item 6) | — |

At the start of each stage: `upgrades_hold`, the unit count above, `baseline_save`,
`df`/`free`. At its end, after its checks: `upgrades_release`.

## 5. Stages

Downtime figures are the 2026-12-06 measurement: about 5 s with the unit stopped and about 13 s
without the API. Tenant Postgres is a child of the controller and restarts with it. Hypervisor
processes keep running and are re-attached.

| Stage | Changes | Restart | Time | Automatic rollback | Way back by hand |
|---|---|---|---|---|---|
| 1 | Catch-up release from `main`, no page, new unit line | controller, once | 3–8 min | yes | step 1e, appendix R |
| 2 | Artifact on the host; page-bearing release, feature off | controller, once | 3–8 min | yes | step 2e, appendix R |
| 3 (optional) | A second page-bearing release | controller, once | 3–8 min | yes | as stage 2 |
| C | Certificate for `call.worldtree.network`; one `[[cert]]` block; gateway reload | none | 5 min | — | step C4 |
| 4 | Five environment lines; the listener comes on | controller, once | 10 min | **no** | `restore-env.sh` |
| 5 | Route file; gateway reload | none | 5 min | withdrawal on doubt, by the helper | `withdraw-route.sh` |
| 6 | Verification and the two-person call | none | 30 min | — | — |

Stages 1 to 3 are ordinary controller deploys through the existing `scripts/deploy.sh`. They are
not gated on anything an ordinary deploy never had. What this runbook adds to them is cheap: a
saved tree path per stage, bounded checks afterwards, the compatibility note in 4.2 and
appendix R.

### Stage 1 — catch-up release, no page

Purpose: bring `main` to production with the call surface off, and get `/run/mjolnir-call`.

**1a. On the host:** the start-of-stage lines from 4.7, then `attempt_new stage1`.

**1b. Deploy.** On the Mac, after 4.5 **[CHANGES PRODUCTION: new release, controller restart]**:

```sh
( env -u MJOLNIR_CALL_ARTIFACT -u MJOLNIR_CALL_ARTIFACT_SHA256 -u MJOLNIR_REQUIRE_CALL_PAGE \
    ./scripts/deploy.sh "$HOST" --app-only; echo "DEPLOY-RC=$?" ) 2>&1 | tee "$TOOLS/stage1-$(date -u +%Y%m%dT%H%M%SZ).log"
```

Expected: an early line with the staged tree, `/opt/mjolnir-releases/<rev>-<time>-<pid>`;
`build-release: no MJOLNIR_CALL_ARTIFACT; this release embeds no call page`;
`Release verified; evidence: /var/lib/mjolnir/releases/<number>-<pid>`; `Deploy complete`;
`DEPLOY-RC=0`.

**1c. Record and check.** On the host, with the evidence path the deploy printed:

```sh
record_release release-1 release-0-baseline /var/lib/mjolnir/releases/<number>-<pid>
after_restart "$(cat $W/release-1)"
systemctl show mjolnir -p RuntimeDirectory -p NeedDaemonReload   # RuntimeDirectory=mjolnir mjolnir-call ; NeedDaemonReload=no
stat -c '%U:%G %a %F' /run/mjolnir-call                          # root:root 750 directory
rpc 'IO.inspect(Mjolnir.CallPage.page())'                        # {:error, :not_embedded}
sites_same                                                       # OK 22 watched URLs answer as in the baseline
```

`record_release` requires: the evidence says `verified`; its candidate is where `/opt/mjolnir`
points; its previous tree is the saved `release-0-baseline`; the running controller reports the
candidate's release stamp; the installed unit is the candidate's. Only then does it save
`release-1`, once.

From the Mac: `curl -s -o /dev/null -w '%{http_code}\n' https://api.vm.worldtree.network/call`
prints `404` (it is `401` today: the old release has no call boundary); `mj doctor`; `mj list`;
`mj exec <one of your VM ids> true`.

**1d. Socket directory proof under the real sandbox** **[CHANGES PRODUCTION: sets an empty
directory to mode 0700 until the next controller restart]**:

```sh
test -d /run/mjolnir-call && test -z "$(ls -A /run/mjolnir-call)" && echo EMPTY
id -g mjolnir                                                    # 988
rpc 'IO.inspect(Mjolnir.CallIngress.Custody.prepare(%Mjolnir.CallIngress.Config{path: "/run/mjolnir-call/ingress.sock", dir: "/run/mjolnir-call", owner: 0, group: 988, host: "call.worldtree.network", port: 443}))'
# :ok          then: stat -c '%U:%G %a' /run/mjolnir-call   ->  root:root 700
```

This runs the controller's own custody code inside its mount namespace. It does not bind or seal;
stage 4 does. **[inferred; not run]**

**1e. Way back.**

- The deploy exited nonzero. First look, change nothing: `readlink -f /opt/mjolnir`. If it is
  the saved `release-0-baseline` and `after_restart "$(cat $W/release-0-baseline)"` prints `OK`,
  the automatic rollback worked; stop and read the build or activation output. A refusal before
  activation (`Release refused: dependency audit findings`) changes nothing on the host.
- Anything else, or the controller is down: appendix R.
- The stage passed but you want to go back. Run `downgrade_gate` first. If `OK`, the guarded
  activation of the saved tree, which also restores its unit **[CHANGES PRODUCTION]**:

  ```sh
  systemd-run --wait --pipe --collect --unit=mjolnir-manual-rollback \
    /bin/bash /opt/mjolnir/scripts/cutover-release.sh "$(cat /root/call-rollout/release-0-baseline)"
  ```

  It needs a working API. Without one: appendix R.

**Stop** if `record_release` or `after_restart` prints `FAIL`; if `/run/mjolnir-call` is missing
or not `root:root`; if the custody call returns anything but `:ok`; if a site changed status.

Not known: whether `main`'s controller is compatible with the sidecars installed on 2026-12-06
(blob door, AIE). `--app-only` leaves them as they are (risk A8).

### Stage 2 — artifact on the host, page-bearing release, feature off

**2a.** On the host: start-of-stage lines (4.7), `call_inputs …`, `attempt_new stage2`.

**2b. Copy the artifact.** On the Mac, after the artifact checks in 4.5
**[CHANGES PRODUCTION: new root-only files; nothing reads them yet]**. One chain; it stops at the
first failure:

```sh
call_inputs "$ART_BUILD" "$ART_SHA" "$ART_ASSETS" "$CALL_RELAYS" && \
ssh "$HOST" "set -eu; umask 077; d=/var/lib/mjolnir/call-artifacts; mkdir -p \$d; chown root:root \$d; chmod 700 \$d; mkdir \$d/$ART_BUILD; echo CREATED \$d/$ART_BUILD" && \
scp -p "$ART/call-page-$ART_BUILD.tar" "$ART/provenance.json" "$ART/SHA256SUMS" "$ART/node_modules.manifest.gz" "$HOST:$ART_HOST/" && \
ssh "$HOST" "set -eu; cd $ART_HOST; chmod 600 ./*; test \"\$(ls -A | wc -l)\" = 4; sha256sum -c SHA256SUMS; test \"\$(sha256sum provenance.json | cut -d' ' -f1)\" = $ART_SHA; echo ARTIFACT-ON-HOST-OK" && \
echo TRANSFER-CHAIN-OK
```

`mkdir` without `-p` fails if the directory exists, and then nothing is copied. If the chain
stops **after** it printed `CREATED …`, remove only what this attempt created, by name:

```sh
ssh "$HOST" "cd $ART_HOST && rm -f call-page-$ART_BUILD.tar provenance.json SHA256SUMS node_modules.manifest.gz && cd .. && rmdir $ART_BUILD"
```

Never remove a directory this attempt did not create, and never the parent.

**2c. Deploy.** On the Mac, after 4.5 **[CHANGES PRODUCTION: new release, controller restart]**:

```sh
( MJOLNIR_CALL_ARTIFACT="$ART_HOST" MJOLNIR_CALL_ARTIFACT_SHA256="$ART_SHA" MJOLNIR_REQUIRE_CALL_PAGE=1 \
    ./scripts/deploy.sh "$HOST" --app-only; echo "DEPLOY-RC=$?" ) 2>&1 | tee "$TOOLS/stage2-$(date -u +%Y%m%dT%H%M%SZ).log"
```

Expected: `artifact: staged build <build id> from <rev> (provenance …) -> priv/call`, **not**
`embeds no call page`, then `Release verified; evidence: …`, `DEPLOY-RC=0`.

**2d. Record and check.** On the host:

```sh
record_release release-2 release-1 /var/lib/mjolnir/releases/<number>-<pid>
after_restart "$(cat $W/release-2)"
rpc 'case Mjolnir.CallPage.page() do {:ok, p} -> IO.puts("PAGE " <> p.build_id <> " assets=" <> Integer.to_string(map_size(p.assets))); o -> IO.inspect(o) end'
echo "PAGE $ART_BUILD assets=$ART_ASSETS"        # the line above must equal this one
test -d /run/mjolnir-call && test -z "$(ls -A /run/mjolnir-call)" && echo NO-LISTENER
grep -c '^MJOLNIR_CALL_' /etc/mjolnir/env        # 0
sites_same
```

From the Mac: `https://api.vm.worldtree.network/call` is `404`; `mj doctor`.

**2e. Way back.** As 1e, with `release-1` as the target of the guarded activation. No downgrade
gate is needed between two trees from `main`. A build refusal happens before activation and
leaves only a partial tree under `/opt/mjolnir-releases`:
`provenance.json is not the expected artifact` (wrong digest),
`provenance sources … are not the release tree's sources` (the artifact is from other page
sources), `priv/call changed during compile`.

### Stage 3 (optional) — a second page-bearing release

It gives a second page-bearing tree as a target for a manual rollback while the page is enabled.
The automatic rollback of any later deploy goes to whatever is active then, so this stage is not
needed for that. It costs one more restart.

Same as stage 2 from 2c on, with `attempt_new stage3` and:

```sh
record_release release-3 release-2 /var/lib/mjolnir/releases/<number>-<pid>
after_restart "$(cat $W/release-3)"
```

`record_release` refuses if the candidate equals the previous tree or if `release-3` already
holds another path, so repeating a step cannot overwrite a saved target.

**If this stage is skipped:** while the page is enabled, the only trees that may be activated are
`release-2` and later page-bearing trees. `release-1` (from `main`, no page) refuses to start
with the call variables set. `release-0-baseline` needs the gate in 2.6.

Do not delete the saved trees, nor `$ART_HOST`, while the page is enabled.

### Stage C — certificate for `call.worldtree.network`

Any time after stage 1 and before stage 5, outside 23:45–00:30 UTC. No restart. The function is
the one the daily renewal uses (2.3). It was not run for this document for this name.

**C1. Before** (the loader check is **[TRANSIENT]**):

```sh
attempt_new cert
bash $W/gw-loader-check.sh absent $ATT/gw-before            # OK absent: …
cp -p /etc/mjolnir/gateway.toml $ATT/gateway.toml.before
bash $W/gw-loader-check.sh hash > $ATT/gw-inputs.before
journalctl -u mjolnir-gateway -n 0 --show-cursor --no-pager | sed -n 's/^-- cursor: //p' > $ATT/gw.cursor
grep -c '^\[\[cert\]\]' /etc/mjolnir/gateway.toml           # 25 today
```

**C2. Issue** **[CHANGES PRODUCTION: obtains a certificate from Let's Encrypt (a transient unit
runs `mjolnir-gateway cert issue` as user `mjolnir`); writes
`/etc/mjolnir/certs/call.worldtree.network/{fullchain,privkey}.pem`; appends one `[[cert]]` block
to `/etc/mjolnir/gateway.toml`; reloads the gateway]**:

```sh
rpc 'IO.inspect(Mjolnir.API.Certs.issue("call.worldtree.network", domain: false), limit: :infinity)'
```

Expected: `{:ok, %{fqdn: "call.worldtree.network", status: :installed, not_after: …}}`. It can
take a minute.

**C3. After:**

```sh
diff $ATT/gateway.toml.before /etc/mjolnir/gateway.toml     # only one added [[cert]] block, for this name
bash $W/gw-loader-check.sh absent $ATT/gw-after             # [TRANSIENT]  OK, same route_count as before
gwlog --after-cursor="$(cat $ATT/gw.cursor)" | grep -E 'cert\.sni_(reloaded|skip)|cert\.reload_failed|config reload failed|config\.reloaded' | tail -5
D=/etc/mjolnir/certs/call.worldtree.network
stat -c '%U:%G %a %n' $D $D/fullchain.pem $D/privkey.pem    # mjolnir:mjolnir; the key is 600
setpriv --reuid=mjolnir --regid=mjolnir --init-groups openssl x509 -in $D/fullchain.pem -noout -subject -enddate -ext subjectAltName
setpriv --reuid=mjolnir --regid=mjolnir --init-groups openssl pkey -in $D/privkey.pem -noout && echo KEY-READABLE-BY-THE-GATEWAY
call_probe                                                  # https certificate=valid status=307 location=https://park…
sites_same
```

Required: a `config.reloaded` line and a `cert.sni_reloaded` line that names
`call.worldtree.network` with one more certificate than before; no `cert.sni_skip`, no
`cert.reload_failed`, no `config reload failed`; a SAN for the name; `certificate=valid` with the
same status and location as before. This `307` to the parking site **with a valid certificate**
is the pre-route answer.

**C4. If it fails, and the way back.**

- `{:error, {:issue_failed, code, output}}`: nothing was installed. Confirm:
  `bash $W/gw-loader-check.sh hash | cmp - $ATT/gw-inputs.before && echo UNCHANGED`. Read the
  output; the usual causes are port 80 not reachable from outside or DNS not yet visible. Do not
  retry more than twice in an hour (the authority limits failed validations per name).
- `{:error, {:ensure_failed, reason}}`: a certificate was issued but not installed. Run the
  `diff` and the loader check from C3 to see what is on disk; the gateway keeps serving either
  way, because a `[[cert]]` problem is skipped, never fatal (2.3).
- Removing it again **[CHANGES PRODUCTION: rewrites `gateway.toml`, reloads]**:
  `rpc 'IO.inspect(Mjolnir.Gateway.Certs.remove("call.worldtree.network", gc: true))'`, expected
  `{:ok, :removed}`; then the loader check and `call_probe` (back to `certificate=NOT-VALID`).

**Stop** before stage 5 unless every C3 line passed.

### Stage 4 — environment and restart (the listener comes on)

This restart has **no automatic rollback** (risk A4). If the controller does not start, the API
and tenant Postgres stay down until `restore-env.sh` has run. VMs keep running.

**4a. Preconditions.** In the `tmux` shell, after the lines in 4.6b:

```sh
exec 9>>/var/lib/mjolnir/releases/activation.lock; flock -n 9 && echo ACTIVATION-LOCK-HELD
upgrades_hold                                                    # [CHANGES PRODUCTION: stops one timer]
systemctl list-units --no-legend 'mjolnir-build-*' 'mjolnir-release-*' 'mjolnir-native-*' 'mjolnir-manual-*' | wc -l   # 0
readlink -f /opt/mjolnir; cat $W/release-3 2>/dev/null || cat $W/release-2      # equal: a saved page-bearing tree is active
systemctl show mjolnir -p RuntimeDirectory -p NeedDaemonReload -p DropInPaths    # mjolnir mjolnir-call ; no ; empty
cmp /etc/systemd/system/mjolnir.service "$(readlink -f /opt/mjolnir)/systemd/mjolnir.service" && echo UNIT-IS-THE-ACTIVE-TREES
stat -c '%U:%G %a' /run/mjolnir-call; test -z "$(ls -A /run/mjolnir-call)" && echo EMPTY    # root:root 750 or 700 ; EMPTY
id -g mjolnir                                                    # 988
baseline_save
attempt_new enable
```

Without `ACTIVATION-LOCK-HELD` an activation is running: wait. While this shell holds the lock,
a controller deploy by anyone fails at activation without changing anything
**[inferred from `release_control.py` `activation_lock`]**. The lock is released in 4g.

**4b. Build the candidate** (writes only under `$ATT`). The live file is never edited in place.

```sh
env_candidate_on
```

It saves the current file, the active tree path and the installed unit in `$ATT`; refuses a file
that is not plain `NAME=value` or that already has a call line; writes
`$ATT/env.candidate` = the saved file plus exactly these five lines; and writes
`$ATT/restore-env.sh`. Leave `MJOLNIR_CALL_INGRESS_PEERS` unset.

```
MJOLNIR_CALL_ORIGIN=https://call.worldtree.network
MJOLNIR_CALL_RELAYS=https://media-relay.worldtree.network:443
MJOLNIR_CALL_TLS_INGRESS_SOCKET=/run/mjolnir-call/ingress.sock
MJOLNIR_CALL_TLS_INGRESS_OWNER=0
MJOLNIR_CALL_TLS_INGRESS_GROUP=988
```

**4c. Validate the candidate. Mandatory** **[TRANSIENT: a second BEAM for a few seconds; no
application starts, nothing binds, no state is written]**:

```sh
env_validate on
```

systemd reads the candidate with its own `EnvironmentFile=` rules; the active release evaluates
its runtime configuration; then the functions startup uses must return **exactly** the expected
values: the origin `{"https", "call.worldtree.network", 443}`, the relay list equal to the
approved one (a bad list is otherwise silent: the page would be served with
`connect-src 'none'`), the ingress configuration with this socket, owner 0, group 988, no
trusted-proxy peers, and the embedded page with the accepted build id and asset count. Last line
`OK the active release … reads the candidate as expected (on)`.

**There is no "proceed anyway".** `env_install` refuses a candidate that did not pass, and one
that was edited after it passed. If the check cannot run, stage 4 stops here with nothing changed.
The expression was run against the controller code on this Mac with good and bad values
**[run]**; the transient unit that carries it was not (risk A6).

**4d. Install and restart.**

```sh
psql -X -h /run/mjolnir -U mjolnir_admin -d postgres -At -c "SELECT count(*) FROM pg_stat_activity WHERE backend_type='client backend' AND pid<>pg_backend_pid() AND xact_start IS NOT NULL"   # 0; wait and repeat otherwise
echo "way back: bash $ATT/restore-env.sh"
# Optional, recommended when working alone: a timed restore that survives a lost connection.
# [CHANGES PRODUCTION in 10 minutes unless cancelled in 4g: puts the saved file back and restarts]
systemd-run --collect --on-active=10min --unit=call-env-restore /bin/bash "$ATT/restore-env.sh"
env_install                                  # [CHANGES PRODUCTION: /etc/mjolnir/env replaced atomically]
systemctl restart mjolnir                    # [CHANGES PRODUCTION: controller restart]
after_restart "$(readlink -f /opt/mjolnir)"
```

`env_install` compares the live file with the saved one **immediately before** the rename and
refuses on any difference. `after_restart` waits at most 150 s and then fails explicitly; `OK`
needs the unit active, the health answer over the operator socket carrying this tree's release
stamp, the same service invocation still healthy 20 s later (no restart loop), Postgres accepting
on `10.200.0.1:5432`, and every hypervisor process of the baseline still running.

The timed restore **[inferred; not run]** runs the same script as the manual way back. If it
fires on a healthy host, the result is calls off and one more controller restart.

**4e. If `after_restart` prints `FAIL`: restore first, diagnose afterwards**
**[CHANGES PRODUCTION: controller restart]**:

```sh
bash $ATT/restore-env.sh && after_restart "$(readlink -f /opt/mjolnir)"
test -d /run/mjolnir-call && test -z "$(ls -A /run/mjolnir-call)" && echo NO-LISTENER
journalctl -u mjolnir --since "$(cat $ATT/env.installed-at)" --no-pager | grep -i -E 'call|custody|\*\* \(' | tail -20
```

The script puts the saved bytes back, **compares**, and only then runs `reset-failed` and
`restart`. If the comparison fails it does not restart. If the live file is neither the candidate
nor the saved file (somebody else edited it meanwhile), it does nothing and says so; read both
files, then `--force`. After five failed starts in 60 s the unit stops retrying; `reset-failed`
in the script clears that. After a reconnect the same command works without any shell variable;
the path is printed by `env_candidate_on` and is `ls -d /root/call-rollout/attempt-*-enable`.

**4f. Verify the listener, before it is public.**

```sh
journalctl -u mjolnir --since "$(cat $ATT/env.installed-at)" --no-pager | grep -i -E 'call ingress|call page|custody|\*\* \(' | tail
stat -c '%U:%G %a %F' /run/mjolnir-call /run/mjolnir-call/ingress.sock
#   root:mjolnir 750 directory
#   root:mjolnir 660 socket
probe() { setpriv "$@" curl -q -sS --noproxy '*' -o /dev/null --max-time 10 -w '%{http_code}' \
            --unix-socket /run/mjolnir-call/ingress.sock http://call.worldtree.network/call; echo " curl-exit=$?"; }
probe --reuid=mjolnir --regid=mjolnir --init-groups          # 200 curl-exit=0   (the gateway's real identity)
probe --reuid=nobody --regid=nogroup --clear-groups          # 000 curl-exit=7   (an unrelated identity is refused)
probe --reuid=mjolnir --regid=mjolnir --init-groups          # 200 curl-exit=0   (so the 7 was a refusal, not a missing listener)
python3 $W/verify-call-page.py "$ART_HOST" http://call.worldtree.network "$CALL_RELAYS" \
  --provenance-sha256 "$ART_SHA" --build-id "$ART_BUILD" --assets "$ART_ASSETS" \
  --unix-socket /run/mjolnir-call/ingress.sock; echo "exit=$?"
sites_same
call_probe                                                   # unchanged: still the 307 of stage C
```

`verify-call-page.py` passes only with `exit=0` **and** a last line
`PASS build <build id>: N of N checks passed (shell 2, assets <count>, denials 7); connect-src https://media-relay.worldtree.network:443; provenance <first 12 digits>`.

From the Mac: `https://api.vm.worldtree.network/api/health` is `200`; `mj doctor`; `mj list`;
`mj exec <one of your VM ids> true`. In stages 1–3 the activation itself checks every guest's
boot id, agent and secret mount; here these three commands stand in for that.

**Stop and run 4e** if the socket or directory has any other owner, group or mode; if the first
or third probe is not `200`; if the unrelated identity gets an answer; if the verifier does not
pass (a `connect-src 'none'` there is the silent relay failure); if a baseline VM is gone.

**4g. Close the stage.**

```sh
systemctl stop call-env-restore.timer 2>/dev/null; systemctl list-timers --all --no-pager | grep -c call-env-restore   # 0
exec 9>&-                                    # release the activation lock
save_once enable-attempt "$ATT"
```

Keep `upgrades_hold` in place and go on to stage 5.

### Stage 5 — the route

No restart. **Never restart the gateway in this stage.** Not within 5 minutes of a controller
restart, and not between 23:45 and 00:30 UTC (4.7).

**5a. Prepare** (the loader check is **[TRANSIENT]**):

```sh
attempt_new route
call_probe | tee $ATT/call-probe.before      # https certificate=valid status=307 location=https://park…
route_prepare
```

`route_prepare` writes `$ATT/call.toml` and `$ATT/withdraw-route.sh`, hashes every gateway input,
and asks the installed gateway (appendix A, mode `add`) whether the live files load, whether they
load with the route file added as `gateway.d/call.toml`, and whether the **only** difference is
one Unix route `worldtree.network/call -> unix:/run/mjolnir-call/ingress.sock`: no new warning, no
skipped drop-in, no other route. It refuses if `call.toml` already exists, also as a dangling
link. The route file:

```toml
# Call page ingress (docs/runbooks/call-page-rollout.md). Withdraw: remove this file, reload.
[[route]]
apex = "worldtree.network"
subdomain = "call"
backend = "unix:/run/mjolnir-call/ingress.sock"
require_tls = true
```

**Stop** unless the last line is `OK route file … is accepted`. Nothing has been published.

**5b. Publish, reload, confirm** **[CHANGES PRODUCTION: one new file in
`/etc/mjolnir/gateway.d/`, gateway reload]**:

```sh
route_publish
save_once route-attempt "$ATT"
```

In order, `route_publish`:

1. refuses if `call.toml` exists, if any gateway input changed since `route_prepare` (a route or
   certificate writer ran: start a new attempt), or if the gateway is not running;
2. writes a complete copy under a name the gateway does not read (`call.new-<pid>`), then makes
   `call.toml` a hard link to it. That is atomic and cannot replace an existing file;
3. runs the loader check again on the **actual** live files (mode `present`) before signalling;
4. takes a journal cursor, reloads, and waits at most 15 s for lines **after that cursor**: a
   `config.reloaded` with the route count the loader check just computed, the drop-in merged with
   `routes=1 aliases=0`, no `config reload failed`, no skipped drop-in, no certificate skip, and
   the gateway's service invocation unchanged (no restart in between);
5. on anything else, runs `withdraw-route.sh` itself and prints `FAIL … the route was withdrawn`.

A reload that the controller sends in the same seconds is fine: any reload after the cursor that
shows that count has loaded the file. The journal patterns the helper looks for
(`config.reloaded … route_count=N`, `config.dropin_merged path=… routes=… aliases=…`,
`cert.sni_reloaded`) were compared with the lines of a real reload in the host journal (17:00 UTC
today) **[run]**.

**5c. Way back** **[CHANGES PRODUCTION: removes the file; gateway reload, or start if it is down]**:

```sh
bash $ATT/withdraw-route.sh     # after a reconnect: bash "$(cat /root/call-rollout/route-attempt)/withdraw-route.sh"
route_gone
call_probe; cat $ATT/call-probe.before       # equal
```

The script removes `call.toml` only if it is the file this attempt published (otherwise it stops;
read the file, then `--force`), and it is not an error if the file is already gone. With the
gateway running it reloads; with the gateway down it runs `reset-failed` and `start`. `route_gone`
then confirms with the installed binary that the live files load without a Unix route. Connections
that were open before the reload keep the table they started with until they close, so check with
`call_probe`, which opens fresh ones.

**Stop and withdraw at once** if `route_publish` printed `FAIL` and `call.toml` is somehow still
there; never leave the file in place while investigating. With a rejected merge on disk, the next
gateway restart, including an unattended one, exits for every site.

### Stage 6 — verification after enabling

Steps 1 to 7 are HTTP checks. **Any failed or uncertain result in 1–7: run 5c first, diagnose
afterwards.** Step 8 is the call; its failure is a finding about the relay, the browser or the
admission flow, not a reason to withdraw.

1. **Every asset, the build id, the headers** (Mac):

   ```sh
   python3 "$TOOLS/verify-call-page.py" "$ART" https://call.worldtree.network "$CALL_RELAYS" \
     --provenance-sha256 "$ART_SHA" --build-id "$ART_BUILD" --assets "$ART_ASSETS"; echo "exit=$?"
   ```

   `exit=0` and the `PASS build …` line as in 4f. The script checks the artifact directory against
   the three recorded values before any request, compares every body byte for byte and every
   header of the policy with the relay list rendered, requires each header exactly once, refuses
   `Set-Cookie` and `Location`, and requires `/`, `/api/health`, `/api/vms`, `/auth/login`, a
   query string, an absent asset and a wrong build id to be the fixed `404`.
2. **Plain HTTP is the fixed 404** (Mac): `curl -q -sS -i --max-redirs 0 http://call.worldtree.network/call`
   shows `HTTP/1.1 404`, `connection: close`, the deny policy, body `not found`, no `Location`.
3. **`/api/*` on the call host is 404**: covered by step 1.
4. **The API host still works** (Mac): `https://api.vm.worldtree.network/api/health` is `200`;
   `https://api.vm.worldtree.network/call` is `404`; `mj doctor`; `mj list`.
5. **Other sites** (host): `sites_same`.
6. **Certificate** (host): `call_probe` prints `https certificate=valid status=200`. From the Mac:
   `echo | openssl s_client -connect call.worldtree.network:443 -servername call.worldtree.network 2>/dev/null | openssl x509 -noout -enddate -ext subjectAltName`.
7. **Wrong SNI is refused** (Mac; expected `421`, from the gateway source, not run):
   `curl -q -s -o /dev/null -w '%{http_code}\n' -H 'Host: call.worldtree.network' https://api.vm.worldtree.network/call`.
8. **A two-person call, once with Chromium as owner and Firefox as guest, once swapped.** This is
   the first time this page meets the installed relay. The flow is the page's own
   **[read: `clients/call-crypto/page/app.ts`, `call/owner-token.ts`, `call/owner-invites.ts`]**:

   1. Owner browser: open `https://call.worldtree.network/call` and choose **Start a protected
      call**. The page creates the room and a label and shows a command of the form
      `mj relay token <room> host-<random> --json`.
   2. Run **exactly that command** on the Mac, logged in (`mj status`). Paste the JSON it prints
      into the box and choose **Use my admission**. The page says
      `Ready. Invite guests now or from inside the call.` A token minted for any other label,
      including the literal `owner`, is refused (`That token is for a different participant label.`).
   3. Under **Invite a guest** the page shows a second command,
      `mj relay token <room> guest-<random> --json`. Run it under the same login, paste the JSON,
      choose **Create invite link**, then **Copy link**. The link is
      `https://call.worldtree.network/call#…`; the part after `#` is the secret. Send it privately.
      Each guest needs a new label; the page shows the next command after each link.
   4. Owner: **Join call**, and allow camera and microphone.
   5. Guest browser (the other engine, a separate profile or machine): open the link. The page
      takes the invite from the address bar and clears it. Choose **Join call** and allow camera
      and microphone. Opening the link alone does not join.
   6. Pass: both pages say `In the call.`; each side sees and hears the other for at least a
      minute; no relay message on either page; no policy violation in either console.
   7. Repeat with a **new** call (new room, new tokens) and the engines swapped.
   8. Record browser versions, the build id and the time. Do **not** record tokens, the JSON or
      links.

   A token lives at most 3600 s and the call ends when it expires.

   **Testing from a Mac with Private Internet Access installed.** Its split tunnel extension breaks
   QUIC in Chromium browsers (Brave, Chrome) even while the VPN is disconnected: the page says
   `Lost the connection to the relay.` and the relay is not at fault. Firefox is not affected. Check
   the Mac first; this must print `ok`, and `ConnectionResetError` means the extension is in the way:

   ```sh
   python3 -c 'import socket;s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM);s.connect(("1.1.1.1",443));s.setsockopt(0,28,1);print("ok")'
   ```

   Turn off PIA's split tunnel setting, then check again. Evidence: the addendum in
   `clients/call-crypto/logs/prod-call/2026-12-26.md`.

   If it does not work, say which layer before concluding anything:

   | What the page says | Layer | Look at |
   |---|---|---|
   | `This call page has no usable relay configured.` | The relay list as the browser parses it | 4.5 (browser parser) against step 4c |
   | `That token is for a different participant label.` / `…already has an invite…` / `…for an open room…` / `…has expired…` | Admission: the command that was run is not the one shown, or is old | Run the displayed command again |
   | The `mj relay token` command itself fails | The mint: login, the `relay:join` scope, the relay key | `mj status`; `docs/runbooks/edge-relay.md` |
   | `Connecting…` that never ends, `Lost the connection to the relay.` | Transport or relay | UDP 443 to `media-relay.worldtree.network` from that network; `journalctl -u mjolnir-relay --since -10min` on the host; the browser's WebTransport support |
   | Joined, but no picture or sound | Media permissions or the relay's forwarding | The browser's permission prompt; the other engine |

   Until admission, browser, transport and relay are told apart, record the result as
   **unresolved**, not as "relay incompatible". HTTP checks alone are not acceptance of the call.

Do **not** add the call URL to `/etc/mjolnir/release-checks.json`. The activation probe treats a
status change of a listed URL as a regression, which would make a later withdrawal look like a
failed deploy.

When the stage is settled: `upgrades_release` **[CHANGES PRODUCTION: starts the timer; a missed
run starts at once and may restart the controller, the gateway and the relay]**. Before that,
`bash $W/gw-loader-check.sh present $W/gw-before-release-$(date -u +%s) worldtree.network call /run/mjolnir-call/ingress.sock`
must print `OK present: …`, because the next gateway restart will load exactly those files.

## 6. Feature withdrawal: calls off

This turns the feature off. It does **not** put the host back to what it was on 2026-12-26; what
remains is listed below, and section 7 deals with it. Calls in progress continue through the
relay until their tokens expire (at most an hour): the page is not in the media path.

1. **Route** **[CHANGES PRODUCTION: gateway reload]**. On the host, in a shell prepared as in 4.6b:

   ```sh
   ATT=$(cat $W/route-attempt); call_probe          # note the current answer
   bash $ATT/withdraw-route.sh
   route_gone
   call_probe; cat $ATT/call-probe.before           # equal: the 307 to the parking site, valid certificate
   ```

   The withdrawal signal is that recorded answer, on a fresh connection. It is not a fixed status
   and not a route count: other routes may have changed since stage 5.
2. **Environment** **[CHANGES PRODUCTION: controller restart]**:

   ```sh
   exec 9>>/var/lib/mjolnir/releases/activation.lock; flock -n 9 && echo ACTIVATION-LOCK-HELD
   upgrades_hold; baseline_save
   attempt_new disable
   env_candidate_off            # the CURRENT file minus the call lines; later unrelated edits are kept
   env_validate off             # [TRANSIENT] origin unset, relay list empty, ingress disabled
   # the quiesce query from 4d, then:
   env_install                  # [CHANGES PRODUCTION]
   systemctl restart mjolnir    # [CHANGES PRODUCTION]
   after_restart "$(readlink -f /opt/mjolnir)"
   test -d /run/mjolnir-call && test -z "$(ls -A /run/mjolnir-call)" && echo NO-LISTENER
   grep -c '^MJOLNIR_CALL_' /etc/mjolnir/env        # 0
   sites_same; exec 9>&-; upgrades_release
   ```

   On `FAIL` from `after_restart`: `bash $ATT/restore-env.sh` (that puts the enabled file back;
   the page-bearing release starts with it), then `after_restart` again.

   `env_candidate_off` works from the file as it is now, not from the copy stage 4 saved, so it
   cannot undo an unrelated edit made in between. It refuses if a line that mentions
   `MJOLNIR_CALL` would remain.
3. Confirm from the Mac: `https://api.vm.worldtree.network/api/health` is `200`; `mj doctor`;
   `https://api.vm.worldtree.network/call` is `404`.

The host is now **off, on a page-bearing release**. That is a supported resting state: the call
surface is off by default, and every deploy path works again with or without an artifact.

**What is still different from 2026-12-26 after withdrawal:**

| Left on the host | Harm if left | Removed by |
|---|---|---|
| A release from `main` instead of `79bfc50e…`; the API host answers `/call` with `404`, formerly `401` | None; it is the newer controller | Section 7, and only under the rule in 2.6 |
| `/run/mjolnir-call`, empty, and the unit line that creates it | None | A release without that line |
| `[[cert]]` for `call.worldtree.network`, its PEM files, and its daily renewal | The name keeps a valid certificate and is re-issued every period | Section 7 |
| The DNS record | The name keeps answering with the parking redirect | The owner, in Cloudflare |
| `/var/lib/mjolnir/call-artifacts/<build id>/`, the release trees | Disk (about 290 MiB per tree) | Section 7 |
| `/root/call-rollout`: saved paths, logs, and **copies of the environment file** | Secrets at rest, root-only | Section 7 |
| Invite links already sent | They open the parking site; the fragment never leaves the browser | — |

## 7. Host restoration

Optional, each item on its own, only after section 6 is verified.

1. **Certificate** **[CHANGES PRODUCTION: rewrites `gateway.toml`, reloads]**: step C4's
   `Certs.remove`, then `bash $W/gw-loader-check.sh absent <new dir>` and `call_probe`.
2. **DNS**: the owner removes the `call` record.
3. **Going back to `79bfc50e…`** **[CHANGES PRODUCTION: controller restart]**. Only if all of:
   section 6 is done (no call line, no route), `downgrade_gate` prints `OK` **now**, and
   `79bfc50e` has not been merged into what you would otherwise run (after the merge in 4.2 there
   is no reason left to go back). Then the guarded activation from step 1e. It restores that
   tree's unit, so `/run/mjolnir-call` disappears. If the gate prints `FAIL`, stay on the newer
   release.
4. **Artifacts and trees**: `rm -r` only a directory named by a saved value, for example
   `/var/lib/mjolnir/call-artifacts/$ART_BUILD` after `call_inputs`, and never a tree that
   `/opt/mjolnir` points to or that a `release-*` file you still rely on names.
5. **The work directory**: when nothing above is pending, remove the `attempt-*` directories
   (`env.before` and `env.candidate` hold secrets) and keep the `release-*` files and logs if wanted.
6. Do **not** revert `0e0c8d9d`, `a110390c` or `83ee570b` in the repository as a host undo. They
   are inert with the feature off.

## 8. While the page is enabled

1. **Every controller deploy carries the artifact.** One procedure, no other entry point:

   ```sh
   ssh "$HOST" "grep -c '^MJOLNIR_CALL_' /etc/mjolnir/env"     # nonzero = enabled
   # on the host: the start-of-stage lines of 4.7 (they include baseline_save)
   # on the Mac: 4.5 (clean tree, audit, tests, artifact against record and tree), then:
   ( MJOLNIR_CALL_ARTIFACT="$ART_HOST" MJOLNIR_CALL_ARTIFACT_SHA256="$ART_SHA" MJOLNIR_REQUIRE_CALL_PAGE=1 \
       ./scripts/deploy.sh "$HOST" --app-only; echo "DEPLOY-RC=$?" ) 2>&1 | tee "$TOOLS/deploy-$(date -u +%Y%m%dT%H%M%SZ).log"
   ```

   `MJOLNIR_REQUIRE_CALL_PAGE=1` turns a forgotten artifact into a refusal before compile.
   Afterwards, **whether it succeeded or rolled back**: `after_restart "$(readlink -f /opt/mjolnir)"`,
   the three probes and the socket verifier of step 4f, and step 6.1 from the Mac. The activation
   itself does not check the socket.

   Nothing enforces this (risk A5). `just deploy`, a bare `./scripts/deploy.sh`, and `just restart`
   are the ways to get it wrong. If you cannot follow the procedure for a deploy, withdraw first
   (section 6); the off state takes any deploy.
2. **A page source change needs a new artifact first**: a new acceptance record, copied under its
   own build id (step 2b), new `call_inputs`, then the deploy. Otherwise the build refuses, before
   activation.
3. **Before any planned gateway restart or gateway deploy** **[TRANSIENT]**:
   `bash $W/gw-loader-check.sh present <new dir> worldtree.network call /run/mjolnir-call/ingress.sock`
   must print `OK present: …`. If it does not, withdraw the route first.
4. **Daily, and after any app deploy that binds a domain** (risk A1):
   `gwlog --since -1d | grep -c 'config reload failed'` must be `0`.
5. **Never edit `/etc/mjolnir/env` in place.** New attempt, candidate, `env_validate`, `env_install`.
6. **Keep** `$ART_HOST`, the saved page-bearing trees and `/root/call-rollout`.
7. **A gateway redeploy from `main`** changes the TLS libraries (rustls 0.23.36 to 0.23.48). Run
   R3 on that pairing first (section 9).
8. **Package upgrades** restart all three services without notice once released (2.7). The loader
   check in item 3 is what makes such a restart safe; item 4 is what tells you it no longer is.

## 9. Where the Linux-only checks run now

The Framework laptop is gone. Neither run needs the production host itself. Neither was run.

| Check | Needs | Where |
|---|---|---|
| Run R2, `scripts/c3/r2-linux-custody.sh` | Linux, root, `unshare --mount --net`, `setpriv`, `mix` with the pinned Elixir, `python3`, `getent`, prebuilt `native/target/debug/mjolnir-b3` and `mjolnir-biscuit`, numeric ids 61001 and 61002 unassigned. No KVM, no systemd | A Mjolnir VM (`mj spawn --base ci-ubuntu-24.04 --memory 4096`). Its sockets go under `/var/tmp`, which in a guest is virtio-fs; mount a tmpfs there first so ownership and inode behaviour match the host's `/run` |
| Run R3, `scripts/c3/r3-gateway-bandit.sh` | The same, plus `cargo`, `openssl`, `ip`, a cold gateway build (up to 90 minutes at two jobs) and a namespace with no default route | The same VM. The script pins the `main` tree and lock. The installed binary is the `main` tree with the **older** lock: run it at `7748f64d` with `R3_EXPECT_CARGO_LOCK=9359d7f1820ee5fb3d468d18e35bbf795f69565b` to test what production runs, and at `main` only before a gateway redeploy |
| The unit sandbox | A real systemd with the unit's properties | Not covered by R2 or R3. Covered on the host by step 1d (directory and `Custody.prepare`) and step 4f (bind, seal, both identities) |

Not verified: that the CI image has `mix`, `cargo`, `unshare` and `setpriv`, and that the guest
kernel allows new mount and network namespaces.

## 10. What was not checked

- **Nothing in sections 5 to 7 was executed on the host.** Host access was read-only.
- **No helper has run under systemd.** `gw-loader-check.sh`'s `systemd-run` branch,
  `env_validate`'s transient unit, the timed restore, `upgrades_hold` and `upgrades_release` were
  tested with stubs or not at all. That the installed binary honours `RUST_LOG=mjolnir_gateway=debug`
  is inferred; the script fails if the debug lines are missing.
- **The verifier never saw the controller serve the page.** It passed 26 of 26 for build
  `f7f1e7c9cdaccb98af73` when the project's reference server (`page/serve-built.mjs`) served it, but the
  controller's own plug and the gateway were not in that path. The request through the ingress
  socket with `http://call.worldtree.network` as the base (step 4f) is taken from the previous
  version of this runbook.
- **No release was built with the artifact then on record** (`f7f1e7c9cdaccb98af73`), and it had no
  acceptance review.
- **The certificate was not issued.** `Mjolnir.API.Certs.issue/2` and `Certs.remove/2` were read,
  not run, for this name. Let's Encrypt's limits are quoted from general knowledge.
- `Custody.prepare` through `rpc` (step 1d), the `setpriv` probes, the `421` for a wrong SNI.
- **The downgrade** to `79bfc50e…`: not exercised in either direction.
- **`mix test`**: not run. The audit and `deploy_test.sh` were.
- Whether any workflow depends on `extra_mounts` spawns (4.2): one running VM uses such mounts;
  three days of the Forgejo runner's journal do not mention them.
- That needrestart is the mechanism behind the 06:00 restarts: inferred from the hook and the timing.
- Compatibility of `main`'s controller with the installed sidecars and with the TAP pool on this host.
- The relay with this page; Safari; whether the CI image can run R2 and R3.
- Who created `/root/call-rollout/baseline` at 16:41 UTC today. It was not this revision.

## Appendix R — recovery without a working API

For root on the host, over SSH (or the hosting provider's console if SSH is gone). Nothing here
needs the controller, the operator socket or the Mac. Paths are literal so that it works in a
fresh shell. **Look first; a deploy that exited nonzero has often already rolled back.**

### R.1 Look. Change nothing.

```sh
systemctl is-active mjolnir mjolnir-gateway
systemctl list-units --no-legend 'mjolnir-release-*' 'mjolnir-manual-*' 'mjolnir-build-*'
readlink -f /opt/mjolnir; cat /opt/mjolnir/priv/release_id
for f in /root/call-rollout/release-*; do echo "$f: $(cat "$f")"; done
cmp /etc/systemd/system/mjolnir.service "$(readlink -f /opt/mjolnir)/systemd/mjolnir.service" && echo UNIT-MATCHES-LINK
grep -c '^MJOLNIR_CALL_' /etc/mjolnir/env
curl -q -sS --max-time 5 --unix-socket /run/mjolnir/operator.sock http://localhost/api/health; echo
journalctl -u mjolnir -n 40 --no-pager
```

- **A `mjolnir-release-*` or `mjolnir-manual-*` unit is listed:** an activation is still running,
  possibly its own rollback. **Wait for it** (it can take over ten minutes: two waits of up to
  300 s). Do nothing else meanwhile.
- The evidence of the activation in question, **by its candidate, never by "newest"**. The
  candidate is the staged tree the deploy printed near its start:

  ```sh
  grep -l '"candidate": "/opt/mjolnir-releases/<name the deploy printed>"' /var/lib/mjolnir/releases/*/activation.json
  python3 -c 'import json,sys; j=json.load(open(sys.argv[1])); print(j["phase"], j.get("failure"), "|", j["previous"], "->", j["candidate"])' <that file>
  ```

  `verified`: the deploy succeeded. `rolled_back`: the previous tree was restored and verified.
  `switched`, `rollback_requested` or `preflight`: it stopped part-way; the journal can lag behind
  what was done, so trust the link, the unit and the health answer you just read, not the phase.

### R.2 Decide.

- `mjolnir` is active, and the health answer carries the stamp of the tree the link points to,
  and `UNIT-MATCHES-LINK`: **the controller is not down.** Stop. If the link is the tree saved
  before the step, the rollback worked. Investigate the failure from the output; do not "repair".
- Otherwise the controller is down or half-switched. Go on.

Choose the tree to bring up, **from the saved files only**: the one that was active and verified
before the step that failed.

| Target | Allowed when |
|---|---|
| `release-2`, `release-3` (page-bearing) | Always. Starts with or without the call lines |
| `release-1` (`main`, no page) | Only with **no** call line in `/etc/mjolnir/env` (it refuses to start otherwise) |
| `release-0-baseline` (`79bfc50e…`) | Only if the gate passes: `. /root/call-rollout/call-rollout-lib.sh; downgrade_gate` (it reads files only). It ignores the call lines |

### R.3 Bring it up **[CHANGES PRODUCTION]**

```sh
T=$(cat /root/call-rollout/release-<N>)       # the target chosen above
test -x "$T/_build/prod/rel/mjolnir/bin/mjolnir" && test -s "$T/priv/release_id" && test -f "$T/systemd/mjolnir.service" && echo TREE-COMPLETE
exec 9>>/var/lib/mjolnir/releases/activation.lock; flock -n 9 && echo ACTIVATION-LOCK-HELD     # nothing printed: an activation holds it; go back to R.1
```

1. **The public call route**, if the listener will not be there afterwards (target without a
   page, or calls turned off below) and `/etc/mjolnir/gateway.d/call.toml` exists:
   `bash "$(cat /root/call-rollout/route-attempt)/withdraw-route.sh"`.
2. **The environment**, if the target must not see the call lines, or if the failed step was
   stage 4:
   - stage 4 just failed: `bash "$(cat /root/call-rollout/enable-attempt 2>/dev/null || ls -d /root/call-rollout/attempt-*-enable | tail -1)/restore-env.sh"`.
     It restores, compares, and restarts by itself; then skip to step 5.
   - otherwise, calls off from the current file, validated by the **target** tree:

     ```sh
     . /root/call-rollout/call-rollout-lib.sh
     attempt_new recover; env_candidate_off && ACTIVE_LINK="$T" env_validate off && env_install
     ```

     For `release-0-baseline` skip this: that release cannot evaluate the check and ignores the lines.
3. **The link**, atomically, then compare:

   ```sh
   ln -s "$T" /opt/mjolnir.next-$$ && mv -Tf /opt/mjolnir.next-$$ /opt/mjolnir && test "$(readlink -f /opt/mjolnir)" = "$T" && echo LINK-OK
   ```

4. **The unit that belongs to that tree**, then reload, clear the failure counter, restart:

   ```sh
   install -m 644 "$T/systemd/mjolnir.service" /etc/systemd/system/mjolnir.service.next && \
     mv -f /etc/systemd/system/mjolnir.service.next /etc/systemd/system/mjolnir.service && \
     cmp /etc/systemd/system/mjolnir.service "$T/systemd/mjolnir.service" && echo UNIT-OK
   systemctl daemon-reload
   systemctl reset-failed mjolnir
   systemctl restart mjolnir
   ```

   Each activation also saved the unit it replaced as
   `/var/lib/mjolnir/releases/<its directory>/mjolnir.service.previous`; that is a second copy of
   the previous tree's unit.
5. **Verify.**

   ```sh
   . /root/call-rollout/call-rollout-lib.sh; after_restart "$T"
   ```

   Or by hand, all of: `systemctl is-active mjolnir` is `active`; the health command from R.1
   prints the content of `$T/priv/release_id`; `pg_isready -h 10.200.0.1 -p 5432` says accepting;
   `pgrep -x cloud-hyperviso | wc -l` is the number in `/root/call-rollout/baseline/vmm-pids`;
   the same again a minute later; from the Mac `mj doctor`, `mj list` and one `mj exec`. Then
   `exec 9>&-`.

### R.4 It still does not start.

`journalctl -u mjolnir -n 80 --no-pager`. Causes this procedure can create:

| The journal says | Cause | Do |
|---|---|---|
| `call page: MJOLNIR_CALL_ORIGIN or MJOLNIR_CALL_TLS_INGRESS_SOCKET is set, but this release has no valid call page` | Call lines set, tree without a page | R.3 step 2 (calls off), restart |
| `dir_unsafe`, `untrusted_ancestor`, a custody or call ingress error | The socket directory or its owner or group | Calls off (R.3 step 2); the directory is recreated at the next start |
| `MJOLNIR_TAP_POOL_SIZE` | A value outside 0–64 was added by hand | Remove that line |
| the unit cannot read `/etc/mjolnir/env` | The file is missing after an interrupted rename | `ls -la /etc/mjolnir/env*`; the saved copy is `env.before` in the last attempt directory |

If none applies and no saved tree starts: stop changing things. The VMs are still running. Use
the contact and the off-host backup the owner wrote down in 4.1 item 4.

### R.5 The gateway is down, or will not start **[CHANGES PRODUCTION]**

```sh
journalctl -u mjolnir-gateway -n 40 --no-pager -o cat | sed 's/\x1b\[[0-9;]*m//g' | grep -E 'config load failed|Error|error' | tail -5
```

- `config load failed` naming a unix route, a conflict or a duplicate on `worldtree.network/call`:
  the collision of risk A1, or a bad route file. Take the call route out:

  ```sh
  bash "$(cat /root/call-rollout/route-attempt)/withdraw-route.sh"      # removes it, reset-failed, start
  # without that script (move, do not delete):
  mv /etc/mjolnir/gateway.d/call.toml /root/call-rollout/call.toml.removed-$(date -u +%s)
  systemctl reset-failed mjolnir-gateway; systemctl start mjolnir-gateway; systemctl is-active mjolnir-gateway
  ```

  Then `bash /root/call-rollout/gw-loader-check.sh absent /root/call-rollout/gw-recover-$(date -u +%s)`
  must print `OK absent`. Find the other declaration on the name (an app's custom domain) before
  the route goes back.
- `config load failed` about something else: this procedure did not cause it. The loader check
  above shows the same message without touching the service; fix the file it names.
- No `config load failed`, but an ACME or certificate error at start: not from a `[[cert]]` entry,
  which is skipped, never fatal. Compare `/etc/mjolnir/gateway.toml` with
  `gateway.toml.before` in the `attempt-*-cert` directory; `[acme]` must be unchanged.

## Appendix A — `gw-loader-check.sh`

Asks the installed gateway binary whether it accepts the gateway files (2.5). Root on the host.
It signals nothing and writes only its evidence directory and a temporary frozen copy under
`/run`, which it removes. ShellCheck clean.

**Test cases [run]**: 37 of 37, on this Mac, against a gateway built from tree `03a379bd…` (the
installed binary's source), with `GW_RUNNER=direct` and fixtures shaped like the production files.

| Case | Expectation | Result |
|---|---|---|
| t01 no route (`absent`); t02 good route file (`add`, 3 → 4 routes); t03 route installed (`present`); t04 route file with uppercase names | OK | OK |
| **r1** a single `[route]` table instead of `[[route]]` (review 4) | FAIL | FAIL: the loader rejects it, `invalid type: map, expected a sequence` |
| **r2** socket path with `/../` (review 4) | FAIL | FAIL: `path must not contain '.' or '..' segments` |
| **r3** a different, valid socket (review 4) | FAIL | FAIL: `the route file does not produce …` |
| **r4a** a TCP duplicate in hidden `.scratch.toml`; **r4b**, **r4c** a Unix duplicate there (review 4) | FAIL | FAIL: the gateway reads hidden `*.toml` files; rejected |
| **r5** duplicate Unix routes on another key (review 4) | FAIL | FAIL |
| **r6a** unreadable drop-in, **r6b** drop-in that is not UTF-8 (review 4: skipped, reduced table) | FAIL | FAIL: `config.dropin_read_error` |
| **r7**, **r7b** syntactically broken drop-in (review 4) | FAIL | FAIL: `config.dropin_parse_error` |
| c01 TCP route on the call key; c02 the same with a bad address; c03 alias on the key | FAIL | FAIL: `conflicts with a unix route` and similar |
| c04 `require_tls = "true"` (quoted); c05 no `require_tls`; c08 apex that is no `[[domain]]` | FAIL | FAIL: rejected by the loader |
| c06 route file with a second route; c07 forbidden section in the file; c09 a route that newly shadows an alias (one more warning) | FAIL | FAIL: more than the one route changes |
| c10 `call.toml` already exists; c11 it is a dangling link; c12 a drop-in is a link | FAIL | FAIL |
| c13 `present` with another socket; c14 `present` but no route; c15 `absent` but a route | FAIL | FAIL |
| c16 base file missing; c17 base file broken; c18 bad argument; c19 binary missing; c20 binary that is not a gateway | FAIL | FAIL |
| h01, h02 `hash` is stable and sees a change | — | as expected |

No case left a frozen directory behind.

<!-- file: gw-loader-check.sh -->

```bash
#!/usr/bin/env bash
# gw-loader-check.sh: ask the INSTALLED gateway binary whether it accepts the gateway files.
#
#   gw-loader-check.sh hash
#       sha256 list of the live inputs (base file and every entry of the drop-in directory).
#   gw-loader-check.sh absent  OUT
#       The live files load, and no unix route is in the table.
#   gw-loader-check.sh present OUT APEX SUB SOCKET
#       The live files load, and the table has exactly one unix route: APEX/SUB -> unix:SOCKET.
#   gw-loader-check.sh add     OUT APEX SUB SOCKET FILE
#       The live files load with no unix route (A). The live files plus FILE, placed as
#       gateway.d/call.toml, load too (B). B differs from A by that one unix route and nothing
#       else: no new warning, no skipped file, no other route.
#
# How. The base file and the WHOLE drop-in directory are copied to a private frozen directory.
# The gateway binary is started on the copy in a transient unit, as the gateway's user, in an
# empty network namespace, with STATE_DIRECTORY=/dev/null. The gateway parses and validates its
# configuration first, logs the result, then fails to create its state directory and exits. That
# is before it binds a listener, reads the Cloudflare token or contacts the certificate
# authority (native/mjolnir_gateway/src/main.rs: config load, then create_dir_all, then bind).
# The running gateway is not signalled and its files are not written.
#
# OUT is a new or existing private directory for the evidence (normalized loader logs and
# inputs.sha256). Exit 0 only for the stated expectation; every other outcome prints FAIL.
#
# Test overrides (not for production): GW_BIN, GW_SRC_BASE, GW_SRC_D, GW_RUNNER=direct,
# GW_FREEZE_ROOT, GW_USER, GW_GROUP.
set -euo pipefail
export LC_ALL=C

GW_BIN="${GW_BIN:-/usr/local/bin/mjolnir-gateway}"
SRC_BASE="${GW_SRC_BASE:-/etc/mjolnir/gateway.toml}"
SRC_D="${GW_SRC_D:-/etc/mjolnir/gateway.d}"
RUNNER="${GW_RUNNER:-systemd}"
FREEZE_ROOT="${GW_FREEZE_ROOT:-/run}"
GW_USER="${GW_USER:-mjolnir}"
GW_GROUP="${GW_GROUP:-mjolnir}"

fail() { echo "FAIL $*"; exit 1; }
sha() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }

# sha256 of the base file and of every regular file in the drop-in directory, with stable
# relative names. Anything that is not a regular file or a directory is listed as NONREGULAR.
hash_inputs() { # base dir
    [ -f "$1" ] && [ ! -L "$1" ] || { echo "MISSING-OR-LINK gateway.toml"; return 0; }
    printf '%s  gateway.toml\n' "$(sha "$1" | cut -d' ' -f1)"
    [ -d "$2" ] || { echo "NO-DROPIN-DIRECTORY"; return 0; }
    (cd "$2" && find . -mindepth 1 ! -type f ! -type d | sort | sed 's/^/NONREGULAR  gateway.d\//')
    (cd "$2" && find . -mindepth 1 -type f | sort | while IFS= read -r f; do
        printf '%s  gateway.d/%s\n' "$(sha "$f" | cut -d' ' -f1)" "${f#./}"
    done)
}

MODE="${1:-}"
if [ "$MODE" = hash ]; then
    [ $# -eq 1 ] || fail "usage: hash"
    hash_inputs "$SRC_BASE" "$SRC_D"
    exit 0
fi

case "$MODE" in
    absent)  [ $# -eq 2 ] || fail "usage: absent OUT" ;;
    present) [ $# -eq 5 ] || fail "usage: present OUT APEX SUB SOCKET" ;;
    add)     [ $# -eq 6 ] || fail "usage: add OUT APEX SUB SOCKET FILE" ;;
    *) fail "usage: hash | absent OUT | present OUT APEX SUB SOCKET | add OUT APEX SUB SOCKET FILE" ;;
esac
OUT="$2"; APEX="${3:-}"; SUB="${4:-}"; SOCKET="${5:-}"; FILE="${6:-}"
if [ "$MODE" != absent ]; then
    [[ "$APEX" =~ ^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$ ]] || fail "APEX must be a lowercase host name"
    [[ "$SUB" =~ ^[a-z0-9]([a-z0-9-]*[a-z0-9])?$ ]] || fail "SUB must be one lowercase label"
    [[ "$SOCKET" =~ ^(/[A-Za-z0-9_][A-Za-z0-9._-]*)+$ ]] || fail "SOCKET must be a plain absolute path"
fi
[ -x "$GW_BIN" ] || fail "gateway binary $GW_BIN is missing or not executable"
[ -f "$SRC_BASE" ] && [ ! -L "$SRC_BASE" ] || fail "base file $SRC_BASE is missing or a link"
if [ "$MODE" = add ]; then
    [ -f "$FILE" ] && [ ! -L "$FILE" ] || fail "route file $FILE is missing or a link"
    if [ -e "$SRC_D/call.toml" ] || [ -L "$SRC_D/call.toml" ]; then
        fail "$SRC_D/call.toml already exists; this procedure publishes only to an unused name"
    fi
fi
if [ "$RUNNER" = systemd ]; then
    [ "$(id -u)" = 0 ] || fail "run as root"
    case "$FREEZE_ROOT" in /tmp*|/var/tmp*|/root*|/home*) fail "the frozen copy must be outside /tmp and home directories (the unit cannot see them)" ;; esac
elif [ "$RUNNER" = direct ]; then
    # Direct execution exists for tests on a development machine only.
    [ "$(id -u)" != 0 ] || fail "GW_RUNNER=direct is refused for root"
else
    fail "GW_RUNNER must be systemd or direct"
fi

umask 077
mkdir -p "$OUT"
FREEZE="$(mktemp -d "$FREEZE_ROOT/gw-loader-check.XXXXXX")"
trap 'rm -rf -- "$FREEZE"' EXIT
chmod 755 "$FREEZE"

freeze() { # name
    mkdir "$FREEZE/$1"; chmod 755 "$FREEZE/$1"
    cp -p "$SRC_BASE" "$FREEZE/$1/gateway.toml" || fail "could not copy $SRC_BASE"
    if [ -d "$SRC_D" ]; then
        cp -a "$SRC_D" "$FREEZE/$1/gateway.d" || fail "could not copy $SRC_D"
    else
        mkdir "$FREEZE/$1/gateway.d"; chmod 755 "$FREEZE/$1/gateway.d"
    fi
}

run_loader() { # dir -> normalized log on stdout. The exit status is nonzero by design.
    {
        if [ "$RUNNER" = systemd ]; then
            systemd-run --quiet --wait --pipe --collect \
                -p User="$GW_USER" -p Group="$GW_GROUP" -p PrivateNetwork=yes -p NoNewPrivileges=yes \
                -p ProtectSystem=strict -p ProtectHome=yes -p PrivateTmp=yes -p CapabilityBoundingSet= \
                -p RuntimeMaxSec=30 -p MemoryMax=512M \
                -E GATEWAY_CONFIG="$1/gateway.toml" -E GATEWAY_CONFIG_D="$1/gateway.d" \
                -E STATE_DIRECTORY=/dev/null -E RUST_LOG=mjolnir_gateway=debug -E NO_COLOR=1 \
                "$GW_BIN" </dev/null 2>&1 || true
        else
            env -i PATH=/usr/bin:/bin GATEWAY_CONFIG="$1/gateway.toml" GATEWAY_CONFIG_D="$1/gateway.d" \
                STATE_DIRECTORY=/dev/null RUST_LOG=mjolnir_gateway=debug NO_COLOR=1 \
                "$GW_BIN" </dev/null 2>&1 || true
        fi
    } | sed -e $'s/\x1b\\[[0-9;]*m//g' -e 's/^[0-9]\{4\}-[0-9T:.-]*Z  *//' -e "s|$1|<cfg>|g"
}

count() { grep -c -- "$1" "$2" || true; }
field() { sed -n "s/.*event=\"config.loaded\".* $1=\([0-9][0-9]*\).*/\1/p" "$2"; }

# The loader must have accepted the files, stopped at the planned place, and shown every route.
accepted() { # log label
    local log="$1" label="$2" n
    if grep -q 'config load failed' "$log"; then
        grep 'config load failed' "$log" | sed "s/^/  $label: /"
        fail "$label: the gateway rejects these files (a restart on them exits)"
    fi
    [ "$(count 'event="config.loaded" source=Toml ' "$log")" = 1 ] || fail "$label: no single 'config.loaded source=Toml' line (see $log)"
    [ "$(count 'event="gateway.startup"' "$log")" = 1 ] || fail "$label: no 'gateway.startup' line (see $log)"
    [ "$(count '^Error: Os { code: 20,' "$log")" = 1 ] || fail "$label: the loader did not end at the state-directory stop (see $log)"
    if grep -E -q 'mjolnir_gateway: (Plaintext listener|TLS listener|ACME cert ready|Starting Iroh endpoint|Gateway ready|QUIC listener ready)' "$log"; then
        fail "$label: the gateway went past configuration loading (see $log)"
    fi
    for ev in config.dropin_read_error config.dropin_parse_error config.dropin_forbidden_section; do
        if grep -q "event=\"$ev\"" "$log"; then
            grep "event=\"$ev\"" "$log" | sed "s/^/  $label: /"
            fail "$label: the gateway skips part of a drop-in ($ev); the table is not what the files say"
        fi
    done
    n="$(field route_count "$log")"
    [ -n "$n" ] || fail "$label: no route_count"
    [ "$(count 'event="route.configured"' "$log")" = "$n" ] || fail "$label: $n routes loaded but not all were listed (debug logging is not active); the backend cannot be checked"
}

summary() { # log
    echo "LOADED apex_count=$(field apex_count "$1") route_count=$(field route_count "$1") alias_count=$(field alias_count "$1") unix_routes=$(count 'event="route.configured".* backend=unix:' "$1") warnings=$(count '^ *WARN ' "$1")"
}

freeze a
hash_inputs "$FREEZE/a/gateway.toml" "$FREEZE/a/gateway.d" > "$OUT/inputs.sha256"
if grep -q -E '^(NONREGULAR|MISSING-OR-LINK)' "$OUT/inputs.sha256"; then
    grep -E '^(NONREGULAR|MISSING-OR-LINK)' "$OUT/inputs.sha256"
    fail "a link or special file is among the gateway inputs"
fi
run_loader "$FREEZE/a" > "$OUT/loader-a.log"
accepted "$OUT/loader-a.log" "live files"
summary "$OUT/loader-a.log"
WANT="event=\"route.configured\" apex=$APEX subdomain=$SUB backend=unix:$SOCKET"
UNIX_A="$(count 'event="route.configured".* backend=unix:' "$OUT/loader-a.log")"

case "$MODE" in
    absent)
        [ "$UNIX_A" = 0 ] || fail "expected no unix route, found $UNIX_A"
        echo "OK absent: the installed gateway accepts the live files; no unix route"
        ;;
    present)
        [ "$UNIX_A" = 1 ] || fail "expected exactly one unix route, found $UNIX_A"
        grep -q -x -F -- "DEBUG mjolnir_gateway: $WANT" "$OUT/loader-a.log" || fail "the unix route is not $APEX/$SUB -> unix:$SOCKET"
        echo "OK present: the installed gateway accepts the live files; one unix route $APEX/$SUB -> unix:$SOCKET"
        ;;
    add)
        [ "$UNIX_A" = 0 ] || fail "the live files already hold a unix route"
        cp -a "$FREEZE/a" "$FREEZE/b" || fail "could not copy the frozen files"
        install -m 644 "$FILE" "$FREEZE/b/gateway.d/call.toml" || fail "could not place the route file"
        run_loader "$FREEZE/b" > "$OUT/loader-b.log"
        accepted "$OUT/loader-b.log" "live files + route file"
        summary "$OUT/loader-b.log"
        NA="$(field route_count "$OUT/loader-a.log")"; NB="$(field route_count "$OUT/loader-b.log")"
        [ "$NB" = "$((NA + 1))" ] || fail "route_count went from $NA to $NB, expected $((NA + 1))"
        [ "$(count 'event="route.configured".* backend=unix:' "$OUT/loader-b.log")" = 1 ] || fail "expected exactly one unix route with the route file"
        grep -q -x -F -- "DEBUG mjolnir_gateway: $WANT" "$OUT/loader-b.log" || fail "the route file does not produce $APEX/$SUB -> unix:$SOCKET"
        MERGED="INFO mjolnir_gateway::config: merged gateway drop-in event=\"config.dropin_merged\" path=<cfg>/gateway.d/call.toml routes=1 aliases=0"
        grep -q -x -F -- "$MERGED" "$OUT/loader-b.log" || fail "the route file was not merged as exactly one route and no alias"
        # B without its two expected lines must equal A with the route count raised by one.
        sed "s/ route_count=$NA / route_count=$NB /" "$OUT/loader-a.log" > "$OUT/loader-a.expected"
        grep -v -x -F -- "$MERGED" "$OUT/loader-b.log" | grep -v -x -F -- "DEBUG mjolnir_gateway: $WANT" > "$OUT/loader-b.rest" || true
        if ! diff "$OUT/loader-a.expected" "$OUT/loader-b.rest" > "$OUT/loader.diff"; then
            sed 's/^/  /' "$OUT/loader.diff" | head -20
            fail "the route file changes more than the one unix route (see $OUT/loader.diff)"
        fi
        echo "OK add: the installed gateway accepts the live files with the route file; the only change is $APEX/$SUB -> unix:$SOCKET (routes $NA -> $NB)"
        ;;
esac
```

## Appendix B — `verify-call-page.py`

Compares a served call page with an artifact directory. Read-only; `python3` and `curl`. Success
is exit status 0 **and** a last line starting with `PASS build`.

**Test cases [run]**: 37 of 37, against a synthetic artifact and a local server (TCP and Unix
socket) that serves it the way the controller does, with tampered artifacts and server faults.

| Case | Expectation | Result |
|---|---|---|
| p1 good; p2 good under `python3 -O`; p3 good through `--unix-socket` | PASS | PASS, 13 of 13 |
| **r1** the same asset twice in the tar (review 12), also under `-O` | FAIL | FAIL: `archive member … appears twice` |
| **r2** empty success policies (review 12), also under `-O` | FAIL | FAIL: `common keys are []` |
| **r3** no relay placeholder in the shell (review 12), also under `-O` | FAIL | FAIL |
| **r4a** archive digest differs from provenance; **r4b** manifest digest differs (review 12), also under `-O` | FAIL | FAIL |
| a1 provenance is not the accepted one; a2 other build id; a3 other asset count; a4 asset twice in the manifest; a5 policy without `{relays}`; a6 artifact directory missing | FAIL | FAIL (a6: `FAIL internal error: FileNotFoundError`, exit 1) |
| g1 relay `https://127.1:443`; g2 no port; g3 uppercase; g4 empty; g4b port 70000; g5 unknown option; g6 base URL with a path | FAIL | FAIL before any request |
| s0 the served relay list differs; s1 list not rendered; s2 `connect-src 'none'`; s3 a header twice; s4 `Set-Cookie`; s5 a denied path answers 200; s6 a redirect; s7 one asset byte changed; s8 wrong content type; s9 a denial with another policy | FAIL | FAIL, each naming the path and the header |
| s10 nothing listening; s11 Unix socket missing | FAIL | FAIL (`curl exit 7`) |

**Against the real artifact [run]**: build `f7f1e7c9cdaccb98af73` (the one on record at the time),
unpacked and served by the project's reference server `clients/call-crypto/page/serve-built.mjs`,
which applies the same route, header and denial rules as the controller's plug:
`PASS build f7f1e7c9cdaccb98af73: 26 of 26 checks passed (shell 2, assets 17, denials 7)`, exit 0,
also under `python3 -O`. With another expected relay than the one served: FAIL, 7 of 26, exit 1.
With `--assets 16` or the old build id: FAIL before any request.

<!-- file: verify-call-page.py -->

```python
#!/usr/bin/env python3
"""Compare a served call page with an artifact directory. Read-only; standard library and curl.

  verify-call-page.py ARTIFACT_DIR BASE_URL RELAYS --provenance-sha256 HEX --build-id ID
                      --assets N [--unix-socket PATH]

ARTIFACT_DIR holds provenance.json and the archive it names. BASE_URL has no path
(https://call.example.org, or http://call.example.org together with --unix-socket). RELAYS is the
MJOLNIR_CALL_RELAYS value. The three expected values come from the artifact's acceptance record,
not from ARTIFACT_DIR: the directory is checked against them before any request is made.

Success is BOTH exit status 0 AND a last line that starts with "PASS build". Every other outcome,
including an internal error, prints a line starting with "FAIL" and exits 1. No check uses assert,
so python3 -O changes nothing.
"""
import hashlib, html, io, json, os, re, subprocess, sys, tarfile, tempfile

PLACEHOLDER = b"__MJOLNIR_CALL_RELAYS__"
META = b'<meta name="mjolnir-call-relays" content="%s"'
# Host names only: the last label starts with a letter, so no address literal passes here.
RELAY = re.compile(r"\Ahttps://([a-z0-9]([a-z0-9-]*[a-z0-9])?\.)*[a-z]([a-z0-9-]*[a-z0-9])?:([1-9][0-9]{0,4})\Z")
HEX64 = re.compile(r"\A[0-9a-f]{64}\Z")
BUILD = re.compile(r"\A[0-9a-f]{16,64}\Z")
NAME = re.compile(r"\A[A-Za-z0-9_][A-Za-z0-9._-]*\Z")
COMMON_KEYS = {"Content-Security-Policy", "Referrer-Policy", "X-Content-Type-Options",
               "Cross-Origin-Opener-Policy", "Cross-Origin-Resource-Policy", "Permissions-Policy"}
DENY = {
    "cache-control": "no-store",
    "content-security-policy": "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
    "cross-origin-opener-policy": "same-origin", "cross-origin-resource-policy": "same-origin",
    "permissions-policy": "camera=(), microphone=(), display-capture=()",
    "referrer-policy": "no-referrer", "x-content-type-options": "nosniff",
    "content-type": "text/plain; charset=utf-8",
}
TEXT = {"text/javascript", "text/css", "text/html", "text/plain", "application/json"}


class Stop(Exception):
    """A check that makes the rest meaningless."""


def need(condition, message):
    if not condition:
        raise Stop(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def arguments(argv):
    need(len(argv) >= 3, "usage: ARTIFACT_DIR BASE_URL RELAYS --provenance-sha256 HEX --build-id ID --assets N [--unix-socket PATH]")
    art, base, relays_raw = argv[0], argv[1].rstrip("/"), argv[2]
    opts, rest = {}, argv[3:]
    need(len(rest) % 2 == 0, "options come in pairs")
    for key, value in zip(rest[0::2], rest[1::2]):
        need(key in ("--provenance-sha256", "--build-id", "--assets", "--unix-socket") and key not in opts,
             "unknown or repeated option %s" % key)
        opts[key] = value
    for key in ("--provenance-sha256", "--build-id", "--assets"):
        need(key in opts, "%s is required" % key)
    need(HEX64.match(opts["--provenance-sha256"]), "--provenance-sha256 must be 64 lowercase hex digits")
    need(BUILD.match(opts["--build-id"]), "--build-id must be 16 to 64 lowercase hex digits")
    need(re.match(r"\A[1-9][0-9]{0,3}\Z", opts["--assets"]), "--assets must be a positive count")
    need(re.match(r"\Ahttps?://[a-z0-9.-]+(:[0-9]+)?\Z", base), "BASE_URL must be scheme://host[:port] with no path")
    relays = [r for r in re.split(r"[\s,]+", relays_raw) if r]
    need(1 <= len(relays) <= 4 and len(set(relays)) == len(relays)
         and all(RELAY.match(r) and int(r.rsplit(":", 1)[1]) <= 65535 for r in relays),
         "RELAYS must be one to four distinct https://name:port values, lowercase, with a host name")
    sock = opts.get("--unix-socket")
    need(sock is None or re.match(r"\A(/[A-Za-z0-9_][A-Za-z0-9._-]*)+\Z", sock), "--unix-socket must be a plain absolute path")
    return art, base, relays, opts["--provenance-sha256"], opts["--build-id"], int(opts["--assets"]), sock


def load_artifact(art, want_prov, want_build, want_assets):
    """Check the directory against the independently held values. Returns the page parts."""
    prov_bytes = open(os.path.join(art, "provenance.json"), "rb").read()
    need(sha(prov_bytes) == want_prov, "provenance.json is not the accepted one (sha256 %s)" % sha(prov_bytes))
    prov = json.loads(prov_bytes)
    need(isinstance(prov, dict) and isinstance(prov.get("page"), dict) and isinstance(prov.get("archive"), dict),
         "provenance.json has no page or archive section")
    need(prov["page"].get("build_id") == want_build, "provenance build id is %r, expected %s" % (prov["page"].get("build_id"), want_build))
    name = prov["archive"].get("name")
    need(isinstance(name, str) and NAME.match(name), "provenance archive name is not a plain file name")
    tar_bytes = open(os.path.join(art, name), "rb").read()
    need(sha(tar_bytes) == prov["archive"].get("sha256") and len(tar_bytes) == prov["archive"].get("size"),
         "the archive does not match the digest and size in provenance.json")
    members = {}
    with tarfile.open(fileobj=io.BytesIO(tar_bytes)) as tar:
        for m in tar.getmembers():
            need(m.isfile() or m.isdir(), "archive member %s is not a regular file or directory" % m.name)
            need(m.name not in members, "archive member %s appears twice" % m.name)
            members[m.name] = tar.extractfile(m).read() if m.isfile() else None
    for required in ("manifest.json", "index.html", "security-headers.json"):
        need(isinstance(members.get(required), bytes), "archive has no %s" % required)
    need(sha(members["manifest.json"]) == prov["page"].get("manifest_sha256"),
         "manifest.json does not match the manifest digest in provenance.json")
    manifest = json.loads(members["manifest.json"])
    need(manifest.get("build_id") == want_build, "manifest build id is %r, expected %s" % (manifest.get("build_id"), want_build))
    for part, member in (("shell", "index.html"), ("headers", "security-headers.json")):
        entry = manifest.get(part)
        need(isinstance(entry, dict) and entry.get("sha256") == sha(members[member]) and entry.get("size") == len(members[member]),
             "%s does not match the manifest's %s entry" % (member, part))
    assets = manifest.get("assets")
    need(isinstance(assets, list) and assets, "manifest lists no assets")
    need(len(assets) == want_assets, "manifest lists %d assets, expected %d" % (len(assets), want_assets))
    seen, parts = set(), []
    for a in assets:
        need(isinstance(a, dict) and isinstance(a.get("name"), str) and NAME.match(a["name"]) and isinstance(a.get("type"), str),
             "manifest asset entry is malformed")
        need(a["name"] not in seen, "manifest lists asset %s twice" % a["name"])
        seen.add(a["name"])
        data = members.get("assets/%s/%s" % (want_build, a["name"]))
        need(isinstance(data, bytes), "archive has no asset %s" % a["name"])
        need(sha(data) == a.get("sha256") and len(data) == a.get("size"), "asset %s does not match its manifest entry" % a["name"])
        parts.append((a["name"], a["type"], data))
    policy = json.loads(members["security-headers.json"])
    need(isinstance(policy, dict) and policy.get("schema") == "mjolnir-call-headers/1", "security-headers.json has another schema")
    for section in ("common", "shell", "asset"):
        need(isinstance(policy.get(section), dict) and all(isinstance(v, str) for v in policy[section].values()),
             "security-headers.json has no %s section" % section)
    need(set(policy["common"]) == COMMON_KEYS, "security-headers.json common keys are %s" % sorted(policy["common"]))
    csp = policy["common"]["Content-Security-Policy"]
    need("default-src 'none'" in csp and csp.count("connect-src {relays};") == 1, "the policy has no single connect-src {relays} directive")
    need(policy["shell"].get("Cache-Control") == "no-store" and "Cache-Control" in policy["asset"],
         "the policy lacks Cache-Control for the shell or the assets")
    need(members["index.html"].count(PLACEHOLDER) == 1 and (META % PLACEHOLDER) in members["index.html"],
         "index.html does not hold the relay placeholder exactly once, in the relay meta tag")
    return members["index.html"], parts, policy


def fetch(base, path, sock):
    """One direct request. No curl config file, no proxy, no redirect."""
    with tempfile.TemporaryDirectory() as d:
        h, b = os.path.join(d, "h"), os.path.join(d, "b")
        cmd = ["curl", "-q", "-sS", "--noproxy", "*", "--max-time", "20", "--max-redirs", "0", "-D", h, "-o", b]
        if sock:
            cmd += ["--unix-socket", sock]
        env = {k: v for k, v in os.environ.items() if not k.lower().endswith("_proxy")}
        r = subprocess.run(cmd + [base + path], capture_output=True, text=True, env=env, timeout=40)
        if r.returncode:
            return None, {}, b"", "curl exit %d %s" % (r.returncode, r.stderr.strip())
        lines = open(h, "rb").read().decode("latin-1").split("\r\n")
        statuses = [line for line in lines if line.startswith("HTTP/")]
        if len(statuses) != 1 or len(statuses[0].split()) < 2 or not statuses[0].split()[1].isdigit():
            return None, {}, b"", "expected one response, got status lines %r" % statuses
        headers = {}
        for line in lines[1:]:
            if ":" in line:
                k, v = line.split(":", 1)
                headers.setdefault(k.strip().lower(), []).append(v.strip())
        return int(statuses[0].split()[1]), headers, open(b, "rb").read(), ""


def main(argv):
    art, base, relays, want_prov, want_build, want_assets, sock = arguments(argv)
    shell_raw, assets, policy = load_artifact(art, want_prov, want_build, want_assets)
    connect = " ".join(relays)
    want = lambda kind: {k.lower(): v.replace("{relays}", connect)
                         for k, v in {**policy["common"], **policy[kind]}.items()}
    need(("connect-src %s;" % connect) in want("shell")["content-security-policy"], "the expected policy does not name the relays")
    shell = shell_raw.replace(PLACEHOLDER, html.escape(connect).encode())
    need((META % html.escape(connect).encode()) in shell, "the expected shell does not name the relays")
    failures, passed = [], 0

    def check(label, path, status, headers, body):
        nonlocal passed
        got, hs, data, err = fetch(base, path, sock)
        problems = [err] if err else []
        if not err:
            if got != status:
                problems.append("status %s, expected %s" % (got, status))
            for k, v in headers.items():
                if hs.get(k) != [v]:
                    problems.append("%s is %r, expected %r" % (k, hs.get(k), v))
            for banned in ("set-cookie", "location"):
                if banned in hs:
                    problems.append("unexpected %s header" % banned)
            if data != body:
                problems.append("body differs (%d bytes sha256 %s, expected %d bytes)" % (len(data), sha(data)[:12], len(body)))
        if problems:
            failures.append("%s %s: %s" % (label, path, "; ".join(problems)))
        else:
            passed += 1

    for path in ("/call", "/call/"):
        check("shell", path, 200, {**want("shell"), "content-type": "text/html; charset=utf-8"}, shell)
    for name, ctype, data in assets:
        check("asset", "/call/assets/%s/%s" % (want_build, name), 200,
              {**want("asset"), "content-type": ctype + ("; charset=utf-8" if ctype in TEXT else "")}, data)
    denials = ["/", "/api/health", "/api/vms", "/call?x=1", "/call/assets/%s/absent.js" % want_build,
               "/call/assets/%s/%s" % ("0" * 20, assets[0][0]), "/auth/login"]
    for path in denials:
        check("deny", path, 404, DENY, b"not found")

    total = 2 + len(assets) + len(denials)
    for f in failures:
        print("FAIL", f)
    ok = not failures and passed == total and total >= 10
    print("%s build %s: %d of %d checks passed (shell 2, assets %d, denials %d); connect-src %s; provenance %s"
          % ("PASS" if ok else "FAIL", want_build, passed, total, len(assets), len(denials), connect, want_prov[:12]))
    return 0 if ok else 1


if __name__ == "__main__":
    try:
        code = main(sys.argv[1:])
    except Stop as stop:
        print("FAIL", stop)
        code = 1
    except BaseException as exc:  # an internal error is a failure, never a silent exit
        print("FAIL internal error: %s: %s" % (type(exc).__name__, exc))
        code = 1
    sys.exit(code)
```

With several relays, pass them in the configured order, joined by commas.

## Appendix C — `call-rollout-lib.sh`

The host-side helpers the stages call. Sourcing it changes nothing. ShellCheck clean.

| Function | Changes production? |
|---|---|
| `call_inputs`, `save_once`, `attempt_new`, `gwlog`, `health`, `health_release`, `env_grammar`, `rpc`, `sites`, `sites_same`, `call_probe`, `vm_pids`, `baseline_save`, `after_restart`, `record_release`, `downgrade_gate`, `env_candidate_on`, `env_candidate_off`, `route_gone` | No (`rpc` runs whatever expression it is given) |
| `env_validate`, `route_prepare` | No; **[TRANSIENT]** |
| `upgrades_hold`, `upgrades_release`, `env_install`, `route_publish`, and the generated `restore-env.sh` and `withdraw-route.sh` | **Yes** |

**Test cases [run]**: 151 of 151 checks, on this Mac, with `systemctl`, `journalctl`,
`systemd-run`, `curl`, `pgrep`, `pg_isready` and `install` replaced by stubs, and the route
functions calling the real `gw-loader-check.sh` with the locally built gateway. The validation
expression that `env_validate` generates was separately run against the compiled controller
**[run]**: with the five values it reports origin, relays, ingress and peers as true (the page is
not embedded in a local build); a relay without a port, group 989 and another origin each turn
their check false; the off expression passes with nothing set and refuses with the origin set.

| Group (checks) | What was exercised |
|---|---|
| inputs (9) | good values; build id `../../etc`, empty; short digest; relay uppercase, no port, with a space, five relays; asset count 0 |
| `save_once`, `attempt_new` (6) | first write; same value again; another value refused and the first kept; a bad attempt name |
| environment grammar (18) | the good file; thirteen refusals (`$(…)`, backticks, both quote kinds, a space, `export`, `;`, `#`, backslash, a `;` comment, `\|`, `${…}`, `A =x`); no final newline; CRLF; a link; no value is printed; `rpc` refuses a non-plain file |
| stage 4 enable (29) | candidate is the saved file plus the five exact lines, mode 600, live file untouched; a second candidate in the same attempt refused; **install refused without validation, after a refused validation, when validation could not run, and when the candidate was edited after validation**; install; a second install refused; restore (restored, `reset-failed` and `restart` called); restore when already restored; **restore refuses when someone else changed the file, and does nothing**; `--force`; already enabled; bad grammar; no inputs; live file changed between save and install |
| disable (9) | exactly the call lines removed and a later unrelated edit kept; validated off; install; restore re-enables; nothing to remove; an unknown `MJOLNIR_CALL_` key refused |
| sites and baseline (14) | good; same; a status changed; an unfetchable URL; no baseline on failure; empty list; missing file; no VM; an earlier plain `baseline` directory refused and untouched; an invalid certificate reported; an earlier baseline kept on refresh |
| `after_restart` (13) | good; link on another tree; the old release answers; unit not active; Postgres down; health fails; no socket (all: explicit FAIL at the deadline); **a restart loop**; a baseline VM gone; a new VM tolerated; no argument; process ids of different lengths, with none and with one gone |
| `record_release` (11) | good and saved; same again; label taken; phase `rolled_back`; evidence of another activation; another previous tree; **a directory instead of the printed evidence path**; no journal; previous stage not recorded; another release running |
| `downgrade_gate` (5) | Linux-only records; a microkernel record; a registry `guest_kind`; no records; an unreadable record |
| upgrades (7) | hold; release; an upgrade run in progress (timer untouched); a package tool running |
| stage 5 route (29) | prepare (nothing published); publish (file present, mode 644, no temporary file left); a second publish refused; withdraw; gone; withdraw when already gone; **reload failed → withdrawn**; **no confirmation within the deadline → withdrawn**; another route count → withdrawn; a skipped drop-in → withdrawn; **inputs changed after prepare → not published**; destination is a dangling link; a TCP collision at prepare; gateway down; **a gateway restart during the reload → withdrawn**; publish without prepare; withdraw refuses a file it did not publish and does nothing; `--force` with the gateway down runs `reset-failed` and `start`, not `reload`; `route_gone` with broken remaining files |

Not exercised: anything through a real `systemctl`, `journalctl` or `systemd-run` (section 10).

<!-- file: call-rollout-lib.sh -->

```bash
# call-rollout-lib.sh: host-side helpers for docs/runbooks/call-page-rollout.md.
#
#   . /root/call-rollout/call-rollout-lib.sh        (root, bash; again in every new shell)
#
# Sourcing changes nothing. Functions that change production say so in their first comment line
# and print "CHANGES PRODUCTION" before they act. Every function prints a last line that starts
# with OK or FAIL and returns 0 only for OK. Nothing here prints a value from /etc/mjolnir/env.
#
# Fixed inputs of this rollout (docs/runbooks/call-page-rollout.md, section 4):
CALL_APEX=worldtree.network
CALL_SUB=call
CALL_HOST=call.worldtree.network
CALL_SOCK=/run/mjolnir-call/ingress.sock
CALL_GID=988
# Paths. The defaults are the production ones; tests point them at fixtures.
W="${W:-/root/call-rollout}"
ENV_FILE="${ENV_FILE:-/etc/mjolnir/env}"
ACTIVE_LINK="${ACTIVE_LINK:-/opt/mjolnir}"
EVIDENCE_ROOT="${EVIDENCE_ROOT:-/var/lib/mjolnir/releases}"
OPSOCK="${OPSOCK:-/run/mjolnir/operator.sock}"
CHECKS_JSON="${CHECKS_JSON:-/etc/mjolnir/release-checks.json}"
GW_DROPINS="${GW_DROPINS:-/etc/mjolnir/gateway.d}"
GW_CHECK="${GW_CHECK:-$W/gw-loader-check.sh}"
PG_HOST="${PG_HOST:-10.200.0.1}"
AFTER_RESTART_DEADLINE="${AFTER_RESTART_DEADLINE:-150}"
AFTER_RESTART_SETTLE="${AFTER_RESTART_SETTLE:-20}"
RELOAD_DEADLINE="${RELOAD_DEADLINE:-15}"
CALL_KEYS='ORIGIN|RELAYS|TLS_INGRESS_SOCKET|TLS_INGRESS_OWNER|TLS_INGRESS_GROUP|INGRESS_PEERS'

_fail() { echo "FAIL $*"; return 1; }
_sha() { sha256sum "$1" 2>/dev/null | cut -d' ' -f1; }
_now() { date -u +%Y%m%dT%H%M%SZ; }

# ---- inputs ---------------------------------------------------------------------------------

# call_inputs BUILD_ID PROVENANCE_SHA256 ASSET_COUNT RELAYS
# The four values come from the artifact's acceptance record and the owner, typed by hand.
# Nothing is read from an artifact directory. Sets ART_BUILD ART_SHA ART_ASSETS CALL_RELAYS ART_HOST.
call_inputs() {
    [ $# -eq 4 ] || { _fail "usage: call_inputs BUILD_ID PROVENANCE_SHA256 ASSET_COUNT RELAYS"; return 1; }
    [[ "$1" =~ ^[0-9a-f]{16,64}$ ]] || { _fail "BUILD_ID must be 16 to 64 lowercase hex digits"; return 1; }
    [[ "$2" =~ ^[0-9a-f]{64}$ ]] || { _fail "PROVENANCE_SHA256 must be 64 lowercase hex digits"; return 1; }
    [[ "$3" =~ ^[1-9][0-9]{0,3}$ ]] || { _fail "ASSET_COUNT must be a positive number"; return 1; }
    [[ "$4" =~ ^https://[a-z0-9.-]+:[0-9]{1,5}(,https://[a-z0-9.-]+:[0-9]{1,5}){0,3}$ ]] ||
        { _fail "RELAYS must be one to four https://name:port values joined by commas, lowercase, no spaces"; return 1; }
    ART_BUILD="$1"; ART_SHA="$2"; ART_ASSETS="$3"; CALL_RELAYS="$4"
    ART_HOST="/var/lib/mjolnir/call-artifacts/$ART_BUILD"
    echo "OK inputs: build $ART_BUILD, provenance ${ART_SHA:0:12}, $ART_ASSETS assets, relays $CALL_RELAYS, host path $ART_HOST"
}

_need_inputs() {
    [[ "${ART_BUILD:-}" =~ ^[0-9a-f]{16,64}$ && "${ART_SHA:-}" =~ ^[0-9a-f]{64}$ && -n "${CALL_RELAYS:-}" ]] ||
        { _fail "run call_inputs first"; return 1; }
}

# save_once NAME VALUE: write $W/NAME once. A second write with another value is refused.
save_once() {
    [ $# -eq 2 ] && [[ "$1" =~ ^[a-z0-9][a-z0-9.-]*$ ]] || { _fail "usage: save_once NAME VALUE"; return 1; }
    if [ -e "$W/$1" ]; then
        [ "$(cat "$W/$1")" = "$2" ] && { echo "OK $1 already holds $2"; return 0; }
        _fail "$W/$1 already holds $(cat "$W/$1"); it is not overwritten"; return 1
    fi
    ( umask 077; mkdir -p "$W" && printf '%s\n' "$2" > "$W/$1" ) || { _fail "could not write $W/$1"; return 1; }
    echo "OK saved $1 = $2"
}

# attempt_new NAME: a new private directory for one attempt. Sets ATT. Never reuses a directory.
attempt_new() {
    [ $# -eq 1 ] && [[ "$1" =~ ^[a-z0-9-]+$ ]] || { _fail "usage: attempt_new NAME"; return 1; }
    local d; d="$W/attempt-$(_now)-$1"
    ( umask 077; mkdir -p "$W" && mkdir "$d" ) || { _fail "could not create $d (it must not exist)"; return 1; }
    ATT="$d"
    printf '%s\n' "$1" > "$ATT/intent"
    echo "OK attempt directory $ATT"
    echo "   after a reconnect:  . $W/call-rollout-lib.sh; ATT=$ATT"
}

_need_att() { [ -n "${ATT:-}" ] && [ -d "$ATT" ] || { _fail "run attempt_new first (or set ATT after a reconnect)"; return 1; }; }

# ---- reading the live system ----------------------------------------------------------------

# Gateway journal as plain text. Arguments go to journalctl.
gwlog() { journalctl -u mjolnir-gateway --no-pager -o cat "$@" | sed $'s/\x1b\\[[0-9;]*m//g'; }

# Health through the operator socket only. No TCP fallback, no proxy, no curl config file.
health() {
    [ -S "$OPSOCK" ] || { _fail "operator socket $OPSOCK is missing"; return 1; }
    curl -q -sS --noproxy '*' --max-time 5 --unix-socket "$OPSOCK" http://localhost/api/health
}
health_release() { health | python3 -c 'import json,sys; print(json.load(sys.stdin)["release"])'; }

# env_grammar FILE: every line is blank, a comment, or NAME=value with no shell-active character.
# Prints counts and line numbers only, never a value.
env_grammar() {
    [ $# -eq 1 ] && [ -f "$1" ] && [ ! -L "$1" ] || { _fail "usage: env_grammar FILE (a regular file)"; return 1; }
    local bad last
    bad="$(grep -n -v -E '^([[:space:]]*(#.*)?|[A-Za-z_][A-Za-z0-9_]*=[^][:space:]$`"'"'"'\\;&|<>()*?~#{}!]*)$' "$1" | cut -d: -f1 | tr '\n' ' ')"
    last="$(tail -c1 "$1" | od -An -c | tr -d ' ')"
    [ -z "$bad" ] || { _fail "$1: lines that are not plain NAME=value: $bad"; return 1; }
    [ "$last" = '\n' ] || { _fail "$1 does not end with a newline"; return 1; }
    echo "OK $1: $(grep -c -E '^[A-Za-z_][A-Za-z0-9_]*=' "$1") assignments, plain grammar, call lines: $(grep -c -E '^MJOLNIR_CALL_' "$1" || true)"
}

# rpc EXPRESSION: evaluate in the running controller, the way the activation verifier does.
# Refused unless the environment file has the plain grammar (it is sourced by bash here).
rpc() {
    [ $# -eq 1 ] || { _fail "usage: rpc 'EXPRESSION'"; return 1; }
    env_grammar "$ENV_FILE" >/dev/null || { _fail "$ENV_FILE is not plain NAME=value; rpc refused"; return 1; }
    ( set -a; . "$ENV_FILE"; set +a; unset RELEASE_ROOT; "$ACTIVE_LINK/_build/prod/rel/mjolnir/bin/mjolnir" rpc "$1" )
}

# sites: one "status url" line per URL the activation probe watches. Fails on an empty list, a
# URL that cannot be fetched, or status 000.
sites() {
    python3 - "$CHECKS_JSON" <<'PY'
import json, subprocess, sys
try:
    urls = json.load(open(sys.argv[1])).get("urls", [])
except Exception as exc:
    print("FAIL cannot read %s: %s" % (sys.argv[1], type(exc).__name__)); sys.exit(1)
if not urls:
    print("FAIL no URL in %s" % sys.argv[1]); sys.exit(1)
bad = 0
for u in sorted(urls):
    r = subprocess.run(["curl", "-q", "-sS", "--noproxy", "*", "-o", "/dev/null", "--max-time", "8",
                        "-w", "%{http_code}", u], capture_output=True, text=True)
    code = r.stdout.strip() if r.returncode == 0 and r.stdout.strip() else "000"
    bad += code == "000"
    print(code, u)
if bad:
    print("FAIL %d of %d URLs could not be fetched" % (bad, len(urls))); sys.exit(1)
PY
}

# sites_same: fetch again and compare with the baseline saved by baseline_save.
sites_same() {
    _need_att || return 1
    local out; out="$ATT/http.$(_now)"
    sites > "$out" || { tail -3 "$out"; _fail "site probe did not complete (see $out)"; return 1; }
    diff "$W/baseline/http" "$out" || { _fail "a watched site changed status (baseline left, now right)"; return 1; }
    echo "OK $(wc -l < "$out" | tr -d ' ') watched URLs answer as in the baseline"
}

# call_probe: what the call host answers right now, on fresh connections. Prints two lines.
# "certificate=valid" means a request that verifies the certificate for the name succeeded.
call_probe() {
    local out rc fmt='status=%{http_code} location=%{redirect_url}'
    out="$(curl -q -sS --noproxy '*' -o /dev/null --max-time 10 --max-redirs 0 -w "$fmt" "https://$CALL_HOST/call" 2>/dev/null)"; rc=$?
    if [ "$rc" -eq 0 ]; then
        echo "https certificate=valid $out"
    elif out="$(curl -q -sS --noproxy '*' -k -o /dev/null --max-time 10 --max-redirs 0 -w "$fmt" "https://$CALL_HOST/call" 2>/dev/null)"; then
        echo "https certificate=NOT-VALID(curl exit $rc) $out"
    else
        echo "https unreachable(curl exit $rc)"
    fi
    if out="$(curl -q -sS --noproxy '*' -o /dev/null --max-time 10 --max-redirs 0 -w "$fmt" "http://$CALL_HOST/call" 2>/dev/null)"; then
        echo "http $out"
    else
        echo "http unreachable"
    fi
}

# vm_pids: the hypervisor processes, one pid per line, in the byte order comm(1) needs.
vm_pids() { pgrep -x cloud-hyperviso | LC_ALL=C sort; }

# baseline_save: record the state before a stage. Writes only under $W/baseline. Never
# overwrites an earlier baseline: a refresh goes to a new dated directory and moves the link.
baseline_save() {
    local d; d="$W/baseline-$(_now)"
    if [ -e "$W/baseline" ] && [ ! -L "$W/baseline" ]; then
        _fail "$W/baseline is a plain directory from an earlier procedure; move it aside first: mv $W/baseline $W/baseline-earlier"; return 1
    fi
    ( umask 077; mkdir -p "$W" && mkdir "$d" ) || { _fail "could not create $d"; return 1; }
    readlink -f "$ACTIVE_LINK" > "$d/release"
    vm_pids > "$d/vmm-pids"
    [ -s "$d/vmm-pids" ] || { _fail "no hypervisor process found; the guest inventory must not be empty"; return 1; }
    sites > "$d/http" || { tail -3 "$d/http"; _fail "site probe did not complete; no baseline"; return 1; }
    call_probe > "$d/call-probe"
    rm -f "$W/baseline"
    ln -s "$d" "$W/baseline" || { _fail "could not point $W/baseline at $d"; return 1; }
    echo "OK baseline $d: release $(cat "$d/release"), $(wc -l < "$d/vmm-pids" | tr -d ' ') VMs, $(wc -l < "$d/http" | tr -d ' ') URLs"
    echo "   read $d/http now: every status must be one you can explain"
}

# after_restart EXPECTED_TREE: bounded proof that the controller is up on that tree.
# Fails explicitly at the deadline. Success needs every check, in this order.
after_restart() {
    [ $# -eq 1 ] && [ -d "$1" ] || { _fail "usage: after_restart /opt/mjolnir-releases/<tree>"; return 1; }
    local tree="$1" stamp deadline inv inv2 got="" missing
    stamp="$(cat "$tree/priv/release_id" 2>/dev/null)"
    [ -n "$stamp" ] || { _fail "$tree has no priv/release_id"; return 1; }
    [ "$(readlink -f "$ACTIVE_LINK")" = "$tree" ] || { _fail "$ACTIVE_LINK points at $(readlink -f "$ACTIVE_LINK"), not $tree"; return 1; }
    deadline=$(( $(date +%s) + AFTER_RESTART_DEADLINE ))
    while :; do
        if systemctl is-active -q mjolnir; then
            got="$(health_release 2>/dev/null || true)"
            [ "$got" = "$stamp" ] && pg_isready -q -h "$PG_HOST" -p 5432 -t 5 && break
        fi
        if [ "$(date +%s)" -ge "$deadline" ]; then
            systemctl show mjolnir -p ActiveState -p SubState -p NRestarts -p Result 2>/dev/null | tr '\n' ' '; echo
            _fail "controller not ready ${AFTER_RESTART_DEADLINE}s after the restart (health release '${got:-none}', expected '$stamp')"; return 1
        fi
        sleep 3
    done
    # No restart loop: the same invocation must still be healthy after the settle time.
    inv="$(systemctl show mjolnir -p InvocationID --value)"
    sleep "$AFTER_RESTART_SETTLE"
    inv2="$(systemctl show mjolnir -p InvocationID --value)"
    [ -n "$inv" ] && [ "$inv" = "$inv2" ] || { _fail "the controller restarted again during the settle time"; return 1; }
    [ "$(health_release 2>/dev/null || true)" = "$stamp" ] || { _fail "health no longer answers with $stamp"; return 1; }
    pg_isready -q -h "$PG_HOST" -p 5432 -t 5 || { _fail "tenant Postgres on $PG_HOST:5432 is not accepting connections"; return 1; }
    missing="$(LC_ALL=C comm -23 <(LC_ALL=C sort "$W/baseline/vmm-pids") <(vm_pids) | tr '\n' ' ')"
    [ -z "$missing" ] || { _fail "hypervisor processes from the baseline are gone: $missing"; return 1; }
    echo "OK controller ready: release $stamp, invocation $inv, Postgres accepting, all $(wc -l < "$W/baseline/vmm-pids" | tr -d ' ') baseline VMs still running ($(vm_pids | wc -l | tr -d ' ') now)"
}

# record_release LABEL PREVIOUS_LABEL EVIDENCE_DIR: after a deploy, check its own evidence
# directory (printed by deploy.sh as "Release verified; evidence: ...") and save the tree path
# once under $W/LABEL. Never looks for "the newest" directory.
record_release() {
    [ $# -eq 3 ] || { _fail "usage: record_release LABEL PREVIOUS_LABEL EVIDENCE_DIR"; return 1; }
    local label="$1" prev="$2" ev="$3" phase previous candidate live stamp
    [[ "$ev" =~ ^$EVIDENCE_ROOT/[0-9]+-[0-9]+$ ]] || { _fail "EVIDENCE_DIR must be $EVIDENCE_ROOT/<number>-<pid>, as deploy.sh printed it"; return 1; }
    [ -s "$W/$prev" ] || { _fail "$W/$prev is missing; the previous stage was not recorded"; return 1; }
    read -r phase previous candidate < <(python3 -c 'import json,sys
j = json.load(open(sys.argv[1] + "/activation.json")); print(j["phase"], j["previous"], j["candidate"])' "$ev" 2>/dev/null) ||
        { _fail "$ev/activation.json is missing or unreadable"; return 1; }
    live="$(readlink -f "$ACTIVE_LINK")"
    [ "$phase" = verified ] || { _fail "activation phase is '$phase', not 'verified'"; return 1; }
    [ "$candidate" = "$live" ] || { _fail "the evidence is for $candidate but $ACTIVE_LINK points at $live"; return 1; }
    [ "$previous" = "$(cat "$W/$prev")" ] || { _fail "the evidence says the previous tree was $previous, but $prev holds $(cat "$W/$prev")"; return 1; }
    [ "$candidate" != "$previous" ] || { _fail "candidate and previous are the same tree"; return 1; }
    stamp="$(cat "$live/priv/release_id" 2>/dev/null)"
    [ -n "$stamp" ] && [ "$(health_release 2>/dev/null || true)" = "$stamp" ] || { _fail "the running controller does not report release '$stamp'"; return 1; }
    cmp -s /etc/systemd/system/mjolnir.service "$live/systemd/mjolnir.service" 2>/dev/null || [ -n "${LIB_TEST:-}" ] ||
        { _fail "the installed unit is not $live/systemd/mjolnir.service"; return 1; }
    save_once "$label" "$live" || return 1
    echo "OK $label = $live (verified, previous $previous, release $stamp)"
}

# downgrade_gate: may the host go back to the release saved as release-0-baseline?
# Yes only while no guest of a kind that release cannot manage exists. Read-only.
downgrade_gate() {
    python3 - "${STATE_DIR:-/var/lib/mjolnir/state}" "${REGISTRY_DIR:-/var/lib/mjolnir/deploy/registry}" <<'PY'
import glob, json, os, sys
state, registry = sys.argv[1], sys.argv[2]
bad, seen = [], 0
for path in sorted(glob.glob(os.path.join(state, "*.json"))):
    try:
        j = json.load(open(path))
    except Exception:
        bad.append("%s: unreadable" % path); continue
    if not isinstance(j, dict):
        continue
    seen += 1
    cfg = j.get("spawn_config") if isinstance(j.get("spawn_config"), dict) else {}
    kind = cfg.get("kind", j.get("kind"))
    if kind not in (None, "linux"):
        bad.append("%s: guest kind %r" % (path, kind))
    for key in ("image_path", "guest_pin", "boot_cmdline"):
        if cfg.get(key) is not None:
            bad.append("%s: spawn_config.%s is set" % (path, key))
for path in sorted(glob.glob(os.path.join(registry, "*.json"))):
    try:
        j = json.load(open(path))
    except Exception:
        bad.append("%s: unreadable" % path); continue
    for key in ("guest_kind", "image_path", "image_digest", "guest_pin"):
        if isinstance(j, dict) and j.get(key) is not None:
            bad.append("%s: %s is set" % (path, key))
for b in bad:
    print("  " + b)
if not seen:
    print("FAIL no VM record found under %s; the gate cannot decide" % state); sys.exit(1)
if bad:
    print("FAIL %d records the old release cannot manage: do NOT go back to it; stay on the newer release with calls off" % len(bad)); sys.exit(1)
print("OK %d VM records, none of a kind the old release cannot manage: going back to it is allowed" % seen)
PY
}

# ---- unattended upgrades --------------------------------------------------------------------

# upgrades_hold: CHANGES PRODUCTION. Stops the timer that installs package upgrades (and with
# them the service restarts). Refused while an upgrade run or a package tool is active.
upgrades_hold() {
    local st; st="$(systemctl is-active apt-daily-upgrade.service 2>/dev/null || true)"
    [ "$st" = inactive ] || [ "$st" = failed ] || { _fail "apt-daily-upgrade.service is '$st': an upgrade run is in progress; wait for it"; return 1; }
    if pgrep -x 'apt-get|dpkg|apt' >/dev/null; then _fail "a package tool is running; wait for it"; return 1; fi
    echo "CHANGES PRODUCTION: stopping apt-daily-upgrade.timer"
    systemctl stop apt-daily-upgrade.timer || { _fail "could not stop the timer"; return 1; }
    [ "$(systemctl is-active apt-daily-upgrade.timer 2>/dev/null || true)" = inactive ] || { _fail "the timer is still active"; return 1; }
    ( umask 077; mkdir -p "$W" && date -u +%FT%TZ > "$W/upgrades-held-since" )
    echo "OK package upgrades are held. Release them with upgrades_release when the stage is verified."
}

# upgrades_release: CHANGES PRODUCTION. Starts the timer again. A run that was missed while it
# was stopped starts right away (Persistent=true), and can restart mjolnir, the gateway and the relay.
upgrades_release() {
    echo "CHANGES PRODUCTION: starting apt-daily-upgrade.timer"
    systemctl start apt-daily-upgrade.timer || { _fail "could not start the timer"; return 1; }
    [ "$(systemctl is-active apt-daily-upgrade.timer 2>/dev/null || true)" = active ] || { _fail "the timer is not active"; return 1; }
    rm -f "$W/upgrades-held-since"
    systemctl list-timers apt-daily-upgrade.timer --no-pager 2>/dev/null | sed -n 1,2p
    echo "OK package upgrades run again on their schedule"
}

# ---- stage 4: environment -------------------------------------------------------------------

_call_lines() {
    printf '%s\n' "MJOLNIR_CALL_ORIGIN=https://$CALL_HOST" \
                  "MJOLNIR_CALL_RELAYS=$CALL_RELAYS" \
                  "MJOLNIR_CALL_TLS_INGRESS_SOCKET=$CALL_SOCK" \
                  "MJOLNIR_CALL_TLS_INGRESS_OWNER=0" \
                  "MJOLNIR_CALL_TLS_INGRESS_GROUP=$CALL_GID"
}

# The restore script of an attempt: absolute paths, no shell variable needed after a reconnect.
_env_restore_script() {
    cat > "$ATT/restore-env.sh" <<EOF
#!/bin/bash
# CHANGES PRODUCTION. Puts back the environment file this attempt saved, then restarts the
# controller. Written by call-rollout-lib.sh for attempt $ATT.
B='$ATT/env.before'; C='$ATT/env.candidate'; E='$ENV_FILE'
if cmp -s "\$E" "\$B"; then
    echo "environment file already equals the saved one"
elif cmp -s "\$E" "\$C" || [ "\${1:-}" = --force ]; then
    install -m 600 -o root -g root "\$B" "\$E.next" && mv -f "\$E.next" "\$E"
else
    echo "FAIL \$E is neither this attempt's candidate nor its saved file: somebody else changed it."
    echo "     Nothing was done. Read both, then run again with --force to put the saved file back."
    exit 1
fi
cmp -s "\$E" "\$B" || { echo "FAIL \$E is not the saved file; the controller was NOT restarted"; exit 1; }
systemctl reset-failed mjolnir 2>/dev/null
systemctl restart mjolnir || { echo "FAIL systemctl restart mjolnir"; exit 1; }
echo "OK environment restored and controller restarted at \$(date -u +%FT%TZ); now run after_restart"
EOF
    chmod 700 "$ATT/restore-env.sh"
}

_env_save() {
    [ ! -e "$ATT/env.before" ] || { _fail "$ATT already holds an environment copy; use attempt_new for a new attempt"; return 1; }
    env_grammar "$ENV_FILE" > "$ATT/env.grammar" || { cat "$ATT/env.grammar"; return 1; }
    ( umask 077; cp -p "$ENV_FILE" "$ATT/env.before" ) || { _fail "could not copy $ENV_FILE"; return 1; }
    cmp -s "$ENV_FILE" "$ATT/env.before" || { _fail "the copy of $ENV_FILE differs from it"; return 1; }
    _sha "$ATT/env.before" > "$ATT/env.before.sha256"
    readlink -f "$ACTIVE_LINK" > "$ATT/release.before"
    cp -p /etc/systemd/system/mjolnir.service "$ATT/mjolnir.service.before" 2>/dev/null || [ -n "${LIB_TEST:-}" ] || { _fail "could not copy the installed unit"; return 1; }
}

# env_candidate_on: build $ATT/env.candidate = the current file plus the five call lines.
# Writes only under $ATT.
env_candidate_on() {
    _need_att && _need_inputs || return 1
    _env_save || return 1
    [ "$(grep -c -E '^[[:space:]]*MJOLNIR_CALL_' "$ATT/env.before" || true)" = 0 ] || { _fail "the environment file already has MJOLNIR_CALL_ lines"; return 1; }
    ( umask 077; { cat "$ATT/env.before"; _call_lines; } > "$ATT/env.candidate" )
    chmod 600 "$ATT/env.candidate"
    env_grammar "$ATT/env.candidate" >/dev/null || { _fail "the candidate does not have the plain grammar"; return 1; }
    [ "$(wc -l < "$ATT/env.candidate")" -eq $(( $(wc -l < "$ATT/env.before") + 5 )) ] || { _fail "the candidate is not the saved file plus five lines"; return 1; }
    cmp -s <(head -n "$(wc -l < "$ATT/env.before")" "$ATT/env.candidate") "$ATT/env.before" || { _fail "the candidate changes existing lines"; return 1; }
    cmp -s <(tail -n 5 "$ATT/env.candidate") <(_call_lines) || { _fail "the five new lines are not the expected ones"; return 1; }
    _env_restore_script
    echo "the five lines that are added (no secret among them):"; tail -n 5 "$ATT/env.candidate" | sed 's/^/   /'
    echo "OK candidate $ATT/env.candidate; way back: bash $ATT/restore-env.sh"
}

# env_candidate_off: build $ATT/env.candidate = the CURRENT file without the call lines, so
# that unrelated edits made since stage 4 are kept. Works with the controller down.
env_candidate_off() {
    _need_att || return 1
    _env_save || return 1
    local n; n="$(grep -c -E "^MJOLNIR_CALL_($CALL_KEYS)=" "$ATT/env.before" || true)"
    [ "$n" -ge 1 ] || { _fail "the environment file has no call line; nothing to remove"; return 1; }
    ( umask 077; grep -v -E "^MJOLNIR_CALL_($CALL_KEYS)=" "$ATT/env.before" > "$ATT/env.candidate" )
    chmod 600 "$ATT/env.candidate"
    [ "$(grep -c 'MJOLNIR_CALL' "$ATT/env.candidate" || true)" = 0 ] || { _fail "a line that mentions MJOLNIR_CALL remains; remove it by hand in the candidate and re-check"; return 1; }
    [ "$(wc -l < "$ATT/env.candidate")" -eq $(( $(wc -l < "$ATT/env.before") - n )) ] || { _fail "the candidate is not the current file minus $n lines"; return 1; }
    env_grammar "$ATT/env.candidate" >/dev/null || { _fail "the candidate does not have the plain grammar"; return 1; }
    _env_restore_script
    echo "OK candidate $ATT/env.candidate removes $n call lines and keeps everything else; way back: bash $ATT/restore-env.sh"
}

# The expression the release evaluates against a candidate: the same functions startup uses.
_validate_script() { # on|off
    if [ "$1" = on ]; then cat <<EOF
:ok = Application.ensure_loaded(:mjolnir)
ingress = Mjolnir.CallIngress.Config.load()
page = Mjolnir.CallPage.page()
checks = [
  origin: Mjolnir.CallPage.origin() == {"https", "$CALL_HOST", 443},
  relays: Mjolnir.CallPage.relays() == String.split("$CALL_RELAYS", ","),
  ingress:
    match?({:ok, _}, ingress) and
      Map.from_struct(elem(ingress, 1)) ==
        %{path: "$CALL_SOCK", dir: "${CALL_SOCK%/*}", owner: 0, group: $CALL_GID, host: "$CALL_HOST", port: 443},
  peers_unset: Application.get_env(:mjolnir, :call_ingress_peers) in [nil, ""],
  page:
    match?({:ok, _}, page) and elem(page, 1).build_id == "$ART_BUILD" and
      map_size(elem(page, 1).assets) == $ART_ASSETS
]
EOF
    else cat <<'EOF'
:ok = Application.ensure_loaded(:mjolnir)
checks = [
  origin_unset: Mjolnir.CallPage.origin() == nil,
  relays_unset: Mjolnir.CallPage.relays() == [],
  ingress_disabled: Mjolnir.CallIngress.Config.load() == :disabled,
  peers_unset: Application.get_env(:mjolnir, :call_ingress_peers) in [nil, ""]
]
EOF
    fi
    cat <<'EOF'
for {name, ok} <- checks, do: IO.puts("  #{name}: #{ok}")

if Enum.all?(checks, fn {_, ok} -> ok end) do
  IO.puts("CANDIDATE-VALID")
else
  IO.puts("CANDIDATE-REFUSED")
  System.halt(1)
end
EOF
}

# env_validate on|off: let the ACTIVE release read the candidate the way it will at the next
# start: systemd parses the file (EnvironmentFile=), the release evaluates its runtime
# configuration, and the functions startup uses must return exactly the expected values.
# Starts a short-lived second BEAM in a transient unit: no application starts, nothing binds,
# no state is written. Mandatory: env_install refuses a candidate that did not pass.
env_validate() {
    _need_att || return 1
    [ "${1:-}" = on ] || [ "${1:-}" = off ] || { _fail "usage: env_validate on|off"; return 1; }
    if [ "$1" = on ]; then _need_inputs || return 1; fi
    [ -s "$ATT/env.candidate" ] || { _fail "no candidate in $ATT"; return 1; }
    local tree; tree="$(readlink -f "$ACTIVE_LINK")"
    rm -f "$ATT/env.validated"
    _validate_script "$1" > "$ATT/validate.exs"
    systemd-run --quiet --wait --pipe --collect -p User=root -p SetLoginEnvironment=yes \
        -p WorkingDirectory="$tree" -p EnvironmentFile="$ATT/env.candidate" -p UnsetEnvironment=RELEASE_ROOT \
        -p RuntimeMaxSec=120 \
        "$tree/_build/prod/rel/mjolnir/bin/mjolnir" eval "Code.eval_file(\"$ATT/validate.exs\")" </dev/null 2>&1 | tee "$ATT/validate.out"
    [ "$(tail -1 "$ATT/validate.out")" = CANDIDATE-VALID ] ||
        { _fail "the release does not read the candidate as expected (or the check could not run). Do not install it."; return 1; }
    _sha "$ATT/env.candidate" > "$ATT/env.validated"
    echo "OK the active release $(basename "$tree") reads the candidate as expected ($1)"
}

# env_install: CHANGES PRODUCTION. Atomically replace the environment file with the candidate,
# only if it passed env_validate and the live file is still byte-for-byte the one this attempt
# saved. Does not restart.
env_install() {
    _need_att || return 1
    [ -s "$ATT/env.candidate" ] && [ -x "$ATT/restore-env.sh" ] || { _fail "no candidate in $ATT"; return 1; }
    [ -s "$ATT/env.validated" ] && [ "$(cat "$ATT/env.validated")" = "$(_sha "$ATT/env.candidate")" ] ||
        { _fail "this candidate did not pass env_validate; it is not installed"; return 1; }
    cmp -s "$ENV_FILE" "$ATT/env.before" || { _fail "$ENV_FILE changed since this attempt saved it; start a new attempt"; return 1; }
    echo "CHANGES PRODUCTION: replacing $ENV_FILE"
    if ! { install -m 600 -o root -g root "$ATT/env.candidate" "$ENV_FILE.next" && mv -f "$ENV_FILE.next" "$ENV_FILE" &&
           cmp -s "$ENV_FILE" "$ATT/env.candidate"; }; then
        _fail "install did not complete; run: bash $ATT/restore-env.sh"; return 1
    fi
    date -u '+%Y-%m-%d %H:%M:%S UTC' > "$ATT/env.installed-at"
    echo "OK $ENV_FILE is the candidate. Not restarted yet. Way back: bash $ATT/restore-env.sh"
}

# ---- stage 5: route -------------------------------------------------------------------------

_gw_cursor() { journalctl -u mjolnir-gateway -n 0 --show-cursor --no-pager 2>/dev/null | sed -n 's/^-- cursor: //p'; }
_gw_since() { gwlog --after-cursor="$(cat "$1")"; }
_gw_hash() { /bin/bash "$GW_CHECK" hash; }

_route_withdraw_script() {
    cat > "$ATT/withdraw-route.sh" <<EOF
#!/bin/bash
# CHANGES PRODUCTION. Removes the call route this attempt published and makes the gateway drop
# it: a reload if the gateway runs, a start if it does not. Written for attempt $ATT.
R='$GW_DROPINS/call.toml'; MINE='$ATT/call.toml'
if [ -e "\$R" ] || [ -L "\$R" ]; then
    if cmp -s "\$R" "\$MINE" || [ "\${1:-}" = --force ]; then
        rm -f -- "\$R" || { echo "FAIL could not remove \$R"; exit 1; }
    else
        echo "FAIL \$R is not the file this attempt published. Nothing was done. Read it, then use --force."
        exit 1
    fi
else
    echo "\$R is already gone"
fi
if systemctl is-active -q mjolnir-gateway; then
    systemctl reload mjolnir-gateway || { echo "FAIL reload"; exit 1; }
    echo "OK route file removed and gateway reloaded at \$(date -u +%FT%TZ); now run route_gone"
else
    systemctl reset-failed mjolnir-gateway 2>/dev/null
    systemctl start mjolnir-gateway || { echo "FAIL the gateway does not start: see the recovery appendix"; exit 1; }
    echo "OK route file removed and gateway STARTED at \$(date -u +%FT%TZ); now run route_gone"
fi
EOF
    chmod 700 "$ATT/withdraw-route.sh"
}

# route_prepare: write the route file under $ATT and ask the installed gateway binary whether
# the live files plus that file load, with that one route as the only change. Read-only for
# production (gw-loader-check.sh starts a short-lived transient unit on a frozen copy).
route_prepare() {
    _need_att || return 1
    [ -x "$GW_CHECK" ] || [ -f "$GW_CHECK" ] || { _fail "$GW_CHECK is missing"; return 1; }
    [ ! -e "$ATT/call.toml" ] || { _fail "$ATT already holds a route file; use attempt_new"; return 1; }
    cat > "$ATT/call.toml" <<EOF
# Call page ingress (docs/runbooks/call-page-rollout.md). Withdraw: remove this file, reload.
[[route]]
apex = "$CALL_APEX"
subdomain = "$CALL_SUB"
backend = "unix:$CALL_SOCK"
require_tls = true
EOF
    chmod 644 "$ATT/call.toml"
    _route_withdraw_script
    _gw_hash > "$ATT/gw-inputs.before" || { _fail "could not hash the gateway inputs"; return 1; }
    /bin/bash "$GW_CHECK" add "$ATT/gw-add" "$CALL_APEX" "$CALL_SUB" "$CALL_SOCK" "$ATT/call.toml" | tee "$ATT/gw-add.out"
    tail -1 "$ATT/gw-add.out" | grep -q '^OK add: ' || { _fail "the installed gateway does not accept the route file with the live files; nothing was published"; return 1; }
    echo "OK route file $ATT/call.toml is accepted; way back after publishing: bash $ATT/withdraw-route.sh"
}

# route_publish: CHANGES PRODUCTION. Publish the prepared file under an unused name, check the
# real merge again, reload the gateway and require positive, fresh confirmation. Any doubt
# withdraws the file before returning.
route_publish() {
    _need_att || return 1
    local dst="$GW_DROPINS/call.toml" tmp want inv line t
    tail -1 "$ATT/gw-add.out" 2>/dev/null | grep -q '^OK add: ' || { _fail "run route_prepare first"; return 1; }
    [ ! -e "$dst" ] && [ ! -L "$dst" ] || { _fail "$dst exists; this procedure publishes only to an unused name"; return 1; }
    _gw_hash | cmp -s - "$ATT/gw-inputs.before" || { _fail "the gateway files changed since route_prepare (a route or certificate writer ran); start a new attempt"; return 1; }
    systemctl is-active -q mjolnir-gateway || { _fail "the gateway is not running"; return 1; }
    inv="$(systemctl show mjolnir-gateway -p InvocationID --value)"
    tmp="$GW_DROPINS/call.new-$$"            # not *.toml: the gateway does not read it
    echo "CHANGES PRODUCTION: publishing $dst"
    if ! { install -m 644 -o root -g root "$ATT/call.toml" "$tmp" && ln "$tmp" "$dst"; }; then
        rm -f -- "$tmp"; _fail "could not publish (nothing was replaced)"; return 1
    fi
    rm -f -- "$tmp"
    date -u '+%Y-%m-%d %H:%M:%S UTC' > "$ATT/route.published-at"
    if ! { cmp -s "$dst" "$ATT/call.toml" &&
           /bin/bash "$GW_CHECK" present "$ATT/gw-present" "$CALL_APEX" "$CALL_SUB" "$CALL_SOCK" | tee "$ATT/gw-present.out" &&
           tail -1 "$ATT/gw-present.out" | grep -q '^OK present: '; }; then
        /bin/bash "$ATT/withdraw-route.sh"
        _fail "the live files with the route did not pass the loader check; the route was withdrawn. Run route_gone."; return 1
    fi
    want="$(sed -n 's/^LOADED .* route_count=\([0-9]*\) .*/\1/p' "$ATT/gw-present.out" | tail -1)"
    _gw_cursor > "$ATT/gw.cursor"
    [ -s "$ATT/gw.cursor" ] && [ -n "$want" ] || { /bin/bash "$ATT/withdraw-route.sh"; _fail "no journal cursor or route count; the route was withdrawn. Run route_gone."; return 1; }
    echo "CHANGES PRODUCTION: reloading the gateway"
    systemctl reload mjolnir-gateway
    t=0; line=""
    while [ "$t" -lt "$RELOAD_DEADLINE" ]; do
        sleep 1; t=$((t + 1))
        _gw_since "$ATT/gw.cursor" > "$ATT/gw-reload.log" 2>/dev/null || true
        grep -q 'config reload failed' "$ATT/gw-reload.log" && break
        line="$(grep -E "event=\"config.reloaded\".* route_count=$want( |\$)" "$ATT/gw-reload.log" | tail -1)"
        [ -z "$line" ] || break
    done
    if [ -n "$line" ] &&
       ! grep -q -E 'config reload failed|config\.dropin_(read_error|parse_error|forbidden_section)|cert\.sni_skip|cert\.reload_failed' "$ATT/gw-reload.log" &&
       grep -q -F "path=$dst routes=1 aliases=0" "$ATT/gw-reload.log" &&
       [ "$(systemctl show mjolnir-gateway -p InvocationID --value)" = "$inv" ]; then
        echo "   $line"
        echo "OK the running gateway swapped to a table of $want routes that includes the call route. Now run the public checks; on any doubt: bash $ATT/withdraw-route.sh"
        return 0
    fi
    grep -E 'reload failed|dropin|sni_skip|config\.reloaded' "$ATT/gw-reload.log" | tail -5 | sed 's/^/   /'
    /bin/bash "$ATT/withdraw-route.sh"
    _fail "no clean confirmation of the reload within ${RELOAD_DEADLINE}s; the route was withdrawn. Run route_gone."; return 1
}

# route_gone: confirm the withdrawal: no file, the installed gateway loads the live files with
# no unix route, and the gateway runs.
route_gone() {
    _need_att || return 1
    local dst="$GW_DROPINS/call.toml"
    [ ! -e "$dst" ] && [ ! -L "$dst" ] || { _fail "$dst still exists"; return 1; }
    /bin/bash "$GW_CHECK" absent "$ATT/gw-absent-$(_now)" | tee "$ATT/gw-absent.out"
    tail -1 "$ATT/gw-absent.out" | grep -q '^OK absent: ' || { _fail "the live files do not load cleanly without the route: do not restart the gateway; see the recovery appendix"; return 1; }
    systemctl is-active -q mjolnir-gateway || { _fail "the gateway is not running"; return 1; }
    echo "OK no call route on disk; the installed gateway accepts the live files; the gateway runs"
    echo "   now compare fresh answers with the baseline:  call_probe; cat $W/baseline/call-probe"
}
```
