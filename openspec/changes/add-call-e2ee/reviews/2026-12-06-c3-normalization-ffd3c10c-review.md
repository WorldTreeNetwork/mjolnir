# Fresh finite normalized-target verification

Verdict: **SEND-BACK for wire-evidence gaps**, not for the accepted port-80 alias.
Reviewed `ffd3c10c` against accepted amendment advise `d7482373` (proposal
`3dd152c3`) and prior controller review `743e66e8`. User-appointed fresh review
sub-agent, 2026-12-06. Track on `mjolnir-rurh.9.11.2` and `mjolnir-rurh.9.11`;
no closure. The finite authority matrix and normalization documentation reconcile
the old raw-target finding, but the accepted amendment's full evidence conditions
are not yet met. Whole `.9.11` also still requires Linux distinct-identity custody
and real gateway TLS → Bandit integration.

## Findings

**R1 — Preserve and assert all received tail bytes (P2, evidence blocker).**
`test/mjolnir/call_ingress_test.exs:91` still implements
`read(_s, [], _buf, acc)` by discarding `_buf`. New later/pipelined body and upgrade
tests at lines 663–682 consume the expected one/two responses, then call
`closed?/1` on the socket. An extra response already received in the same packet
has disappeared before that closure check. This is the specific prior review
743e66e8 gap; adding the new cases did not repair it. N6 dies on the missing
`connection: close` header, before its new tail checks, so its kill is not a
counterexample proving the reader detects a coalesced extra response.

Fresh deterministic reproduction using the actual helpers extracted in memory:
feed a complete 404 with `connection: close` followed by a complete 200 with body
`EXTRA` to `read/4`, expecting one GET. It returns only the 404 and loses the 200.
No production module or test source was changed. Retain residual bytes between
reads and assert zero trailing bytes through actual close for refusal cases (or
add independent dispatch counting), with a control that an extra coalesced
response makes the test fail. Keep the existing complete preceding-shell check.
This is a demonstrated test blind spot, not an observed production tail dispatch.

**R2 — Prove parser close rather than timeout (P2, evidence blocker).**
`read/4` at line 102 maps *every* receive error, including `:timeout`, to
`:closed`. The new parser-400 branch at lines 468–472 accepts `[:closed]` as its
pipelined tail. First/later 400 cases only assert status and never check closure.
A parser that answers 400 and remains open/idle can therefore pass this contract
check. Fresh helper reproduction on a live idle local socket returns `[:closed]`
after two seconds, then receives `"still open"` on that same socket. Require an
actual `{:error, :closed}` and distinguish timeout; collect the complete preceding
response and assert no trailing response/bytes. Add closure checks for first and
later parser errors too. No claim that current Bandit actually leaves them open.

The prior requested CL+TE and repeated-CL raw parser controls also remain absent
from this file. Keep these on `.9.11` with the framing evidence; current source
inspection of Bandit's rejection logic is not an executed regression control.

## Verified scope

- Production changes in ffd3c10c are moduledoc-only. No Plug expression changed;
  no existing test assertion was weakened or removed. The two authority checks
  remain independent: one parser-delivered Host checked against public HTTPS
  port (bare means 443), then adapter hostname/numeric-port agreement using 80
  for a bare Host. Neither target scheme nor Forwarded headers grants authority.
- The actual raw Unix Bandit suite exercises all six accepted core rows: public
  443/8443, Host bare/:443/:8443, origin form and absolute omitted/:80/:443/:8443,
  both HTTP/HTTPS target schemes. Each case runs first, later after a good shell,
  and pipelined between good shells. Observable conflicts get fixed 404 without
  close and the pipelined following shell is answered. Accepted 80 aliases are
  explicit contract limits, not repaired raw-target rejection.
- Shell and manifested boot asset GET/HEAD aliases compare the entire parsed
  header list against origin form, excluding only date, and compare bodies
  (HEAD empty). This includes actual wire content-length/type/cache/Vary headers;
  cookies, redirects and challenges are separately forbidden. These are complete
  **fixture-response parity** assertions, not proof that the fixture contains
  the final production artifact header policy: it has CSP/referrer/nosniff and
  cache policy, not the entire production policy. R5 artifact work and R6
  built-artifact/header parity are not accepted by this review.
- Target empty/zero-padded ports, stripped fragments, empty queries, target/name
  case, parser-trimmed Host OWS and HTTP/1.0 are accurately described and tested.
  Nonempty queries, encoded/dot-segment/extra paths and target-host conflicts
  deny. Missing/duplicate Host, internal Host whitespace/userinfo, Host overflow,
  target userinfo/unsupported scheme/negative or overflow port are explicitly
  parser 400; Host `:0`, empty/zero-padded ports, empty value, trailing dot and
  IPv6 reach the Plug deny where recorded. OWS is distinguished from internal
  whitespace. The earlier loose zero-port comment remains superseded by these
  exact new assertions.
- The terminal listener still mounts only its Plug, serves the closed shell/asset
  map and denies API paths; body/upgrade/CONNECT close guards remain. Pinned
  Bandit skips body drain when keepalive is false. No API/Auth dispatch or
  Forwarded-trust bypass was found in the reviewed boundary.
- Direct-mode documentation now correctly states **hostname-only** adapter
  agreement. `request_origin/1` still uses parsed Host port and connection scheme;
  `configured_call_host?/1` independently fences either authority naming the call
  host. The terminal amendment does not grant a waiver for shared API routing,
  authenticated signatures or generic proxying. No concrete shared-API boundary
  regression was found; no new shared-API security acceptance is implied.

## Execution and receipt assessment

Fresh local run: **60 passed** (40 ingress + 20 CallOriginPlug), seed 9112, real
Unix Bandit 1.14.1, macOS, Elixir 1.20.4 / OTP 29. Used existing dependency BEAMs,
compiled only the small reviewed modules in memory, and loaded the unchanged
focused tests. The script explicitly sets the existing `config/test.exs`
`call_page_runtime_dir_allowed` flag before compilation. An initial isolated
runner omitted this flag and got 16 fixture mismatches against embedded bytes;
correcting runner configuration produced 60/60, without changing source or
assertions. This is local controller evidence, not Linux or real TLS acceptance.

Read raw green and N1–N6 diffs/failure receipts. All six are behavioral kills:
N1 adapter port (3/40 failed), N2 adapter host (2), N3 public Host port (4), N4
close-on-authority-deny (7), N5 parser default 443 (19), N6 no-close body/upgrade
(7). They were inspected, not rerun or regenerated. N6's limitation is above.
No receipt suggests a compile-only mutant kill.

Reproducible focused-run script/output and both reader counterexamples:
[review evidence](2026-12-06-c3-normalization-ffd3c10c-evidence.txt).
Read root/OpenSpec AGENTS, bd prime, amendment/advise/prior finding, runbook,
terminal/shared Plug, fixture/tests and relevant pinned Bandit parser source.
No source edits, deployment, Framework/build-host/browser operations, subagents,
artifact rebuild, client-unit changes or issue closure. Existing R5 artifact WIP
and client work remain outside this review. Resolve R1/R2 before claiming complete
finite reconciliation; retain Linux custody and production-handler gateway TLS
integration as separate `.9.11` acceptance gates.
