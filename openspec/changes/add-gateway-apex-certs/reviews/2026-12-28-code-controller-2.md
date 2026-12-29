READER: codex gpt-6.3-astra high
VERDICT: send-back

Hold rollout steps 2 and 3. I reviewed c7e6f97f, 11973277, 03309f50, 3b78e7a5 and eff546df together against revision 7, the gateway interface, rollout and both specs. Production comparisons use c7e6f97f^ as requested. File references below are under lib/mjolnir unless otherwise marked.

## Must fix

### 1. Critical — One skipped app freezes the whole route file

`gateway/publisher.ex:50–57,116–125`, `gateway/routes.ex:378–425`. Start with the old unmarked apps.toml, one healthy app and a stored invalid, reserved or undeclared name, or a row whose VM is gone. Routes skips that row, then included/2 vetoes the entire candidate. I reproduced `:route_omitted` with a newline, an undeclared suffix and a gone VM separately. A healthy redeploy never reaches the gateway. Every retry encounters the same row. Even a newly admitted name under the excluded Sites apex can trigger this. Production skips individual gone or unmatched rows and has no global veto. Remove the blanket inclusion gate. Validate the routes actually emitted, publish the healthy subset and carry omissions separately for retry and per-deploy confirmation. Keep refusing an unreadable snapshot. Test one bad row alongside a changing good one.

### 2. Critical — A valid address can bypass the stop guard

`gateway/config.ex:184–206`, `deploy/runtime.ex:607–637,953–962`, `network.ex:125–137,303–306`, `vm.ex:2723–2728,5082–5104`. B replaces A at 10.0.0.1. The fresh confirmed configuration serves B exactly and also routes another name to `[::ffff:a00:1]:9`. The local D7 binary accepted and returned that spelling. Runtime called stop on A. Only the dotted mapped spelling is normalized, and arbitrary text ending in a numeric port also passes as an address. Separately, hashing the raw registry spelling can miss the address of a reattached VM that stop resolves canonically. Production already stopped unconditionally and had the spelling mismatch. The new defect is treating valid D7 evidence of a live reference as clearance for a delayed stop. Parse addresses to tuples, normalize all mapped forms and reject unknowns. Resolve canonical VM identities to actual guest addresses, retaining A on uncertainty.

### 3. Critical — A reconciler restart lets an old render publish after cutover

`gateway/route_reconciler.ex:184–195`, `gateway/publisher.ex:43–59`, `application.ex:148`. I held A's candidate at replacement validation, stopped just the reconciler, started its replacement and let B publish and confirm. B's deploy stopped A. Releasing the original worker put A back in apps.toml and invoked reload. The monitor points from parent to worker only. A supervisor restart loses the serialization state while the old writer survives. Production rendered in the server process. Serialize the full render across server generations with a single node-local writer lock acquired before the snapshot, or make the reconciler itself own the rename and reject results from obsolete workers. Test a restart at the barrier.

### 4. High — Adoption snapshots a VM before deciding whether adoption is allowed

`api/adopt.ex:44–48,113–122`, `api/router.ex:2334–2359`, `vm.ex:518–526,4992–5030`. Without a supplied snapshot, a request for a missing VM now exits at GenServer.call instead of returning the existing 404. I reproduced the exit and observed the snapshot callback on a conflicting app. A real rejected request can pause a serving guest, create a snapshot or return a snapshot failure instead of 409. Production checked existence and conflict first. Move ensure_snapshot after the checks inside the canonical VM lock, keeping reconciliation outside. Alternatively precheck before snapshot and repeat the checks inside the lock, handling disappearance during snapshot.

### 5. High — Microkernel success can give clients the wrong URL

`deploy/runtime.ex:252–284,493–505`, `deploy/registry.ex:211–223`, `deploy/orchestrator.ex:158–167`. I changed the inherited domain from app.example.com to changed.example.com between the final read and put. The write preserved the new name, its route confirmed and A stopped, but both the registry URL and deploy result still said https://app.example.com. A concurrent clear can similarly leave a public URL for a domainless guest. Production could overwrite the domain edit, but derived both fields from the same value. Compute the microkernel URL from the effective domain in the serialized write, using the guest URL as fallback, and return the written URL.

### 6. High — Unpin can report success with the pin still active

`gateway/certs.ex:214–224,436–485,588–607`. A valid `[acme]` table with `"domains" = ["example.com"]` passes the real checker. I obtained `{:ok, :unpinned}` with the quoted assignment still on disk and active. The editor recognizes only a bare key and verifies only wildcard changes. A six-name pin can therefore pass the rollout's six-name check while later apexes never enter automatic issuance. Production has no unpin operation. Decode the edited TOML with the existing parser and refuse the rename if the semantic key remains or parsing fails. Keep the existing strict gateway check and preserve unrelated keys.

### 7. High — The publication deadline can expire without ending confirmation or its children

`gateway/routes.ex:226–229`, `gateway/publisher.ex:32–39,154–184,257–276`, `gateway/config.ex:306–339,359–379`. VM enumeration precedes the budget. A confirming check can finish after the deadline and still authorize the stop. I reproduced confirmation at about 152 ms on a 50 ms budget using the check seam. With the real port runner, a wrapper exited on TERM while its same-group child ignored TERM. The leader disappeared, the KILL check skipped the group and the child survived the timeout. Killing the reload task also provides no OS-process cleanup guarantee. Repeated stalls can accumulate processes and block publication. Production had blocking reload, but no timed check process tree or late confirmation authorizing a stop. Start the deadline before VM enumeration, check it before rename and after the fresh check, and run checks and reload through one bounded runner that owns the group until termination and reap. Do not signal an unverified recycled PID.

## Previous review

1. **Closed under revision 7.** No deferred retirement. Clearing and domainless cutover retain the accepted immediate behavior.
2. **Open.** Dotted mapped addresses and canonical ID equality work. Hex mapped addresses and raw address derivation remain unsafe (#2).
3. **Open, existing.** Partial registry load and intent reads remain. The new fleet-wide veto is separate (#1).
4. **Closed for deferred stops and write-time domain inheritance.** The existing stale full-row edit remains. Adoption and the microkernel URL have separate regressions (#4–5).
5. **Open, existing.** Generated hostname ownership remains ambiguous.
6. **Partial.** Admission checks inherited apexes and routed replacements check the target, but omitted routes block healthy apps (#1).
7. **Closed by removal.** No durable retirement completion can forget a returning VM.
8. **Closed by removal.** No completion queue or retirement limit. Publication failures and pending results retry.
9. **Closed by removal.** No tombstone reaches listing, ownership or issuance.
10. **Closed.** The node-local base lock uses the calling PID and spans the edit.
11. **Partial.** Normal multiline edits preserve ACME settings. A quoted key silently survives (#6).
12. **Closed.** Checks discard stderr without an ordinary /tmp write.
13. **Partial.** Coalescing and a bounded caller wait exist. Worker ownership, deadline and cleanup remain open (#3, #7).
14. **Partial.** Anchors reject newlines, but one persisted bad label still blocks the file (#1).
15. **Closed.** Site classification uses the tolerant command. Install and renewal avoid strict drop-in validation and same-path renewals reload.
16. **Closed for serialization.** Smoke recovery uses publish and cannot replay a stale file. Verification still has limits.

## Mutation evidence

Each mutation was run separately and restored. K means test/mjolnir/gateway/cutover_test.exs (19 tests), C means controller_certs_test.exs (31 tests) in the same directory. Numbers are failing tests. Green means the mutation survived.

| Rule broken | File | Caught |
| --- | --- | --- |
| Stop on pending, still return the warning | K | Yes, 1 |
| Ignore the new address | K | No |
| Ignore the new port | K | No |
| Ignore matching previous addresses | K | Yes, 2 |
| Check the previous address only on port 3000 | K | Yes, 2 |
| Remove dotted mapped IPv4 normalization | K | Yes, 1 |
| Ignore other rows at replacement | K | No |
| Ignore extras by app name, also tried disabling the backing row scan | K | No in both runs |
| Ignore extras by direct VM ID | K | Yes, 1 on the registry metadata |
| Ignore the returned named flag at stop | K | No |
| Ignore changed count / disable increments | K | Yes, 2 each |
| Ignore registry epoch at stop | K | No |
| Bypass the adoption lock | K | No |
| Use the last pre-put read for previous | K | No |
| Write the earlier inherited domain into attrs | K | No |
| Drop inheritance in Registry / confirm the earlier domain | K | Yes, 8 / 2 |
| Give base writers the same lock requester | C | Yes, 3 |
| Drop the other ACME keys | C | Yes, 2 |
| Give every binary check a fresh 10 seconds | K, C | No in either |
| Extend the check timeout on output for 4 / 12 chunks | K | No / Yes, 1 at 2.9 s |
| Remove TERM and KILL cleanup | K | Yes, 1 on the wrapper |
| Disable automatic retry on failure | K | Yes, 1 |
| Cancel retry for pending reloads | K | No |
| Drop all in-flight triggers | K | No |
| Return the in-flight result to a queued caller | K | No |
| Wait forever while keeping the advertised timeout | C | No |

In the overlap test, C reaches its last read only after B commits, so that read already sees B. The domain-change fake deletes the attribute under test. The restart test compares two epochs without attempting a stop. The adoption tests finish adoption before the stop proceeds. The trigger test allows zero later publications.

## Uncovered cases and verification

- Hidden reference worked in all eight combinations of Linux/microkernel, app-name/direct-ID extra and applied/pending second render. I confirmed B with the extra shadowed, cleared the winner, rendered A, moved the backing row off A when present and returned the first confirmation. A survived even with no current row naming it.
- A gzipped Plug POST to /api/deploy with an existing inherited domain and malformed gateway config returned 503 gateway_config_unreadable before streaming. Direct Linux and microkernel starts also refused before spawn. The prior row remained.
- Both paths share commit. Linux secrets, ticket and unit failures and definite registry write errors tear down the new VM as before. No new post-commit publication error tears it down. The serialized put, canonical count and epoch, static references and lock around generation plus stop work on the routed path subject to the findings above. Rendered routes and the base end at 0644, certificates at 0644 and keys at 0600. Key and certificate ownership is prepared before rename. I did not verify live UID/GID mappings.
- 228 unmodified tests passed across 12 single-file runs, including four opt-in binary checks. Thirteen temporary probes passed, several by asserting the defects. Used MJOLNIR_API_PORT=4395, local D7 check/classify, real file renames, simulated reload/marker and VM effects. I did not contact production, run the Linux unit, KVM, live HTTPS or the full suite, commit, push or deploy. The macOS prctl helper warning did not fail these files. Shell syntax and tracked-file restoration checked.

## Can follow

- **High, existing** — `deploy/registry.ex:368–395`, `gateway/routes.ex:567–590`. A skipped record or failed intent read at boot can drop a route. Track incomplete reads and retry (mjolnir-zdea).
- **High, existing** — `api/domains.ex:82–86,127–129,233–243`. A late domain write can restore a displaced VM after the count read. Update just the domain on the current row (mjolnir-zdea).
- **High, existing** — `gateway/routes.ex:82–98`, `deploy/runtime.ex:571–573`. Duplicate owners can select the wrong backend and a first deploy accepts file confirmation alone. Enforce ownership and check the requested route (mjolnir-u552).
- **Medium, existing** — `deploy/registry.ex:296–303`. shop.one and shop_one share one disk record. Use reversible filenames (mjolnir-lvqm).
- **High, existing exposure** — `deploy/runtime.ex:505–508`. A domainless replacement can stop a shared VM. I reproduced this with a force-adoption in the final read/write gap. The target now follows the write, as D8 requires. Consider skipping named displacements without changing ordinary immediate cutover.
- **High, new operational consequence** — `deploy/runtime.ex:633–637`. An unrelated Unix route alone kept both versions running in my probe. Alias node IDs also fail IP parsing. Account for duplicate jobs and capacity under D8's conservative rule, and distinguish supported non-IP forms where absence of a reference is provable.
- **Medium, existing exposure reduced** — `gateway/base_file.ex:56–69`, `gateway/certs.ex:975–990`. With umask 022 a reader can open the empty key temp before chmod and retain the descriptor. Create it inside a root-only directory or atomically at 0600.
- **Medium, new** — `gateway/certs.ex:60–64,379–388`, `gateway/config.ex:161–169`. Every base edit transfers ownership to 999:988 and sets 0644, and validation uses umask. Preserve the base owner and intended read access. Verify the service UID and directory traversal before rollout.
- **Medium, new** — `gateway/certs.ex:119,218,390,906–917`. Stalled systemctl now holds the shared edit lock across installs and unpin. Bound reload and release the lock after rename.
- **Medium, new** — `gateway/admission.ex:23–26,40–61`, `api/domains.ex:75–86`. Separate checks can mix reservations and apexes from different revisions. Use one checked body per admission.
- **Medium, new** — `gateway/config.ex:243–255`, `gateway/publisher.ex:96–106`. A malformed v1 host can pass decoding and matching ignores kind/source. Validate required fields and match the generated route.
- **Low, new** — `deploy/runtime.ex:649–652`, `deploy/orchestrator.ex:156–158,669–671`. Pending redeploys emit the warning twice. Keep one progress emission and the final detail.
- **Medium, existing** — `deploy/runtime.ex:293–295,457–465,496`. A precommit failure can tear down a concurrently adopted fresh guest. Check for use under the VM lock before ordinary teardown, preserving the secrets refusal.
- **Medium, existing** — `deploy/registry.ex:93–95`, `deploy/runtime.ex:496`. A timed-out put may still commit after the stream exits. Reconcile by VM ID before retrying.
- **Low, existing limitation** — `scripts/smoke-custom-domain.sh:193–195,217–228`. Presence and the legacy fingerprint cannot verify actual backends or per-name issuance. Compare each served backend and certificate at rollout.
