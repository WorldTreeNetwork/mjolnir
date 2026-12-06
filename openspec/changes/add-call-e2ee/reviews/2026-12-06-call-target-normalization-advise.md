# Finite call-target normalization amendment review

> **ADVISE:** accept
> **READER:** Codex / gpt-6-astra, fresh user-appointed review sub-agent
> **SPAWN:** user-appointed reader session; no further delegation
> **CONTRACT:** amendment-2026-12-06-call-target-normalization.md at 3dd152c3, versus controller finding 743e66e8 and P1 d29b586e, with the precise conditions below
> **TRACKING:** mjolnir-rurh.9.11.2 and mjolnir-rurh.9.11 remain open

Accept the finite architectural amendment, including the normalization limits
below. This replaces the stricter raw-target interpretation of P1; it does not
establish that the existing controller satisfied that interpretation. No parser
fork or generic gateway parser is required by the evidence. Implementation tests,
contract/record reconciliation and Linux real-gateway integration remain due.
No production route, DNS, certificate, deployment or issue closure is granted.

## Security boundary and conditions

The authority is the protected TLS-only Unix connection plus one independently
validated Host field per request, resolved against the configured public HTTPS
origin. The target URI is neither a transport selector nor permission to reach
another origin. The adapter hostname (case-insensitive DNS comparison) and numeric
port must still agree with that Host using the parser-side default 80. The public
Host default remains 443. These are two distinct checks; neither may replace the
other. Forwarded headers remain irrelevant.

This is defensible because the listener terminates **every** request at the same
closed, immutable shell/manifest asset map, with no API/Auth/router mount, proxy
operation, filesystem lookup from the target, redirect, cookie or fallback. The
public nature of the shell alone would not justify relaxing authority checks on
a shared API listener. Here accepted aliases cannot choose another backend,
credential scope or resource set. Main-controller forwarded-peer serving remains
fail-closed. Socket custody and TLS provenance remain prerequisites, including
trusted local owner/root and gateway-group writers; this is not cryptographic
peer authentication or protection against hostile privileged socket replacement.

Retain P1 body/upgrade/CONNECT rejection and close without drain or trailing
request dispatch, native bounded parser-error exceptions, safe success/deny
headers and terminal decisions for first, later keep-alive and pipelined requests.
Nothing in this acceptance relaxes those rules or gateway no-fallback behavior.

## Exact core matrix

Fresh raw Unix Bandit requests confirmed this matrix for GET `/call`, canonical
matching target hostname and a loaded fixture. Absolute columns apply equally to
HTTP and HTTPS target schemes; the external connection premise remains HTTPS.

| Public port | Host field suffix | Origin form | Absolute omitted port | Absolute :80 | Absolute :443 | Absolute :8443 |
| --- | --- | --- | --- | --- | --- | --- |
| 443 | bare | 200 | 200 | 200 | 404 | 404 |
| 443 | :443 | 200 | 404 | 404 | 200 | 404 |
| 443 | :8443 | 404 | 404 | 404 | 404 | 404 |
| 8443 | bare | 404 | 404 | 404 | 404 | 404 |
| 8443 | :443 | 404 | 404 | 404 | 404 | 404 |
| 8443 | :8443 | 200 | 404 | 404 | 404 | 200 |

Thus even `https://host/call` with explicit Host `host:443` is refused, while
`http://host:443/call` with that Host is accepted. Do not promise general
absolute-form support or target-scheme enforcement. For other public ports the
same two-check rule applies, including explicitly configured HTTPS port 80.
Conflicting normalized hostname is denied even when Host itself is valid.

## Additional normalization limits to incorporate

The amendment's examples are not an exhaustive raw-syntax allowlist. Reconcile
P1's “exact raw” wording and controller comments to these actual boundaries:

1. **Target port spelling is lost.** Bandit accepts empty target port (`host:`)
   as absent and leading-zero numeric ports as their numeric value. The probe
   returned 200 for `http://host:/call` and `https://host:00080/call` with bare
   Host/public 443, and `https://host:00443/call` with Host `host:443`/public 443.
   Leading zeros are skipped before significant-digit bounds. This permission
   does not extend to the Host field: CallPage's canonical decimal grammar still
   rejects empty/zero-padded explicit Host ports. Negative/overflow target ports
   were parser 400, not aliases that wrap to 80.
2. **Fragments are stripped; empty queries collapse.** `/call#ignored?x=1`,
   `/call?` and `http://host/call#ignored` can serve the shell. Bandit splits at
   `#` before `?`; `/call?x=1#ignored` retains a nonempty query and is denied.
   The resource contract is exact **adapter request_path** plus empty adapter
   query, not exact raw request-target bytes or rejection of every raw `?`/`#`.
   The same normalization applies to manifested asset paths. No fragment-derived
   content is reflected or used as authority. Browser fragment scrubbing and the
   prohibition on redirects are unchanged; clients must not send secrets in raw
   wire targets, and this review promises no parser/log redaction.
3. **Case and header parsing.** Uppercase target hostname and `HTTPS://` served
   the same shell in the bare-Host case. Host comparison already lowercases DNS
   names. “Raw Host” means the single parser-delivered Host field, independent of
   target authority and forwarded headers, not untouched wire octets: Bandit
   lowercases header names and trims field OWS. Do not claim wire-canonical
   casing/whitespace validation or raw target-scheme validation.
4. **No general path canonicalizer is authorized.** `/%63all`, `/call/../call`,
   `//call` and `/api/vms` were 404. Keep matching request_path rather than a
   decoded/normalized path_info or filesystem path. Userinfo and `ftp://` were
   parser 400 in this probe, not new supported schemes. HTTP/1.0 remains the
   pre-existing Bandit-supported version subject to the terminal single-Host
   rule; no claim of HTTP/1.1-only validation is added.

These are explicit finite limits of the chosen supported boundary, not requests
to broaden resource access. If raw spelling rejection later becomes necessary for
signatures, authenticated routing or proxy operation, this acceptance does not
cover that use: preserve the required information at a supported parser boundary
and review that change separately.

## Evidence and remaining work

Read root/OpenSpec AGENTS, bd prime, amendment, P1 and controller finding, terminal
Plug and shared serving/authority implementation. Local Bandit source:
`http1/socket.ex:194–250` reparses absolute authority and rejects ambiguous paths;
`pipeline.ex:76–160` selects transport scheme, defaults missing ports to 80 on
this transport, validates authority, then strips fragments/splits query;
`headers.ex:130–145,239–255` accepts empty ports and strips leading zeros.
`call_ingress/plug.ex:45–73` retains both authority checks and close guards;
`api/call_origin_plug.ex:68–107` confines serving to the loaded page and exact
adapter-path allowlist. No original target survives as a supported Plug field.

Fresh probe: 168 single-request connections, two temporary Unix listeners,
Bandit 1.14.1, Elixir 1.20.4 / OTP 29, existing dependency BEAMs and current small
production modules compiled in memory. No Mjolnir application startup or build.
Full script/output: [normalization evidence](2026-12-06-call-target-normalization-evidence.txt).
The probe collects through connection close; it is a matrix observation, not a
replacement for the full regression suite or TLS integration. Fixture headers
are test headers, not proof of the final production artifact policy.

Before controller completion, update tests/runbook/P1 notes to the matrix and
limits above; include aliases and conflicts on first, later and pipelined
requests, complete success-header parity, assets/HEAD, raw Host failures and
body/upgrade tails without discarded buffered bytes. Retain the original review's
Linux distinct-identity custody checks and real production-handler gateway TLS
→ Bandit integration (SNI/plaintext refusal, bounded dial failure/no fallback,
per-request authority decisions). This review does not reaccept concurrent
gateway configuration repairs or artifact work. No implementation changes made.
