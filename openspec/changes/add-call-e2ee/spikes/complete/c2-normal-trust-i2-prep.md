# C2 normal-trust browser rerun and I2 native handoff — prep (2026-12-02)

> **Superseded in part by mjolnir-rurh.9.9 (review c8de554b).**
> - **Fixture closure:** see `spikes/fixture/README.md`. Both roots now use the
>   materialized product carry tree 205fc771, with explicit locks and a
>   metadata gate. The `git archive … native/.moq-carry` recipe and the
>   "duplicate/carry risk" reading below are withdrawn.
> - **Native codec result:** owned, bounded, preserved (`complete/native.rs`).
> - **Run binding:** fresh run directory and nonce, owned-child checks, atomic
>   results, exact path/epoch binding (`browser/lib.sh`, `i2-cross.sh`,
>   `run.sh`, `nativeVerdict`).
> - **Firefox trust:** `ignoreHTTPSErrors` removed.
> - **Evidence:** `logs/c2-prep-r9.9.log`.


Local preparation only. No Framework job, build, browser run, Nix or
container. Evidence: `logs/c2-normal-trust-prep.log`. Accepted repairs
(`c1361949`, review `b91e20b5`) are unchanged. The browser rerun uses the
current `bridge.ts`, i.e. that repair.

## 1. Normal-trust browser rerun (product bridges, Chromium)

**Certificate.** The prebuilt keyframe `harness` hard-coded `not_after
2026-12-03`, and the reused build predates even that: it made a 1975..4096
certificate with no IP SAN. The fix is harness-only:
- `rolling_cert.rs` is new: a pure-std window from yesterday through 12 days
  ahead, 13 days in all.
- `harness.rs` `cert_pair` uses that window; the SANs were already
  `DNS:localhost` and `IP:127.0.0.1`.
- `rustc --test`: 3/3, covering leap day and month/year rollover.
- **Not compiled here.** The rcgen 0.13.2 `date_time_ymd(i32,u8,u8)`
  signature was checked against the registry source.

**Trust policy.** `browser/events.mjs` `trustPlan` is pure and unit-tested
(4/4 with `retiredAfter`):
- `TRUST=normal` allows only `serverCertificateHashes`: the certificate must
  be valid now, span ≤ 14 days, and carry a localhost/127.0.0.1 SAN.
  Otherwise the run aborts.
- Without it, a non-pinnable certificate runs labelled `BYPASS (not
  certificate validation)`, never as pinning.
- On real openssl certificates, the 13-day one pins with no flags; the
  1975..4096 one is refused.

**Reconnect criterion (driver).** The reconnect must re-accept the same epoch
with **0 additional C1 resubscribe charges** (measured from C1's counters via
`window.resubs()`) and **0 new `track_failed`**. The parent's
fresh-retire-offset check (`retiredAfter` with `retireEpoch`) is unchanged.

**Build (needs parent release of the heavy slot).** Rebuild only the harness
bin, from a `git archive` of the commit carrying this change, with a copied
target directory so `/tmp/kf-after` is not mutated:
```
git archive <commit> openspec/changes/add-edge-keyframes/harness/rust native/mjolnir_relay native/vendor native/.moq-carry | tar -x -C ~/c2-proof/src
cp -a --reflink=auto /tmp/kf-after ~/c2-proof/kf-target
cd ~/c2-proof/src/openspec/changes/add-edge-keyframes/harness/rust && CARGO_TARGET_DIR=~/c2-proof/kf-target cargo build --locked --bin harness
```
**Risk to decide first.** `native/mjolnir_relay` now resolves moq through the
`.moq-carry` path tree, unlike when `kf-after` was built. The harness crate
pins moq by git rev. This graph may recompile the carry crates or fail on
duplicate moq crates; the harness's own `check-harness-patch.sh` checks that
invariant. If it does, the alternative is rebuilding at the revision that
produced `kf-after`, plus only this certificate patch. That revision is not
recorded on the Framework.

No prebuilt product `mjolnir-relay` has a provable source identity:
`/tmp/mj13-*` builds carry no git metadata. Running one also needs root-owned
key files and starts Iroh. Not proposed.

**Run.**
```
TRUST=normal HARNESS=<rebuilt harness> P=/tmp/mjC2-proof clients/call-crypto/browser/run.sh control product
```
**Pass criteria:**
- `trust` = `serverCertificateHashes (normal pinned trust)`, with no bypass
  arguments;
- the plaintext control finds the markers;
- the product run passes join, late audio, TRACK_INFO difference, refresh,
  reconnect (2 accepted, same epoch, `additionalCharges` 0, `trackFailures`
  0), opaque tap (0 hits), retire (new `instance_ended` for the current
  epoch, 0 frames after), and 0 key leaks.

## 2. I2: Firefox emitted codec plus native decode

**Correction to `868a4650`.** That run's Firefox failure was **this
harness's** fault: the driver passed no certificate hash at all when the
certificate wasn't pinnable, so Firefox had no trust anchor. It is not
established as a Firefox limitation. The earlier spike run
(`logs/b5-cross-firefox.log`, Firefox 159) connected with hash pinning.

**Native reader: it exists.**
- It is the spike test `rust/tests/complete_cross.rs` with
  `complete/native.rs::read_and_play`.
- It discovers label `alice` (context `mjolnir-call/v1/<owner>/r1/alice`,
  secret `[17;32]`, kid 1, identical to the product page and driver).
- It drives decryption from the D4 manifest into a mirror and plays it with
  the iroh-live `RemoteBroadcast` player, which decodes H.264 only.
- Its in-process relay certificate is already rolling (now−1h .. now+7d), so
  it is pinnable.
- The harness `protected-read` is **not** usable: it has a fixed credential
  and no decode.

**Gap closed here (source only, not compiled).** `read_and_play` returned an
empty manifest and no codec. It now opens a second decrypted `catalog.json`
subscription and reports `codec:<string>` for each Hang video rendition, plus
the manifest names. These land in `native-read-browser.json`.

**Gap that remains.** No `complete_cross` binary exists on the Framework.
**Build (needs a parent grant).**
```
cd openspec/changes/add-call-e2ee/spikes/rust
cargo test --features native-media --test complete_cross --no-run
```
This is iroh-live media (ffmpeg/openh264 class dependencies), a broad build;
the README defaults `CARGO_TARGET_DIR` to the shared
`native/mjolnir_relay/target`.

**Run** (`browser/i2-cross.sh`, normal trust enforced):
```
CROSS=<binary> PWFF=$HOME/work/WorldTree/Dreamball clients/call-crypto/browser/i2-cross.sh
```
- The Firefox build is 148.0.2 = `firefox-1511`, matched by Playwright 1.59.1
  there.
- The driver mode `i2native` passes only if the NATIVE result has ≥ 10
  decoded frames and a non-empty `codec:` list from the decrypted catalog.
- Browser reception or a catalog alone does not count.

## 3. C5 coverage map (prep only; no run)

| Row | Status |
|---|---|
| Key exhaustion: publisher invocation/byte, reader replay, probe re-announce | covered: lowered harness K1–K4 (accepted) |
| Frame-index tamper | covered: P07 (renumber → authentication), P02 resume, B05 |
| Kid tamper | **missing**: wrong-kid credential reading a real publication. Repro shape: B04 with `kid: 2` |
| Epoch tamper (relabel / forged greater epoch) | covered: B04 (aliased forged greater epoch → bar), V8 |
| Replayed older group with current timestamps; duplicate groups; high unauthenticated group; continued frames in the current group | C1 tracker rows plus B05/W2; **no bridge-level row** for a high unauthenticated group |
| Both shared-vector suites in browsers; Rust repeat | **missing**: release check, needs the browser/native fixture |

Impairment (120 ms), C3 and C4 remain separate.

## Parent runner-boundary repair after dda7d554 (2026-12-02)

`wait_page` now uses an overall deadline and caps every curl connection/request
at the smaller of one second and its remaining budget. It rechecks the owned
server after a successful response. Requested TERM teardown refuses an already
exited server rather than accepting its earlier zero status.

EXIT cleanup gives owned children one shared two-second TERM grace, then sends
KILL to survivors and allows one further second. It reaps exited children and
never blocks waiting on a still-live process after KILL (an uninterruptible
syscall cannot be guaranteed to exit). Such a survivor is reported and cannot
make a successful run pass. The original nonzero failure status is preserved.
Explicitly reaped children are removed from ownership to avoid signalling a
later reuse of their PID.

`browser/lifecycle.test.py` uses a real TCP peer that accepts but never responds,
a TERM-resistant child, and an already-exited-zero page-server stand-in.
These are local lifecycle probes, not browser/media runs. The prior dependency
and codec source acceptance is unchanged; Rust remains uncompiled.

Final local results: lifecycle probes 3/3, existing mocked runner 11/11,
Python/shell syntax and whitespace checks pass. Logs: c2-lifecycle-boundary.log
and c2-runner-boundary.log. The lifecycle probes are now in scripts/test.sh.
Two development failures are not passes: an empty readiness file in the first
probe setup was correctly refused, and an early cleanup draft inherited shell
errexit, allowing a failed liveness check to interrupt cleanup. The final trap
disables errexit locally and always returns the saved original failure status.
No browser or compiler run occurred. Fresh narrow review remains owed.
