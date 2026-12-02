# Product enforcement review

Verdict: **send back — two P2 correctness findings**.

Follow-ups: R1 is `mjolnir-rurh.4.1`; R2 is `mjolnir-rurh.4.2`. Both remain open under the existing product bead.

Target: `a13543dc5069b3424f7fe95a19ba33efc0609e49`. Reader: fresh user-designated Codex review sub-agent, independent of the Opus builder; no delegates. Reviewed the accepted carry design, parent design/spec, product-stage record, accepted core `22946d50` / review `a00fbff2`, and actual source/tests. This does not reopen the accepted runtime artifact or accept the full metering stage. `mjolnir-rurh.4` remains open. No product changes, deployment, enablement, or closure.

## R1 — P2: a pending setup can lose its root binding before acquiring its hold

`enforce.rs:269–297` interns a name while it has no lease. `intern` may replace any such idle name. The session receives that serial in its stats account, but `open` independently interns the root again (`enforce.rs:302–333`). There is no reservation connecting those two operations. `charge` (`enforce.rs:368–383`) treats the now-absent first serial as collapsed, even though this admitted session holds a valid root lease.

Both transports use this ordering. Iroh explicitly calls `stats_session` and then `open` at `iroh_sessions.rs:184–191`. WebTransport builds the stats account during cluster admission, before `connection.rs` obtains the setup hold. Concurrent setup can interleave between these calls; it does not need to exceed the session cap.

Independent deterministic reproduction against the unchanged product modules:

1. Open and close 64 roots of one owner, leaving their names and book slots idle.
2. Resolve A's stats handle for root 0.
3. Resolve B's stats handle for root 64, replacing A's idle name.
4. Open A's root 0 successfully, then reserve and commit 10 ingress bytes using A's already-issued handle.

Observed: owner settled **10**, retained ingress **10**, live root 0 ingress **0**. The root has a lease and a slot. Conservation survives, but the promised root attribution of an ordinary admitted session does not. The regression assertion expecting root ingress 10 fails. No hash collision or forged account is involved.

Required repair: bind the stats handle and setup lifetime so a pending valid handle cannot be evicted between mapping and admission, while keeping tables bounded and all cancellation/error paths releasing their provisional state. Preserve full-owner identity, stale-handle isolation, and routing of genuinely retired handles into retained accounting. Add this interleaving as a deterministic regression, including abandonment of the competing setup. A larger name table is not a proof of lifetime correctness.

## R2 — P2: mint and relay disagree on a positive pull limit

`Limits::owner_book_from` accepts `MJOLNIR_RELAY_MAX_PULLS=4294967296` (`admission.rs:120–147`). `Quota.parse_owner_book` also accepts it (`quota.ex:108–125`). But `Enforcer::start` rejects any pull cap that does not fit `u32` (`enforce.rs:169–170`). `Enforcement::from_limits` consequently becomes Closed, refusing both transports while the mint continues issuing tokens with this configuration.

Independent results: the exact Rust parser returns `Mode::OwnerBook`, followed by `Enforcer::start == None`; the assertion that accepted configuration can start fails. Running the actual Elixir module with the shipped configuration map accepts pull caps `4294967295`, `4294967296`, and `18446744073709551615`. The latter two cannot start the relay book. The existing parity test omits this boundary.

Required repair: apply one representability policy consistently to relay parsing/startup and mint parsing, with boundary tests on both sides. This is a fail-closed availability/configuration defect, not an unlimited-quota bypass. Keep `mint_iroh` behavior unchanged.

## Accepted portions and safety assessment

- The bridge claims a free translation row before book reservation and returns it on refusal. Its storage is fixed at 8192 rows; owner rows and per-owner names are bounded. Owner identity is the full decoded 32 bytes, not a prefix. Account and name serials do not alias another owner. Existing receipts capture book root generations; replacement sends their late deltas to retained totals. R1 concerns a new admitted session's initial binding, not settlement of an already-bound receipt.
- The additive `release_tail` arithmetic is sound in the reviewed paths. It means “remove this many bytes from the current remaining tail,” not “replay this original interval.” A second successful call releases a different tail. Range/generation/account checks and owner/root counter preflight precede bucket, live-range, and process-byte mutations. The bridge additionally requires authentic move-only Notices; copying a receipt does not authorize a refund. Prefix settlement, tail release, and middle retirement conserve without refunding settled bytes.
- Independent tail probes covered all 45 prefix/tail splits of an eight-byte reservation, then exact middle retirement, stale repeats, and owner/root/process conservation. Another probe overflowed the root or retained released counter in each direction; refusal left totals, receipt extent/outstanding/prefix, process live count/bytes, residue, refill timestamp, and fractional numerator unchanged. Both passed. The 17 shipped owner-book tests also passed.
- The bridge checks issuer, epoch, handle, generation, range, length, and flow. Move-only Notice accounting matters to the finite epoch argument: a successfully completed bridge has consumed its entire issued remainder. I found no reachable stale-notice refund from normal epoch cycling. An independent second-book probe passed: a notice from book A changes nothing in book B, even though both currently use generation 1. This does not establish the future export-generation contract.
- WebTransport's setup hold is acquired before SETUP OK and retained through supervision/end reporting. Iroh holds the book slot/root through handshake and run. Payload stats are attached to the handshake and both origin scopes. The strong run-scoped SessionGate owns the weak abort target; the observer does not introduce a session ownership cycle. The new code takes enforcer state then book state, and book operations do not call back into the enforcer or model. No reverse lock path or new callback reentrancy was found.
- Pull counts are owner-wide reader-session counts on the accepted runtime's 0→1/1→0 edges, not track counts. Rate refusals return before creating a book receipt. Book/startup failure installs refusal behavior on both transports. The lite-06 profile and observer are installed before Relay::load. Default-off and the prior mint/Iroh partial phase remain separate.

## Verification and provenance

An isolated local harness compiled complete copies of the target's `admission.rs`, `owner_book.rs`, and `enforce.rs`, plus the exact canonical-owner function. Permit/Receipt/Notice/issuer definitions were extracted from the unchanged accepted runtime patch. Only the transport-facing Session constructor, installation functions, and setup trait were inert stand-ins. Thus these are source-level accounting/binding probes, **not** real transport or full Cargo integration results.

The first run passed all **35 shipped tests** in those modules and the independent cross-book notice probe; the two correctness assertions above failed: **36 passed, 2 failed**. The subsequent two additional tail probes both passed. Actual `Quota` plus its shipped standalone ExUnit file passed **8 tests**. Local Rust was 1.96.0. The initial direct `rustc --test owner_book.rs` attempt did not compile because that file's tests reference crate-level Limits/Mode; the complete-module harness resolves those dependencies without changing product source.

Harness, copied sources, probes, logs, and Elixir parity script are retained at `/var/folders/2n/bmf28cr51l7456rv53ckjv7m0000gn/T/mj-review-a13543dc-hkp2j8bl`. No heavy Framework build or live test job was started by this review.

Read-only Framework inspection corroborated the recorded builder results: full2 explicitly recompiles mjolnir-relay, then passes 89 lib tests, five enforcement tests, the closed-config test and the listed existing integration binaries; three repeats each pass 5/5; pinned 1.95 all-targets check exits 0. I matched SHA-256 for **all 23 staged relay Rust source/test files** against this target. Lock hash is `449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd`; runtime patch hash is `0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070`. All 5094 expected carry-tree files, executable modes, and symlink contents match tree `414417c3c6e3499ff972e57ca99579f5d074ba0a`.

The runner now touches `src` and `tests` before Cargo. The earlier live2/live3 failures remain failed in the logs and are not counted as passes. Current source hashes plus explicit compilation support the later evidence, but the runner did not log a complete source manifest before each historical build; current hashes are not an immutable attestation of every earlier run. I did not independently rerun the reported 56-test broader Elixir suite.

## Coverage boundaries and remaining stage

The cancellation test waits for reserved bytes beyond the whole egress frame, live outstanding bytes, and egress not fully settled, rather than sleeping before abort. It asserts exact final accounting and no live remainder. The inspected repeat logs show actual partially unsettled transfers and nonzero released/parked tails. The observation and abort are not atomic, so the test does not guarantee one particular split on every scheduler; its claims correctly avoid that assertion.

The five live tests exercise known N on both transports, shared session caps, WebTransport pull refusal, WebTransport egress quota abort with another Iroh owner continuing, and WebTransport cancellation. They do not demonstrate live Iroh over-quota abort, live ingress refusal, or product datagram traffic. The accepted unchanged runtime already has its scoped hook evidence; this review does not demand repeating that entire matrix. The two concrete regressions above require focused repairs/tests before this product stage can be accepted. Existing unit coverage and live pass counts cannot substitute for those tests.

“WebRTC ingest not metered” must mean no second edge-local tenant meter: `moq_session.rs:81–96,119–130` feeds WHIP into the pooled connection's publisher origin, whose relay-side MoQ hop is subject to this book. It must not imply exempting that hop. The per-publisher WebRTC safety rail remains distinct. No new edge-local accounting scope is requested.

Snapshot export, unique exported restart generations, and exported restart-zeroing acceptance remain the separate next stage. The enforcer currently constructs generation 1; issuer isolation protects present in-memory notices, but it is not the promised exported restart identity. No export or restart acceptance is granted here. Prior artifact and core acceptance remain intact.
