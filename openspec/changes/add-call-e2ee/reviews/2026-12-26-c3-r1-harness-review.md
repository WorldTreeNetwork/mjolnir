**SEND-BACK — C3 R1.** Keep the December 15 execution evidence. Both named processors ran on both pages in both engines. Firefox ran the capture Worker's top level. Chromium never demonstrated Worker execution. The green exit also admits missing cases, alternative URLs and missing failure signals. It cannot close the requested gate.

Independent source and receipt review of `d53c8616`, `cb6317fd`, `f043050c` and all four runs. Line references use the run revision `f043050c` for [the packet](../proposal-2026-12-07-c3-runtime-packet.md), [driver](../../../../clients/call-crypto/browser/r1-exec.mjs), [runner](../../../../scripts/c3/r1-browser-exec.sh) and [hold](../../../../test/mjolnir/call_ingress_gateway_test.exs). Below, run names complete `clients/call-crypto/logs/c3-runtime/2026-12-15-r1-…`. C and F mean `pass/r1-chromium.json` and `pass/r1-firefox.json`. MoQ paths are under `js/` at the locally inspected Git pin `4a6f522483168ace392718d68b58a402533c897d` from `clients/call-crypto/logs/c3-repair/f4-refresh/producer/artifact-provenance.json:8–10,104–111`.

### 1. P1 — Zero failures can omit the Worker and entire required cases

`r1-exec.mjs:124–164,318–342,410,439–441,465,482–488` counts only literal false as failure. Missing realm data fails P1, but an absent Worker wrapper or zero matching constructors yields a NOTE and a passing empty “other” list. No negative hit, unchanged policy or failed startup can also be NOTE. `r1-browser-exec.sh:68,270–282` accepts a browser subset. Even a labelled BYPASS or PREF connection passes the relay row (`r1-exec.mjs:301–315`). No NOTE was added to the PASS count. None blocks rc=0.

C:163–173,238–248,283–285,386–419,474–479 shows exactly this coverage hole for the Worker and all three Worker negatives. The main-thread path in MoQ `publish/src/video/processor.ts:14–25` explains it. F:163–180,245–262 has one ready per party with supported=false. MoQ `publish/src/video/capture-worker.ts:42,63–82` posts ready at top level and frames only in the loop. Firefox uses the video polyfill (F:28,48). Neither browser proved a Worker frame loop. The final `pass/README.md:34–41` discloses this.

**Repair.** Require both browser results, normal trust, installed hooks and an explicit list of exercised cases for acceptance. Retain diagnostic modes separately. Add a labelled Chromium probe using the actual hosted Worker under the same served policy, including its negatives, or leave that cell open. A forced probe cannot establish natural page selection. Require frames only when the Worker reports support.

### 2. P1 — “No other URL” admits real alternative attempts

`r1-exec.mjs:291–292,330–339,349–367,399–418` recognizes any path ending in any of three basenames. The proxy also mutates every matching suffix. I evaluated the unmodified predicates in memory with two rejected loads, one at the build path and one at `/another/render-worklet.js`, both seen by the proxy. The no-other-URL row passed. A different origin with the same basename also gets through the hook filter. Render uses two pages but reads only host hooks. C:448–472 and F:454–478 show one host rejection even where there were two hits. Neither CSP case even computes `tried` (`r1-exec.mjs:425–473`). This leaves `pass/README.md:29–32`, `r3/README.md:61–64` and `relay-ca/README.md:24–27` too broad.

Delivery is a separate verified Node GET of the first host pathname at the original gateway, with two of three sufficient. It drops the supplied origin. The right paths, MIME and digests appear at C:279–303 and F:287–315. The earlier Firefox delivery PASS even lacks render (`relay-public/r1-firefox.json:273–297`). “Every request” can pass with no events, explicitly skips blob/data and misses worklet traffic by design (driver:36–38). C:312–316 counts zero relay sessions, F:324–328 two.

**Repair.** Resolve against each page, require the exact origin, build path and file for that API, and reject extra targets including queries, blobs and cross-file substitutions. Save sanitized attempts per participating page through a defined terminal observation window in every negative. Mutate only the exact target. Require the expected delivery set and scope the request claim to observed traffic.

### 3. P2 — Negative PASS can mean missing observations or timeout

`r1-exec.mjs:164,220–241,260–263,405–418,436–441` turns evaluation failure into null, returns the last attribute on timeout, and samples media before the extra sleep. With one proxy hit, null hooks and `video_starting`, the actual Worker predicate returned true in isolation. Empty `every` and anything except `video_live` suffice. An unrelated worker-src violation plus an empty Worker list also passes the CSP predicate. The actual Firefox records (F:398–426,480–497) are stronger. Each case has a Worker error, no ready and `video_unavailable`, and the violation names the right URL.

Worklet rows require nonempty rejected promises and zero successful matching host nodes. They record no required page error. C:422–472 and F:428–478 show AbortError, `audio_idle` on broken capture and `audio_live` on broken render. Idle is the initial attempt state (`clients/call-crypto/call/media-state.ts:184–195`), live describes local publishing (`call/session.ts:731–748`). Neither establishes a receive failure code. Wrong-type preserves whatever upstream status/body arrived (driver:102–111,402). Packet:170–174 asks for a 404 error code.

**Repair.** Fail unreadable hooks and expired waits. Require the attempted target, an actual error or throw, exact blocked URI where reported, and fresh terminal media state. Check upstream 200 and expected bytes before changing MIME. Assert the agreed per-path failure code, distinguishing browser rejection from page state. Keep missing page error evidence open.

### 4. P2 — CSP refusal is credible for capture only. Reporting is a separate observation

Compare `relay-public/r1-chromium.json:474–483` with C:481–497 and F:499–522. The old assertion failed on reporting despite rejection. The new test changes script-src on the shell, reaches startup, observes a real rejection and counts zero matching proxy requests in a fresh profile (`r1-exec.mjs:177–197,446–473`). This strengthens the pre-network refusal evidence while dropping the report requirement. Firefox also names the blocked capture URL. Chromium's generic AbortError alone cannot isolate CSP. The unaltered control requires two frame thresholds and both host processors, but checks only zero alterations and records aggregate traffic (C:362–384, F:374–396, driver:388–397). It never requires that the target crossed the proxy. The solo case cannot exercise render. Packet:173–174 still requires a violation for worker-src removal, a different case.

The empty event, console and Audits rows (C:175–179,250–277, F:188–192,270–285) mean no matching observations. Contrary to driver:210–213,346–348, Audits has no demonstrated worklet sensitivity. The negative filters issues by directive and basename before saving them. Even “nowhere” means only those filters. The positive console regex at driver:344 misses the actual hyphenated Firefox message at F:519, verified against that string. Collection at driver:203–204 also filters levels and truncates.

**Repair.** Require the same exact module request and successful execution in the allowed control, then rejection, zero requests, zero nodes and no alternate attempt in the denied case. Exercise render separately with capture allowed. Keep the Worker violation mandatory. Capture and check the actual positive shell CSP, use the same tested console matcher in both directions and label uncalibrated Audits silence diagnostic.

### 5. P2 — P2 omits render attachment and overstates video decode

`r1-exec.mjs:267–290,316–317,371–379` uses the correct opposite labels, requires each count above ten and checks both local capture codes. A timeout below threshold cannot pass those positives. P2 compares the same booleans and codes, so two equally failed passes can agree. Its host-only absence check also accepts evaluation failure. C:82–114,318–360 and F:82–114,330–372 really are live on both sides. But `clients/call-crypto/page/app.ts:249–256` separates receive from capture, and `page/ports.ts:264–289` takes frames from MoQ `watch/src/video/decoder.ts:663–677`, which increments on accepted ingress before decode. One threshold sample establishes neither continuing progress nor decoded output. No P2 field measures remote audio attachment as required by packet:164–168.

**Repair.** Require successful absence reads and independently passing controls on both pages. Sample counter growth, label it ingress unless measuring decoder output, and add an independent render-attachment signal. An API availability flag alone is insufficient.

### 6. P3 — The null sink qualifies the Firefox result

`r1-browser-exec.sh:201–240,274–279` starts private audio services, disables hardware monitors and checks one sink. Local `pass/r1-run.log:1–4` names r1-null. The public runs have matching page manifests (`relay-public/r1-receipt.txt:6–7`, `pass/r1-receipt.txt:7–8`). Before the sink, Firefox resolved capture but built no node and never loaded render (`relay-public/r1-firefox.json:85–151,437–473`). MoQ `publish/src/audio/capture.ts:203–219,235–258` gates construction on a running graph. The results fit a missing audio backend. They do not measure context state or establish the exclusive cause asserted at `pass/README.md:14–18`. A stuck idle state or failed recovery without output could be hidden. No physical device or audible playout was tested.

**Repair.** Qualify the result as synthetic media with output available. Keep a separate no-output control recording context state, bounded failure and recovery before claiming graceful behavior there.

### 7. P2 — Preserve reproducible receipts for the actual stack

`.gitignore:34` excludes all twelve local logs. Only 17 files in the four directories are tracked. The raw exit codes below are verifiable in the main checkout only. `r3/README.md:4–5,20–31` overstates log retention and endings. Hold logs end in ExUnit results and relay tails in shutdown text. `r3/gateway-build-receipt.txt:1–11` has a release hash but two empty test hashes and no Rust versions. `r1-browser-exec.sh:93–103,164–180,274` checks the supplied receipt and expected harness hash, records versions and sets a browser path without hashing it (packet:176–178,200–206,276–281).

The C2 baseline is documented at `openspec/changes/add-call-e2ee/spikes/fixture/run-2026-12-02/README.md:8–28`. Comparing `cea7541d` to `cb6317fd` across the Rust harness, `native/mjolnir_relay` and vendored moq-webrtc gives only nine added lines in `openspec/changes/add-edge-keyframes/harness/rust/src/bin/harness.rs:5,24–32`. Supplying both paths selects the external pair. Supplying neither keeps self-minting. Supplying only one panics. Listener, admission, minting of tokens and relay loop are unchanged (lines 33–46,56–105). The insecure Rust client at 49–54 is separate from browser dialing. `pass/r1-receipt.txt:1–3,13` identifies `b6fcba5d180fdd98ce3975750e8c1dfe6b9a40a5a1b42df7168a8f5ccd63d5d5`, distinct from `r3/r1-receipt.txt:2`'s `a13cb714…c9d15`. No patched build receipt binds those bytes to that diff, carry tree, toolchain or invocation. I could not rehash the executable or certify binary equivalence.

**Repair.** Retain sanitized run/hold outputs under tracked names, hash the browser installation and record the patched build inputs, command and output digest. Fill the missing R3 fields. Keep the historical gateway separate from the December 26 pins at `ac4ffa8a:scripts/c3/r3-gateway-bandit.sh:22–26`.

### Final PASS audit

Every true row is counted once below. Driver P1 and P2 are test phases. The numbered headings above give review severity.

| Rows | Chromium | Firefox | What makes them pass |
|---|---:|---:|---|
| Page and relay | 2 | 2 | Actual initial state and host connection. Any successful trust mode qualifies (1). |
| Two-party DOM and capture | 2 | 2 | Both frame thresholds and positive capture codes. Decode remains unobserved (5). |
| Module, construction, process × two processors × two parties | 12 | 12 | Nonempty per-page signals. URL identity has the limits in 2. |
| CDP WebAudio | 2 | 0 | At least two engine nodes per page, without processor names (driver:205–209,341). |
| Worker ready | 0 | 2 | Constructed Worker and actual ready per page. Missing cases become notes (1). |
| No other Worker | 2 | 2 | Empty complement, including empty input in Chromium (1–2). |
| CSP events, console, Audits | 4 | 3 | Empty filtered lists, with blind spots (4). |
| Delivery and request destinations | 2 | 2 | Two real hash matches minimum. Destination filter can see nothing (2). |
| Uninstrumented controls | 2 | 2 | Null read and equal selected fields, both fallible (5). |
| Proxy control | 1 | 1 | Real host messages and bilateral counts. No guest hook or target hit required (4). |
| Worklet 404 and MIME | 4 | 4 | Mutations and host rejections required. Fallback and state gaps (2–3). |
| Worker 404, MIME and worker-src | 0 | 3 | Actual errors here, vacuous alternatives in 3. |
| Narrowed script-src | 1 | 1 | Nonempty capture rejection and no matching proxy hit (4). |
| **Total** | **34** | **36** | |

### Evidence retained

- **Execution.** Driver:119–163,197–209,318–342 requires real nonempty resolutions, named successful constructions and positive per-node messages. Waiting out driver:231–240 cannot supply missing messages. MoQ `publish/src/audio/capture-worklet.ts:13–34` and `watch/src/audio/render-worklet.ts:64–125,145` post only inside process. The page code starts the ports (MoQ `publish/src/audio/capture.ts:291–308`, `watch/src/audio/buffer.ts:438`). C:117–261 records host/guest capture 611/412 and render 76/72, plus two CDP WebAudio nodes per page. F:117–278 records 1220/944 and 176/179 with realm evidence only. CDP counts corroborate construction only. The Firefox ready checks require nonempty successful Worker instances. The third run's resolved-but-silent capture is a useful sensitivity control. No fetch or hash supplied execution credit.
- **Trust.** C and F:4–18,68–79 show a single normal connection each. Driver:166–195 imports a private page CA in fresh profiles, no relay anchor in public mode. Neither Chromium exception flag nor Firefox's third-party-root override is on that path. DNS mapping, fake media, API and autoplay settings remain. `clients/call-crypto/page/policy.mjs:123–130`, `page/call-session.ts:144–150` and MoQ `net/src/connection/connect.ts:829–862` show HTTPS, no caller pin, no HTTP fingerprint fetch and no WebSocket fallback. No disguised trust bypass found. Page and relay rows test startup and connection, not the verifier itself. Issuer and leaf hash describe configured input (runner:81–87,169–172,255–257). Neither a peer transcript nor effective system trust settings were retained. `relay-ca/README.md:18–23` cannot generalize from those two local trust failures to every local anchor.
- **Hold.** `call_ingress_gateway_test.exs:78–103,125–175,180–194,238–251,321–335,484–520` uses the staged shell and relay substitution, real TLS-to-Unix route, checked gateway identity, supervised ingress and verifying shell comparisons before ready and after stop. Runner:182–196,259–299 passes isolated settings and propagates browser and hold failures. Ready/stop remain 30/10 seconds (hold:42–43,197–234). The 2,700 s hold, 3,000 s gateway and 3,300 s namespace extend packet:104–107,220–226. Document that deviation. This is the held phase B stack. The six R3 cases ran separately (`r3/r3-run.log:361–364`).
- **Secrets.** No token, invite key, PEM private key or credential fragment found in the 17 committed files or twelve local logs. The two JWT queries contain only `[SECRET]` (`r3/r1-chromium.json:26`, `relay-ca/r1-chromium.json:27`). C:38–58 contains broadcast/track identifiers (`clients/call-crypto/bridge.ts:6,160`). `relay-public/README.md:23–41` gives locations and a hash. This is a check of these files only. Driver:69–80,274–276 redacts known whole values and runner:50–54,301–305 sanitizes paths.

**Recount.** Counted true/false/null directly in all eight result arrays, checked the summaries and matched all 284 status, phase and name rows against the local run logs. The counts and overall exits agree with `r3/README.md:29–31,49–55,75–78`, `relay-ca/README.md:3–16`, `relay-public/README.md:3–19` and `pass/README.md:1–10`. Values are PASS / FAIL / NOTE. Log lines include both browser exits, hold and overall rc.

| Run | Chromium JSON | Firefox JSON | Relay modes, Chromium / Firefox | Local r1-run.log | rc |
|---|---|---|---|---|---|
| r3 | 32 / 1 / 6 (506–510) | 1 / 1 / 0 (57–61) | BYPASS / failed including PREF | 44–51,62 | 1 |
| relay-ca | 32 / 1 / 6 (508–512) | 22 / 12 / 7 (531–535) | BYPASS / PREF | 44–45,88–90,101 | 1 |
| relay-public | 32 / 1 / 6 (485–489) | 22 / 12 / 7 (518–522) | normal / normal | 44–45,88–90,101 | 1 |
| pass | 34 / 0 / 7 (499–503) | 36 / 0 / 6 (524–528) | normal / normal | 47–48,92–94,105 | 0 |

No browser, build, remote execution, deployment, tracker change or product/harness edit. This review gives no current-gateway, production, cryptographic, real-device or whole-C3 acceptance.
