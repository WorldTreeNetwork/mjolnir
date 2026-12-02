# Narrow review of 1b0cc124

Verdict: **ACCEPT** the deterministic close/report-boundary regression row. No repair requested. This resolves the P2 test gap in review88f213 (committed at 75c807d8), within the model boundary below. Previously accepted ownership and explicit cap-refusal rows remain accepted. This is not full-meter acceptance; keep mjolnir-rurh.4 open.

## Source evidence

Reviewed exact 1b0cc124, report-barrier.md, report-barrier.rs, and patch SHA-256 `d1f0c71a019f308b15c5088e7238bcec467e818075591b3318ec075df21ab798` atop the frozen 88f213f3 series. Read repository/OpenSpec instructions, bd prime, the prior review, and bead context. Only review documentation and a bead comment are changed.

The positive fixture is not a standalone supervision reenactment. report-barrier.rs:108–178 starts the real Relay, installs the real setup-admission callback, assesses a signed grant, and establishes a WebTransport connection. In the reconstructed upstream tree, connection.rs:231 passes that hold into actual supervise. Its terminal select closes the lease (lines 475–492), then awaits transport closure (498). The new pause is at 509, before reported.await at 510 and drop(hold) at 512.

The fixture arms the pause before dropping the client session (188–196). It waits up to five seconds for the reached watch, samples the real Admission count and tracked Hold drop flag, then waits up to two seconds for the oneshot acknowledgement from the same live lease's Producer::poll_closed (190–211). The probe sends only after kio::wait completes; upstream Producer::poll_closed returns Ready only once closed is present. The held predicate is sessions == 1 && !released. The second held assertion is after acknowledgement and before release_report_pause, so an unpolled close waiter is no longer the explanation for a passing sample. Sleeps only poll eventual admission/release counts; they do not replace this acknowledgement.

Release at line 213 permits the real supervise continuation. Lines 214–220 require both zero sessions and the drop flag within five seconds. Lines 222–229 establish the same owner again and require one session. The pause is one-shot. For this default current-thread Tokio test, the reached notification and the first poll of RELEASE.notified() have no intervening await; the test cannot release between them. This assessment is for the serialized fixture, not a claim of a reusable multi-thread barrier API.

The negative control (49–91) uses a real Admission guard and real Producer/Consumer lease. Its detached task awaits Producer::poll_closed, drops the guard, sets the flag, and only then acknowledges (71–75), with a two-second acknowledgement bound. It first asserts released && sessions == 0 outside catch_unwind. The catch encloses only assert!(held(sessions, released)); held is the same pure predicate used by the live test. Consequently the expected caught panic is the held invariant, not a timeout, channel error, setup failure, or unrelated task panic. Without that invariant failure the test fails.

## Model boundary

The positive test exercises actual connection/supervise ownership. The negative control is a small old-waiter model using real primitives, not an old-behavior mutation run through that WebTransport connection. It proves that the acknowledged old release ordering fails the identical held predicate; it does not claim an end-to-end mutation run. Together with the positive path's forced pause and acknowledgement, this addresses the prior narrow scheduling gap.

The pause prevents reaching reported.await; it does not prove that reported itself is pending. Producer::new supplies an in-process lease, not a delayed external end-report HTTP exchange. The test closes the client session rather than reproducing every revoke/shutdown branch. These are limits of the evidence, not regressions in the accepted ownership code. Observer-book integration and late Writer/Terminal settlement remain separate existing work; no production pin, wiring, architecture, or closure is authorized here.

## Reproduction and runtime provenance

Independently extracted upstream `4a6f522483168ace392718d68b58a402533c897d` from local git objects into a fresh temporary directory. Applied the eight patches in mixed-supervise.md order, followed by report-barrier.patch, with patch --batch --fuzz=0 (hook -p1, others -p0). All nine applied without offsets or fuzz. All eight prior patches are byte-identical between 88f213f3 and 1b0cc124. The admission-guard hash remains `a344f99c582556adef04d70b823890ec4aefed428c2fbecfa92b298225d68fa2`.

The three reviewed working files match their 1b0cc124 blobs. Fixture SHA-256: `82e75d0068b83fb3bc722827c2d1273e0a4282077e3ec6825c37c70253bad338`. Recipe SHA-256: `09d1eb387d460365fe67099ff21d18ce4d8dfb2caa32c99e5fca5e14a3df1d38`. Source reconstruction and inspection are independent; runtime is **builder-reported only**.

report-barrier.md records Framework rustc 1.98.1, offline one-job cargo test, 2026-11-30T15:19:57Z–15:20:47Z, CARGO_STATUS=0, **2 passed in 0.04s**, binary report_barrier-c97fd68a6403c969, and slot release at 15:20:47Z. It also records the two earlier compile failures. I did not build, execute the Rust fixtures, access the remote builder, retrieve logs, or authenticate the binary inputs. No subagents, source changes, deployment, pin changes, or bead closure.
