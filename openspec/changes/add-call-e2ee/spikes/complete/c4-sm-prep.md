# C4 S-M preparation: can the relay-hop measurement run on this Mac?

Date: 2026-12-26. Scope: preparation for slice S-M of [`proposal-2026-12-26-c4-rekey-r2.md`](../../proposal-2026-12-26-c4-rekey-r2.md) §7, under findings 9, 11 and 12 of [the round 2 advise](../../reviews/2026-12-26-c4-rekey-r2-architecture-advise.md). Nothing here is a scored result. No product file, `native/` file, lockfile or vendored file changed.

## Answer

1. **Yes, on macOS.** The relay harness builds and runs on loopback. The pin's JS client connects to it as publisher and as reader over real WebTransport, in Brave (Chromium) and in stock Firefox. The native client works too.
2. **The relay's stock debug log already shows most of finding 11**: every SUBSCRIBE and FETCH stream at both hops, with a connection id, including a FETCH the relay later abandons. No patch is needed for request totals.
3. **It does not show the part that decides A1 and A3**: when the relay processes an upstream `SUBSCRIBE_START`, when it opens the first upstream group, who caused a fill, upstream updates, or how a successful fetch or a subscription ended. §4 proposes eight log points for that. Until they exist there is no two-hop eligibility.
4. **The START race is real over this relay.** With nothing held, the first group was handled before `SUBSCRIBE_START` in 3 of 4 cold Brave joins. Each of those walked every key to 0, and the relay passed every FETCH upstream. In the fourth, and in the one Firefox join, START came first and there was no FETCH. This is six exploratory sessions, not a rate.

## 1. What was built

| Item | Value |
|---|---|
| Mjolnir revision | `fc8f9637d67257f1c715610ae9f5925811e18213` |
| Trees | `native/mjolnir_relay` `a88ae8639fac8ff5472636856873d504f56e52c0`, `native/vendor` `3a758ccae617c8c58c515e8f2d6ab54ccd5231c2`, harness `f12257fb180be51a1dc6ce3c8db1d7793f8983cf` |
| moq base | `4a6f522483168ace392718d68b58a402533c897d` |
| `carry/runtime.patch` | sha256 `0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070`, tree `414417c3c6e3499ff972e57ca99579f5d074ba0a` |
| `carry/runtime-setup-account.patch` | sha256 `2551387c7fc5d42a786b881426a58dc6d1c88287098e5be4f844a951b5ec4e66`, tree `205fc771098e7e2a73aac400d9466a9f7c6adf61` |
| Vendored moq-webrtc patch | sha256 `bceb9c2d8f769076ca7795e35dc65258e5e500c11659ad2af3d605ecbe4f4483` |
| Harness manifest and lock | `e79756f018d747b077f63a05f469f61a7c278c4ddff92b68dc6aa8bcaecafc44`, `93754fa098c61e24b4cf37f06e1dfa40e761245dee73e9982eda8fccb9693efb`; both equal the values in [`fixture/README.md`](../fixture/README.md) and were unchanged by the build |
| Toolchain | rustc and cargo 1.96.0 (`ac68faa20`), `aarch64-apple-darwin`, `dev` profile |
| Binary | `harness`, 127 270 856 bytes, sha256 `f89697ddb89d54a8685684cf5bd059e0d1f9c7c59f286d9eba6a399ec2c7eda6` |

- **How.** `git archive` of the three trees into a scratch mirror, `moq-carry.sh` there with `MOQ_GIT` set to the local pinned checkout (every gate passed), then `cargo build --locked --offline --bin harness` with the shared `CARGO_TARGET_DIR`. The compile took 62 s.
- **Local crate sources.** 441 of the 606 locked registry archives had been pruned from this Mac's cargo cache, so the first offline build stopped at `aho-corasick`. All 606 were still unpacked in `~/.cargo/registry/src`. A scratch directory source over copies of them, carrying the lock's checksums, let the build run with no download. **Limit:** cargo did not re-hash those unpacked files against the lock. For a scored run, fetch the archives with `cargo fetch --locked` and build again.
- **Not reproducible by hash across machines.** A `dev` binary embeds paths. Record the hash of the binary used, and rebuild from the same mirror path to compare.
- **The unknown-start line is in the built tree.** `rs/moq-net/src/model/track/miss.rs:999`, `let start = state.start.key().unwrap_or(0);`. The file is byte-identical to the pin (sha256 `22cf3553…1ea8d`); the carry does not touch it. The same file's lines 1000 to 1010 remove no prefix in that case. That it causes a walk at the relay is still a source reading.

## 2. What ran

Loopback only: `lsof` showed one socket, UDP on `127.0.0.1`. Tokens were minted from a key made for each run and deleted after it. Every process was stopped and nothing was left listening.

**Native.** `harness publish` (ffmpeg H.264 and Opus at 1 s groups) to the relay, then `harness catalog` and two `harness frames` readers for 4 s. Video 5 groups, 134 frames. Audio 5 groups, 220 frames. All four sessions negotiated `moq-lite-06`. An earlier identical run gave 5 groups each with 136 and 223 frames.

**Pinned JS in a browser.** One page bundled from `clients/call-crypto/node_modules/@moq` (the locked tree), served on `127.0.0.1`, relay certificate pinned by `serverCertificateHashes`, WebSocket off, `moq-lite-06`. The publisher wrote a millisecond track with keys 300, 1300, 2300 and so on, one per second, max age 30 s. The reader used the product's setting, oldest start and 60 s. These are bare tracks, not the product bridges. Brave 158.1.100.62 (Chromium 158.0.8127.108), Firefox 161.0.1.

| Session | Browser | Handled first at the reader | FETCH sent by reader | Received by relay | Opened by relay | Received by publisher |
|---|---|---|---|---|---|---|
| 1, cold | Brave | group 1300 | 1299 | 1299 | 1299 | 1299 |
| 2, cold | Brave | START | 0 | 0 | 0 | 0 |
| 3, cold | Brave | group 1300 | 1299 | 1299 | 1299 | 1299 |
| 4, cold, START held 300 ms at the reader | Brave | group 1300 | 1299 | 1299 | 1299 | 1299 |
| 5, two readers, natural | Brave | cold: group 1300; second reader: START | 1299 and 0 | 1299 | 1299 | 1299 |
| 6, cold | Firefox | START | 0 | 0 | 0 | 0 |

- **The walk.** 1299 down to 301, then 299 down to 0, each key once, newest first, all refused `not found`. Key 300 was delivered, so it was not asked.
- **START named 300 while the first group handled was 1300.** "First received key" therefore needs a definition for each hop (§5.3).
- **Two readers shared one upstream SUBSCRIBE.** The walk belonged to the first alone. Subtracting key sets would not show that.
- **Session 4 shows why receipt time is not enough.** START was decoded before the group and still lost, because it was handled later.
- **Limits.** One track, loopback, no loss, debug logging on. In every session the relay opened as many fetches as it was asked for, so no walk of the relay's own was seen. The order at the relay's upstream side was not visible, so A3 is untouched.

## 3. What the relay reports today

Run it with `RUST_LOG=warn,moq_relay=info,moq_net=debug`. `moq_relay=info` turns on the `conn{id= remote= session=}` span (`moq-relay/src/connection.rs:242`), which puts a connection id on every line. Without it, lines from different sessions cannot be told apart. Paths are in the carry tree, under `rs/moq-net/src/lite/`.

| Question | Upstream, relay to publisher (`subscriber.rs`) | Downstream, reader to relay (`publisher.rs`) |
|---|---|---|
| SUBSCRIBE opened | `subscribe started` id, broadcast, track (11091). Logged when registered, before the stream opens. **No range or budget** | `subscribed started` with the whole request: id, ranges, `max_delay` (1894) |
| SUBSCRIBE_UPDATE | **Nothing** (`buffer_update`, 11209) | **Nothing** |
| START processed | **Nothing** (`apply_response`, 12510; state set at 12599) | **Nothing** when sent (5681) |
| Group accepted | **Nothing** on success; `group error` on failure (1719) | `serving group` subscribe, key (5713); `finished group` key only |
| FETCH opened | `fetch started` broadcast, track, group, once the stream opens (13402) | `fetch started` with the whole request (1894) |
| FETCH refused or cancelled | `fetch refused`, `fetch not served`, `fetch abandoned`: track and group (13371, 13537, 13562, 13597) | `fetch error` or `fetch cancelled`: broadcast and track, **no group** |
| FETCH succeeded | **Nothing** | `fetch complete`, no group |
| Cause of a FETCH | **Nothing** | Not applicable |
| Subscription ended | `subscribe canceled (idle)` track only (10950); `subscribe complete`, `subscribe error`, `track released (idle)` | `subscribed complete` or `cancelled`, no id |

**Order in the log.** Lines come out in the order the code runs. That order means something only where a line sits at the state change. The two events that matter most, START processed and first group opened, run in different tasks and have no line at all.

**Cancellations.** An upstream FETCH withdrawn after its stream opened is visible. In the first native run a reader's FETCH for audio group 6 000 000 was opened upstream and abandoned 0.8 ms later, and the publisher logged both the start and the cancel. One withdrawn while still waiting for a stream logs `fetch abandoned` with no `fetch started`, so it can be told apart, but only by pairing.

**Other sources.** The counters in `moq-net/src/stats.rs` count requests in the model, once per coalesced fetch. They do not count streams opened, so they cannot replace the log.

**Can be done with the stock log:** SUBSCRIBE and FETCH opens at both hops, refusals and cancellations, for each connection and track. **Cannot:** natural START order upstream, prefix against interior gap, a relay's own miss against a forwarded FETCH, the effective budget sent upstream except as the publisher receives it, and proof that no work is outstanding.

## 4. Proposed instrumentation (a proposal, nothing patched)

One patch over the materialized `.moq-carry` in the disposable mirror, applied after `moq-carry.sh` has verified the tree. The product carry and its gates stay as they are. Record the patch hash, the resulting tree and the binary hash beside every result.

Each point writes one line with target `hop` and these common fields:

- `seq`, from one process-wide `AtomicU64` taken at the state change, under the same lock where there is one. The order of two events is then not inferred from timestamps.
- The connection id comes from the existing span.
- `sub` is the wire subscribe id, which both endpoints also see. A FETCH has no wire id, so `req` is a process-wide ordinal. The analyzer matches it to an endpoint by broadcast, track, group and occurrence.

| # | File, function | Log |
|---|---|---|
| 1 | `lite/subscriber.rs`, `Establish::poll`, after the flush at 11289 | `up_sub_open` sub, broadcast, track, ranges, `max_delay` |
| 2 | `lite/subscriber.rs`, `buffer_update` (11209) | `up_sub_update` sub, ranges, `max_delay` |
| 3 | `lite/subscriber.rs`, `apply_response`, `Start` arm, after `start_resolved` (12637) | `up_start` sub, resolved start, whether a group was already open |
| 4 | `lite/subscriber.rs`, `TrackEntry::open`, after `create_group_at` (424) | `up_group` sub, key, new or duplicate or refused, whether START was already processed |
| 5 | `lite/subscriber.rs`, `FillServeRun::new` (13175) | `up_fill` range and cause: `fill.is_fetch()` (`model/track/fill.rs:972`) separates a forwarded FETCH from the relay's own miss |
| 6 | `lite/subscriber.rs`, `FetchServeRun` (13275 to 13620) | `up_fetch` req, group and state: created, opened (13402), refused, not served, abandoned, complete, dropped. The existing `Drop` (13293) covers the last |
| 7 | `lite/subscriber.rs`, at the idle cancel (10950), `Establish::abort` (11310), and the three `ServeEnd` arms (11840, 11850, 11870) | `up_sub_end` sub, reason, fetches still open |
| 8 | `lite/publisher.rs`, `RequestState` started, complete, cancelled and error (1822 to 1894), and `resolve` (5681) | `down_req` req, sub or group, state; `down_start` sub, start |

- **Smallest set.** Points 3, 4, 5 and 6 answer A1 and A3. All eight are needed before a two-hop pass can be claimed, because 1, 2 and 7 give the effective budget, the updates and zero outstanding work.
- **Allow-list.** The analyzer keeps `hop` lines only. No request debug output, URL or token is stored.
- **One fault hook, separate patch.** The reset between relay and reader (H-L c) needs the relay to reset one named downstream group after its first frame, in `lite/publisher.rs` at `serve` (5713), from a run-time setting that is off by default. A reader that cancels its own stream is a local cancel, not a loss.
- **Not covered.** Point 5's cause is read when the fill starts. If a FETCH later joins a miss, the pair counts as a miss. The analyzer reports such fills as shared.

## 5. Clients on this Mac

| Client | Runs here | Records | Cannot |
|---|---|---|---|
| Pinned JS in Brave | Yes, both roles, headless, with a temporary profile | By wrapping the pin's prototypes, as S0 did: SUBSCRIBE, UPDATE and FETCH sent; START decoded and START released; groups received and delivered; at the publisher, SUBSCRIBE and FETCH received. Can hold START or groups, and reset a group stream at the publisher | Google Chrome is not installed. Brave is a Chromium build, so label results Brave |
| Pinned JS in stock Firefox | Yes, both roles, headless over WebDriver BiDi (`playwright-core` 1.61.1, channel `moz-firefox`) | The same | Playwright's own Firefox build is not installed here |
| Pinned JS in Node 26.3.0 or Bun 1.3.14 | **Not over QUIC.** Neither has `WebTransport`, and this Node has no `node:quic` | The in-memory transport, as in S0 | The pin's WebSocket fallback would connect if the harness enabled it, but it carries all streams over one ordered connection. The race would not be the same, so it must not stand in for QUIC |
| Native `harness publish`, `frames`, `catalog`, `export` | Yes | The same debug lines as the relay, on both ends | `frames` subscribes with the default budget of 0. `export` can raise the budget (`EXPORT_MAX_DELAY`) but not choose a range. No holds or named start |
| Native `iroh-*` examples in `native/mjolnir_relay` | Not built | Not needed: they use Iroh, not the page's WebTransport | |

The product page and bridges were not run here. The page's media needs a camera or a synthetic source, and `browser/main.ts` already has one. Safari was not tried.

## 6. Matrix sketch (proposal for review)

Answers finding 12. Freeze it as a data file with one row per cell before the first scored run. A cell id is `group-plan-condition`, for example `H-J-A-CB`.

### 6.1 Terms

**Plans.** Every run carries four tracks: manifest, catalog, video (µs) and audio (µs). Classes are therefore not a separate dimension.

| Id | Reader | Publisher |
|---|---|---|
| A | Oldest start, 60 s: today's setting, the failing control | Today's `createGroup` |
| B | Live edge, 60 s | As A |
| C | Live edge; media 250 ms, catalog and manifest 0 | Media `appendGroup` with declared gaps and max age 250 ms; catalog max age 0 |
| D | Live edge, 0 on every class | As C, with max age 0 on every class |
| E | As C, opened at 0 and widened to 250 ms by UPDATE after START | As C |
| C− | As C | As C, without declared gaps |
| Cn | As C, with a named time start at the mark group on resume | As C |

**START order.** N: natural, recorded. F: START forced first at both hops. R: held at the reader until its first group is delivered. U: held at the publisher until the relay logs `up_group`. B: R and U together. Holds are released by an observed event, never by a delay.

**Relay cache.** C: cold, no earlier subscriber. I: idle, one reader received at least two groups and left 5 to 20 s ago, inside the relay's 30 s linger. W: warm, another reader has been receiving for more than 35 s.

### 6.2 Cells

| Group | Enumeration | Cells |
|---|---|---|
| **H-J** join, two publishers with first keys tenfold apart | Plans A, C × {CN CF CR CU CB, IN IF IR IU IB, WN WF WR} = 26. Plans B, D, E × {CR CU CB IU} = 12 | 38 |
| **H-G** new generation | Plans A, C × {N F R U B} × old subscription {open, closed} = 20. Plan D × B × {open, closed} = 2 | 22 |
| **H-Q** quiet, two groups before it, then resumed | Plans A, B, C, D × {40 s, 120 s}, START forced first | 8 |
| **H-L** loss, one video and one audio group | Plans A, B, C, C−, D × {a publisher aborts before the first frame, b reset between publisher and relay after the first frame, c reset between relay and reader after the first frame}, F | 15 |
| **H-R** resume in mid-group | Plan Cn × {F R U B} × {no newer group, newer group cached} = 8. Plan A × {F B} × the same two = 4. Plan C × F × the same two = 2 | 14 |
| **H-E** end with the reader still subscribed | Plans A, C × {finish, abort} × {F, B}. A with B has a walk in progress | 8 |
| **H-D** late group, delivered after its successor | Plans B, C, D × {held between publisher and relay, between relay and reader} × {60 ms late, inside the window; 200 ms late, outside it} | 12 |
| **H-S** lossless steady flow, 60 s | Plans A, C × {1 reader, 2 readers}, F | 4 |
| **Total** | | **121** |

| Block | Runs |
|---|---|
| Primary: 121 cells × seeds 1, 2, 3, in Brave | 363 |
| Firefox: plans A and C × {J-CF, J-CB, G-B open, Q 40 s, L a, R-B newer cached, E finish-B, D 60 ms at the first hop} × seed 1. For A and C the resume row uses each plan's own resume setting (A, Cn) | 16 |
| Native: {native publisher to JS reader, JS publisher to native reader} × join, cold, natural × 3 | 6 |
| Unpatched relay: H-J-A-CB × 3, compared with the instrumented run at both endpoints | 3 |
| Prevalence: H-J-A-CN × 20 in each browser. Descriptive, no pass rule | 40 |
| **Total** | **428** |

The observation windows in 6.3 add up to about 3.8 hours, before setup and drain.

**Excluded, with the reason.** W with U or B: a warm join opens no upstream subscription, so there is nothing to hold. B, D and E outside the rows above: they are judged only where they differ from C. H-Q, H-L, H-D and H-S with START late: the prefix walk would mix with the count under test. Native in other groups: no range, budget or hold control. A mixed final plan is **not** in this total. After S-B it runs again with no substitution, as S-X's own frozen list.

### 6.3 Rules for every run

- **Windows.** J, G, R, E, D: 20 s after the injection. S: 60 s. Q: the quiet time plus 20 s. L: 75 s, because P5 shows a 60 s budget defers the burst.
- **Drain.** At most 45 s until every opened request has a logged end at both hops and none is outstanding. Then an explicit close, and 5 s in which nothing new may open. A run that does not drain fails.
- **Receipts.** Each injection needs its own: START and first group in the intended `seq` order at the intended hop; the cache state; both groups before a quiet period; each lost key and a later delivered key; the equal group resumed at the next frame index; the late group's arrival at the authentication gate. A missing receipt makes the run **inconclusive**. It is neither a pass nor a zero.
- **First received key.** At the reader, the key of the first group delivered to the bridge. At the relay, the key of the first `up_group` on that subscription. Also record the START key, the first served and the first authenticated.
- **Counting.** Every FETCH opened counts once, on the connection it was opened on. A shared upstream request counts once upstream. Everything from commit to the end of drain is charged. Causes: prefix, interior gap, resume, after end, relay's own miss, unknown. **Unknown counts against the ceiling.**
- **Ceilings**, unchanged from proposal §8.1: 0 prefix, 0 steady, 2 per injected loss, 0 or 2 per quiet resumption by class, 0 after end. The number of losses and resumptions comes from the script, never from retries. At most one SUBSCRIBE per track, generation and scripted resume at each hop.
- **Progress** is judged by the cell: E ends, D's plan D drops, and a muted interval is quiet. No single rule for all cells.
- **A repeat** is a new matrix run with a new id, reported beside the first.

### 6.4 Sensitivity controls

A group's result is void unless its control fires in all three seeds.

| Mechanism | Control cell | Must show |
|---|---|---|
| Prefix walk at the reader hop | H-J-A-CR, H-G-A-R | At least 100 prefix FETCH opened by the reader and by the relay |
| Interior gap after a loss | H-L-A, H-L-C− | More than 2 FETCH for the lost key's gap |
| Quiet track | H-Q-A, H-Q-B | A burst after the resumption |
| Work after an end | H-E-A with B | A walk open when the end is injected |
| Equal group on resume | H-R-C, newer cached | The equal group is **not** resumed |
| Late delivery | H-D-D, 60 ms | The late group is **not** delivered |
| Steady flow | H-S-A | Groups delivered on every track, with one scripted FETCH counted at both hops |

There is no control that must fire for a walk the relay starts itself. H-J-A-CU is the test of A3. If it shows none, that is a finding only when its receipt proves the relay opened the group before it processed START.

The thresholds for H-L-C− and H-Q-B come from in-process results (P5, Q1). If a control does not fire over the relay, the mechanism differs there and the group returns for review.

## 7. Before S-M can start

1. Review and freeze §4 and §6.
2. `cargo fetch --locked` for the harness, then rebuild and record the hash.
3. Write the fixture under `spikes/fixture/c4-hop/`: bridge page, holds, analyzer, matrix file.
4. Decide whether Brave may stand for Chromium, or install a Chromium build. This Mac has no Playwright browsers.
