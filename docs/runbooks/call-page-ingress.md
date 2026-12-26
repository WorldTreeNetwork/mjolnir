# Call page origin: rollout and ingress contract

**Status: off everywhere.** No gateway route, DNS name, certificate or host setting exists for a call
origin, and nothing here authorizes one. An owner approves each rollout. Still open before a first
release: the runtime evidence and owner decisions in
`openspec/changes/add-call-e2ee/reviews/2026-12-26-c3-release-readiness-audit.md` section 5, the
Linux checks at the end of the rollout section, and the dependency audit findings that currently stop
`build-release.sh` from packaging any release (review `2026-12-26-call-delivery-code-review.md`,
"release blocker").

The page is reached only through the gateway's TLS listener and a Unix socket (the P1 ingress,
below). Header-based trust of the gateway hop is withdrawn and unsupported.

## Rollout

Two rules hold for every step:

- **Never edit `MJOLNIR_CALL_*` in `/etc/mjolnir/env` by hand, and never set one anywhere else** (a
  unit drop-in, `Environment=`, a second environment file). A wrong value stops the controller at its
  next start, and an automatic rollback reads the same file. `scripts/call-origin.sh` is the only
  supported way to change them. Deploys, activations and the tool itself refuse, before changing
  anything, when a call variable appears in any other place or in any other form than one plain
  `NAME=value` line.
- **Never install a gateway config or binary by hand.** Use `release_control.py gateway` (step 5)
  and `deploy.sh --gateway`. A gateway that rejects its configuration keeps serving until its next
  restart, and then stops every site.

On the host the tools are `/opt/mjolnir/scripts/call-origin.sh` and
`python3 /opt/mjolnir/scripts/release_control.py`. Run them as root.

### Owner inputs

| Input | Value |
|---|---|
| Public hostname | **OWNER INPUT**, written `<call-host>` below. See "Hostname" |
| DNS record for it, to the gateway | **OWNER INPUT** |
| Certificate | **OWNER INPUT**: ACME through the route's apex, or a `[[cert]]` entry you supply. See step 5 |
| Relay list | **OWNER INPUT**. Likely `https://media-relay.worldtree.network:443`. The page has not been tested against the installed relay binary |
| Where the artifact bytes are kept, and where its digest is kept apart from them | **OWNER INPUT** |

**Hostname.** The call page must be the only thing on its origin: no other application, redirect or
alias on `<call-host>`. A browser also groups origins into sites by registrable domain. A name
outside `*.vm.worldtree.network` but still under `worldtree.network` is a different origin and the
**same site** as every other `https://*.worldtree.network` page, including guest-hosted ones. If
the page has to be isolated from those at the site level (cookies scoped to the parent domain,
`SameSite` and Fetch Metadata treatment, process sharing), `<call-host>` needs its own registrable
domain, for example `call.<another-domain>`. Decide which boundary is required before requesting DNS
or a certificate, and record the decision with the owner inputs. While `MJOLNIR_CALL_ORIGIN` is set,
the controller refuses to generate an application route for that hostname
(`Mjolnir.Gateway.Routes`, `reserved_hosts/0`).

### 1. Artifact and digest

`clients/call-crypto/scripts/produce-artifact.sh <out-dir>` builds the artifact directory
(`call-page-<build>.tar`, `provenance.json`, `SHA256SUMS`) and prints the sha256 of
`provenance.json`. It runs on an Apple silicon Mac only, with a `TMPDIR` that contains no symlink.
The bytes are reproducible; they are never committed.

Accepted artifact: build `6f148e2777fde335c73b`, produced with `MJOLNIR_REV=16983248`, 17 assets.

- provenance: `322beef265c35491540cabc87a156d3e3d3d6f7f8572f1f7d1888c5fd83b8474`
- tar: `c28b39ab8c261e09113415baa22b5388158852052856a97561b9e8bca557bee5`

An artifact is valid only for a tree with the same page sources. Any edit under
`clients/call-crypto/page/` or `call/` needs a new artifact and a new review.

`deploy.sh` takes the directory and the digest from the environment. Take the digest from the review
or the owner's record, never from the artifact directory:

```sh
export MJOLNIR_CALL_ARTIFACT=/path/to/artifact-dir
export MJOLNIR_CALL_ARTIFACT_SHA256=322beef265c35491540cabc87a156d3e3d3d6f7f8572f1f7d1888c5fd83b8474
```

`deploy.sh` copies the three files to a private directory, verifies that copy and sends that copy. On
the host the files are verified again as soon as they arrive, before any build and before `--rootfs`
replaces a base image, and once more by `build-release.sh` before it compiles the page in. After
packaging, the release gets a record (`<release>/.call-page.json`: build id, provenance digest,
manifest digest) only if the packaged page is that verified page, file for file. Activation is told
which build and provenance to expect and refuses any other.

### 2. Gateway

The gateway must be built from this revision or later: it needs Unix routes with refusal of
malformed ones (`6c2c5b80`) and the `check-config` command, which every later step uses. A controller
deploy does not update it. This restarts the gateway for every site:

```sh
./scripts/deploy.sh <host> --gateway
```

The deploy asks the binary it has just built whether it accepts the configuration on disk (the base
file merged with every drop-in, read as the service user with the service's environment). If it does
not, nothing is installed. If the new gateway does not stay up after its restart, the previous binary
and unit are put back and restarted. Afterwards:

```sh
ssh <host> 'python3 /opt/mjolnir/scripts/release_control.py gateway check'
# gateway configuration valid: <n> apexes, <n> routes (<n> unix)
```

### 3. Release with the page, feature still off

```sh
./scripts/deploy.sh <host> --app-only
```

This also installs the unit that provides `/run/mjolnir-call`. One such release is enough: the next
deploy rolls back to it automatically. Deploy a second one only if you want an older page-bearing
release to roll back to by hand while the call origin is on.

Then ask the installed release whether it would start with the settings you intend. This changes
nothing and restarts nothing:

```sh
/opt/mjolnir/scripts/call-origin.sh check \
  --origin https://<call-host> --relays https://media-relay.worldtree.network:443 \
  --group "$(getent group mjolnir | cut -d: -f3)" \
  --build-id 6f148e2777fde335c73b \
  --provenance-sha256 322beef265c35491540cabc87a156d3e3d3d6f7f8572f1f7d1888c5fd83b8474
# call origin: enabled, build 6f148e2777fde335c73b; evidence: /var/lib/mjolnir/releases/<run>-call
```

`check` builds the proposed settings file, hands it to the release under a transient systemd unit
with the controller unit's own environment sources, and the release runs its startup checks
(`Mjolnir.CallPage.Preflight`: the page, the relay list, the ingress settings) without starting. It
also compares the page compiled into the release with the release's record and with the build id and
provenance you passed, checks that the unit provides the socket directory, and runs the gateway
check. Any refusal names the part that failed, never a setting's value.

Separate several relays with a comma. Spaces, quotes and `#` are refused in every value.

### 4. Enable

```sh
/opt/mjolnir/scripts/call-origin.sh enable \
  --origin https://<call-host> --relays https://media-relay.worldtree.network:443 \
  --group "$(getent group mjolnir | cut -d: -f3)" \
  --build-id 6f148e2777fde335c73b \
  --provenance-sha256 322beef265c35491540cabc87a156d3e3d3d6f7f8572f1f7d1888c5fd83b8474
```

The socket is `/run/mjolnir-call/ingress.sock` and its owner uid `0` unless `--socket` and `--owner`
say otherwise. `MJOLNIR_CALL_INGRESS_PEERS` is never written. To keep an older release as a manual
rollback target while calls are on, add `--also-release /opt/mjolnir-releases/<name>`: it has to pass
the same check.

What `enable` does, in order, holding the activation lock so no deploy can interleave:

1. Everything `check` does, on the proposed file. Refused means nothing was written.
2. Takes the baseline a deploy takes: controller health, guests, public endpoints. A controller that
   is not healthy is not a controller to enable calls on.
3. Keeps the current file as `/etc/mjolnir/env.call-previous` (0600) and installs the new one
   atomically, with the old mode and owner. Only `MJOLNIR_CALL_*` lines differ.
4. `systemctl reset-failed mjolnir`, then `systemctl restart mjolnir`.
5. Waits up to five minutes for **readiness**: operator health reports the same release, Postgres
   accepts connections, every VM process and guest boot id is unchanged, public endpoints answer as
   before, the running process really has the installed call settings, `/run/mjolnir-call` and the
   socket have the sealed owner, group and modes, and a request for `/call` made **as the gateway
   user** through the socket returns 200.
6. If readiness is not reached: puts the previous file back, restarts, and waits for readiness
   again. If the controller does not come up with the previous file either, removes every call
   setting, which is the state every release starts in, and restarts once more.

The command prints which of those states it ended in and exits non-zero unless step 5 succeeded. The
journal is `/var/lib/mjolnir/releases/<run>-call/call-origin.json` (`phase`: `verified`, `restored`,
`fallback_off`, or a `..._requested` phase when a restore itself did not reach health).

To change a setting later (another relay, for example), run `enable` again with the new values. To
check the current state at any time: `call-origin.sh check`.

### 5. DNS, certificate, then the route

The route comes last: until then nothing public reaches the page. Its apex must already be a
`[[domain]]`. Add this to a **copy** of `/etc/mjolnir/gateway.toml`:

```toml
[[route]]
apex = "<apex>"
subdomain = "<label>"       # "" is the bare apex
backend = "unix:/run/mjolnir-call/ingress.sock"
require_tls = true
```

**A bad Unix route rejects the whole gateway config, not just itself.** Causes include a missing
`require_tls = true`, an unknown apex, and any other route or alias on the same name. On reload the
gateway keeps serving the old table, so all looks well. But every later reload, including the
automatic ones for deployed apps, is ignored too, and the next restart exits and **stops every
site**. So the copy is checked first, and installed only through the tool:

```sh
python3 /opt/mjolnir/scripts/release_control.py gateway check --proposed /root/gateway.toml.new
python3 /opt/mjolnir/scripts/release_control.py gateway install-config /root/gateway.toml.new
```

`check --proposed` validates the copy merged with the live drop-ins, with the installed binary, the
service user and the service's environment, and installs nothing. `install-config` repeats that
check, keeps the current file as `/etc/mjolnir/gateway.toml.previous`, installs the copy, reloads,
and then requires the gateway's own log line `route table swapped`. If the reload is rejected or
cannot be confirmed within 15 seconds, the previous file is put back and reloaded, and the command
fails. `systemctl reload` succeeding only means the signal was sent.

**Certificate.** Establish what will be served for `<call-host>` before the route goes in, and
confirm it afterwards:

- Read the effective ACME name list. If `[acme].domains` in `gateway.toml`, or
  `GATEWAY_ACME_DOMAINS` in `/etc/mjolnir/gateway.env`, is set, that explicit list **replaces** the
  derived one: the route adds nothing to the certificate request, and `<call-host>` has to be added
  to the list by hand. Only without an explicit list, under an apex with `fallthrough = "none"` and
  ACME on, does the route add the name. A `[[cert]]` for the host keeps it out of ACME; then that
  certificate's renewal is yours.
- Issuance happens after the route is published and can fail (DNS not yet pointing at the gateway,
  rate limits, CAA). Until it succeeds, clients get a certificate that does not cover the name.
- Verify coverage and expiry from another machine, by SNI:

  ```sh
  H=<call-host>
  echo | openssl s_client -connect "$H:443" -servername "$H" -verify_hostname "$H" 2>/dev/null |
    openssl x509 -noout -subject -ext subjectAltName -enddate
  # the name must be in subjectAltName, and "Verification: OK" must appear without -noout:
  echo | openssl s_client -connect "$H:443" -servername "$H" -verify_hostname "$H" 2>&1 | grep -c 'Verification: OK'   # 1
  ```

- Renewal: the gateway renews the names in its own ACME certificate; a named-host `[[cert]]` is
  renewed by `mjolnir-cert-renew.timer` inside 30 days of expiry. Whichever applies, record the
  `enddate` above, and confirm it has moved once that window opens. A renewal that fails for this
  name (DNS moved, the name dropped from an explicit list) shows only as an unchanged date, so put
  the expiry in whatever watches the other gateway certificates.
- **If the certificate is not issued or does not cover the name: withdraw the route** (install the
  `.previous` file with `gateway install-config`), fix DNS or the name list, and publish again. Do
  not leave a route that serves the wrong certificate.

### 6. Checks after enabling

From another machine, with the artifact at hand. The script exits non-zero unless the page serves
exactly the reviewed build: the expected build id, the expected number of assets, and every asset
byte-identical. An empty or unreadable manifest is a failure, not a pass.

```sh
H=<call-host> BUILD=6f148e2777fde335c73b ASSETS=17 python3 - "$MJOLNIR_CALL_ARTIFACT" <<'PY'
import hashlib, io, json, os, sys, tarfile, urllib.request
host, build, expected = os.environ["H"], os.environ["BUILD"], int(os.environ["ASSETS"])
with tarfile.open(os.path.join(sys.argv[1], "call-page-%s.tar" % build)) as tar:
    manifest = json.load(tar.extractfile("manifest.json"))
assets, bad = manifest["assets"], []
if manifest["build_id"] != build or len(assets) != expected or expected == 0:
    sys.exit("FAIL: artifact is build %s with %d assets, expected %s with %d"
             % (manifest["build_id"], len(assets), build, expected))
shell = urllib.request.urlopen("https://%s/call" % host, timeout=20)
page = shell.read().decode()
if shell.status != 200 or "/call/assets/%s/" % build not in page or "no-store" not in shell.headers.get("cache-control", ""):
    sys.exit("FAIL: /call is not the shell of build " + build)
for asset in assets:
    try:
        body = urllib.request.urlopen("https://%s/call/assets/%s/%s" % (host, build, asset["name"]), timeout=30).read()
        if hashlib.sha256(body).hexdigest() != asset["sha256"] or len(body) != asset["size"]:
            bad.append(asset["name"] + " (different bytes)")
    except Exception as error:
        bad.append("%s (%s)" % (asset["name"], type(error).__name__))
if bad:
    sys.exit("FAIL: %d of %d assets: %s" % (len(bad), len(assets), ", ".join(bad)))
print("OK: build %s, %d of %d assets identical to the artifact" % (build, len(assets), len(assets)))
PY
```

Then, each of these has an expected answer; anything else is a failure:

```sh
H=<call-host>
curl -s -D - -o /dev/null "https://$H/call" | grep -i '^content-security-policy'   # connect-src lists exactly the relays
curl -s -o /dev/null -w '%{http_code} %{redirect_url}\n' "http://$H/call"          # 404, no redirect
for p in / /api/health /api/vms; do curl -s -o /dev/null -w "%{http_code} $p\n" "https://$H$p"; done   # 404 404 404
curl -s -o /dev/null -w '%{http_code}\n' https://api.vm.worldtree.network/api/health   # as before
```

- Every other site still serves: `just smoke-domains`.
- On the host: `/opt/mjolnir/scripts/call-origin.sh check` prints `enabled` and the build, and
  `python3 /opt/mjolnir/scripts/release_control.py gateway check` reports one more unix route.
- Hold a two-person call in each supported browser on separate networks, with real camera and
  microphone. `mj relay token <room> <label> --json` once per person. A token lasts at most an hour
  by default, and the call ends with it.
- Only now add `https://<call-host>/call` to `/etc/mjolnir/release-checks.json`. Earlier, enabling
  would count as a regression.

### Later deploys

Every controller deploy to a host with the call origin on must carry the page. Keep both variables
set, for example in the `.env` that `just` loads. Before it stages or builds anything, `deploy.sh`
asks the host one question with a time limit (`MJOLNIR_CALL_PROBE_TIMEOUT`, 150 seconds; connection
setup 20 seconds) and gets one word back:

| Answer | Meaning |
|---|---|
| `disabled` | No call variable enables calls. An ordinary deploy; on a host with no call variable at all this reads one file and asks systemd for the unit's configuration |
| `enabled` | Calls are on and the running release, the automatic rollback target, passes its own check. The artifact is required |
| `refused` | The state could not be established, or the running release would not start with it. The host prints why. Nothing is deployed |

A timeout, an unreachable host, a failed command and anything else on stdout (a login banner) are
refusals too, each with its own message. **Unclear never means disabled.** A missing or unreadable
`/etc/mjolnir/env` refuses on every host: the unit requires that file.

Activation then repeats the whole check for the release it is activating **and** the release it
would roll back to, with the settings on disk, before the baseline snapshot; it compares the file
with the environment of the running controller; and it re-reads the file and the unit immediately
before the switch. A release from before these checks cannot answer and is refused while any call
setting is present. A host with the call origin off is not affected beyond the two reads above.

When a deploy stops, its last lines say what it left: only a staged tree, a staged tree and a
replaced base image (`--rootfs`), or an activation that did or did not begin.

### Turning it off

1. Remove the call URL from `/etc/mjolnir/release-checks.json`. `disable` refuses while it is listed.
2. Withdraw the gateway route: remove the `[[route]]` from a copy of `gateway.toml` and run
   `release_control.py gateway install-config <copy>`. It must report the swap. Confirm from another
   machine on a **new** connection; connections that were open keep their old route until they close:

   ```sh
   curl -s -o /dev/null -w '%{http_code}\n' --no-keepalive "https://<call-host>/call"   # not 200
   ```

3. `/opt/mjolnir/scripts/call-origin.sh disable`. It removes every `MJOLNIR_CALL_*` line (the file as
   it was is kept as `env.call-previous`), restarts, and succeeds only on **positive confirmation**:
   the controller is healthy, the running process has no call setting, and no ingress socket is left.
4. `call-origin.sh check` prints `disabled`. Unset `MJOLNIR_CALL_ARTIFACT` and
   `MJOLNIR_CALL_ARTIFACT_SHA256` wherever deploys take them from (the `.env` that `just` loads) if
   later releases are to be page-free again.
5. Only then, if needed, activate an older release (below).
6. Decide what happens to the name. Either keep `<call-host>` reserved (DNS still pointing at the
   gateway, which now answers it like any unknown host) or retire its DNS record and remove it from
   any explicit ACME name list or `[[cert]]`, so that renewal does not start failing for a name that
   no longer resolves. Do not hand the name to another application while clients may hold the page.

Turning the page off does not end calls in progress; their media goes through the relay until the
tokens expire.

### When something has gone wrong

| Situation | Do this |
|---|---|
| `enable` or `disable` failed | Read its last lines. `restored`: nothing changed. `fallback_off`: calls are off and the controller is healthy; the intended file is `env.call-previous`. `ACT NOW`: run `call-origin.sh disable` |
| The controller is down and `journalctl -u mjolnir` names `MJOLNIR_CALL_*`, the call page, or relays | `call-origin.sh disable`. It works with the controller down and with a settings file nobody can read: it removes the call lines, clears the start limit, restarts and verifies |
| `systemctl status mjolnir` says `start-limit-hit` | The unit crashed five times in a minute and systemd gave up. A plain `systemctl restart` is refused until `systemctl reset-failed mjolnir`. `call-origin.sh disable` and every activation do that themselves |
| A deploy or `call-origin.sh check` says the settings file was edited by hand, or names a line | Do not restart the controller. Run `call-origin.sh disable`, then `enable` with the intended values. The running controller keeps serving with what it started with until then |
| A call variable is reported in a drop-in, `Environment=` or another environment file | Remove it there (for a drop-in: delete the line in the file under `/etc/systemd/system/mjolnir.service.d/`, then `systemctl daemon-reload`). Nothing but `/etc/mjolnir/env` may carry one |
| `gateway check` refuses the configuration on disk | **Do not restart or redeploy the gateway.** It is still serving the last good table. Fix the file it names (usually a generated route colliding with the call route, in `/etc/mjolnir/gateway.d/`), reload, check again |
| Calls are on and the running release would not start (`refused` at deploy) | Restore service first: `call-origin.sh disable`. Deploy a release with the page, then enable again |

### Rolling back by hand

Activation of an older release is the same guarded activation, and is refused before anything
changes while call settings are present and either release would not start with them. Run it with
the newest helper the host has seen, kept outside every release tree. The helper inside an old
release may predate these checks:

```sh
systemd-run --wait --pipe --collect --unit=mjolnir-manual-rollback \
  python3 /var/lib/mjolnir/releases/guard/release_control.py activate /opt/mjolnir-releases/<release>
```

Rolling back between two page-bearing releases built with these checks needs no change to the
settings. To go back to a release without them, turn the call origin off first.

### Not yet verified on a real host

Nothing below has been run on Linux. Each needs a disposable host or container, never production:

- `scripts/test-call-ingress-unit.sh` (needs docker): custody under the shipped unit and a real
  systemd, in a throwaway container, including a kill, a new process and fresh connections.
- `scripts/c3/r2-linux-custody.sh` and `scripts/c3/r3-gateway-bandit.sh`: distinct identities, and
  the real gateway to Bandit. The gateway source changed (`check-config`), so pinned gateway
  evidence has to be repeated against the new tree.
- The transient-unit check (`systemd-run -p EnvironmentFile=...` running `bin/mjolnir eval`) with the
  real release: that systemd delivers the file as the tool read it, for plain, CRLF, quoted,
  multiline, `export`, duplicate and drop-in cases, and that no secret reaches a log.
- `call-origin.sh enable` and `disable` against the real release, unit and Postgres, including a
  forced failure, the restore, the fallback, and a unit in `start-limit-hit`.
- `release_control.py gateway check`, `install-config` with a rejected and an accepted file, and
  `gateway deploy` with a binary that does not stay up.
- A real `deploy.sh` with the artifact, with and without `--rootfs`, and an injected activation
  failure with calls on.

## Socket directory

The unit provides `/run/mjolnir-call` through `RuntimeDirectory=`: root, 0750, recreated on every
start. Do not put the socket anywhere under `/run/mjolnir`. Postgres takes ownership of that
directory at each start, so custody refuses the socket there (`dir_unsafe`), and refuses any
directory below it (`untrusted_ancestor`). The tool and activation refuse a socket whose directory
the unit does not provide.

# Ingress contract (add-call-e2ee C3, review R1)

## What the controller compares

`Mjolnir.API.CallOriginPlug` serves the call page only when the request origin equals
`MJOLNIR_CALL_ORIGIN` exactly, as `{scheme, host, port}`:

| Configured origin | Resolved |
|---|---|
| `https://call.example.org` | `https`, `call.example.org`, **443** |
| `https://call.example.org:8443` | `https`, `call.example.org`, 8443 |
| `http://localhost` / `http://127.0.0.1:4123` | local testing only; default port 80 |

Anything else (`http` for a non-local host, a path, query, fragment, userinfo, uppercase scheme,
port outside 1..65535 or with a leading zero, a non-LDH host, a trailing dot, IPv6 literal) is no
origin at all: no call route on any host.

The request origin is built from connection facts:

- **Authority.** The single parser-delivered `Host` header, canonical, port in 1..65535 or
  omitted (omitted = the scheme default, never "any port"). Its hostname must equal the
  adapter's `conn.host`, so an absolute-form target cannot name another host; in this mode the
  target's port and spelling are not compared (the P1 ingress below also checks the port). A
  second `Host` header is refused.
- **Scheme.** The connection's own scheme only: direct TLS, or explicit local http testing.
  `X-Forwarded-Proto` is never a scheme fact. A request whose TCP peer is listed in
  `MJOLNIR_CALL_INGRESS_PEERS` has no usable scheme and is denied on the call host: trusted-proxy
  mode is **unsupported** until the proposal below is implemented and reviewed (review 7751cdb2
  R1b; test "proxy mode is unsupported").
- **Never read, from anyone:** `Forwarded`, `X-Forwarded-Host`, `X-Forwarded-Port`.

An invalid `MJOLNIR_CALL_INGRESS_PEERS` disables the call origin (fail closed). Every refusal is
the same 404 with one fixed deny policy (`CallOriginPlug.deny_headers/0`).

## What the gateway actually does (corrected)

The earlier version of this runbook said the gateway removes every client `X-Forwarded-Proto`. That
is true only of a connection's **first** request. Primary source, `native/mjolnir_gateway/src/main.rs`:

- `read_until_headers` (around line 564) reads until the first `\r\n\r\n` and returns that buffer,
  which may also hold body bytes and further pipelined requests.
- `set_or_replace_header` (around line 705) rewrites matching lines in that **first header block**
  only and copies the rest of the buffer unchanged.
- `handle_connection` (around line 1177) checks SNI against the first request's Host and stamps proto
  from the listener, once.
- `run_proxy_local` (around line 1111) writes that buffer, then `tokio::io::copy`s every later
  client byte raw to the backend.
- Bandit serves repeated and pipelined HTTP/1.1 requests on one connection (`handler.ex`, default
  `max_requests` 0), and the controller sets no cap.

So a second keep-alive or pipelined request on the same socket reaches the controller with
whatever `Host` and `X-Forwarded-Proto` the client wrote, from the loopback peer. On TLS, later
requests also skip the SNI/Host check. This is established from source, not from a live test.
**Header-based trust of the gateway hop is therefore withdrawn.**

## Design record: a connection-bound scheme, not a header

Accepted and implemented as P1; the sections after this one describe what was built. Kept for the
reasoning.

**P1 (chosen): a dedicated call ingress listener that only the gateway's TLS side dials.**

*Controller.*

- A second Bandit listener on a Unix socket, `MJOLNIR_CALL_TLS_INGRESS_SOCKET` (for example
  `/run/mjolnir-call/ingress.sock`, mode 0660, group of the gateway user `mjolnir`; the controller
  runs as root).
- Its plug is terminal and mounts nothing else. Every connection it accepts has the scheme `https`
  and the public port from `MJOLNIR_CALL_ORIGIN`, because of **which listener accepted it**, not
  because of any header.
- Per request it requires the single raw `Host` to equal the configured call host (port omitted or
  equal), then serves the page exactly as `CallOriginPlug` does, or returns the fixed deny.
- It never dispatches to `Mjolnir.API.Router`, Auth or any API.
- `X-Forwarded-*` and `Forwarded` are ignored.

*Gateway, transport only, no new HTTP parsing.*

- A local-route backend kind `unix:<path>`, dialed like `dial_local`.
- A route flag `require_tls = true`. A connection accepted on the plain listener for that host
  never dials the backend: the gateway writes a fixed refusal or a `308` to https itself.
- The TLS listener dials the socket and raw-copies exactly as today.

*Why it holds for keep-alive, pipelining and upgrades.*

- **Keep-alive and pipelining.** Every byte on that backend connection came from one TLS
  connection on the gateway's TLS listener, so `https` is true for every request on it.
- **Host.** `Host` is still client-written on later requests, but it is checked per request, and a
  non-call `Host` only ever gets the deny. Nothing on this listener reaches the API.
- **Upgrades.** Denied by the plug.

*Residual trust, stated.* Anyone who can open the socket can claim https. File permissions
restrict that to the gateway user, and what they obtain is the public call page. There is no new
shared secret and no forwarded-header trust.

*Required before activation.* (1) is `test/mjolnir/call_ingress_test.exs`; (2) is the gateway crate's
`unix_` and `gateway_ingress` tests; (3) is `scripts/c3/r3-gateway-bandit.sh`, whose run on the
current gateway is still owed.

1. **Controller, a real Bandit on a temporary Unix socket, driven by a raw socket client:**
   - Keep-alive sequence:
     - `GET /call` with `Host` the call host: 200.
     - `GET /api/vms` with `Host` the call host: deny.
     - `GET /call` with `Host` the API host: deny.
     - `GET /call` with `X-Forwarded-Proto: http`: still served, because headers are ignored.
   - The same requests pipelined in ONE write: correct responses, in order.
   - An upgrade request: header-bearing 404.
   - The main :4000 router: call host plus loopback plus `X-Forwarded-Proto: https`: deny (today's
     test).
2. **Gateway:**
   - A `require_tls` route on the plain listener performs zero backend dials.
   - A TLS connection with a second, pipelined request carrying a spoofed proto and a changed Host
     delivers both on the one backend connection, where (1) decides them.
   - A `unix:` dial failure returns 502.
3. **Live control, after (1) and (2):** the real gateway and controller on a test host, with
   sequential and pipelined requests. No production route.

*Size.* Controller: one plug plus one supervised listener. Gateway: one backend variant, its dial,
and one route flag.

**Alternatives considered:**

- **Per-request header sanitization in the gateway.** This needs full HTTP/1.1 framing
  (Content-Length, chunked bodies, trailers, upgrades, pipelined buffers) in a general proxy.
  Rejected as a broad ad hoc patch.
- **Force one request per connection** (`Connection: close`, or stop copying after the first
  response). This needs response framing, and buffered pipelined bytes can still be consumed; it
  cannot be claimed without a live pipelined control. Rejected.
- **PROXY protocol v2** (connection-level TLS flag, `PP2_TYPE_SSL`). Also connection-bound and not
  forgeable by later requests, but ThousandIsland/Bandit has no native support, so it needs a
  custom transport. Viable but heavier than a separate socket.
- **Direct TLS on the controller.** Valid and supported today (`conn.scheme` is the fact). It needs
  a certificate on the controller and its own listener.

## P1 controller half (implemented, not activated)

Contract: review `2026-12-06-c3-p1-ingress-architecture-advise.md` (accept). Gateway half:
`openspec/changes/add-call-e2ee/spikes/c3-ingress/GATEWAY-UNIX.md`. Neither is activated.

| Env | Meaning |
|---|---|
| `MJOLNIR_CALL_TLS_INGRESS_SOCKET` | Unset or empty: no listener. Set: absolute normalized path in a dedicated directory, e.g. `/run/mjolnir-call/ingress.sock` (≤ 100 bytes) |
| `MJOLNIR_CALL_TLS_INGRESS_OWNER` | Numeric uid that owns the directory and socket (the controller's, `0` in production) |
| `MJOLNIR_CALL_TLS_INGRESS_GROUP` | Numeric gid of the gateway user (`getent group mjolnir`) |
| `MJOLNIR_CALL_ORIGIN` | Must be canonical `https://`. Its host and port (default 443) are the external authority |
| `MJOLNIR_CALL_RELAYS` | One to four `https://host:port`, port required, comma-separated. Rendered into the page and its `connect-src` |

If the socket is set and any of the first four is invalid, startup fails. No TCP fallback. If the
socket or the origin is set, startup also fails without a page in the release, or with a missing or
invalid relay list.

- **Supervision.** `Mjolnir.CallIngress` runs `Prepare → Bandit → Seal` under `one_for_all`.
  Bandit runs HTTP/1.1 only (HTTP/2 and WebSocket off), with a 15 s read timeout and a 5 s
  shutdown. Its only plug is `Mjolnir.CallIngress.Plug`: no API, Auth, operator or AIE.
- **Custody.**
  - Every ancestor must be a real directory owned by root or the owner, and not group- or
    world-writable unless sticky.
  - The directory is locked to `0700` before the bind. After the bind the socket is set to
    `owner:group 0660`, then the directory to `owner:group 0750`. The gateway can traverse and
    connect, but cannot write.
  - A live listener, a foreign socket, a symlink, a file or a directory at the path fails the
    start. A stale socket of the owner's is reclaimed only if its inode is unchanged.
  - Shutdown unlinks only the inode the listener sealed.
  - Recovery after a refusal: inspect the path, and remove it yourself only if nothing listens.
- **Per request.** Two distinct checks, under the finite target-normalization amendment
  (`openspec/changes/add-call-e2ee/reviews/2026-12-06-call-target-normalization-advise.md`,
  accepted). It replaces P1's stricter "exact raw target" reading; it does not say the earlier
  controller met that reading.
  - **Host.** Exactly one `Host` field as the parser delivers it. Bandit lowercases header
    names and trims surrounding whitespace, so this is not a check of raw wire octets. The value
    must pass the canonical grammar (DNS name case-insensitive; no empty or zero-padded port),
    name the configured host, and carry a port (omitted = 443) equal to the configured port.
  - **Adapter agreement.** The adapter's hostname (case-insensitive) and numeric port must agree
    with that `Host`, using the parser default 80. That default is never the external port.
  - **Resource.** The exact adapter `request_path` (`/call`, `/call/` or a manifested asset)
    with an empty adapter query. The raw request-target is not matched byte for byte.
  - `Forwarded` and `X-Forwarded-*` are never read.
  - A request with a nonzero `Content-Length`, any `Transfer-Encoding`, `Expect`, an upgrade or
    `CONNECT` gets the fixed 404 with `connection: close`. The body is not drained and the
    pipelined tail is not dispatched.
  - An authority conflict gets the fixed deny without `close`; the next request on the
    connection is still answered.
- **Core matrix** (GET `/call`; absolute columns hold for `http://` and `https://` targets alike;
  the same result on a first, a later keep-alive and a pipelined request):

  | Public port | `Host` | Origin form | Absolute, no port | Absolute `:80` | Absolute `:443` | Absolute `:8443` |
  |---|---|---|---|---|---|---|
  | 443 | bare | 200 | 200 | 200 | 404 | 404 |
  | 443 | `:443` | 200 | 404 | 404 | 200 | 404 |
  | 443 | `:8443` | 404 | 404 | 404 | 404 | 404 |
  | 8443 | bare | 404 | 404 | 404 | 404 | 404 |
  | 8443 | `:443` | 404 | 404 | 404 | 404 | 404 |
  | 8443 | `:8443` | 200 | 404 | 404 | 404 | 200 |

  So `https://host/call` with `Host: host:443` is refused while `http://host:443/call` with it
  is served. Nothing here promises general absolute-form support or target-scheme enforcement.
- **Normalization limits** (accepted, finite; each alias reaches only the same closed asset map):
  - Target port spelling is lost: `host:` is absent and leading zeros are skipped
    (`https://host:00080/call` is port 80). The `Host` field keeps the canonical grammar, so
    `Host: host:` and `Host: host:0443` are denied. Negative or overflowing target ports are
    parser `400`s, never a wrap to 80.
  - The fragment is dropped and an empty query collapses: `/call#x?y=1`, `/call?` and
    `http://host/call#x` serve the shell; `/call?x=1#y` keeps a query and is denied. The same
    holds for asset paths. Clients must not put secrets in raw targets; no parser or log
    redaction is promised.
  - Target hostname and scheme case are ignored (`HTTPS://CALL.EXAMPLE.TEST/call`). A target
    hostname that disagrees with `Host` is denied even when `Host` is valid.
  - No path canonicalizer: `/%63all`, `/call/../call` and `//call` are denied.
  - HTTP/1.0 is accepted under the same single-`Host` rule.
- **Parser errors.** Bandit answers its own bounded `HTTP/1.0 400` and closes, without the plug's
  deny headers: missing `Host` on HTTP/1.1, duplicate `Host`, `Host` with whitespace or
  userinfo, `Host` port above 65535, userinfo or `ftp://` targets, negative or overflowing
  target ports. Responses already buffered ahead of it on the connection are delivered whole.

Evidence: `test/mjolnir/call_ingress_test.exs`. It runs a real Bandit on a temporary Unix socket
with a raw client: keep-alive, pipelined and split requests, HEAD, assets, bodies, upgrades and
custody. The `amendment …` tests run the core matrix, every limit above, alias parity for assets
and HEAD, raw `Host` failures and body/upgrade tails, each as a first, a later and a pipelined
request, and compare every accepted alias's headers with the origin-form response. Mutant
receipts: `clients/call-crypto/logs/c3-repair/ingress-controller/` and
`clients/call-crypto/logs/c3-repair/ingress-normalization/`. Linux distinct-identity custody and
the real gateway TLS → Bandit integration are still owed.

## Not covered

- HTTP/2 to the controller (`:authority` instead of `Host`): refused, because there is no single
  `Host` header. The gateway speaks HTTP/1.1 to local backends.
- Any gateway route, DNS or certificate for a call host: none exists. Nothing here authorizes one.
