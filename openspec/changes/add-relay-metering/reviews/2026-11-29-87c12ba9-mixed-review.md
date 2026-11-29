# Independent mixed-admission review

**Verdict: SEND BACK the setup-owned mixed-transport integration claim.** Accept the narrower source result: real verified EdDSA owners feed one product Admission map, and the fixture exercises ordinary loopback session close/reconnect with another owner present. The reported runtime pass is builder evidence only. This does not replace the accepted setup-owned guard patch or complete the mixed refusal proof.

Reviewed exact `87c12ba9d600f40cf7b8b0d458ea186820cdeb6a`, root/OpenSpec instructions, bd prime and open `mjolnir-rurh.4`, design, existing setup patch and prior narrow reviews. Review docs/bead only; no builds, Framework access/load, product edits, pins, deployment, closure, or subagents.

## R1 — P1: lease-end ownership is not setup-through-supervision ownership

`native/mjolnir_relay/src/lib.rs:257–269` calls `guard.setup()`, `ok()` and `run()` synchronously in the decider, before handing the consumer to the relay. Thus it already changes pending into sessions before actual SETUP OK. It then moves the guard into a detached Tokio task waiting for `Producer::poll_closed`. This is a real retained guard, not an immediately dropped local variable, and it can hold the shared cap while the ordinary session lives. But the connection setup/supervision future never owns it.

At exact upstream base `4a6f522483168ace392718d68b58a402533c897d`, `moq-auth/src/lease.rs:275–277` resolves on `state.closed`. `Consumer::close` sets that state; dropping the last consumer also sets it (`402–422`). In `moq-relay/src/connection.rs:432–460`, supervision closes the lease inside its selected branch, then separately awaits transport closure and the end report. In particular, the lease-ended branch aborts the session and closes the lease before awaiting `session.closed()`. Therefore the spawned waiter may release Admission while supervision is still pending. Lease-close notification is not completion of that future; scheduler delay can also postpone release. The fixture contains no hold at this boundary to distinguish them. Consumer-drop cleanup offers a source argument for eventual release on abandoned setup, not the accepted setup-future Drop ownership proof.

The existing exact WT patch `fe2153490aefe42f2b24e6ed6c16acbf531fd129a291a26c509c2a93bd151c1e` instead reserves in `connection::start` after the admitted lease and before `request.ok`, carries the same slot into `supervise`, and retains `_slot` through transport closure/reporting. Its scratch `Slots` map is separate from product Admission. The mixed fixture neither applies that patch nor installs a shared guard into it. Independent lease/task evidence and independent setup-slot evidence cannot be combined into proof of their integration. This is the specific gap against design.md:132, not a rejection of the earlier setup proof.

## R2 — P2: negative results do not identify a cap refusal

`tests/mixed_admission.rs:147–152` accepts three seconds without Iroh `Connected`; `171–173` accepts any WebTransport establishment error. Neither asserts that this request reached `Admission::decide` and got `SessionsFull`, nor observes `tenant_limited` or a specific wire refusal. Counts remaining at 1 also hold if a dial never reaches admission. Loopback binds, `RelayMode::Disabled`, MemoryLookup, other-owner success, and successful later opposite-transport connections substantially improve the controls over the failed public-relay attempt, but cannot rule out an individual dial/handshake failure as the negative result's cause. The WT positive controls occur before and after the negative; there is no simultaneous other-owner WT positive in the reverse direction.

Keep the positives, add a bounded per-attempt server-side admission-result acknowledgement (or a typed client refusal with equivalent specificity), and require exactly SessionsFull for both negatives with no new reservation. Stop the rejected Iroh node before releasing A's WT slot: `_iroh_denied` is currently retained to the end of the test, so the fixture does not explicitly exclude that node from competing with the later A reconnect. Another owner's count staying 1 establishes slot isolation, not continued payload traffic.

## What this exact fixture does establish

The generated EdDSA public key enters KeySet; both paths call product `assess`, which invokes `keys.verify` and profile/root validation. WT passes `grant.root` into Admission. Iroh TokenPolicy converts the verified grant to root-prefixed patterns; `billable_root` extracts a valid tenant root from those patterns. Admission checks the canonical 32-byte base58 owner and uses one mutex-protected pending-plus-sessions cap. `with_admission(Arc::clone(...))` shares that same map, rather than calling `with_limits` to allocate another one. This is valid binding for the fixture's bare `t/<owner>` roots with `**` permissions. It is not execution coverage for mixed protected/open/malformed roots, asymmetric permission patterns, or mixed-root adversarial grants. The earlier assess unit remains separate unit evidence.

The ordinary happy path asserts A WT=1, B Iroh=1, A WT close to 0 while B remains 1, A Iroh=1, A Iroh close to 0, and A WT reconnect=1. Source supports real sockets and retained leases. There is no observer book, Writer/Terminal, data transfer, or late settlement after a setup guard release here; none is credited or demanded as an undisclosed feature of this increment. Production main still uses `spawn_web_decider` and `with_limits`.

## Exact sources and lightweight reproduction

Independently extracted the four changed files' parent versions from git objects, applied `git diff 87c12ba9^ 87c12ba9` using `patch --batch --fuzz=0 -p1`, and byte-compared all four postimages to exact 87c12ba9: all match, no offsets/rejects. The two additions correctly have no parent blob. Also extracted affected upstream base files and applied the committed WT setup patch with `patch --batch --fuzz=0 -p0`: all nine postimages apply cleanly, no offsets/rejects. This is two separate source reproductions, not a combined runtime. An initial upstream-object lookup used a repository lacking the object; the successful extraction used `/tmp/moq-hook-4a6f522`. No existing scratch tree was modified.

SHA-256 at 87c12ba9:

| Artifact | SHA-256 |
| --- | --- |
| mixed commit delta | `376487198f4b5bd42906a8fb02ac7b14ac53a0bc86c115038b57a40828a4aafb` |
| src/lib.rs | `d62285f2d823566131d446e57a20e8874e2e6de5619cf2d9afc21b690dbb3074` |
| src/iroh_sessions.rs | `787778368018972ef9f0973afaada14879f3ad696f687efc09b1e6303fbaab32` |
| tests/mixed_admission.rs | `24269daf5f6a1c4d9e79289fcc44f0c405788768fafcd8da9a08a4e830263165` |
| Cargo.toml | `3d9be3f1b37227a4c078975db89b502d623adbe9a43ee4ae42496b416529f018` |
| Cargo.lock | `1845e7c1c664f1055b3c05ac5bbbd7705e95b271bc315fd0923cd4f37ac82357` |

The manifest still selects base moq `4a6f52248`, not the patched setup tree. The spike note reports one pass / 3.30s, CARGO_STATUS=0, binary `mixed_admission-88e6045f58aa5082`, offline one job on Framework Rust 1.98.1. I did not retrieve the remote tree/log or independently authenticate its build inputs. The note does not give an exact cargo invocation, complete scratch/vendor preparation recipe, or build-input manifest. The next combined run should record those and ordered patch hashes; git postimage equality alone cannot prove which files that remote binary compiled.

## Smallest next integration

In a scratch-only successor, adapt the existing verified-grant/pre-SETUP-OK boundary to reserve from the same Arc<Admission> used by Iroh, move that guard through real setup into `supervise`, and keep it through the selected transport-close/report completion point. Remove the parallel WT decider reservation from that fixture to avoid double charging; do not retain an independent WT Slots cap as the claimed shared budget. Preserve fail-closed canonical identity and pending accounting. Add deterministic refusal observations in both directions, a pre-OK setup cancel/error check, and a held close/report check that cannot pass with early lease-end release. Retain B and verify re-admission after the actual guard drops. This connects the two already useful pieces without reopening accepted permit/fetch/Writer work or installing production behavior.

All prior accepted finite permit/fetch/datagram/Writer/canonicalization rows remain accepted. Observer integration, real Writer late settlement after setup release, and the other full-meter gates retained by review `8d9652a4` remain open. Keep `mjolnir-rurh.4` open. Preserve unrelated working files and stashes.
