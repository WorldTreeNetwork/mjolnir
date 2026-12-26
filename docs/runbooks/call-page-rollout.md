# Call page rollout on the production host (manual, staged)

**Status: proposal for review. Nothing in this document has been executed on production.**
The host was only read (2026-12-26). Every command that changes production is marked
**[CHANGES PRODUCTION]**. Everything else reads, or writes only under a private work directory.

This is a hand-run procedure. It deliberately adds no deploy automation: two automated delivery
paths were built and reverted (`c843c720`; reviews
`openspec/changes/add-call-e2ee/reviews/2026-12-26-call-delivery-code-review.md` and
`…-call-delivery-repair-review.md`). Their findings are used here as a list of traps.

Evidence labels: **[read]** read from code, a file or a host journal; **[run]** a command run for
this document; **[inferred]** follows from code or systemd semantics, not executed.

Related: `docs/runbooks/call-page-ingress.md` (contract; its banner and its socket paths are out
of date, see section 2), `docs/runbooks/application-releases.md`, `docs/runbooks/edge-relay.md`,
audit `openspec/changes/add-call-e2ee/reviews/2026-12-26-c3-release-readiness-audit.md`.

## 1. What the host looks like today

Host `root@45.76.77.97`, read 2026-12-26 about 15:40 UTC.

| Fact | Value | Label |
|---|---|---|
| Active controller release | `79bfc50e07cd-20261206T205410Z-3543440`, previous `801958b57a5f-20261203T230926Z-74255` | read |
| Controller source age | `79bfc50e` is 277 commits behind `main`; 30 of them touch `lib`, `config` or `mix.lock`. It has **no call code at all** (no `CallOriginPlug`, no `call_ingress`) | run (`git`), read (host tree) |
| Installed gateway | `/usr/local/bin/mjolnir-gateway`, sha256 `b98e4a9fdc9319e2aa3b59808b54941f9db8cd3332db3191534b5cd302b0b8d3`, `mjolnir-gateway 0.1.0`, built 2026-12-09 from source revision `7748f64d` | run |
| Gateway source of that build | tree `03a379bd1005bb0a31867ccf8f5594f7ddb0d0c8`, **identical to `main`**. `native/Cargo.lock` differs: `9359d7f1` (rustls 0.23.36, aws-lc-rs 1.17.0) against `2aefd1bf` on `main` (0.23.48, 1.20.0) | run (`git rev-parse`) |
| Unix backend in that binary | Present: the strings `unix route refused on the plain listener`, `requires require_tls = true`, `conflicts with a unix route`, `unix ingress unavailable` and `X-Forwarded-For` are in the binary. No `check-config` (that was reverted and never deployed) | run |
| Gateway configuration | TOML mode. Base `/etc/mjolnir/gateway.toml` plus `/etc/mjolnir/gateway.d/{apps,catalog,dreamcatcher,iroh-relay}.toml`. 11 apexes, 26 routes | read (file, journal) |
| Certificates | `[acme].domains` is **explicit**: `*.vm.worldtree.network`, `vm.worldtree.network`, `worldtree.network`, `mimir.worldtree.network` (DNS-01 through Cloudflare; expires 2027-02-15). Every other name uses a `[[cert]]` entry (25 loaded) | read, run (`openssl s_client`) |
| Controller unit | `RuntimeDirectory=mjolnir`, mode 0750, `ProtectSystem=strict`, no drop-ins. Installed unit equals the active release's copy | read |
| `/run/mjolnir` | `mjolnir_pg:mjolnir_pg 0750` (Postgres chowns it). `/run/mjolnir-call` does not exist. `/` and `/run` are `root:root 0755`. `/var/run` is a link to `/run` | run |
| Gateway identity | `uid=999(mjolnir) gid=988(mjolnir) groups=988(mjolnir),994(kvm)` | run |
| `/etc/mjolnir/env` | `0600 root`, 40 lines, plain `KEY=value` only (no quotes, `export`, continuation or CRLF). No `MJOLNIR_CALL_*` line | run (names only) |
| Relay | `/usr/local/bin/mjolnir-relay` sha256 `1178ab385edc16567d9c7a37bf3bf5bf3029c3c9f7bf0af888d8d207027c57d2`, installed 2026-11-23, built from `ca61ceba3256`; UDP 443; `MJOLNIR_RELAY_HOST=media-relay.worldtree.network`; certificate `CN=media-relay.worldtree.network`, expires 2027-02-20 04:02 UTC, `mjolnir-relay-renew.timer` active; one Ed25519 key, kid `mQ6GXa6wAxDdZxbWbQxSwQ`. The binary has no `--version` | run |
| Relay against the page | Same moq pin in both: `4a6f52248…` in the relay's `Cargo.toml` at `ca61ceba3256` and in `producer-pins.json`. Never run together | read |
| Headroom | 8 CPUs, load 3.0; 31.9 GiB RAM, 14.6 GiB available; **swap 8161 of 8191 MiB used**; `/` 89% used, 23 GiB free; 27 hypervisor processes; one release tree is about 290 MiB, 21 retained (24 GiB) | run |
| Last deploy timing | 2026-12-06: build 2 min 11 s, activation 45 s. Unit stopped 20:56:51, started 20:56:56, API listening 20:57:04: **5 s unit down, 13 s without the API** | read (journal) |
| Unattended restarts | Package upgrades restarted `mjolnir`, `mjolnir-gateway` and `mjolnir-relay` on 2026-12-25 06:07 UTC. The gateway also restarted at 06:33 on 12-10 and 06:04 on 12-13. Next `apt-daily-upgrade.timer`: 2026-12-27 06:08 UTC | read (journal) |

Two consequences shape the stages:

1. **No gateway deploy is needed.** The installed binary already has the Unix backend and is the
   `main` gateway source. That removes the one step that restarts every site.
2. **The first controller deploy is a 20-day catch-up**, not a call change. It brings the
   bun-microkernel guest code, `Mjolnir.CoreSchedCookie` and TAP preparation to production for the
   first time. It is its own stage so that its failures are not confused with the page.

`X-Forwarded-For` (`7748f64d`): the gateway replaces it in the first header block before routing,
on the Unix route too (`native/mjolnir_gateway/src/main.rs:1311-1312`, before `classify`). The call
ingress never reads it. `lib/mjolnir/call_ingress/plug.ex:58-80` reads only `content-length`,
`transfer-encoding`, `expect`, `upgrade`, `connection` and `host`; `CallOriginPlug.serve/1` adds
none **[read]**. No test covers the header on the Unix route.

## 2. Decisions built into this procedure

**Socket path (G1).** `/run/mjolnir-call/ingress.sock`, with one unit line changed:
`RuntimeDirectory=mjolnir mjolnir-call`. Reasons **[inferred from `custody.ex` and systemd]**:

- systemd creates `/run/mjolnir-call` as `root:root 0750` before the controller starts, and a
  runtime directory is writable under `ProtectSystem=strict`.
- `Custody.prepare/1` accepts it: ancestors `/` and `/run` are root-owned and not group- or
  world-writable; the directory is owned by owner 0 with mode bits `& 0o027 == 0`.
- systemd removes the directory when the unit stops, so each start begins from an empty one.
- The two documented alternatives fail: a directory the controller creates itself under `/run`
  (read-only), and `/run/mjolnir/…` (owned by `mjolnir_pg`, so `dir_unsafe` or
  `untrusted_ancestor`).

The unit file is replaced by every activation (`release_control.py` `install_unit`), so the line
must be in the repository. A hand edit of `/etc/systemd/system/mjolnir.service` would be lost at
the next deploy. Owner must be `0` and group must be `988`: the unit runs as root and systemd
creates the directory as root, so any other owner stops the controller at start (`dir_unsafe`).

**Order (G2, G3).** Catch-up release, page-bearing release with the feature off, a second
page-bearing release, environment and restart, then the route. Why each undo works:

- Until the environment is edited, every release starts: the call surface is off by default.
- Releases older than `main` (`79bfc50e`, `801958b5`) contain no call code and ignore the call
  variables. Rolling back to them with the variables set starts normally **[inferred]**.
- A release from `main` **without** a page refuses to start while the variables are set
  (`application.ex:19`). After stage 3, both the active and the previous release have the page.
- The automatic rollback target of any later deploy is the release that is active at that time.
  The second page-bearing release is therefore not required for automatic rollback. It gives one
  page-bearing target for a manual rollback while enabled. Skipping it is defensible; it costs one
  more restart.

**Route file.** The route goes in its own drop-in, `/etc/mjolnir/gateway.d/call.toml`. The base
file is rewritten by certificate tooling (it changed at 00:10 UTC today), and `apps.toml` is
generated. A separate file has a one-command undo.

**Route validation.** The installed gateway has no parse-only mode. A reload (`SIGHUP`) that
fails keeps the previous table; a **restart** with the same files exits and takes every site
down. So the reload is the validator, and a route file whose reload was not positively confirmed
is removed at once.

**Deploy flags.** `--app-only`: controller only. `just deploy` passes `--agent` and rebuilds the
guest agent (26 minutes warm, over an hour cold); do not use it here.

## 3. Hostname options

| Option | DNS the owner must create | Certificate | Trade-off |
|---|---|---|---|
| **A. `call.vm.worldtree.network`** | None. `*.vm.worldtree.network` is a CNAME to `vm.worldtree.network`, which is `45.76.77.97` **[run]** | None. The served certificate has `*.vm.worldtree.network`, valid to 2027-02-15 **[run]** | Fastest. Shares a name space with guest apps: an app bound to `call.vm.worldtree.network` creates the fatal route collision (section 9). Same site as every guest app |
| B. `call.worldtree.network` | One record in the Cloudflare zone `worldtree.network`: `call` type `A` value `45.76.77.97`, **DNS only** (not proxied; the zone apex is proxied) | Not covered. Because `[acme].domains` is explicit, adding a route does **not** add the name. Needs a `[[cert]]` entry issued for this name, or the name added to `[acme].domains`. Neither is specified here | Leaves the guest name space. Still the **same site** as guest apps (`worldtree.network` is the registrable domain), so it does not give site isolation. A collision needs someone to bind exactly this name |
| C. `call.<a separate domain>` | Register or choose a domain with no guest content; `call` type `A` value `45.76.77.97`; a `[[domain]]` block in the base gateway file | A `[[cert]]` entry for the name | The only option with a different browser site. If the apex is **not** added to the controller's `:gateway_apexes`, the route generator cannot emit a route for it at all, which removes the collision. Most work; a base-file edit |

Recommendation: **A for this test.** It needs no DNS or certificate change, and every stage below
is undone by removing things this procedure added. Before a public announcement, move to C. Do
not use a bare apex (an empty `subdomain`) for the call route.

Changing the hostname later means: new `MJOLNIR_CALL_ORIGIN`, a restart, a new route file. Links
already handed out stop working.

## 4. Owner inputs and prerequisites

### 4.1 Decisions

1. The hostname (section 3).
2. The relay list. One to four `https://host:port`, port required, comma-separated with no
   spaces. Expected: `https://media-relay.worldtree.network:443`.
3. Approval to bring `main` to production in stage 1 (277 commits; see section 9).
4. Fresh protected backups of the tenant databases and `/etc/mjolnir`, with an off-host copy, as
   `docs/runbooks/application-releases.md` requires before a production controller restart.
5. A window. Not within an hour of 06:00 UTC, when package upgrades restart these services.
6. Where the artifact bytes are kept (4.3).

### 4.2 Repository changes that must be on `main` first

Each is small, and each needs review like any other change. None is applied by this document.

**(a) Dependency audit.** `scripts/build-release.sh:65-72` refuses a release when
`mix hex.audit` reports any finding. Today it reports **10**, so every controller deploy is
refused before packaging **[run on this Mac, Hex 2.6.0, 2026-12-26]**:

| Package (locked) | Findings | Highest severity |
|---|---|---|
| `mint` 1.11.0 | 6 (`EEF-CVE-2026-144982`, `-140329`, `-134902`, `-144881`, `-143856`, `-142018`) | 9.5 |
| `plug` 1.20.4 | 3 (`EEF-CVE-2026-135639`, `-130409`, `-155471`) | 8.0 |
| `postgrex` 0.22.4 | 1 (`EEF-CVE-2026-139965`) | 3.0 |

Smallest fix, three lock lines. In a scratch copy it brought the audit to zero findings **[run]**:

```sh
mix deps.update mint plug postgrex     # mint 1.12.1, plug 1.21.0, postgrex 0.23.1
MIX_ENV=prod mix hex.audit --format sarif --output /tmp/audit.json; echo "rc=$?"   # rc=0
mix test
```

`plug` and `postgrex` move a minor version. Run the full suite, and the call suites in particular
(`test/mjolnir/call_ingress_test.exs`, the origin plug and header tests), because the page's
response parity was accepted on `plug` 1.20.4. The host's last audit (2026-12-06) had zero
findings; advisory data is fetched at audit time, so the host is expected to refuse too
**[inferred]**.

**(b) Unit line.**

```diff
--- a/systemd/mjolnir.service
+++ b/systemd/mjolnir.service
@@ -47,7 +47,8 @@
 DeviceAllow=/dev/net/tun rw
 
 # --- Resource limits ---
-RuntimeDirectory=mjolnir
+# mjolnir-call holds only the call ingress socket (docs/runbooks/call-page-rollout.md).
+RuntimeDirectory=mjolnir mjolnir-call
 RuntimeDirectoryMode=0750
 LimitNOFILE=65536
 
```

It takes effect at the next controller restart, which the stage 1 activation performs
(`install_unit`, `daemon-reload`, restart). Nothing in the repository reads `RUNTIME_DIRECTORY`
**[run: grep]**.

**(c) Passing the artifact to the build.** `scripts/build-release.sh:32-61` already reads
`MJOLNIR_CALL_ARTIFACT` and `MJOLNIR_CALL_ARTIFACT_SHA256` from its environment and needs no edit.
`scripts/deploy.sh:88` starts it in a transient unit without them. An edit is not strictly needed
(appendix C runs the same steps by hand), but it is recommended: once the page is enabled, every
controller deploy has to carry the artifact, and six hand-typed commands per deploy is where a
mistake will happen. The edit only validates and forwards three values. It copies nothing and
probes nothing.

```diff
--- a/scripts/deploy.sh
+++ b/scripts/deploy.sh
@@ -45,6 +45,22 @@
     fi
 fi
 
+# Call page (docs/runbooks/call-page-rollout.md). The artifact directory is already on the
+# host. These values are only handed to the build unit; nothing is copied or probed here.
+CALL_BUILD_ENV=""
+if [[ -n "${MJOLNIR_CALL_ARTIFACT:-}${MJOLNIR_CALL_ARTIFACT_SHA256:-}" ]]; then
+    [[ "${MJOLNIR_CALL_ARTIFACT:-}" =~ ^(/[A-Za-z0-9_][A-Za-z0-9._-]*)+$ ]] || {
+        echo 'MJOLNIR_CALL_ARTIFACT must be an absolute path on the host' >&2; exit 1; }
+    [[ "${MJOLNIR_CALL_ARTIFACT_SHA256:-}" =~ ^[0-9a-f]{64}$ ]] || {
+        echo 'MJOLNIR_CALL_ARTIFACT_SHA256 must be 64 lowercase hex digits' >&2; exit 1; }
+    CALL_BUILD_ENV="--setenv=MJOLNIR_CALL_ARTIFACT=$MJOLNIR_CALL_ARTIFACT --setenv=MJOLNIR_CALL_ARTIFACT_SHA256=$MJOLNIR_CALL_ARTIFACT_SHA256"
+fi
+case "${MJOLNIR_REQUIRE_CALL_PAGE:-}" in
+    '' | 0) ;;
+    1) CALL_BUILD_ENV="$CALL_BUILD_ENV --setenv=MJOLNIR_REQUIRE_CALL_PAGE=1" ;;
+    *) echo 'MJOLNIR_REQUIRE_CALL_PAGE must be 1, 0 or unset' >&2; exit 1 ;;
+esac
+
 # Refuse the old layout before rsync can overwrite any running files.
 remote "test -L $ACTIVE_CODE && test -d $ACTIVE_CODE" || {
     echo 'Migrate the existing installation to the versioned-release symlink first.' >&2; exit 1;
@@ -85,7 +101,7 @@
     remote "python3 -c 'import tomllib; tomllib.load(open(\"/etc/mjolnir/gateway.toml\", \"rb\"))'"
 fi
 if $BUILD_ELIXIR; then
-    remote "systemd-run --quiet --wait --pipe --collect --property=User=root --property=SetLoginEnvironment=yes --property=CPUQuota=200% --property=MemoryMax=4G --unit='mjolnir-build-$RELEASE_NAME' /bin/bash '$REMOTE_CODE/scripts/build-release.sh' '$REMOTE_CODE' '$RELEASE_NAME'"
+    remote "systemd-run --quiet --wait --pipe --collect --property=User=root --property=SetLoginEnvironment=yes --property=CPUQuota=200% --property=MemoryMax=4G $CALL_BUILD_ENV --unit='mjolnir-build-$RELEASE_NAME' /bin/bash '$REMOTE_CODE/scripts/build-release.sh' '$REMOTE_CODE' '$RELEASE_NAME'"
     if ! $APP_ONLY; then
         # Finish native compilation before changing the running controller.
         native_build blob
```

Checked on a scratch copy: `bash -n` and ShellCheck pass; the block accepts a well-formed pair,
refuses a path with shell characters or `..`, a path without a digest and a digest without a path
**[run]**. Not run: `bash scripts/deploy_test.sh -v`, which must pass after the edit. The
strict patterns matter because the values are placed inside a remote shell string.

`MJOLNIR_REQUIRE_CALL_PAGE=1` makes `build-release.sh` refuse **before compile** when no artifact
is given. It is the operator's guard against a page-free deploy onto an enabled host (section 8).

### 4.3 The page artifact (parameter)

The accepted build `6f148e2777fde335c73b` (tar `c28b39ab…`, provenance `322beef2…8474`) is about
to be superseded by a subscription fix. This runbook takes the artifact as two parameters:

- `ART`: the directory `produce-artifact.sh` wrote (`call-page-<build_id>.tar`,
  `provenance.json`, `node_modules.manifest.gz`, `SHA256SUMS`).
- `ART_SHA`: the sha256 of `provenance.json`. **Take it from the artifact's acceptance review, not
  from the directory.** The build compares the directory against this separately held value.

The artifact is bound to page sources: `artifact.py stage` refuses unless the provenance source
digest equals that of the tree being deployed (`page/`, `call/`, the root `*.ts` files,
`build-page.sh`, `check-page.py`). At `c6c750eb` that digest is `6fcc0d65…d018`, still the accepted
artifact's **[run]**. After the fix it will differ, and only a new artifact will be accepted.

Produce (Apple silicon only; no production change):

```sh
# TMPDIR must be a real path. macOS /var and /tmp are links to /private/...
export TMPDIR=/private/tmp/call-producer.$$ && mkdir -m 700 "$TMPDIR"
MOQ_GIT=<moq clone that contains 4a6f522483168ace392718d68b58a402533c897d> \
BUN_ZIP=<the pinned bun-darwin-aarch64.zip> PRODUCER_CACHE=<persistent cache dir> \
MJOLNIR_REV=<commit to deploy> \
  clients/call-crypto/scripts/produce-artifact.sh <new, absent out dir>
# last line: "provenance sha256 <hex> (MJOLNIR_CALL_ARTIFACT_SHA256 for build-release.sh)"
```

The node binary on `PATH` (or `NODE_BIN`) must match the pin in
`clients/call-crypto/scripts/producer-pins.json`. Keep the bytes in three places: a directory on
this Mac outside any temporary path, the host copy made in stage 2
(`/var/lib/mjolnir/call-artifacts/<build_id>/`), and one private off-machine copy of the owner's
choice. Keep `BUN_ZIP` and the node binary with them, so the artifact can be reproduced. Record
the build id, the tar sha256 and the provenance sha256 in git, in the acceptance review.

### 4.4 Shell variables

On the Mac, in a clean checkout of `main`:

```sh
export HOST=root@45.76.77.97
export CALL_APEX=vm.worldtree.network CALL_SUB=call           # owner input (section 3)
export CALL_HOST=$CALL_SUB.$CALL_APEX
export CALL_RELAYS=https://media-relay.worldtree.network:443  # owner input
export ART=/absolute/path/to/artifact-dir                     # owner input
export ART_SHA=<64 hex, from the acceptance review>           # owner input
export ART_BUILD=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]+"/provenance.json"))["page"]["build_id"])' "$ART")
export ART_HOST=/var/lib/mjolnir/call-artifacts/$ART_BUILD
```

In every root shell on the host:

```sh
export CALL_APEX=vm.worldtree.network CALL_SUB=call CALL_HOST=call.vm.worldtree.network
export CALL_RELAYS=https://media-relay.worldtree.network:443
export ART_HOST=/var/lib/mjolnir/call-artifacts/<build_id>
export W=/root/call-rollout; umask 077; mkdir -p $W/baseline
REL=/opt/mjolnir/_build/prod/rel/mjolnir/bin/mjolnir
# Run an expression in the live controller, as release_control.py does. Valid only while
# /etc/mjolnir/env holds plain KEY=value lines.
rpc() { ( set -a; . /etc/mjolnir/env; set +a; unset RELEASE_ROOT; "$REL" rpc "$1" ); }
# Gateway journal without colour codes.
gwlog() { journalctl -u mjolnir-gateway --no-pager -o cat "$@" | sed 's/\x1b\[[0-9;]*m//g'; }
```

Copy the two helper scripts from appendices A and B to `$W` on the host
(`$W/gw-call-check.py`, `$W/verify-call-page.py`) and keep `verify-call-page.py` on the Mac too.

### 4.5 Local checks on the Mac (no production change)

```sh
git fetch origin && git status --porcelain && git rev-parse HEAD origin/main   # clean, equal
MIX_ENV=prod mix hex.audit --format sarif --output /tmp/audit.json; echo "rc=$?"   # rc=0
bash scripts/deploy_test.sh -v
grep -n 'RuntimeDirectory=mjolnir mjolnir-call' systemd/mjolnir.service
test "$(python3 clients/call-crypto/scripts/check-page.py --sources .)" = \
  "$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["mjolnir"]["sources_sha256"])' "$ART/provenance.json")" && echo SOURCES-MATCH
(cd "$ART" && shasum -a 256 -c SHA256SUMS) && test "$(shasum -a 256 "$ART/provenance.json" | cut -d' ' -f1)" = "$ART_SHA" && echo ARTIFACT-OK
dig +short A "$CALL_HOST" @1.1.1.1            # ends in 45.76.77.97
echo | openssl s_client -connect 45.76.77.97:443 -servername "$CALL_HOST" 2>/dev/null \
  | openssl x509 -noout -enddate -ext subjectAltName   # a SAN must cover $CALL_HOST
mj doctor
```

`deploy.sh` copies the **working tree**, not `HEAD`. A dirty tree deploys uncommitted files.

**Stop** if any line fails. For option B or C, the `dig` and `openssl` lines must pass before
stage 4, not later.

### 4.6 Baseline on the host (writes only under `$W`)

```sh
readlink -f /opt/mjolnir | tee $W/baseline/release
pgrep -x cloud-hyperviso | sort -n > $W/baseline/vmm-pids; wc -l < $W/baseline/vmm-pids
sha256sum /etc/mjolnir/env /etc/mjolnir/gateway.toml /etc/mjolnir/gateway.d/*.toml \
  /etc/systemd/system/mjolnir.service /usr/local/bin/mjolnir-gateway /usr/local/bin/mjolnir-relay \
  > $W/baseline/sha256
sites() { python3 -c '
import json, subprocess
for u in json.load(open("/etc/mjolnir/release-checks.json"))["urls"]:
    r = subprocess.run(["curl", "-s", "-o", "/dev/null", "--max-time", "8", "-w", "%{http_code}", u],
                       capture_output=True, text=True)
    print(r.stdout.strip() or "000", u)'; }
sites | tee $W/baseline/http          # one status per public URL the activation probe watches
gwlog -n 2000 | grep -E 'config\.(loaded|reloaded)' | tail -1    # note route_count: N (26 today)
grep -c 'unix route refused on the plain listener' /usr/local/bin/mjolnir-gateway   # 1
python3 $W/gw-call-check.py $CALL_APEX $CALL_SUB absent            # OK ... unix_routes=[]
grep -l -i "$CALL_HOST" /var/lib/mjolnir/deploy/registry/*.json; echo "rc=$? (1 = no app holds the name)"
df -h / | tail -1; free -m | sed -n 2,3p; cat /proc/loadavg
```

**Stop** if `gw-call-check.py` prints `STOP`, if an app already holds the name, if `/` has less
than 5 GiB free, or if available memory is under 6 GiB (the build unit may use 4 GiB and swap is
already full).

A helper used after every restart below:

```sh
after_restart() {
  for i in $(seq 1 30); do
    systemctl is-active -q mjolnir &&
      [ "$(bash /opt/mjolnir/scripts/operator-curl.sh -s -o /dev/null -w '%{http_code}' http://localhost:4000/api/health)" = 200 ] && break
    sleep 2
  done
  systemctl show mjolnir -p ActiveState -p SubState -p NRestarts
  bash /opt/mjolnir/scripts/operator-curl.sh -s http://localhost:4000/api/health; echo
  pg_isready -h 10.200.0.1 -p 5432
  diff <(pgrep -x cloud-hyperviso | sort -n) $W/baseline/vmm-pids && echo VMS-UNCHANGED
}
```

`VMS-UNCHANGED` compares against the baseline. A VM that a user started or stopped since then
shows as a difference; explain every difference before continuing.

## 5. Stages

Downtime figures are the 2026-12-06 measurement: about 5 s with the unit stopped and about 13 s
without the API. Tenant Postgres is a child of the controller and restarts with it. Hypervisor
processes keep running and are re-attached.

| Stage | Changes | Restart | Expected time | Automatic rollback |
|---|---|---|---|---|
| 1 | Catch-up release from `main`, no page, new unit line | controller, once | 3 to 8 min | yes |
| 2 | Artifact on host; page-bearing release, feature off | controller, once | 3 to 8 min | yes |
| 3 | Second page-bearing release | controller, once | 3 to 8 min | yes |
| 4 | Five environment lines; listener on | controller, once | 5 min | **no** |
| 5 | Route file; gateway reload | none | 2 min | no (manual, one command) |
| 6 | Verification and the two-person call | none | 30 min | — |

Do one stage, run its checks, then decide. Stages 1 to 3 can be days apart. Do stages 4 and 5 in
one sitting.

### Stage 1 — catch-up release, no page

Purpose: bring `main` to production with the call surface off, and get `/run/mjolnir-call`.

On the Mac **[CHANGES PRODUCTION: new release, controller restart]**:

```sh
env -u MJOLNIR_CALL_ARTIFACT -u MJOLNIR_CALL_ARTIFACT_SHA256 -u MJOLNIR_REQUIRE_CALL_PAGE \
  ./scripts/deploy.sh "$HOST" --app-only
```

Expected: `build-release: no MJOLNIR_CALL_ARTIFACT; this release embeds no call page`, then
`Release verified; evidence: /var/lib/mjolnir/releases/<id>`, then `Deploy complete`.

Checks on the host:

```sh
readlink -f /opt/mjolnir                                   # a new <rev>-<time>-<pid> tree
after_restart                                              # active/running, 200, VMS-UNCHANGED
systemctl show mjolnir -p RuntimeDirectory                 # RuntimeDirectory=mjolnir mjolnir-call
stat -c '%U:%G %a %F' /run/mjolnir-call                    # root:root 750 directory
rpc 'IO.inspect(Mjolnir.CallPage.page())'                  # {:error, :not_embedded}
diff <(sites) $W/baseline/http && echo SITES-UNCHANGED
```

From the Mac: `curl -s -o /dev/null -w '%{http_code}\n' https://api.vm.worldtree.network/call`
prints `404` (it is `401` today, because the old release has no call boundary), and `mj doctor`
passes.

G1 proof under the real sandbox, before anything is enabled
**[CHANGES PRODUCTION: sets an empty directory to mode 0700 until the next restart]**:

```sh
rpc 'IO.inspect(Mjolnir.CallIngress.Custody.prepare(%Mjolnir.CallIngress.Config{path: "/run/mjolnir-call/ingress.sock", dir: "/run/mjolnir-call", owner: 0, group: 988, host: "call.vm.worldtree.network", port: 443}))'
# :ok          then: stat -c '%U:%G %a' /run/mjolnir-call   ->  root:root 700
```

This runs the controller's own custody code inside its mount namespace: trusted ancestors, an
accepted directory and a permitted `chmod`. It does not bind or seal; stage 4 does. It was not
run for this document.

Undo. Automatic if verification fails (the activation restores link and unit and restarts). By
hand, the guarded activation of the previous tree, which also restores the old unit
**[CHANGES PRODUCTION]**:

```sh
systemd-run --wait --pipe --collect --unit=mjolnir-manual-rollback \
  /bin/bash /opt/mjolnir/scripts/cutover-release.sh /opt/mjolnir-releases/79bfc50e07cd-20261206T205410Z-3543440
```

**Stop** if the deploy exits nonzero; if `activation.json` in the evidence directory does not say
`"phase": "verified"`; if `/run/mjolnir-call` is missing or not `root:root`; if the custody call
returns anything but `:ok`; if a site changed status. A build refusal
(`Release refused: dependency audit findings`) changes nothing on the host; fix 4.2(a).

Not known: whether `main`'s controller is compatible with the sidecars installed on 2026-12-06
(blob door, AIE) and with the state the old controller wrote. `--app-only` leaves those sidecars
as they are. Decide this before the stage, not during it.

### Stage 2 — artifact on the host, page-bearing release, feature off

Copy the artifact. On the Mac **[CHANGES PRODUCTION: new root-only files, nothing reads them yet]**:

```sh
ssh "$HOST" "umask 077; mkdir -p /var/lib/mjolnir/call-artifacts && mkdir '$ART_HOST'"   # fails if it exists
scp "$ART/call-page-$ART_BUILD.tar" "$ART/provenance.json" "$ART/SHA256SUMS" \
    "$ART/node_modules.manifest.gz" "$HOST:$ART_HOST/"
ssh "$HOST" "chmod 600 '$ART_HOST'/* && cd '$ART_HOST' && sha256sum -c SHA256SUMS && \
  test \"\$(sha256sum provenance.json | cut -d' ' -f1)\" = '$ART_SHA' && echo ARTIFACT-OK"
```

Check: three `OK` lines and `ARTIFACT-OK`. Undo: `ssh "$HOST" "rm -r '$ART_HOST'"` (only while no
release was built from it). **Stop** on any mismatch.

Deploy. On the Mac **[CHANGES PRODUCTION: new release, controller restart]**:

```sh
MJOLNIR_CALL_ARTIFACT="$ART_HOST" MJOLNIR_CALL_ARTIFACT_SHA256="$ART_SHA" MJOLNIR_REQUIRE_CALL_PAGE=1 \
  ./scripts/deploy.sh "$HOST" --app-only
```

Expected in the build output: `artifact: staged build <build_id> from <rev> (provenance …,
darwin-aarch64 pinned) -> priv/call`, and **not** `embeds no call page`.

Checks on the host:

```sh
after_restart
rpc 'case Mjolnir.CallPage.page() do {:ok, p} -> IO.puts("PAGE " <> p.build_id <> " assets=" <> Integer.to_string(map_size(p.assets))); o -> IO.inspect(o) end'
# PAGE <build_id> assets=<count in the manifest>     build_id must equal the artifact's
ls -A /run/mjolnir-call | wc -l                  # 0: no listener, the feature is off
grep -c '^MJOLNIR_CALL_' /etc/mjolnir/env        # 0
readlink -f /opt/mjolnir | tee $W/page-release-1
```

From the Mac: `https://api.vm.worldtree.network/call` is `404`;
`https://$CALL_HOST/call` is still `400` (option A: no route yet).

Undo: guarded activation of the stage 1 tree (same command as in stage 1, with that tree's path).
**Stop** if the build refuses. A refusal here happens before activation and changes nothing but a
partial tree under `/opt/mjolnir-releases`: `provenance.json is not the expected artifact` (wrong
`ART_SHA`), `provenance sources … are not the release tree's sources` (the artifact was built
from other page sources), `priv/call changed during compile`.

### Stage 3 — second page-bearing release

Same deploy command as stage 2, same checks **[CHANGES PRODUCTION: new release, controller
restart]**. Afterwards:

```sh
readlink -f /opt/mjolnir | tee $W/page-release-2
python3 - <<'PY'
import glob, json, os
d = max((p for p in glob.glob('/var/lib/mjolnir/releases/*') if os.path.isdir(p)), key=os.path.getmtime)
j = json.load(open(d + '/activation.json')); print(j['phase'], j['previous'], '->', j['candidate'])
PY
# verified <page-release-1> -> <page-release-2>
```

Both names must differ, and `previous` must be the stage 2 tree. Do not delete either tree, nor
`79bfc50e07cd-…`, nor `$ART_HOST`, while the page is enabled.

Undo: guarded activation of `$(cat $W/page-release-1)`. Skipping this stage: see section 2.

### Stage 4 — environment and restart (the listener comes on)

This restart has **no automatic rollback**. If the controller does not start, the API and tenant
Postgres stay down until the undo below is run. VMs keep running.

**4a. Preconditions** (read-only):

```sh
systemctl list-units --no-legend 'mjolnir-build-*' 'mjolnir-release-*' 'mjolnir-native-*' | wc -l   # 0
pgrep -fa 'unattended-upgr|apt-get|dpkg ' | grep -v pgrep | wc -l                                   # 0
rpc 'IO.inspect(match?({:ok, _}, Mjolnir.CallPage.page()))'                                         # true
systemctl show mjolnir -p RuntimeDirectory; stat -c '%U:%G %a' /run/mjolnir-call   # ...mjolnir-call ; root:root 750 or 700
getent group mjolnir | cut -d: -f3                                                                  # 988
grep -c '^MJOLNIR_CALL_' /etc/mjolnir/env                                                           # 0
tail -c1 /etc/mjolnir/env | od -An -c                                                               # \n
```

**4b. Build a candidate file** (writes only under `$W`). Never edit `/etc/mjolnir/env` in place:
an unrelated restart would read a half-checked file.

```sh
cp -p /etc/mjolnir/env $W/env.before && sha256sum /etc/mjolnir/env | tee $W/env.before.sha256
{ cat $W/env.before
  printf '%s\n' "MJOLNIR_CALL_ORIGIN=https://$CALL_HOST" \
                "MJOLNIR_CALL_RELAYS=$CALL_RELAYS" \
                "MJOLNIR_CALL_TLS_INGRESS_SOCKET=/run/mjolnir-call/ingress.sock" \
                "MJOLNIR_CALL_TLS_INGRESS_OWNER=0" \
                "MJOLNIR_CALL_TLS_INGRESS_GROUP=988"; } > $W/env.candidate
chmod 600 $W/env.candidate
diff <(head -n -5 $W/env.candidate) $W/env.before && echo REST-UNCHANGED
tail -n 5 $W/env.candidate | grep -c -E '^MJOLNIR_CALL_[A-Z_]+=[A-Za-z0-9:/.,_-]+$'      # 5
tail -n 5 $W/env.candidate                                                             # read it
```

Leave `MJOLNIR_CALL_INGRESS_PEERS` unset. The five values contain no secret. No quotes, no
spaces, no comment on the same line: systemd would make a trailing comment part of the value.

**4c. Validate the candidate as the controller will parse it (G4).** A transient unit reads the
candidate with systemd's own `EnvironmentFile=` rules, then the active release evaluates its
runtime configuration and the same functions startup uses. `eval` starts no application, binds
nothing and uses no node name **[read: launcher; review 2]**. **[CHANGES PRODUCTION: runs a
short-lived second BEAM; no state is written.]** Not run for this document.

```sh
systemd-run --wait --pipe --collect --quiet -p User=root -p SetLoginEnvironment=yes \
  -p WorkingDirectory=/opt/mjolnir -p EnvironmentFile=$W/env.candidate -p UnsetEnvironment=RELEASE_ROOT \
  "$REL" eval ':ok = Application.ensure_loaded(:mjolnir); IO.inspect({Mjolnir.CallPage.origin(), Mjolnir.CallPage.relays(), Mjolnir.CallIngress.Config.load(), match?({:ok, _}, Mjolnir.CallPage.page())}, limit: :infinity, width: 200)'
```

Expected, exactly (option A):

```
{{"https", "call.vm.worldtree.network", 443}, ["https://media-relay.worldtree.network:443"], {:ok, %Mjolnir.CallIngress.Config{path: "/run/mjolnir-call/ingress.sock", dir: "/run/mjolnir-call", owner: 0, group: 988, host: "call.vm.worldtree.network", port: 443}}, true}
```

**Stop** if the origin is `nil`, the relay list is `[]` (a bad list is silent at startup: the
page would be served with `connect-src 'none'`), the third element is `{:error, …}` or
`:disabled`, the last is `false`, or the command fails for any other reason. Do not install the
file. If `eval` cannot be made to run, the remaining check is 4e after the restart, which compares
the served policy with the expected relay list; then keep the undo command ready before
restarting.

**4d. Install and restart.**

```sh
psql -X -h /run/mjolnir -U mjolnir_admin -d postgres -At -c "SELECT count(*) FROM pg_stat_activity WHERE backend_type='client backend' AND pid<>pg_backend_pid() AND xact_start IS NOT NULL"   # 0; wait and repeat otherwise
pgrep -x cloud-hyperviso | sort -n > $W/baseline/vmm-pids          # refresh the VM baseline
install -m 600 -o root -g root $W/env.candidate /etc/mjolnir/env.next && mv -f /etc/mjolnir/env.next /etc/mjolnir/env   # [CHANGES PRODUCTION]
cmp /etc/mjolnir/env $W/env.candidate && echo INSTALLED
systemctl restart mjolnir                                          # [CHANGES PRODUCTION]
after_restart
```

**4e. Verify** (deadline: 60 s after the restart for the first three lines):

```sh
journalctl -u mjolnir --since -3min --no-pager | grep -i -E 'call ingress|call page|custody|\*\* \(' | tail
stat -c '%U:%G %a %F' /run/mjolnir-call /run/mjolnir-call/ingress.sock
#   root:mjolnir 750 directory
#   root:mjolnir 660 socket
# As the real gateway identity (not the gid we configured):
setpriv --reuid=mjolnir --regid=mjolnir --init-groups \
  curl -s -o /dev/null -w '%{http_code}\n' --unix-socket /run/mjolnir-call/ingress.sock "http://$CALL_HOST/call"   # 200
# As an unrelated identity: must not connect.
setpriv --reuid=nobody --regid=nogroup --clear-groups \
  curl -s -o /dev/null --unix-socket /run/mjolnir-call/ingress.sock "http://$CALL_HOST/call"; echo "rc=$?"         # rc=7
# The whole page against the artifact, through the socket, before it is public:
python3 $W/verify-call-page.py "$ART_HOST" "http://$CALL_HOST" "$CALL_RELAYS" --unix-socket /run/mjolnir-call/ingress.sock
#   PASS build <build_id>: N of N checks passed (shell 2, assets <count>, denials 7); connect-src https://media-relay...
rpc 'IO.inspect(Mjolnir.CallPage.relays())'                        # the list, not []
```

From the Mac: `https://api.vm.worldtree.network/api/health` is `200`; `mj doctor` and `mj list`
work; `https://$CALL_HOST/call` is still `400` (no route yet).

**Undo** **[CHANGES PRODUCTION: controller restart]**:

```sh
install -m 600 -o root -g root $W/env.before /etc/mjolnir/env.next && mv -f /etc/mjolnir/env.next /etc/mjolnir/env
cmp /etc/mjolnir/env $W/env.before && systemctl reset-failed mjolnir; systemctl restart mjolnir
after_restart; ls -A /run/mjolnir-call | wc -l       # 0
```

`reset-failed` matters: after five failed starts in 60 s the unit stops retrying.

**Stop and undo** if the unit is not active within 60 s; if the socket or directory has any other
owner, group or mode; if the gateway-identity probe is not `200`; if the unrelated identity can
connect; if `verify-call-page.py` prints `FAIL` (a `connect-src 'none'` there is the silent relay
failure); if the VM set changed.

### Stage 5 — the route

No restart. **Never restart the gateway in this stage.**

**5a. Preconditions** (read-only):

```sh
python3 $W/gw-call-check.py $CALL_APEX $CALL_SUB absent           # OK
sha256sum /usr/local/bin/mjolnir-gateway                          # b98e4a9f…b8d3 (or re-check the strings, 4.6)
gwlog -n 2000 | grep -E 'config\.(loaded|reloaded)' | tail -1     # note route_count N
cat > $W/call.toml <<EOF
# Call page ingress (docs/runbooks/call-page-rollout.md). To withdraw: remove this file, reload.
[[route]]
apex = "$CALL_APEX"
subdomain = "$CALL_SUB"
backend = "unix:/run/mjolnir-call/ingress.sock"
require_tls = true
EOF
python3 -c 'import tomllib,sys; print(tomllib.load(open(sys.argv[1],"rb")))' $W/call.toml
```

The backend is exactly `unix:` plus the path. `require_tls` is the bare word `true`; a quoted
`"true"` rejects the whole configuration.

**5b. Install, check, reload.**

```sh
T0=$(date -u '+%Y-%m-%d %H:%M:%S')
install -m 644 -o root -g root $W/call.toml /etc/mjolnir/gateway.d/call.toml   # [CHANGES PRODUCTION]
python3 $W/gw-call-check.py $CALL_APEX $CALL_SUB installed       # must print OK. On STOP: rm the file now.
systemctl reload mjolnir-gateway                                  # [CHANGES PRODUCTION]
sleep 3; gwlog --since "$T0 UTC" | grep -E 'call\.toml|config\.reloaded|reload failed'
```

Expected: `merged gateway drop-in … path=/etc/mjolnir/gateway.d/call.toml routes=1`, then
`route table swapped event="config.reloaded" … route_count=<N+1>`. There must be no
`SIGHUP: config reload failed, keeping previous`. The controller also sends reloads, so read the
last `config.reloaded` line and its count, not the first.

**Undo** **[CHANGES PRODUCTION: gateway reload]**:

```sh
rm /etc/mjolnir/gateway.d/call.toml && systemctl reload mjolnir-gateway
sleep 3; gwlog -n 200 | grep -E 'config\.reloaded|reload failed' | tail -1    # route_count=N
python3 $W/gw-call-check.py $CALL_APEX $CALL_SUB absent
```

Connections that are already open keep the table they started with until they close. Check the
withdrawal from a fresh connection: `https://$CALL_HOST/call` is `400` again (option A).

**Stop and undo at once** if there is no `config.reloaded` line with `N+1` within 10 s, or any
`reload failed` line. Do not leave the file in place while investigating: with a rejected file on
disk, the next gateway restart, including an unattended one, exits and every site is down.

### Stage 6 — verification after enabling

All from the Mac unless stated. Read-only.

1. **Every asset, the build id and the headers.**

   ```sh
   python3 verify-call-page.py "$ART" "https://$CALL_HOST" "$CALL_RELAYS"
   ```

   Must print `PASS build <ART_BUILD>: N of N checks passed (shell 2, assets <count>, denials 7)`.
   The script takes the asset list from the artifact, so it cannot pass on zero assets. It
   compares every body byte for byte, the full header policy with the relay list rendered, the
   absence of `Set-Cookie` and `Location`, and that `/`, `/api/health`, `/api/vms`, `/auth/login`,
   a query string, an absent asset and a wrong build id are the fixed `404`.
2. **Plain HTTP gives the fixed 404.**

   ```sh
   curl -sS -i --max-redirs 0 "http://$CALL_HOST/call"
   ```

   `HTTP/1.1 404`, `connection: close`, the deny policy
   (`content-security-policy: default-src 'none'; …`), body `not found`, no `Location`.
3. **`/api/*` on the call host is 404**: covered by step 1; by hand,
   `curl -s -o /dev/null -w '%{http_code}\n' "https://$CALL_HOST/api/health"` prints `404`.
4. **The API host still works.** `https://api.vm.worldtree.network/api/health` is `200`;
   `https://api.vm.worldtree.network/call` is `404`; `mj doctor`; `mj list`.
5. **Other sites.** On the host: `diff <(sites) $W/baseline/http && echo SITES-UNCHANGED`
   (`sites` is defined in 4.6; define it again in a new shell).
6. **Certificate.** The `openssl s_client` line from 4.5: a SAN covers the name; note the expiry.
7. **Wrong SNI is refused** (expected `421` from `GATEWAY-UNIX.md`; not run):
   `curl -s -o /dev/null -w '%{http_code}\n' -H "Host: $CALL_HOST" https://api.vm.worldtree.network/call`.
8. **Two-person call, once in Chromium and once in Firefox** (this is the G5 check: this page has
   never met the installed relay).
   1. `mj relay token <room> owner --json` and `mj relay token <room> guest --json`. A token
      lives at most 3600 s; the call ends when it expires.
   2. Owner browser: open `https://$CALL_HOST/call`, paste the owner JSON, start the call.
   3. In the owner page, paste the guest JSON; copy the link it produces
      (`https://$CALL_HOST/call#…`).
   4. Second browser (other engine, separate profile): open the link.
   5. Pass: each side sees and hears the other for at least a minute; no relay error on either
      page; the browser console shows no policy violation.
   6. Repeat with the engines swapped. Record browser versions and the build id.

   If the call does not connect while steps 1 to 7 pass, the deployment is correct and the
   finding is relay compatibility. Record it. The page can stay enabled or be disabled; nothing
   else on the host is affected.

Only after this passes, and only if wanted: add `https://$CALL_HOST/call` to
`/etc/mjolnir/release-checks.json`. The activation probe treats any status change of a listed URL
as a regression, so remove it again **before** disabling.

## 6. Full disable: back to today's state

Run in this order. Calls in progress continue; media goes through the relay, not this page.

1. If added, remove the call URL from `/etc/mjolnir/release-checks.json`
   **[CHANGES PRODUCTION]**.
2. Remove the route: the stage 5 undo **[CHANGES PRODUCTION: gateway reload]**. Confirm
   `route_count=N` and a fresh `https://$CALL_HOST/call` is `400`.
3. Remove the five lines and restart **[CHANGES PRODUCTION: controller restart]**. Build the
   file from the **current** one, in case other variables changed since stage 4, and remove only
   exact call keys:

   ```sh
   grep -v -E '^MJOLNIR_CALL_(ORIGIN|RELAYS|TLS_INGRESS_SOCKET|TLS_INGRESS_OWNER|TLS_INGRESS_GROUP|INGRESS_PEERS)=' \
     /etc/mjolnir/env > $W/env.off; chmod 600 $W/env.off
   diff /etc/mjolnir/env $W/env.off        # exactly the five call lines, nothing else
   grep -c MJOLNIR_CALL $W/env.off         # 0
   # quiesce query from 4d, then:
   install -m 600 -o root -g root $W/env.off /etc/mjolnir/env.next && mv -f /etc/mjolnir/env.next /etc/mjolnir/env
   systemctl restart mjolnir; after_restart
   ls -A /run/mjolnir-call | wc -l         # 0
   sha256sum /etc/mjolnir/env; cat $W/env.before.sha256   # equal, unless other variables changed
   ```

   The host is now off, on a page-bearing release. That is a supported resting state: the
   surface is off by default and every deploy path works again, with or without an artifact.
4. Only if the release itself must go back **[CHANGES PRODUCTION: controller restart]**: the
   guarded activation from stage 1 with `/opt/mjolnir-releases/79bfc50e07cd-20261206T205410Z-3543440`.
   It restores that tree's unit, so `/run/mjolnir-call` disappears. Do this only **after** step 3
   is verified for any target built from `main` without a page. Whether the old controller reads
   the state `main` wrote in the meantime was not examined.
5. Optional: `rm -r $ART_HOST`; revert 4.2(b) and (c) in the repository. Leaving the unit line
   costs an empty directory.

Final check: `gw-call-check.py … absent` prints `OK`; no `MJOLNIR_CALL_` line;
`/etc/mjolnir/gateway.d/call.toml` absent; `diff <(sites) $W/baseline/http` prints nothing.

**Emergencies.**

- Controller down after stage 4: the stage 4 undo. If stage 5 was already done, remove the route
  first if the gateway is up; the page answers `502` meanwhile, nothing else is affected.
- Gateway down and its journal says `conflicts with a unix route`, `duplicate unix route` or
  `unix route …`: `rm /etc/mjolnir/gateway.d/call.toml; systemctl reset-failed mjolnir-gateway;
  systemctl start mjolnir-gateway` **[CHANGES PRODUCTION]**. Then find the other declaration on
  the same key before putting the route back.

## 7. Where the Linux-only checks run now

The Framework laptop is gone. Neither run needs the production host itself. Neither was run.

| Check | Needs | Where |
|---|---|---|
| Run R2, `scripts/c3/r2-linux-custody.sh` | Linux, root, `unshare --mount --net`, `setpriv`, `mix` with the pinned Elixir, `python3`, `getent`, prebuilt `native/target/debug/mjolnir-b3` and `mjolnir-biscuit` (built as a normal user), numeric ids 61001 and 61002 unassigned. No KVM, no systemd, no host service | A Mjolnir VM (`mj spawn --base ci-ubuntu-24.04 --memory 4096`). The script puts its sockets under `/var/tmp`, which in a guest is virtio-fs; mount a tmpfs there first (`mount -t tmpfs tmpfs /var/tmp`) so ownership and inode behaviour match the host's `/run` |
| Run R3, `scripts/c3/r3-gateway-bandit.sh` | The same, plus `cargo`, `openssl`, `ip`, a cold gateway build (up to 90 minutes at two jobs) and a namespace with no default route | The same VM. The script pins the **`main`** tree and lock. The installed binary is the `main` tree with the **older** lock, so run it at `7748f64d` with `R3_EXPECT_CARGO_LOCK=9359d7f1820ee5fb3d468d18e35bbf795f69565b` to test what production runs, and at `main` only before a gateway redeploy |
| The unit sandbox (G1) | A real systemd with the unit's properties | Not covered by R2 or R3. Covered on the host by stage 1 (directory and `Custody.prepare`) and stage 4 (bind, seal, both identities). A guest's own systemd could rehearse `RuntimeDirectory=` with `systemd-run`, but that is a rehearsal, not evidence about the host |

Not verified: that the CI image has `mix`, `cargo`, `unshare` and `setpriv`, and that the guest
kernel allows new mount and network namespaces. Check with
`mj exec <id> 'command -v unshare setpriv mix cargo openssl ip'` before planning a run.

## 8. While the page is enabled

1. **Every controller deploy carries the artifact.** A release from `main` without a page does
   not start while the call variables are set; the activation then waits up to 300 s and rolls
   back, with the API and tenant Postgres down for that time. Always:

   ```sh
   ssh "$HOST" "grep -c '^MJOLNIR_CALL_' /etc/mjolnir/env"     # nonzero = enabled
   MJOLNIR_CALL_ARTIFACT="$ART_HOST" MJOLNIR_CALL_ARTIFACT_SHA256="$ART_SHA" MJOLNIR_REQUIRE_CALL_PAGE=1 \
     ./scripts/deploy.sh "$HOST" --app-only
   ```

   `MJOLNIR_REQUIRE_CALL_PAGE=1` turns a forgotten artifact into a refusal before compile.
   Nothing enforces that the operator sets it. Putting the three variables in the Mac's `.env`
   covers `just` recipes only.
2. **A page source change needs a new artifact first**, copied to the host under its own build
   id, then deployed. Otherwise the build refuses (harmless, before activation).
3. **Before any planned gateway restart or gateway deploy**:
   `python3 $W/gw-call-check.py $CALL_APEX $CALL_SUB installed` must print `OK`.
   Daily, or after any app deploy that binds a domain:
   `gwlog --since -1d | grep -c 'reload failed'` must be `0`.
4. **Never edit `/etc/mjolnir/env` in place.** Candidate, validate (4c), install, restart.
5. **Keep** `$ART_HOST`, both page-bearing release trees and `$W`.
6. **A gateway redeploy from `main`** changes the TLS libraries (rustls 0.23.36 to 0.23.48).
   Run R3 on that pairing first.

## 9. Risks this procedure does not remove

1. **Unattended restarts.** Package upgrades restart the controller, the gateway and the relay
   around 06:00 UTC without an operator (three gateway restarts in December). Any state that is
   only safe until the next restart is therefore unsafe: a rejected gateway file on disk, an
   enabled host whose release has no page. The stages keep those windows to seconds, but the
   owner should decide whether these units belong in needrestart's exclusion list.
2. **Route collision.** Anyone who may deploy an app can bind a custom domain
   (`X-Domain` on deploy, or the domains API). Binding the call hostname writes a TCP route on
   the same key into `apps.toml`. The reload then fails and keeps the old table, **every later
   route change is silently not applied**, and the next gateway restart exits for all sites.
   There is no reservation in code (it was in the reverted work). This procedure can only detect
   it (section 8 item 3). Option C removes it.
3. **Stage 1 is a large unrelated change**: 277 commits, including new guest and scheduling code
   that has never run on this host, with sidecars from 2026-12-06. It has automatic rollback,
   but its compatibility was not reviewed here.
4. **Stage 4 has no automatic rollback.** The checks in 4c reduce the chance of a failed start;
   they cannot prove bind and seal. The undo is two commands and one restart.
5. **Relay compatibility (G5)** is first tested in stage 6. Same moq pin on both sides is the
   only prior evidence.
6. **Evidence still owed** from the audit: run R2 has no receipt; run R3 has none for the
   installed binary (tree `03a379bd`, lock `9359d7f1`) nor for the forwarded-address header on
   the Unix route; the browser harness review is a send-back. Deploying before these is the
   owner's decision; this runbook does not replace them.
7. **A bad relay list is silent at startup** (G4 is not fixed in code). 4c and 4e catch it at
   enable time. A later hand edit that breaks the list is caught only by re-running
   `verify-call-page.py`.
8. **Same site as guest content** for options A and B.
9. **Memory.** Swap is full. A build may use 4 GiB. If available memory is low, postpone.
10. **Pre-existing, noticed while reading:** `/etc/mjolnir` is owned by `mjolnir:mjolnir`, the
    gateway's user, so that user can replace files in it, including the root controller's
    environment file. This is outside the call work and unchanged by it.

## 10. What was not checked

- Nothing in sections 5 and 6 was executed. The `eval` validation (4c), the `Custody.prepare`
  call and the `setpriv` probes are written from code reading.
- The two helper scripts were tested only against local mocks (a fake page server and fake
  gateway files), not against the real page or host.
- One host command was more than a read: `mjolnir-relay --version` was run to identify the
  binary. It has no such flag, tried to start, and exited at once with
  `Error: environment variable not found` before binding anything. The running relay was not
  affected (same PID, no restart).
- Compatibility of `main`'s controller with the installed sidecars and existing state.
- Whether the host's Hex reports the same ten advisories (expected; not run there).
- Certificate issuance for options B and C.
- Whether the CI image can run R2 and R3 (section 7).
- Safari.

## Appendix A — `gw-call-check.py`

Read-only. Mirrors the loader rules that reject the whole configuration for a Unix route key.
It is a second opinion, not the gateway's parser.

```python
#!/usr/bin/env python3
"""Read-only check of the gateway files for the call route key. Python 3.11+ (tomllib).

  gw-call-check.py APEX SUBDOMAIN absent|installed [BASE [DROPIN_DIR]]

Mirrors the loader rules that reject the WHOLE configuration: any other [[route]] or [[alias]]
on a unix route's (apex, subdomain) key, a second unix route on it, an apex that is no
[[domain]], require_tls not exactly true. Exit 0 only for the stated expectation.
"""
import glob, os, sys, tomllib

apex, sub, expect = sys.argv[1].lower(), sys.argv[2].lower(), sys.argv[3]
base = sys.argv[4] if len(sys.argv) > 4 else "/etc/mjolnir/gateway.toml"
ddir = sys.argv[5] if len(sys.argv) > 5 else os.path.join(os.path.dirname(base), "gateway.d")
problems, unix_here, others = [], [], []
domains = set()
for path in [base] + sorted(glob.glob(os.path.join(ddir, "*.toml"))):
    try:
        doc = tomllib.load(open(path, "rb"))
    except Exception as exc:
        problems.append("%s does not parse as TOML: %s" % (path, exc))
        continue
    if path == base:
        domains = {str(d.get("suffix", "")).lower() for d in doc.get("domain", [])}
    routes = doc.get("route", [])
    routes = [routes] if isinstance(routes, dict) else routes
    for r in routes:
        key = (str(r.get("apex", "")).lower(), str(r.get("subdomain", "")).lower())
        backend = r.get("backend", "")
        is_unix = isinstance(backend, str) and backend.strip().lower().startswith("unix:")
        if is_unix or "require_tls" in r:
            if not (is_unix and backend.startswith("unix:/") and r.get("require_tls") is True
                    and len(backend[5:].encode()) <= 100 and key[0] in domains):
                problems.append("%s: malformed protected route %r" % (path, r))
        if key == (apex, sub):
            (unix_here if is_unix else others).append("%s -> %s" % (path, backend))
    for a in doc.get("alias", []):
        if (str(a.get("apex", "")).lower(), str(a.get("subdomain", "")).lower()) == (apex, sub):
            others.append("%s -> alias" % path)
if apex not in domains:
    problems.append("apex %s is not a [[domain]] in %s" % (apex, base))
if others and (unix_here or expect == "installed"):
    problems.append("OTHER DECLARATIONS ON THE CALL KEY (fatal beside a unix route): %s" % others)
elif others:
    problems.append("the call key is already used: %s" % others)
if len(unix_here) > 1:
    problems.append("more than one unix route on the key: %s" % unix_here)
if expect == "installed" and len(unix_here) != 1:
    problems.append("expected exactly one unix route on %s/%s, found %d" % (apex, sub, len(unix_here)))
if expect == "absent" and unix_here:
    problems.append("expected no unix route on %s/%s, found %s" % (apex, sub, unix_here))
for p in problems:
    print("PROBLEM", p)
print("%s %s/%s expect=%s unix_routes=%s" % ("OK" if not problems else "STOP", apex, sub, expect, unix_here))
sys.exit(1 if problems else 0)
```

## Appendix B — `verify-call-page.py`

Read-only. Needs `python3` and `curl`. Extra arguments go to `curl` (for example
`--unix-socket /run/mjolnir-call/ingress.sock` on the host).

```python
#!/usr/bin/env python3
"""Compare a served call page with an artifact directory. Read-only; stdlib and curl only.

  verify-call-page.py ARTIFACT_DIR BASE_URL RELAYS [curl options...]

BASE_URL has no trailing slash (https://call.example.org, or http://call.example.org with
--unix-socket PATH). RELAYS is the exact MJOLNIR_CALL_RELAYS rendering, space separated.
Exit 0 only when the shell (both spellings), every manifested asset and every denial match.
"""
import hashlib, html, io, json, os, subprocess, sys, tarfile, tempfile

art, base, relays = sys.argv[1], sys.argv[2].rstrip("/"), " ".join(sys.argv[3].replace(",", " ").split())
curl_extra = sys.argv[4:]
prov = json.load(open(os.path.join(art, "provenance.json")))
tar = tarfile.open(fileobj=io.BytesIO(open(os.path.join(art, prov["archive"]["name"]), "rb").read()))
member = lambda name: tar.extractfile(name).read()
manifest = json.loads(member("manifest.json"))
build = manifest["build_id"]
assert build == prov["page"]["build_id"], "manifest and provenance disagree on the build id"
policy = json.loads(member("security-headers.json"))
connect = relays if relays else "'none'"
want = lambda kind: {k.lower(): v.replace("{relays}", connect)
                     for k, v in {**policy["common"], **policy[kind]}.items()}
DENY = {
    "cache-control": "no-store",
    "content-security-policy": "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
    "cross-origin-opener-policy": "same-origin", "cross-origin-resource-policy": "same-origin",
    "permissions-policy": "camera=(), microphone=(), display-capture=()",
    "referrer-policy": "no-referrer", "x-content-type-options": "nosniff",
    "content-type": "text/plain; charset=utf-8",
}
TEXT = {"text/javascript", "text/css", "text/html", "text/plain", "application/json"}
failures, passed = [], 0


def fetch(path):
    with tempfile.TemporaryDirectory() as d:
        h, b = os.path.join(d, "h"), os.path.join(d, "b")
        r = subprocess.run(["curl", "-sS", "--max-time", "20", "--max-redirs", "0", "-D", h, "-o", b,
                            *curl_extra, base + path], capture_output=True, text=True)
        if r.returncode:
            return None, {}, b"", "curl exit %d %s" % (r.returncode, r.stderr.strip())
        lines = open(h, "rb").read().decode("latin-1").split("\r\n")
        status = int(lines[0].split()[1])
        headers = {}
        for line in lines[1:]:
            if ":" in line:
                k, v = line.split(":", 1)
                headers.setdefault(k.strip().lower(), []).append(v.strip())
        return status, headers, open(b, "rb").read(), ""


def check(label, path, status, headers, body=None, sha=None):
    global passed
    got, hs, data, err = fetch(path)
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
        if body is not None and data != body:
            problems.append("body differs (%d bytes, expected %d)" % (len(data), len(body)))
        if sha is not None and hashlib.sha256(data).hexdigest() != sha:
            problems.append("sha256 differs")
    if problems:
        failures.append("%s %s: %s" % (label, path, "; ".join(problems)))
    else:
        passed += 1


shell = member("index.html").replace(b"__MJOLNIR_CALL_RELAYS__", html.escape(relays).encode())
assert b"__MJOLNIR_CALL_RELAYS__" not in shell, "placeholder not rendered"
for path in ("/call", "/call/"):
    check("shell", path, 200, {**want("shell"), "content-type": "text/html; charset=utf-8"}, body=shell)
assets = manifest["assets"]
assert assets, "manifest lists no assets"
for a in assets:
    ctype = a["type"] + ("; charset=utf-8" if a["type"] in TEXT else "")
    data = member("assets/%s/%s" % (build, a["name"]))
    assert hashlib.sha256(data).hexdigest() == a["sha256"] and len(data) == a["size"], a["name"]
    check("asset", "/call/assets/%s/%s" % (build, a["name"]), 200,
          {**want("asset"), "content-type": ctype}, body=data, sha=a["sha256"])
denials = ["/", "/api/health", "/api/vms", "/call?x=1", "/call/assets/%s/absent.js" % build,
           "/call/assets/%s/%s" % ("0" * 20, assets[0]["name"]), "/auth/login"]
for path in denials:
    check("deny", path, 404, DENY, body=b"not found")

total = 2 + len(assets) + len(denials)
for f in failures:
    print("FAIL", f)
print("%s build %s: %d of %d checks passed (shell 2, assets %d, denials %d); connect-src %s"
      % ("PASS" if not failures and passed == total else "FAIL", build, passed, total,
         len(assets), len(denials), connect))
sys.exit(0 if not failures and passed == total else 1)
```

With several relays, the controller renders them in the configured order joined by single
spaces; pass the same list (commas are accepted).

## Appendix C — a page-bearing deploy without editing `deploy.sh`

These are the commands `deploy.sh --app-only` runs (`scripts/deploy.sh:49-95`), with the two
variables added to the build unit. Use only if 4.2(c) is not merged. Run from a clean checkout of
`main` on the Mac. Each line must succeed before the next. **[CHANGES PRODUCTION from the
`activate` line on; the earlier lines create a new tree and nothing else.]**

```sh
REV=$(git rev-parse --short=12 HEAD); NAME="$REV-$(date -u +%Y%m%dT%H%M%SZ)-$$"; TREE=/opt/mjolnir-releases/$NAME
ssh "$HOST" "test -L /opt/mjolnir && test -d /opt/mjolnir"
ssh "$HOST" "python3 - stage '$NAME'" < scripts/release_control.py
rsync -az --delete --filter=':- .gitignore' --exclude='.git' --exclude='.env' --exclude='.beads' \
  --exclude='.beads.gate.lock' --filter='P /bin/***' --filter='P /_build/***' --filter='P /deps/***' \
  --filter='P /native/**/target/***' --filter='P /native/target/***' ./ "$HOST:$TREE/"
ssh "$HOST" "printf '%s\n' '$REV' > '$TREE/.source-revision'; export PATH=/root/.local/bin:/root/.cargo/bin:\$PATH; cd '$TREE' && mise trust .mise.toml"
ssh "$HOST" "systemd-run --quiet --wait --pipe --collect --property=User=root --property=SetLoginEnvironment=yes \
  --property=CPUQuota=200% --property=MemoryMax=4G \
  --setenv=MJOLNIR_CALL_ARTIFACT='$ART_HOST' --setenv=MJOLNIR_CALL_ARTIFACT_SHA256='$ART_SHA' --setenv=MJOLNIR_REQUIRE_CALL_PAGE=1 \
  --unit='mjolnir-build-$NAME' /bin/bash '$TREE/scripts/build-release.sh' '$TREE' '$NAME'"
# activate:
ssh "$HOST" "systemd-run --quiet --wait --pipe --collect --unit='mjolnir-release-$NAME' /bin/bash '$TREE/scripts/cutover-release.sh' '$TREE'"
```

Compare these lines with `scripts/deploy.sh` at the commit being deployed before use; if that
script has changed, this appendix is stale.
