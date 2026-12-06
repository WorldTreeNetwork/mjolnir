# C3 P1 controller source/evidence review

Verdict: **SEND-BACK**, narrowly for the unresolved absolute-form authority contract.
Reviewed controller `eeccd11c` and receipts `382f0350` against accepted P1
`d29b586e`. Reader: user-appointed Codex review sub-agent, 2026-12-06.
Tracking: `mjolnir-rurh.9.11.2`; `.9.11` and `.9` remain open. This is neither
whole-ingress acceptance nor permission to activate a route.

Read root/OpenSpec AGENTS, full bd prime context, accepted architecture contract,
runbook, config/runtime/supervision/custody/terminal plug, shared CallOriginPlug and
CallPage, test fixture, 31-test source and raw green/red receipts, all 12 mutant
diffs and failure outputs, 20-origin and 261-API receipts. Inspected local pinned
Bandit HTTP1 socket, pipeline and adapter source. The gateway configuration repair
was concurrent: `41f27f46` landed during this review; its acceptance is not inferred
from this controller review. Controller source remained identical to `eeccd11c`.

## Blocking finding: explicit target port 80 is accepted against external 443

**P1 / mjolnir-rurh.9.11.2.** `lib/mjolnir/call_ingress/plug.ex:63–71` checks
`conn.port == (stated || 80)` after resolving bare Host externally to 443. Send:

```http
GET https://call.example.test:80/call HTTP/1.1
Host: call.example.test
Connection: close
```

A fresh real Unix Bandit probe returned **200 OK**. The corresponding `http://`
target also returned 200. Origin-form `/call` returned 200; target `:8443` returned
404. Both explicit-80 requests and origin-form exposed the identical tuple to the
plug: `{:http, "call.example.test", 80, "/call", "", same_headers}`. This is a
real accepted-contract violation, not a speculative API bypass. No API access was
observed; the terminal listener still serves only public content.

The loss happens **after parsing**, not in the raw parser: Bandit
`http1/socket.ex:194–250` parses raw absolute authority, including the explicit port;
`pipeline.ex:76–104` chooses the local transport scheme (`http`), selects target
host/port over Host, and substitutes local default 80 when absent. It constructs a
Plug URI and drops target-form/explicitness/scheme. `Bandit.Adapter` and
`HTTP1.Socket` retain no original request-target field. Their buffer contains
remaining bytes, not a reliable copy of this request line. `conn.request_path`,
`conn.scheme`, private fields, or an invented raw-target getter cannot fix this.

Accepted §2 explicitly forbids a conflicting absolute target port. Runbook
“Residual” language and “only the same public shell” do not constitute an approved
exception. Parent must choose a finite, explicit contract amendment describing
exactly the accepted normalized-authority limitation, **or** preserve/validate the
needed target information at a supported parser boundary and review that bounded
change. Do not solve this with a new general gateway HTTP parser. This review
makes neither choice on the parent's behalf. Regression evidence must include
explicit 80, omitted target port, explicit 443/nondefault targets, first/later and
pipelined requests, against the chosen finite rule. Current absolute-form test
(line 283) omits the actual failing case; I02's killed mutation proves the existing
port guard is useful, not sufficient.

## Positively established controller behavior

- Default disabled: missing/empty socket yields no child. Enabled configuration
  requires HTTPS origin, normalized absolute path in a dedicated directory,
  explicit numeric owner/group. `child_specs/0` raises on invalid configuration;
  permission failures fail supervisor startup. No TCP fallback. Controller cap is
  **100 bytes**. The original gateway 103-byte cap was pending alignment at review
  entry; concurrent `41f27f46` is a separate repair requiring its own verification.
- Independent `one_for_all` supervisor starts Prepare, Unix Bandit, Seal in that
  order. HTTP/2 and WebSocket disabled; 15-second read, 5-second connection shutdown
  bounds. Only terminal ingress Plug is mounted; no Router/Auth/operator/AIE.
- Raw single Host is checked on each request; external bare-host default is 443,
  not configured nondefault port. Forwarded/X-Forwarded headers do not participate.
  Bodyless GET/HEAD routes reuse existing CallPage/CallOriginPlug serving and deny
  policy, including manifest lookup, query rejection, missing-artifact denial.
- CL other than exactly one `0`, any TE/Expect and upgrade/CONNECT are refused.
  Application rejection sets `connection: close`; Bandit `ensure_completed/1`
  skips draining with keepalive false. No API pipeline is reachable on this socket.
  Native malformed framing/Host errors remain the accepted bounded parser-error
  exception, not a promise of application 404 headers. HTTP/1.0 is still accepted
  by Bandit; HTTP/2 is disabled (the implementation is HTTP/1-only).
- Main-controller forwarding remains fail-closed; its host fence is unchanged.
  Only shared serving/deny visibility and optional close header changed there.

## Custody assessment and limits

`custody.ex:32–163` does **not** unlink on connection refusal alone. It first
validates trusted, non-symlink ancestors, verifies/creates an owner directory,
locks it 0700, verifies a socket owned by the configured owner, probes it (500 ms),
requires exactly ECONNREFUSED, then re-lstats the same socket inode before removal.
Other errors fail closed. Live listeners, foreign sockets, files/directories and
symlinks are rejected. Bind occurs inside 0700; socket owner/group 0660 is verified
before exposing directory owner/group 0750. Gateway group has no directory write.

This is a reasonable stale-socket policy **under the accepted trusted owner/root
and protected-directory model**. Sticky ancestors are allowed only with trusted
ownership, and each nested ancestor is checked too. A gateway group member alone
cannot replace the endpoint. No untrusted arbitrary-unlink route was established.
It is not atomic against concurrent owner/root mutation: lstat-to-unlink/chown
windows remain; identity is inode-only, not an open directory handle or device +
inode + generation. ECONNREFUSED is a point-in-time observation, not proof that a
same-owner process cannot begin listening immediately afterward. Do not advertise
protection against hostile same-UID/root replacements or concurrent owners.

Release only removes a socket matching the sealed inode; a different replacement
inode is preserved. The fresh 31-test run exercised stale reclamation, live
rejection, symlink ancestors/path conflicts, modes, permission failure, child
restart and replaced-socket preservation. It does not test a replacement **symlink
at shutdown**, a foreign-owner socket, or an adversarial change between lstat and
unlink. Those are evidence limits, not claims of observed exploits. Seal failure
before directory opening leaves 0700; the documentation's blanket claim that
*every* later verification failure leaves 0700 is stronger than code (no rollback
after the final chmod). Trusted custody is material to that distinction.

## Receipt quality and remaining acceptance evidence

Fresh isolated local execution: **31 passed**, rc=0, using existing dependency
BEAMs and recompiling the small reviewed modules in memory. The added raw probe
established the explicit-80 failure above. Full script, command and raw output are
in [controller-review-evidence.txt](2026-12-06-c3-controller-review-evidence.txt).
No Mjolnir application startup or native build was needed. Expected restart and
native parser errors appear in the output, not test failures.

Original receipts substantiate 31/31, all I01–I12 killed by assertion failures
(rather than compilation errors), 20/20 origin and 261/261 API. The latter two and
the mutants were inspected, not rerun. Red receipt is module-absence compilation
failure, not a red behavioral counterexample. Mutants validate the selected
branches; they do not prove the omitted explicit-80 case or full permission model.

Required completion evidence remains on `.9.11`:

1. **Real gateway TLS → Unix Bandit integration**, using production handlers and
   terminal Plug: sequential and pipelined 200/404/404/200, split headers, hostile
   later authority/proto, first SNI mismatch/missing with zero dials, plaintext
   fixed refusal/zero dials, bounded backend failures and no fallback. Recorder
   bytes from the Rust fixture are not terminal per-request decisions.
2. **Linux permissions with distinct identities**, including actual gateway-group
   connect, outsider refusal, inability to write directory, bind-before-exposure,
   permission failure/restart/cleanup. Current fixture uses the same UID/GID for
   owner and client; its foreign-group failure assumes non-root and will not
   demonstrate the production root case. Do not run it as root and call a changed
   outcome proof. Assert explicit stale/foreign and shutdown-symlink cases.
3. **Strengthen wire assertions**: success tests check only selected header values
   (CSP substring, type/cache), not the complete shared policy for shell, GET asset
   and HEAD. `read(_s, [], _buf, acc)` drops buffered trailing bytes; following
   `closed?/1` can therefore miss an extra response already received in the same
   packet. Preserve/assert the entire tail or count dispatches for body/upgrade
   cases, and add CL+TE/repeated-CL native-parser controls. Code/source evidence
   supports no tail dispatch, but this harness alone does not prove it.

These obligations already belong to accepted P1; they do not reopen artifact
producer/provenance/compile-bound bytes, client work, or a general proxy redesign.
Continue reusing CallPage. No source edits, deployment, browser/Framework/host
operations, heavy build, subagents or issue closure in this review. Concurrent
Grok configuration and Opus artifact work were preserved.
