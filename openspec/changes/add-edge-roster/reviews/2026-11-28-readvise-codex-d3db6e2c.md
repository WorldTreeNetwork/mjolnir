# Independent architecture re-review — add-edge-roster

> **ADVISE:** send-back
> **READER:** independent Codex / gpt-6-astra, user-dispatched review reader
> **SPAWN:** fresh user-requested review session; no child agents
> **CONTRACT:** d3db6e2c123f439c0e94fa9b96c5accf95608762
> **DISPOSITION:** task-red; preparation gate remains open; no implementation acceptance

Read AGENTS, openspec/AGENTS, bd prime, mjolnir-rurh.14, the prior advise and its a5bae08c supplement, and the amended proposal/design/delta/tasks and both proof sources. Compared the actual pooled dial, relay scope/install, pinned wire source, HTTP/1 adapter and room generation ownership. The selected architecture remains appropriate. No product edit, build, Framework job, deploy, fold or close was performed. Proof output was inspected, not independently executed.

## Resolved from R1–R4

The full-root rescope is removed correctly. Relay `cluster.rs:1713` scopes the server publisher to the token root and patterns; `connection.rs:153` installs that publisher. Edge `moq_session.rs:80–97` creates a fresh subscriber origin, retains the discovery watch, and WHEP uses the bare suffix at line 149. The memory-session proof is substantially stronger than the old absolute-origin fixture: it observes relative names and the empty second full-root scope. Its `alice/**` restriction is useful evidence. The literal-hidden observation is correctly qualified: visible on the server scope, not forwarded in that development-wire run. Every-segment filtering is still necessary.

Identity-preserving filtering and JSON strings fix the decode alias and raw-SSE injection hazards. Subscribe permission is now required without manufacturing a broadcast or demanding a broad grant. Four slots include pending setup, and one generation owns both reservation and pool ref. The planned SSE cancellation survives header flush and is separate from SDP delivery. UTF-8 fragmentation, CRLF, parser buffering, old-generation exclusion and per-peer admission are substantially specified.

The one-second timeout now explicitly produces **no snapshot**, rather than an authoritative partial result. The inherited origin replay allocation is explicitly unbounded; one second is a time cutoff, not a memory cap. Keep that qualification for ongoing origin/cursor storage too: the application queue limit does not bound the vendor cursor while the HTTP sink stalls.

## Smallest remaining corrections

### F1 — Close the production synchronization proof narrowly

The spike hardcodes `moq-lite-07-wip` (`spikes/pooled-namespace/src/main.rs:23`) and `names()` waits for a quiet interval; it never asserts `poll_synced`. Do not present it as runtime proof of the production snapshot boundary.

Source inspection **does support Lite06**, despite `lite/version.rs:403` reporting no explicit synced marker. `version.rs:269–277,357` excludes Lite07 by default and prefers Lite06. In `lite/publisher.rs:1395–1435`, the older path builds an initial set and sends `AnnounceOk.active`; `lite/subscriber.rs:2254–2280,2349–2364` keeps the snapshot guard until that count is received. The origin cursor must then consume its queued events before sync. Existing source tests `a_counted_initial_set_catches_up` and `a_partial_initial_set_holds` at lines 9429 and 9460 assert precisely those cases; these tests were read, not run. Lite07 uses a different route-stream path (`lite/subscriber.rs:981–1008`). This is not a finding that Lite06 is unsupported.

Minimal prerequisite evidence: extend/run the existing lightweight memory fixture with **Lite06**, a cold client cursor (and dial-shaped retained hidden discovery watch), asserting relative/narrow names and sync only after the initial events are consumed. Include an empty set and a delayed/incomplete initial set that cannot authorize a snapshot at the one-second cutoff. Reuse the existing fixture/dependencies; no real relay, heavy build or repeat of the synthetic scope matrix is needed. This closes a meaningful cold-start/production-path gap rather than asking for a second broad spike.

Amend the contract's sync qualification: `origin.rs:8697–8715` defines synchronization relative to the immediate peer's announced state, **not global upstream convergence**; closed cursors also report ready. A ready result on a closed cursor, dead relay, expired token or obsolete generation must not commit a successful snapshot. Preserve the precommit lifecycle recheck. Older negotiated wire versions with only best-effort boundaries must be refused for this guarantee or explicitly excluded; a default preference alone is not a version restriction.

### F2 — Make reset, EOF and browser recovery one truthful contract

`design.md:33` correctly makes reset best-effort under the existing deadline, but delta lines 49–51 still require it to be sent unconditionally. Under blocked output it may never reach the browser. The browser rules (`design.md:39`, delta lines 56–59) name reset/non-200/reopen but omit ordinary EOF and rejected reads. A browser can therefore retain a stale set indefinitely after the server correctly aborts an overflowed response.

Require immediate invalidation on EOF/read error as well as reset, including a partial trailing UTF-8 sequence/frame; do not wait for a successful reconnect to invalidate authority. Define bounded retry/backoff and expiry cutoff, and reject malformed JSON/event shape/order (including deltas before snapshot) without applying a partial set. Snapshot replacement must reconcile removals, not just admit additions; retain existing media unless the chosen reconciliation policy explicitly removes that roster-owned peer. Old callbacks must not touch replacement peers.

Use the same best-effort-reset-then-unconditional-close wording in design, tasks and delta. EOF is the fallback invalidation signal; never add another five seconds merely to try a reset after the deadline. Clarify that server read EOF means **underlying socket receive EOF**, not normal completion of the empty GET request body. An ordinary browser fetch GET must stay open after its request body completes; an actual TCP half-close ends this SSE response under the selected policy.

### F3 — Reconcile application bounds, eligible names and latency

The amendment currently specifies **512-byte suffixes**, **2048-byte frames**, **32 queued frames**, **64 paths**, **64 KiB parser buffer**, **one-second update writes**, and **five seconds per write/flush**. A 2048-byte path limit is not what these files say. `edge.rs:27,1535–1554` accepts a full canonical path up to 4096 bytes and a depth bound; it does not impose the roster's ASCII-only segments. A valid 513-byte suffix or `alice/cam.main` is now silently omitted by the roster. Explicitly choose and document a narrower roster-eligible namespace in the normative delta (and its journey limitations), or preserve accepted names with safe encoding. Do not call the narrower result a complete listing of all open media broadcasts. Preserve exact identity and every-dot-segment rejection in either choice.

Specify bounds **during initial collection**, before any snapshot, as well as after HTTP 200. A 65th initial member must not be accumulated without limit or silently truncated. The 2048-byte frame cap also applies to the aggregate snapshot: four permitted 512-byte names already exceed it. Choose an explicit refusal/reset policy for that case, or a separately bounded snapshot size; the 64-path cap alone does not guarantee success. State encoded-frame byte accounting and whether the in-flight frame is additional to the 32 queued frames. Oversized frames must be rejected before entering that bounded queue.

Delta line 15 promises every write within one second while design line 33 permits a five-second blocked write; queued frames can wait much longer. Distinguish update observation/enqueue latency from successful delivery. Define a finite absolute deadline for the complete frame's write **and flush**, and a maximum queue age/lag or equivalent total delivery bound. A fresh five-second timer on each partial socket write permits a trickling client to hold the stream forever. Keep lifecycle cancellation able to wake both writes and flushes independently of body polling. No claim that these application limits cap pooled origin memory.

## Acceptance boundary

F1's small production-wire/cold-sync proof and F1–F3 contract reconciliation precede fresh architecture acceptance. Everything below is implementation acceptance, not a demand to build product code before advise:

- Through the actual HTTP/1 adapter: concurrent fifth reservation while four are pending; every failure releases once; held write **and** held flush after headers are cancelled by expiry/drain/relay death/disconnect; empty GET body does not terminate SSE; socket half-close does; sibling established media survives; stale cleanup cannot release a newer pool generation.
- Initial/live overflow and oversized snapshot, finite frame/flush deadline under trickle, full queue and EOF when reset cannot flush; timeout never emits a partial authoritative snapshot.
- Browser split UTF-8/CRLF, malformed/truncated frames, EOF/error invalidation, fresh-snapshot removals, bounded retries/expiry, old-generation callbacks and denied peer admission.

No generic namespace re-spike, new management UI, vendor memory redesign, deployment, or packaging-lane load is requested. Fresh gates stay unchecked, original review remains unchanged, and `.13`/`.15` stay open.
