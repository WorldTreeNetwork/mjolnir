# C3 P1 connection-bound call ingress: finite architecture review

> **ADVISE:** accept
> **READER:** Codex / gpt-6-astra, fresh user-appointed review sub-agent
> **SPAWN:** user-appointed reader session; no further delegation
> **CONTRACT:** eaaecae4 HEAD versus review 7751cdb2; docs/runbooks/call-page-ingress.md P1, with the parent-selected constraints and the finite acceptance contract below
> **TRACKING:** mjolnir-rurh.9 and mjolnir-rurh.5 remain open

Accept P1 for implementation under this contract, not the runbook's optional-308
wording and not gateway-backed activation. The parent explicitly selected fixed
plaintext refusal, a dedicated Unix Bandit listener, and no API/Auth mount.
The small amendments below make those choices concrete before code. No additional
architecture round is required for their incorporation; implementation and real
socket evidence remain due. This does not accept current ingress as production-ready.

## Evidence and independent assessment

Read root/OpenSpec AGENTS, bd prime, the accepted C3 round-2 review (38840270),
amendment §§2/4/5, the prior R1 review (7751cdb2), current runbook, CallOriginPlug,
CallPage, API router/supervision, gateway connection/configuration source and local
locked Bandit/ThousandIsland source. call-e2ee is an added capability in the change;
no folded call-e2ee living spec exists. Historical proposal banners are not a new
activation grant. This reader performs no implementation or activation.

The invariant is that every served request has the configured external HTTPS
origin and can reach only the immutable call shell/asset surface. It cannot depend
on a client header being sanitized once. A dedicated backend connection reached
only from TLS supplies the scheme; a terminal per-request plug supplies authority
and resource isolation. This deliberately trusts local socket writers, and does
not authenticate the gateway process cryptographically. It is a finite transport
change, not a new HTTP proxy/parser or a global proxy-policy repair.

The original finding is confirmed: gateway main.rs:564 read_until_headers can
retain pipelined bytes; :705 set_or_replace_header rewrites only the first header
block; :1111 run_proxy_local writes it then copies bytes in both directions;
:1164 handle_connection checks first Host/SNI only. A later Host/proto is raw.
Current CallOriginPlug request_scheme denies configured ingress peers; its
configured_call_host? fence denies origin mismatches before API router.ex:130
continues into body parsing/vanity/AIE/Auth. Preserve both properties.

Local primary API evidence establishes feasibility: mix.lock pins Bandit 1.14.1
and ThousandIsland 1.6.0. deps/bandit/lib/bandit.ex:31–38 explicitly documents
ip: {:local, path} with port: 0; :332–365 maps scheme :http to the TCP transport;
deps/thousand_island/lib/thousand_island/transports/tcp.ex:16–17 and :50–60
pass this to :gen_tcp.listen. Existing application.ex:157–198 already uses the
same listener API for operator/AIE sockets. P1 therefore needs no invented
transport or unsupported fallback. Use scheme: :http on the Unix transport;
external HTTPS is trusted plug configuration, not Bandit's transport scheme.
Do not copy the existing unconditional File.rm or post-start chmod lifecycle.

## Finite implementation acceptance contract

### 1. Opt-in listener and per-request boundary

Unset MJOLNIR_CALL_TLS_INGRESS_SOCKET starts no extra listener and changes no
existing route. Enabling it requires a valid canonical HTTPS call origin, absolute
socket path, protected directory and explicit ownership policy; invalid enabled
configuration fails startup rather than silently opening a TCP listener. Supervise
it in the existing controller with an independent child identity and bounded read
and shutdown behavior. No second controller and no API Router, Auth, operator or
AIE pipeline is mounted on it. Disable HTTP/2 on this listener for this finite
HTTP/1.1 contract; do not change other listeners.

Every parsed request terminates here: GET/HEAD only, empty query, no upgrade,
exact raw /call or /call/, or current manifest-listed /call/assets/<build>/<name>.
No redirect, SPA fallback, cookie or API dispatch. Other methods, paths, hosts and
invalid origin/configuration return the fixed CallOriginPlug deny policy and
body-independent 404. Successful responses retain C3's shared header/MIME policy;
HEAD has no response body. Missing/invalid artifact means denial, never API fallback.
Forwarded and every X-Forwarded-* header have no authority, on every request.
Keep the main controller's forwarded-peer mode fail-closed; this listener is not
permission to restore X-Forwarded-Proto trust there.

### 2. Exact external authority, including ports

Require one canonical raw Host on every request; its name must match both the
configured host and the adapter's parsed host. Resolve an omitted Host port to
HTTPS default 443, NOT the configured port and NOT Bandit's Unix port 0 or plain
HTTP-derived conn.port 80. Thus origin https://call.example:8443 accepts only
Host: call.example:8443, whereas the default-443 origin accepts bare host or :443.
Wrong, zero, overflow, noncanonical and duplicate authorities never serve bytes.
The proposal's “port omitted or equal” must be narrowed accordingly.

Absolute-form request targets must not bypass authority checks through a conflicting
host OR port. Bandit pipeline.ex:92–104 gives target authority precedence over Host;
comparing conn.host alone does not establish port agreement. Preserve/check the
adapter authority semantics without replacing the external origin by local port
facts. Add explicit conflicting target-port tests; conservative refusal of
absolute-form is acceptable if implemented with an actually available source API.
Do not claim that conn.request_path alone retains the original request-target form.

### 3. TLS-only route and failure behavior

Introduce the finite Unix backend variant and require explicit require_tls=true
for EVERY Unix backend declaration. Missing/false flag, empty/relative/invalid
path or conflicting declaration is a configuration error at startup and reload;
a bad reload retains the last good table. Validate these constraints before the
existing orphan/invalid/duplicate-route skip logic can discard the declaration.
Do not silently skip an unsafe Unix route into wildcard/sites/Iroh fallback.
Reject an alias/fallback conflict for the dedicated Unix route; its dial failure
must not invoke the existing retained-Iroh failover in main.rs:1250 onward.
Ordinary TCP routes retain their existing defaults and behavior.

Use explicit accepted-listener provenance (plain versus TLS), independent of
client headers and independent of whether optional SNI is present. main.rs:2030–2049
currently conveys optional SNI as its only discriminator: do not make that an
implicit positive TLS assertion. For this route, missing or mismatched first SNI
is refused before dial; matching SNI/first Host is necessary but insufficient,
since the terminal plug checks every later request's Host and port.

A plaintext request selecting this route receives fixed 404, safe deny headers,
Connection: close and no Location; zero Unix, TCP, Iroh or fallback backend dials.
This includes a first request containing buffered pipelined TLS-looking headers.
A 308 is forbidden: fragment-bearing navigation must not be redirected before
bootstrap can scrub it. Existing ACME challenge handling may remain unchanged,
provided it cannot dial the backend or redirect call navigation.

TLS uses one bounded UnixStream connect then the existing raw-copy mechanism;
no new HTTP framing parser. Unix connect timeout, missing socket, permission
failure and refused connection return bounded fixed 502 and close, with no path
or internal detail in the response and no fallback/retry loop. Existing request
header timeout remains bounded. Configure numeric bounds in code/tests (use the
existing configured connect_timeout for dialing); no infinity for this listener.

### 4. Bodies, pipelining and parser limits

Pipelining is not globally prohibited: each framed, bodyless request must get its
own decision. Deny body-bearing requests, including GET/HEAD with nonzero
Content-Length, any Transfer-Encoding, or Expect; deny upgrade/CONNECT attempts.
Use fixed 404 plus Connection: close for these cases, without reading/draining an
attacker body or dispatching trailing bytes. Zero Content-Length may be accepted.
Bandit HTTP1 socket.ex:868–878 skips draining when keepalive is false; otherwise
ensure_completed reads the body. Merely calling halt is not proof of no drain.

Ambiguous framing and malformed/missing/duplicate Host can be rejected by Bandit
before the plug. Its bounded parser error/close is acceptable; do not promise
plug-owned 404 headers for parser-level errors. Assert no successful page/API
response and no reinterpretation of payload bytes as an authorized request.
Valid application denials still require the fixed safe 404 policy. No claim of
universal parser-generated header parity or new gateway parser is needed.

### 5. Socket custody and trust

Use a dedicated controller-owned directory with no untrusted write access, e.g.
root:gateway-group 0750, and socket 0660 with the explicitly configured gateway
group. All ancestors must be trusted, non-symlink directories; reject a symlink,
regular file, unsafe owner/mode or conflicting endpoint at the socket path.
Avoid a bind-to-chmod exposure window: keep the directory inaccessible to clients
until ownership/modes are correct, then permit intended gateway access. Permission
setup failure must stop this ingress, not leave a permissive listener running.

An owning lifecycle wrapper must distinguish its own socket from a pre-existing
one, avoid unlinking a live listener, and clean up only the inode/path it owns.
On restart, either safely establish ownership of a stale socket under the protected
directory or fail closed with an operator recovery instruction. Never blindly
File.rm a configured path. Test replacement/symlink cleanup and child restart.
The gateway user needs traversal/connect permission, not directory write access.

Anyone in the allowed local identity/group (and root) can connect and assert
external HTTPS. Such processes are trusted for ingress; a writable directory lets
them substitute the backend and is therefore outside the guarantee. Unix mode
bits are not a secret or a TLS attestation. With the terminal plug, permitted local
writers obtain only public call content, never API scope. No new shared secret,
PROXY protocol, peer-header authentication or global localhost policy change.

## Required evidence before ingress acceptance

These are obligations, NOT tests run by this review.

1. Start real Bandit on a temporary protected Unix socket with the production
   terminal plug and a raw Unix client. In one keep-alive connection send valid
   shell, call-host /api/vms, wrong-host shell, and valid shell with spoofed proto:
   expect 200/404/404/200 in order. Repeat in ONE pipelined write and with split
   headers across writes. Include HEAD and a real manifested asset; assert body
   framing, exact headers, no cookies/Location, and no API/Auth invocation.
2. Raw authority matrix: default and nondefault public ports, omitted/explicit
   ports, conflicting absolute-target host/port, duplicate/malformed Host, hostile
   forwarded headers. Run later-request host/proto cases as well as first-request
   cases. Body/Expect/chunked/upgrade plus appended API requests must close safely;
   no body drain wait, upgrade or trailing API dispatch. Parser-level malformed
   cases use the explicit parser-error exception above.
3. Gateway production handler tests: plain route zero dial counter even with
   spoofed proto/pipelining; real local TLS fixture with first SNI/Host match and
   later changed Host/spoofed proto reaches exactly ONE Unix backend connection.
   Integrate that stream with the real Bandit test endpoint so the later request
   decision is observed, not inferred from a byte echo. First mismatched/missing
   SNI must perform zero dials. Fixtures are isolated, not production hosts/certs.
4. Config tests: omitted/false require_tls, malformed Unix path, duplicate/orphan
   Unix declarations, alias/fallback conflicts, invalid reload, disabled defaults
   and unchanged TCP routes. Unix dial failures/timeout terminate within the
   configured bound with fixed 502 and zero fallback dials. Socket lifecycle tests
   cover permissions, unsafe parents/symlinks, existing/live endpoint, restart and
   owned-versus-replaced cleanup; test target Linux permissions as well as local API.
5. Preserve the main-controller fail-closed regression for loopback/guest requests
   with spoofed XFP, including call-host /api and wrong scheme/port. Run the relevant
   controller/gateway suites when implemented. No live production route, DNS,
   certificate issuance, deployment or browser work is authorized by this report.

## Retained boundaries

The server artifact producer, ingest/provenance validation and compile-bound bytes
work remain independent and unchanged. Reuse their served byte map; do not add a
runtime filesystem lookup or rebuild the page for ingress. R2–R5/rest of R6 and
all client/product/browser/native/network/C4/I1/C5 gates retain their prior status.
No code, build, test execution, host operation, subagent, issue closure or whole-C3
acceptance occurred in this review. Only this fresh report and append-only bead
notes are written. The runbook's activation warning remains valid until the
implementation and required evidence land.
