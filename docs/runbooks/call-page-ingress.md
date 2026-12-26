# Call page origin: rollout and ingress contract

**Status: off everywhere.** No gateway route, DNS name, certificate or host setting exists for a call
origin, and nothing here authorizes one. An owner approves each rollout. Still open before a first
release: the runtime evidence and owner decisions in
`openspec/changes/add-call-e2ee/reviews/2026-12-26-c3-release-readiness-audit.md` section 5, and the
Linux checks at the end of the rollout section.

The page is reached only through the gateway's TLS listener and a Unix socket (the P1 ingress,
below). Header-based trust of the gateway hop is withdrawn and unsupported.

## Rollout

### Owner inputs

| Input | Value |
|---|---|
| Public hostname | **OWNER INPUT**, written `<call-host>` below. A name outside `*.vm.worldtree.network` does not share a site with guest-hosted pages |
| DNS record for it, to the gateway | **OWNER INPUT** |
| Certificate | **OWNER INPUT**: ACME through the route's apex, or a `[[cert]]` entry you supply |
| Relay list | **OWNER INPUT**. Likely `https://media-relay.worldtree.network:443`. The page has not been tested against the installed relay binary |
| Where the artifact bytes are kept, and where its digest is kept apart from them | **OWNER INPUT** |

### 1. Artifact and digest

`clients/call-crypto/scripts/produce-artifact.sh <out-dir>` builds the artifact directory
(`call-page-<build>.tar`, `provenance.json`, `SHA256SUMS`) and prints the sha256 of
`provenance.json`. It runs on an Apple silicon Mac only, with a `TMPDIR` that contains no symlink.
The bytes are reproducible; they are never committed.

Accepted artifact: build `6f148e2777fde335c73b`, produced with `MJOLNIR_REV=16983248`.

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

It verifies them locally, copies the three files to `<release>/.call-artifact` on the host, and
`build-release.sh` verifies them there again before it compiles the page in.

### 2. Gateway

The gateway must contain `6c2c5b80` (Unix routes, and refusal of malformed ones). A controller deploy
does not update it, and the installed binary does not print its revision, so deploy it from current
`main` unless you know what is installed. This restarts the gateway for every site:

```sh
./scripts/deploy.sh <host> --gateway
```

### 3. Release with the page, feature still off

```sh
./scripts/deploy.sh <host> --app-only
ssh <host> 'ls /opt/mjolnir/_build/prod/rel/mjolnir/lib/mjolnir-*/priv/call/manifest.json'
```

This also installs the unit that provides `/run/mjolnir-call`. One such release is enough: the next
deploy rolls back to it automatically. Deploy a second one only if you want an older page-bearing
release to roll back to by hand while the call origin is on.

### 4. Environment

Back up `/etc/mjolnir/env`, then add these lines. Set them only in this file, not in a unit drop-in:
the deploy and rollback checks read nothing else. Bash also sources the file, so separate relays with
a comma, not a space.

```sh
MJOLNIR_CALL_ORIGIN=https://<call-host>
MJOLNIR_CALL_RELAYS=https://media-relay.worldtree.network:443
MJOLNIR_CALL_TLS_INGRESS_SOCKET=/run/mjolnir-call/ingress.sock
MJOLNIR_CALL_TLS_INGRESS_OWNER=0
MJOLNIR_CALL_TLS_INGRESS_GROUP=<gid from: getent group mjolnir>
```

Leave `MJOLNIR_CALL_INGRESS_PEERS` unset. A missing page, a missing or invalid relay list, or an
invalid ingress setting stops the controller from starting, and a plain restart has **no automatic
rollback**. So ask the installed release first. This starts no controller:

```sh
bash -c 'set -a; . /etc/mjolnir/env; set +a; unset RELEASE_ROOT
exec /opt/mjolnir/_build/prod/rel/mjolnir/bin/mjolnir eval "
Application.load(:mjolnir)
:ok = Mjolnir.CallPage.require_page!()
:ok = Mjolnir.CallPage.require_relays!()
{:ok, ingress} = Mjolnir.CallIngress.Config.load()
{:ok, page} = Mjolnir.CallPage.page()
IO.inspect({page.build_id, Mjolnir.CallPage.relays(), ingress})"'
```

It must print the expected build id, relays, host, path, owner `0` and group. Then:

```sh
systemctl restart mjolnir
stat -c '%n %U:%G %a' /run/mjolnir-call /run/mjolnir-call/ingress.sock
# /run/mjolnir-call root:mjolnir 750 ; ingress.sock root:mjolnir 660
runuser -u mjolnir -- curl -si --unix-socket /run/mjolnir-call/ingress.sock http://<call-host>/call | head -20
```

If the controller does not come up, comment the `MJOLNIR_CALL_*` lines out again, restart, and read
`journalctl -u mjolnir`.

### 5. DNS, certificate, then the route

The route comes last: until then nothing public reaches the page. Its apex must already be a
`[[domain]]`.

```toml
[[route]]
apex = "<apex>"
subdomain = "<label>"       # "" is the bare apex
backend = "unix:/run/mjolnir-call/ingress.sock"
require_tls = true
```

Under an apex with `fallthrough = "none"` and ACME on, the route also adds the name to the
certificate request. A `[[cert]]` for the host keeps it out.

**A bad Unix route rejects the whole gateway config, not just itself.** Causes include a missing
`require_tls = true`, an unknown apex, and any other route or alias on the same name. On reload the
gateway logs `SIGHUP: config reload failed, keeping previous` and keeps serving the old table, so all
looks well. But every later reload, including the automatic ones for deployed apps, is ignored too,
and the next restart exits and **stops every site**. So never leave a rejected file in place, and
check a copy first. With its listeners removed the gateway parses the config and exits:

```sh
T=$(mktemp -d); cp -r /etc/mjolnir/gateway.d "$T/"
# <new-config> is the edited copy of gateway.toml, not yet installed
grep -vE '^[[:space:]]*(listen|listen_tls)[[:space:]]*=' <new-config> > "$T/gateway.toml"
env -u GATEWAY_CONFIG_D GATEWAY_CONFIG="$T/gateway.toml" /usr/local/bin/mjolnir-gateway
# good: "no listeners configured"    bad: "config load failed: ..."
```

If the config has a `[quic]` table, delete it from the copy too, or the check goes on to start.
Install the file, then:

```sh
systemctl reload mjolnir-gateway
journalctl -u mjolnir-gateway --since -1min | grep -i 'reload failed'    # must print nothing
```

### 6. Checks after enabling

From another machine, with the artifact at hand:

```sh
H=<call-host>; BUILD=6f148e2777fde335c73b
curl -s -D - -o /dev/null "https://$H/call"       # 200, no-store, and connect-src lists exactly the relays
tar -xOf "$MJOLNIR_CALL_ARTIFACT/call-page-$BUILD.tar" manifest.json |
  python3 -c 'import json,sys; [print(a["sha256"], a["name"]) for a in json.load(sys.stdin)["assets"]]' |
  while read -r want name; do
    got=$(curl -sf "https://$H/call/assets/$BUILD/$name" | shasum -a 256 | cut -d' ' -f1)
    [ "$got" = "$want" ] && echo "ok $name" || echo "BAD $name"
  done
curl -s -o /dev/null -w '%{http_code} %{redirect_url}\n' "http://$H/call"      # 404, no redirect
for p in / /api/health /api/vms; do curl -s -o /dev/null -w "%{http_code} $p\n" "https://$H$p"; done   # 404
curl -s -o /dev/null -w '%{http_code}\n' https://api.vm.worldtree.network/api/health   # as before
```

- Every other site still serves: `just smoke-domains`.
- Hold a two-person call in each supported browser on separate networks, with real camera and
  microphone. `mj relay token <room> <label> --json` once per person. A token lasts at most an hour
  by default, and the call ends with it.
- Only now add `https://<call-host>/call` to `/etc/mjolnir/release-checks.json`. Earlier, enabling
  would count as a regression.

### Later deploys

Every controller deploy to a host with the call origin on must carry the page. Keep both variables
set, for example in the `.env` that `just` loads. `deploy.sh` refuses, before it stages or builds
anything, when the artifact is absent or does not verify, or when the running release has no page.
Activation checks the candidate and the running release again before it touches the controller. A host
with the call origin off is not affected.

### Turning it off, and rolling back

1. Remove the call URL from `/etc/mjolnir/release-checks.json`.
2. Remove the gateway route (check the copy as above) and reload. The page is now unreachable.
3. Comment out every `MJOLNIR_CALL_*` line in `/etc/mjolnir/env` and `systemctl restart mjolnir`.
   systemd removes the socket and empties `/run/mjolnir-call`.
4. Only then, if needed, activate an older release (`application-releases.md`).

An activation is refused, with nothing changed, while the call origin is on and either the release to
activate or the running one has no page: a release without a page does not start with these variables
set, so it would take the control plane down. Rolling back between two page-bearing releases needs no
change. Turning the page off does not end calls in progress; their media goes through the relay until
the tokens expire.

### Not yet verified on a real host

- `scripts/test-call-ingress-unit.sh` (needs docker): custody under the shipped unit and a real
  systemd, in a throwaway container.
- `scripts/c3/r2-linux-custody.sh` and `scripts/c3/r3-gateway-bandit.sh`: distinct identities, and
  the real gateway to Bandit.
- The real release under the real unit with Postgres running: the step 4 `stat` and `curl`, then the
  same again after `systemctl restart mjolnir`.
- A real `deploy.sh` with the artifact, and the config check in step 5, which is read from the
  gateway source and has not been run.

## Socket directory

The unit provides `/run/mjolnir-call` through `RuntimeDirectory=`: root, 0750, recreated on every
start. Do not put the socket anywhere under `/run/mjolnir`. Postgres takes ownership of that
directory at each start, so custody refuses the socket there (`dir_unsafe`), and refuses any
directory below it (`untrusted_ancestor`).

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
