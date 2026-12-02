# TURN architecture assessment at 10bc095f

> **ADVISE:** send-back
> **READER:** codex-gpt-6-astra (independent user-requested review sub-agent)
> **SPAWN:** direct user review assignment; no nested agents
> **Scope:** architecture only, not product acceptance or deployment authorization

Reviewed exact `10bc095f15553e429e905ba9a63dfeee5fd1296b`: TURN proposal, steer, design, delta, tasks, ADR 0018, both reviews introduced by `e40013d1`, spike verdicts and underlying evidence; open-room D5 and its tasks; beads `mjolnir-rurh`, `.10`, `.10.1`, `.16` including root comments. This is a directed assessment of F1–F3, not a newly blind review. The earlier blind take is historical evidence, not my authorship.

**Disposition:** the parent can choose C now for F1, investigate pinned private distribution for F2, and adopt the concrete F3 policy below. The exact contract still needs amendment and the narrow F2 feasibility proof before implementation acceptance. Full reboot/ufw/browser/flood proof is not a prerequisite to reviewing the plan. No acceptance marker, product box, status, or deployment gate is cleared here.

## Decisions that stay fixed

Owner allowlist; host and guests are not TURN clients; whole-daemon-uid peer isolation without a source-port-3478 exemption; eturnal plus reaper; `<unix>:<class>.<owner>` with room/participant only in the mint log; 25 Mbit/s host-wide cap. Closed `.4` is MoQ metering and retires neither TURN gate. `.16` remains a separate reviewed exception in both filters; nothing here opens the same-host edge. C2 crypto and native lanes are outside this review.

## F1 — retain C now; A is a compatible future contract

**Safe parent choice now:** open-room mint omits TURN entirely; `c2` stays reserved. This closes F1 for the base TURN plan, without completing `.10.1`. It need not block protected-room/general TURN implementation once the other findings are resolved.

**Future A:** `<expiry>:c2.<owner>` follows the existing user decision. It distinguishes protected versus open class at equal expiry and owner, without adding a wire-visible room or participant. Parent adoption under the recorded reversible in-scope authority need not ask Duke to reconfirm D4. Issuance still needs an explicit recorded adoption and amendment/review of the affected contracts.

**Amending `add-open-room-kind` D5 is necessary before issuance.** Its `design.md:55`, `tasks.md:56,69`, and `.10.1` description currently require `.room.participant`. Replace that grammar and its test obligations together; do not silently reinterpret a checked handoff. Preserve all non-TURN full-root requirements. This review does not edit that other lane.

Required future tests/limits:

- Equal owner and **equal expiry**: `c1` versus `c2` usernames differ, with each credential verified against its full username.
- Equal owner/class/expiry and signing secret: different rooms or participants have byte-identical usernames and passwords, for both call classes. “Same second” alone is insufficient if requested token expiries differ, or rotation changes the signing secret.
- Canonical owner and class delimiter validation; no room, participant, root, or random suffix added to restore inequality.
- Mint logs can identify the *set of mints* sharing a username. They cannot attribute a particular allocation uniquely to a room or participant when that credential is shared. Class separation is neither per-room accounting nor a daemon peer ACL.
- Existing expiry/reaper behavior remains; no TURN credential grants MoQ rights.

Option B requires an explicit change to Duke's D4 and is not the recommendation.

## F2 — investigate the actual control flow, preserve peer isolation

### Evidence, not diagnosis

`spikes/evidence/framework-morphie-2026-11-25.txt`, “Startup versus the filter”: after the writable run-directory repair, this configuration failed to bind within 49 seconds with the table, and bound in two seconds without it. Control calls failed with the table and listed six sessions after removal. This implicates filtering in that configuration; it does **not** identify the dropped tuple or prove a general impossibility of pre-start filtering.

The earlier `framework-2026-11-25.txt` records a bind after about 35 seconds with the table, and explicitly warns that “Node is not running!” also occurred while the daemon accepted Allocate. Reconcile these observations instead of converting a control-channel error into proof of process death. The earlier missing cookie/home and unwritable run directory were actual diagnosed startup faults, but neither explains the remaining filtered run after those repairs. The peer `rp_filter` finding explains missing relay payload, not necessarily BEAM startup.

The recorded exemption is **destination** TCP 3470 only. A plausible explanation for control failure is that responses target the control client's ephemeral port, not destination 3470. Name resolution or other startup connections are also hypotheses. No packet trace, syscall trace, or tuple-specific counters in the retained evidence establish which caused the remaining startup failure. “Distribution uses more than that port” in the spike verdict overstates what was measured.

No local pinned eturnal source/package was found in the workspace, `/tmp`, or searched work/cache paths. A read-only upstream check of [1.12.3 vm.args](https://raw.githubusercontent.com/processone/eturnal/1.12.3/config/vm.args) confirms loopback node/interface configuration; it does not establish all package-wrapper startup connections. The local tarball evidence already records loopback 3470 and `-start_epmd false`. Thus “pin distribution” means verifying the entire request/response path and wrapper behavior, not assuming a currently random listening port. No claim here that a Unix control API is shipped, that a particular OTP flag cures startup, or that the tag alone proves the downloaded tarball's contents.

### Minimal testable strategy

Keep the egress table installed before daemon start as the preferred path. Once Framework is available, one isolated lab experiment should retain the exact pinned artefact, wrapper/arguments/environment, UID, cookie/run-directory permissions and complete ruleset; capture denied tuples and process/socket state through start and one sessions/disconnect transaction. Compare the same setup with and without filtering. Record both packet directions and any resolver traffic. Stop after this bounded diagnosis and one minimal correction; do not iteratively broaden accepts until startup works.

Investigate a dedicated control caller UID with access to the TURN cookie only, pinned loopback daemon endpoint, and a narrowly verified **reply-direction control connection** allowance. Keep new daemon-originated connections to host/guest services denied. A separate caller UID alone does not fix daemon reply drops; a dport-only allow alone does not allow the reverse flow. Generic loopback ACCEPT, generic ESTABLISHED before the isolation drops, controller epmd access, and source-port exceptions are unacceptable substitutes. A numeric control-port exception must not admit relayed UDP to that port or relax the whole-uid destination policy for other sockets.

If startup genuinely needs other network access, first investigate pre-provisioned local name resolution and removing that dependency. Alternatives needing their own demonstrated feasibility are private control in an isolated network namespace, or a Unix/private control transport if supported or explicitly implemented and reviewed. Do not claim either exists in the pinned package. Switching to Pion is a new daemon decision after these fail, not an automatic fallback authorized by this review.

**Before public reachability** is the security objective; **before process start** is the strongest simple way to meet it. A parent may amend the latter only with a concrete quarantine design: an explicit deny/barrier already protects *all* client access (public, host, guest, existing flows and relay ports), the daemon has no route to forbidden host/guest destinations during initialization, and private operator control alone remains usable. Install/verify permanent isolation and shaping before releasing quarantine atomically. Any failure leaves quarantine and no usable allocations; shutdown removes public reachability before removing protection. An absent public ACCEPT rule is not quarantine: ufw's loopback/established accepts and guest paths invalidate that argument. Starting unfiltered on the ordinary host network is rejected.

**Minimal F2 contract correction:** narrow “pre-start filtering is refuted” to “this lab ruleset failed”; select one control strategy; specify control-only permitted flows and the failure state; remove the blanket “traffic between loopback and distribution endpoint” allowance. Keep pre-start filtering unless a separately reviewed quarantine mechanism proves the stronger access invariant. No host operation was performed in this assessment.

## F3 — a concrete bounded cleanup policy, not a hard allocation quota

Recommended initial policy, for the parent to record as its choice rather than Duke's words:

- **10 allocations per canonical owner, summed across every username and class**, is the cleanup threshold. At exactly 10, no eviction. At more than 10, disconnect **all exact usernames of that owner** from the snapshot, rather than attempting to trim individual sessions. Expired usernames are disconnected independently. Duplicated username lines are counted as sessions but disconnected once. Other owners are left alone in a successful normal sweep.
- Run at most **60 seconds between sweep starts**, including timer accuracy/jitter; start an initial successful sweep before advertising availability. Give the entire list/parse/disconnect/verify transaction **5 seconds total**, not five seconds per username. No overlapping sweeps or unbounded retries. Bound captured output and reject truncation, malformed usernames, missing totals, or inconsistent snapshots. Use argument arrays, never shell interpolation of session text.
- Maintain root-owned readiness only after a completely successful sweep. Missing/stale readiness, timeout, parse failure, failed disconnect, or failure to verify expiry/over-limit cleanup withdraws availability. Room mint omits `ice_servers`; the general route returns unavailable. An independent supervisor must quarantine traffic and stop the daemon within **5 seconds** of that failure/deadline. A missed sweep must be detected no later than 65 seconds after the previous successful sweep start. Keep the egress filter throughout shutdown. Recovery requires a fresh successful sweep; do not automatically restart a flapping failure loop into public availability.
- These deadlines give a proposed **70-second maximum post-expiry relay window** with a progressing host clock/scheduler: at most 60 until the next sweep, 5 for cleanup, and 5 for fail-closed stop if cleanup fails. Measure this; do not present it as observed. Define clock handling explicitly: username expiry uses Unix time, scheduling/liveness uses monotonic time; clock discontinuity invalidates readiness until revalidated. The independent enforcement path must work when the reaper is hung, not depend on its heartbeat being updated by itself after failure.

The [1.12.3 control source](https://raw.githubusercontent.com/processone/eturnal/1.12.3/src/eturnal_ctl.erl) exposes disconnect by username; the local allocation spike demonstrates twelve sessions removed by one exact username. That is compatible with the action above. Same-owner/class/expiry collisions mean innocent sibling calls sharing that username are also evicted. Do not promise per-participant fairness or selective eviction.

**Residual:** the daemon still admits allocations between sweeps; a credential holder can exceed 10, occupy the whole port pool, and reallocate after eviction. Removing mint permission does not revoke already-issued HMAC credentials. This policy is a bounded detection/cleanup policy, not a hard maximum or a prevention of transient denial of service. Repeated over-limit observations or verification races fail closed host-wide under the policy above; that availability cost must be explicit. If an instantaneous per-owner ceiling is required, eturnal plus external polling does not satisfy it and the admission mechanism must be reconsidered. The accepted allowlist/reaper decision permits choosing this delayed policy without inventing an eturnal quota.

### The cap still has a material hole

`design.md:167` and the recorded HTB rule exclude UDP source port 3478. That is not merely an unauthenticated-control exception: TURN data returning to the client uses the allocation's server/client transport, including UDP 3478. See [RFC 8656 sections 3.2, 11.3 and 12.7](https://www.rfc-editor.org/rfc/rfc8656.html). The measured 23.99 Mbit/s peer direction does not prove a 25 Mbit/s aggregate host cap.

Minimal correction: shape **all public egress of the daemon UID**, including peer-bound traffic, client-bound ChannelData/Data indications and control replies, in a shared aggregate 25 Mbit/s budget. Separate control prioritization is permissible only within that aggregate; no port exemption. Measure both directions concurrently and pin the permitted token-bucket burst, not an impossible zero-burst instantaneous claim. No kernel-filter exemption is introduced. This follows Duke's existing cap decision and does not need a new product choice.

CPU, task and memory ceilings, flood behavior, connection/tuple pressure, bandwidth burst behavior, and parser cost remain release measurements. A byte shaper neither bounds packet rate nor shared conntrack state; 1,000 unauthenticated requests leaving no sessions is not a memory/CPU flood result. Do not justify safety by presumed fair sharing, eturnal's ignored max_allocations, or the unmeasured Refresh lifetime. A failed measured safety budget must prevent release and may force a revised plan.

## Finite gates and minimal author amendments

**Before implementation acceptance (three gates):**

1. Reconcile proposal/design/delta/tasks/ADR with F1=C, F3's threshold/deadlines/fail-closed semantics, whole-public-egress shaping, and evidence-qualified F2 text. Define the allowlist file contract and readiness ownership/format; routine paths and parser choices belong to the author. Fix “same-second” to equal expiry/signing context. Preserve the production and `.16` gates.
2. Resolve only the genuine F2 feasibility fork in an isolated lab: pinned artefact starts with protection, sessions/disconnect works, and the chosen control path cannot carry a relayed peer packet into protected host/guest endpoints. If using quarantine, demonstrate its barrier before release. Framework offline means this gate remains pending; no host calls, builds, installs, DNS or firewall actions now.
3. Fresh independent architecture review of that concrete amended contract and the F2 evidence. This review is send-back on the exact pinned contract, not conditional product acceptance. F1 future A does not join this gate while open TURN stays withheld.

**After implementation, before test-release acceptance/production request (five groups):**

1. Offline mint/reaper/lifecycle tests: owner derivation, allowlist and file validation, equality/collision cases, optional-room fault behavior, exact-username collateral eviction, multi-class owner totals, malformed/truncated/oversized listings, deadlines, stale readiness, restart/failure ordering and secret rotation. Correct the existing removed-secret Refresh claim: the evidence got 438 and did not retry with the new nonce; it does not prove final rejection.
2. Production-like Ubuntu host lab: pinned binary/listeners/cookie/sandbox and resource ceilings; IPv6/TCP relay refusals; every denied address class including broadcast and the two unprobed ranges; live guest/TAP and same-host targets; positive public-peer control. Repeat with daemon blacklist removed/default relay range so kernel independence is actually exercised.
3. Lifecycle on that lab host with ufw active: start, restart, reboot, ufw reload, failed install/reload/remove, reaper failure and concurrent allocations; no unprotected reachability window. No requirement to perform these invasive rehearsals on production.
4. Aggregate cap in both directions under load, bounded burst and control progress; CPU/memory/tasks and conntrack/packet-rate pressure under authenticated and unauthenticated floods; observed reaper worst-case time and expiry deadline; Refresh grants. Record safety thresholds before measuring, and refuse release on failure.
5. TCP 3478 relay transport and browser relay-only journey from another network on the test install, followed by independent product review. Production enable still requires Duke's explicit authorization. A same-host edge journey belongs to `.16`; current base TURN cannot promise it.

Future `.10.1` has its own finite pre-issuance gate: explicit parent adoption of A, amend D5/TURN/bead handoffs, review and test cross-kind inequality plus same-kind equality. No re-opening of D4, no claim that MoQ metering finishes TURN, no E2EE changes.

## Work performed

Read-only repository/bead/evidence assessment and primary upstream source/protocol reads only. Wrote this review and additive bead comments. No production source, accepted contract, checkbox, deployment, host state, DNS, build, firewall, install, or issue closure changed. Other lanes and existing untracked artifacts were preserved. Documentation validation is `git diff --check`; runtime gates remain explicitly unrun.
