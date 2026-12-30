VERDICT: ACCEPT

## MUST-FIX

None under the stated bar. I found no reachable wrong row, loss of a published real claim without the required evidence inside C14, reversal of a published sticky reason, regression of the live dormant path, or new crash or wait. Each TC from 66 through 75 caught a mutation I ran. There is a gap **before** the first sticky publication, described below.

## SHOULD-FIX

1. **Publish the sticky refusal before logging it.** In `lib/mjolnir/gateway/cert_requests.ex:374–390,890–894,963–977,1293–1304`, evaluating `fault(state, found)` calls Logger before `put`. I loaded A into the simulated gateway, dropped reloads, started on damaged bytes with an empty allow-list and stopped the reader's owner in a synchronous Logger filter on the damage event. The publication was still `:not_read` with no claims. I killed the owner, removed the file, failed the next start check and first read, then let the child see absence. Row 5 published `:dormant`, `claim(A)` was nil and the gateway still held A. A successful absent start check would permit it even earlier (lines 399–410). Logging after publication would close this observable window. It cannot make reading and publishing indivisible. D4 starts the lasting guarantee at publication (`design.md:403–424`). Here neither a real claim nor a sticky reason had ever been published. With an earlier real, nonpending claim, the same absence takes row 7. This is a limit of the guarantee, not a way to clear a published mark.

2. **Specify the instant that controls the HTTP error.** In `lib/mjolnir/api/cert_store.ex:72–85,126–132,149,173–174` and `lib/mjolnir/gateway/cert_requests.ex:656–662,727–733`, start an authorized listed POST while resolved, replace the requests process on a damaged or missing file with a prior claim after classification and before admission, then admit. I reproduced both variants through the router. The first POST returned 503 `certificate_requests_unreadable` without a reason. A repeat returned 503 `certificate_requests_unresolved` with the correct reason. Neither wrote or issued. The check has the priority D4 specifies at `design.md:463`. The first answer **does violate the literal resolved-only SHALL** at `specs/gateway-certs/spec.md:821` if applied when admission decides, also relevant to lines 640 and 644. It satisfies the rule at the initial gate. State that sampling point explicitly or authorize propagation of the reason from admission in a follow-up. C14 forbids editing this mapper (`tasks.md:71`). This is a response discrepancy outside the must-fix categories.

3. **Synchronize the timeout fixtures.** In `test/mjolnir/gateway/cert_requests_test.exs:3733–3737,3757–3765,3941–3958`, let the reader select `:hang` and deschedule it before it sends `{:stuck, pid}`. The owner's 30 ms timeout can finish first. The test resets the disk and uses `assert_received`, which waits zero milliseconds. I injected 180 ms at that exact point in the test seam. Both TC70 tests at 3935 and 3976 failed at 3956 and 3763 respectively, despite the correct timeout. TC73 and TC74 share the helper. Keep the disk set to hang until a bounded `assert_receive` has observed the reader, then restore it and release the reader. That also covers a reader delayed before it consults the disk.

4. **Clarify what to log when a sticky look fails.** At `lib/mjolnir/gateway/cert_requests.ex:876–888,974–998`, start on damage and then return I/O failure. I verified that the state and reason stay put and no path diagnostic is emitted. A timeout takes the same branch. This implements row 1 and TC70 for state, but the logging requirement at `specs/gateway-certs/spec.md:648` and the advice at `design.md:467–470` give no exception for this first failure. Either qualify that instruction or log the read failure without implying it will clear the sticky reason. TC73 at `cert_requests_test.exs:4246–4275` checks transient logs only after a nonsticky start.

## NOTES

### Ordered look

Line numbers here refer to `lib/mjolnir/gateway/cert_requests.ex`. This is the complete partition for a read, first match wins (`design.md:397–453`). A dormant process does no read (851, 870). No publication defaults to `:not_read` with no claims (218–234). Before a start, the separate check at 399–415 preserves either sticky reason, otherwise publishes empty dormancy only on confirmed absence, empty allow-list and zero real claims, otherwise carries the sets under `:not_read`.

| D4 row | Winning conditions and result in code | Lines |
|---|---|---|
| 1 | Either sticky reason wins for every result, held state, debt and set. Failure keeps it, damage keeps it, absence or any valid list gives lost. No rewrite, repair or gateway judgment. | 851–863, 872–888, 963–971, 1000–1002 |
| 2 | I/O failure or timeout preserves bytes and debt. Before resolution it gives not read. After resolution it adds only unclaimed listed names to fallback. Repeating the same fault changes nothing. | 890–895, 974–998, 1256–1277, 1372–1406 |
| 3 | Damage before resolution gives unreadable, including held bytes with a failed first sync. | 892, 963–971 |
| 4 | Damage after resolution keeps the resolved fault union, including across repeated faults. | 893–894, 1274–1277 |
| 5 | Absent, no held bytes, real set empty, including fault-only alone. Clears the claims and fallback together. Empty list cancels the timer and goes dormant, otherwise resolves empty. | 239–240, 898, 926–936, 1261–1280 |
| 6 | Absent, no held bytes, nonempty real set entirely pending. Writes those withdrawals. A failure before rename leaves no bytes to hold. A failed directory sync leaves held rows for row 8. | 940–958, 1493–1514 |
| 7 | Absent, no held bytes, any nonpending real claim, including beside pending or fault-only names. Lost, no reconstruction. | 948–949, 963–971 |
| 8 | Held bytes and absence rewrite the held rows. Equal active bytes need only outstanding work. After fault or on different valid bytes, take the read rows and rewrite. No marker is appended. | 901–907, 915–922, 954–958 |
| 9 | Valid list without held bytes. Ordinarily hold it and owe sync. After earlier damage under a resolved owner, take it over and rewrite as before. Claim presence in the file changes the sets, never the winning row. | 910–922, 1256–1281 |

**Debt and reachability.** The process's resolution flag matters independently of a prior publication (587–604, 1256–1259). A failed read leaves an owed sync outstanding, even when the reason changes to not read. A good read with a failed sync gives not durable before resolution. A successful repair or durable rewrite settles it (854–864, 1004–1017, 1493–1514). A resolved owner can still owe durability. In the synthetic matrix, 32 row 5 inputs with no bytes, no real claim, no prior resolution, nonempty allow-list and an injected owed debt gave not durable at 936, 1257–1272. D4 line 451 explicitly assumes no debt here. The only ordinary way to owe a rewrite without holding bytes is a failed row 6 replacement, which retains at least one real pending claim. Init starts debt-free, and the other debt-producing paths hold bytes (592–604, 910–922, 940–958, 1493–1501). I found no reachable mismatch.

**Publication and withdrawal.** A check takes a number only while the owner is absent. Registration precedes the owner's new number. A check racing that step either publishes first and is inherited or loses the exchange. A superseded candidate cannot select its key. A reader missing a retired key retries. Once the owner's key is shown, replacing the single persistent term under that key publishes the whole map, including fallback (256–310, 323–393, 563–565, 1293–1304). The owner reads the publication after the bounded read (872–878). The registered GenServer serializes its own decisions. I found no competing production writer that could replace a sticky value with stale process state. The explicit test reset at 242–244 simulates a fresh VM. Killing a first publisher before the exchange leaves the predecessor visible, as in the first finding. Killing it after publication retains the reason through the next check.

The final write publishes the marker before replacement. Failed replacement restores the claim. A successful sync removes only the marker for rows still present, and only names absent from the durable rows complete (1008–1014, 1040–1069, 1078–1118, 1175–1207, 1493–1514). A lost owner with only pending claims and no file therefore requires fresh evidence after row 6. An owner still holding the post-rename rows can finish by syncing them. I found no unsupported release except the expressly excluded readable hand edits in rows 8 and 9 and the new-VM boundary (`design.md:455–465`).

**Renewal and production.** Selection reads one publication. The winner is checked again at issue. A sticky publication between the checks gives the same failed run and no command. A later publication cannot cancel an already admitted command (`lib/mjolnir/api/certs.ex:67–103,215–269`). `lib/mjolnir/gateway/cert_supervisor.ex:42–78` still spawns the first look and starts the supervisor. Only its task waits for the look. Cell creation, numbering, stat and failure logging remain off the application's start path. With no history, empty list and confirmed absence, start and restart give empty dormancy even if initialization fails. An unsuccessful check or initial read gives not read until absence is confirmed. A dormant owner does no periodic read. The 30-second exception of steer 47 is unchanged. The exact recorded return and effect comparisons and case-count check remain at `test/mjolnir/api/cert_store_test.exs:197–207,218–232,261–285`. They passed, including with the process suspended and absent.

### Six readings

1. **Agree.** Once a read supplies a row, its claim has independent evidence. Keeping its old fallback marker through failed sync and another loss could hide a real claim. Lines 1270–1272 promote only names in the held claims. Other fallback entries survive the unresolved merge. TC74 at 4393–4412 exercises that sequence.
2. **Agree.** Row 9 preserves the prior takeover after row 4. A resolved owner with no bytes sees damage then a valid list. Its damage flag sends it to 915–922 for a fresh write. Damage before resolution would already have selected row 1 on the next look.
3. **Agree for published claims.** Row 5 has no historical file condition. An empty allow-list cannot override a real claim or a sticky publication. A gateway can still hold a name never published here, as the pre-publication kill probe shows. Retaining the former process-local flag would not survive that kill either.
4. **Agree on state.** Silence is the logging qualification above. An ordinary nonsticky read failure on a host that never had a file cannot manufacture a real claim. Repeated faults add no duplicate and a restart carries the distinction (402–409, 1274–1280).
5. **Agree on the observed window and safety**, with the SHALL qualification above. Direct listed requests and withdrawals get unreadable in fault mode. An unlisted direct request still gets not listed first (656–670, 727–733). C14 requires an error for both.
6. **Agree.** An unanswered wait returns unknown under either sticky reason even when the name is lasting. The trigger replies unreadable to live waiters and clears them. An absent server returns unreadable directly (486–498, 640–643, 963–971). An already expired caller can only observe its own timeout result.

### Verification

Reviewed `29afe7c6..56d9775b`, the six original failing cases, the cited reviews and contract. `git diff --check 29afe7c6..56d9775b` passed. The supervisor edit is documentation only. The API edit adds only the lost detail and renewal documentation. The second commit changes just the eleven ticks. No executable change outside the permitted scope.

On macOS, Elixir 1.20.4 and OTP 29, compiled this checkout in a temporary Mix build using local dependencies and existing native binaries. Ran the Mix test task for `test/mjolnir/api test/mjolnir/gateway --include gateway_binary` with 945 passed and one excluded. Reran the two changed suites plus `cert_start_test.exs` with `--include full_wait`, all 243 passed. The temporary build's initial relative priv link was corrected to the checkout. The Linux-only scheduling helper warned on macOS. No Cargo build, external CA, Cloudflare or remote host.

An in-memory probe exercised the checkout's look and publication branches with substituted read, publication storage and a recording pre-rename write failure. It crossed the seven publication classes, all subsets of requested, releasing and fault-only names for nonempty-capable classes, held bytes, debt, process resolution, list emptiness, active/fault mode, damage history, absence, damage, I/O, timeout and eight valid claim subsets. Of 32,256 inputs, row counts in order were 12,288 / 3,328 / 832 / 832 / 256 / 192 / 384 / 7,488 / 6,656. These include synthetic states and test dispatch, not successful disk writes. The ExUnit runs exercised real replacement and sync paths. Three additional in-memory tests passed for the two POST races, the pre-publication kill and sticky held bytes followed by I/O and disappearance. The delayed-reader negative control failed both targeted tests as described above.

Each mutation below ran in a separate VM against the named test location and failed at the intended assertion. All were in memory. Locations are in `test/mjolnir/gateway/cert_requests_test.exs` except the indicated API case.

| TC | Test line | Mutation caught |
|---|---|---|
| 66 | 3837 | Keep unreadable after removal, both allow-list variants |
| 67 | 3868 | Skip the damage trigger when prior claims exist, both variants |
| 68 | 3913 | Reconstruct whenever any marker exists beside a real request |
| 69 | 2628 | Leave unreadable unchanged on valid repair |
| 70 | 3976 | Let sync debt mask a failed read |
| 71 | 4096 | Drop sticky priority at the pre-start check |
| 72 | 4172 and `test/mjolnir/api/cert_store_test.exs:832` | Let a timed-out sticky withdrawal return pending, separately reuse the unreadable detail for lost |
| 73 | 4223 | Remove the one-minute retry wording |
| 74 | 4393 | Keep a newly evidenced row in fallback |
| 75 | 4498 | Append pending names to the held rows on disappearance |

Process loss is real at 324–330 and 3790–3794. TC71 and the short-wait case seed one pending marker directly at 4075–4094, then exercise real fault publication and process death. TC75 independently gates the actual owner before rename and after rename before directory sync (3414–3435, 4417–4489). Opening the gate for future calls does not release the already blocked owner. The tests kill it and compare the entire publication before the successor reads.
