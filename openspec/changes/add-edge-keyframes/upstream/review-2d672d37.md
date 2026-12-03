# Independent narrow review — all-share runner and VM record

Verdict: **SOURCE CHECKS ACCEPTED; VM PASS REMAINS BUILDER-REPORTED.** No artifact-invalidating blocker established. Independent VM/environment acceptance is withheld pending access to the installed launcher and retained raw logs. This is not a rejection of the reported run and does not require interrupting the separately authorized strict full-CI run.

Reviewed `2d672d37a004eddcf05715a64b507579aad4df4c`, runner implementation `64257d3a`, output selection `e4b289d0`, AST scope `812bef12`, result `07b7b6b5`, source repair `029996b8`, acceptance `4cdde56e`, root/OpenSpec AGENTS, bd prime, and `mjolnir-rurh.12.1.1`. Read the current run/inner/argv/selftest and prior source-review fixtures. No build, container, benchmark, VM, slot mutation, source edit, subagent, or closure was performed by this reviewer. Only the report and bead comment are authored here.

## Independent checks and findings

The launcher selector requires exactly one derivation and exactly one main output ending in `-run-virtiofsd-qemu-1.0`; the anchored expression excludes `-dist`. Independently executed the actual main-output selection fragment with mock output files: dist plus main passes; dist only, empty output, and duplicate main each exit 1. Build status is captured before selection and must be zero. Selecting the main output does not waive a failed build or formatter check. Installed `__init__.py` must also be unique.

The AST walker requires one top-level async function named `virtiofsd` and exactly one `create_subprocess_exec` call inside it. QEMU's separate call is excluded without selecting an arbitrary first call. On the hash-verified pinned source plus the accepted one-line insertion, the checker passes; missing Never, conditional/starred Never, missing function, and duplicate function fail. No false pass caused by the two mechanical fixes was found in these checks.

**Concrete selftest defect, fixed by parent:** at reviewed `2d672d37`, `ci-allshare-selftest.sh:135` searched for 33 `b` characters against a 32-character fixture. Two local runs exited 1 at that assertion, before `SELFTEST_OK`; the mocked container failure had already propagated as status 9. Parent fixed the final assertion to exact full-path `grep -qxF` in `607f4d52`. Independently reran that version: exit 0, `SELFTEST_OK`. This was a false failure in the selftest, not evidence of a failed VM or a masked VM result.

**Evidence qualification:** `ci-allshare-argv.py` checks AST structure; it does not evaluate the three argument lists. In particular, flag/cache need only be f-strings, and socket/source expressions are not checked. A local mutation replacing `f"--{flag}"` with a writeback-only f-string still passes. Therefore `ARGV_OK nix-store readonly always; ...` is a hardcoded summary, not a retained evaluated argv trace. The exact accepted pinned source has the correct expressions: this reviewer independently evaluated its argument expressions for nix-store/readonly/always, xchg/writeback/auto, and shared/writeback/auto. Each retained exactly one Never, correct flag/cache/source/socket, sandbox/seccomp, no-announce-submounts, and UID/GID mapping. This is source evidence, not installed-output verification. Future generic use of this helper should evaluate and compare complete lists rather than treating its summary as proof.

Current files are byte-identical to `029996b8` and independently hash to:

| Artifact | SHA-256 |
|---|---|
| 0003 | `b8d628b9b7f3ad987b02e61f449ea83fcfbf0e9ab1ceeef3d0ce1571a93b3bde` |
| 0005 | `c4b9cd2c4c6bb4dda13959341a69487614d7c80ebbebdb7deb48587e91b1a2a2` |
| copied-tree Nix helper | `97d7d1714d135a1f6f0c22dcc26b4723af083ba70bd4436d561863f022360ed7` |
| inner launcher patch | `8d7aa64a61b872d20ce35fd5c2f8fb28e4449efa62ba4890f384cdc3db3d675b` |

The cached original launcher independently hashes to `ec687673bed4d229c69f4faafbc2d184897ada61bd6598d23ec8704eacd6c1d3`. Runner source verifies these accepted artifacts, exact clean port HEAD `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5`, lock `e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9`, and seccomp `b14b3e4eaeff6c9f538b32a047a6b1e1548ae5eb24962b83474ab5b6aae76d86`; applies 0003 then 0005 without fuzz; and refuses existing result logs. These are code guarantees, not a fresh observation of the remote staged tree.

Readonly and writable semantics remain separate from Never: store uses readonly/always and scratch uses writeback/auto. The unchanged pinned launcher forwards those values. The previously reviewed host store ro mount/guest overlay and private scratch parent remain the boundary; shared scratch is test-wide, not per-VM isolation. Never retains inode descriptors; cache expiry is not an FD release timer. No new capability, outer seccomp, exported path, or mount grant appears in these runner fixes.

## Runtime evidence boundary

Read-only SSH attempts to the configured Framework LAN address and `100.121.90.25` timed out. No raw all-share logs or installed launcher were found locally. Parent confirmed the access limitation and requested completion with explicit builder attribution; no repeated host attempts or full-CI interference followed.

The startup source connects each socket, holds the client for one second, and checks the PID before reporting `HELD_OK`; it does not accept a socket pathname alone. This is not a filesystem I/O probe or a guarantee against every zombie/liveness race. The subsequent actual guest test is the stronger evidence. Source runs that test only after startup status 0, captures Nix status directly, writes `VM_STATUS`, and exits with it. The outer runner returns the container status; cleanup's ignored kill/wait failures do not replace the captured test status. The 1500s VM timeout is inside the container; the host watchdog bounds the whole run at 2400s. Thus the packet's literal “host-enforced 1500s” wording is not the implementation, though both bounds are finite. This distinction does not invalidate a reported normal completion.

The builder's `ci-allshare-20261203.md` reports installed virtiofsd SHA-256 `b46a452f284353694b16406e5238c80e6ba95f33a8f1a5cb14ad10914b7de4e7`, launcher derivation `653ql5mjkfdkzbzw97zrr1d6b7k71q38-run-virtiofsd-qemu-1.0.drv`, three held sockets, startup 0, container 0, and VM 0 at `2026-12-03T07:56:06Z`. It reports ten guest subtests: carrier-less TAP, host forwarding, guest isolation, spoofed reply, registration user, IPv4-only uplink, locked-memory budget, cache drop, memory kill, and storage across restart. The retained runner-test source contains actual guest assertions, but this reviewer did not observe their execution or compare the remote test script.

Reported retained log hashes, **not independently rehashed in this review**:

| Log | Builder-reported SHA-256 |
|---|---|
| launcher | `d50b0f7fffa70f4a0b27c781e1a013fc08e0f64676d4fce310d808796a6b7478` |
| startup | `c493afbedaf818401776f91dbe4a7111b392663a759ce307c77c07e90cd86957` |
| VM | `95d06ed0c431c857e459d2e1f4cc7228732a5c8e6ac04ea2c71007f8842cc3c6` |
| first stop: two outputs | `f719c04c48145293e0f58d77efc60bc46a91f8a6983f4dadc5e638a588a06610` |
| second stop: two subprocess calls | `14855ab9566aa344bca0454ddeecca9f972b65629a503cea9d8675115a2197de` |

Future evidence completion can fetch these exact logs and the installed launcher without a new build or rerun, rehash them, evaluate installed argv, and match actual guest assertion completion and exit status. Until then, the builder's runtime claims remain attributed rather than independently accepted.

The unpatched base kernel-modules derivation remains unexecuted; patched success does not fill that boundary. Historical worklet ECONNREFUSED remains unexplained despite later non-reproduction. Preserve historical ruff rejection `715642bb40c3ee070738566a67adadcc76379d6fd35191abd197fa3a80f085c8` and shared refusal `e326cc80268ce0f887ddaf6f753b5d701c9032197bf40c8c6b4af736b089a930`; their continued remote presence was not independently verified here. No full-CI acceptance, U1/U2 closure, product acceptance, or upstream publication follows from this report. Grok's separate strict full-CI grant remains untouched.
