# Proposed finite call-ingress target-normalization contract

Status: PARENT PROPOSAL for fresh architecture advise, not implementation or
activation acceptance. Resolves review 743e66e8 / mjolnir-rurh.9.11.2 without a
Bandit fork, custom HTTP parser, or gateway request-framing rewrite.

## Invariants retained

This applies only to the dedicated terminal Unix call listener accepted in
P1 (d29b586e). The TLS-only gateway connection and protected socket establish
external HTTPS. Each request's single raw canonical Host must independently equal
the configured call hostname and PUBLIC port (omitted Host port means HTTPS 443).
Forwarded headers never supply authority. Every request terminates at the call
shell/versioned-asset allowlist; API, Auth, terminal, other hosts, bodies and
upgrades retain their existing deny/close rules. The main controller continues
to refuse forwarded-peer call serving. No redirect, new route, DNS or deployment
is authorized.

## Proposed amendment to the absolute-target requirement

Bandit 1.14.1 normalizes the parsed request-target before invoking Plug. For a
bare Host, an origin-form target and absolute-form HTTP/HTTPS targets with an
omitted port or explicit port 80 may produce the same Plug tuple. The original
raw target form, target scheme and explicit-port marker are not exposed through
the supported Plug boundary. We will not claim to validate information already
lost, or infer it from the remaining socket buffer.

Accept these normalized aliases only when they are indistinguishable from an
otherwise accepted origin-form request. The raw Host/public-origin check above
remains mandatory. Retain the current normalized-target consistency check: the
adapter hostname must match raw Host; its port must equal the explicit raw Host
port, or 80 if raw Host omitted a port (the Unix listener's HTTP parser default).
That port check is a redundant parser-consistency check, NOT the public-origin
port check. Observable contradictions still fail. Some absolute targets that
spell the public origin can therefore be conservatively refused; this endpoint
is an origin server, not a forward proxy, and promises no general absolute-form
proxy support.

Explicit limitation: with configured https://call.example.test and bare
Host: call.example.test, an absolute target https://call.example.test:80/call
(or its http form) may receive the same public shell as /call. It does not select
port 80, an HTTP backend, another artifact, another origin or the API pipeline.
The response still travelled over the gateway's TLS connection. This limitation
is deliberate, not evidence of a repaired raw-target rejection.

For configured https://call.example.test:8443, a bare Host is refused regardless
of target. Host: call.example.test:8443 is required; an observable target port 80
or 443 against that explicit Host is refused. Non-call Host and conflicting
normalized target hostname are always refused.

## Why this boundary rather than a parser patch

The security authority is the TLS-only connection plus exact per-request raw
Host and terminal resource allowlist. An absolute request target does not supply
additional authority or route selection. Supporting a raw-target hook would
require a maintained dependency patch/custom parser boundary solely to reject
aliases which cannot change the accessible surface here. This proposal keeps
the existing audited parser and records its limitation. It does not generalize
to a proxy, authenticated API, signed-request verifier or routing by target URI.

## Required tests and documentation

Use the real Bandit Unix listener, not a synthetic Plug tuple. Test origin-form,
omitted absolute-target port, explicit target ports 80/443/8443, HTTP/HTTPS target
schemes, bare and explicit raw Host ports, and conflicting hostnames. Include the
specific 200 aliases above as named limitations, plus denied observable conflicts.
Repeat on first, later keep-alive and pipelined requests. Require identical
secret-free public shell/header policy for aliases, no redirects/cookies, and no
API/Auth invocation or trailing-body reinterpretation. Keep the P1 parser-error
exception for malformed framing/Host. Run the eventual real gateway TLS→Bandit
integration so the connection-bound HTTPS premise is exercised.

After fresh acceptance, reconcile the runbook, P1 acceptance notes and tests to
this explicit rule. Do not silently mark the old stricter requirement satisfied.
Controller socket custody/Linux checks and gateway config review remain separate
implementation gates. No production operations are part of this amendment.
