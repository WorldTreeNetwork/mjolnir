READER: codex gpt-6.3-astra high
VERDICT: send-back

# Controller review at 8097a85e

Review 6 findings 2 and 3 are closed. Each rewrite gets another check, and a first deploy or same-VM redeploy with a confirmed endpoint succeeds. Finding 1 is partly closed. A conflict that clears before the retry recovers automatically, both during settlement and after validation. An extra domain can still disappear indefinitely if the conflict reaches the next initial read.

## Must-fix

### 1. The first retry can forget an extra domain

`lib/mjolnir/gateway/publisher.ex:54–58,71–78,104–111,177–189`, `lib/mjolnir/gateway/routes.ex:400–405`, `lib/mjolnir/gateway/route_reconciler.ex:223–229`, `config/prod.exs:10–18`.

I used the real CLI, a running Zine extra at zine.identikey.io and a stable registry route. I introduced a different Zine TCP route in 00-early.toml during the first replacement check, then separately during reload. I left it through the retry's initial check and removed it immediately after that read. The retry reserved Zine before building its candidate. The new render had no Zine route to settle or check for late conflicts, and the registry omission scan could not see the extra. Both runs stopped at two reloads with an idle reconciler, no retry timer, only stable in the applied inventory, and no Zine in apps.toml. No event followed. With Zine in the registry a third reload restored both names. Clearing the conflict before the retry also recovered the extra in two reloads.

Keep retrying a still-desired, reachable extra when another file reserves it on a subsequent pass. Distinguish that case from an intentionally absent extra VM. Extend `test/mjolnir/gateway/cutover_test.exs:2024–2073` through the next initial read. The current conflict lasts one check.

### 2. A fresh inventory can lose a route without scheduling recovery

`lib/mjolnir/gateway/publisher.ex:62–78,162–165,177–189`, `lib/mjolnir/gateway/config.ex:269–272`, `native/mjolnir_gateway/src/config.rs:1291–1299`.

With two registry routes on separate apexes, I removed the identikey.io domain from the base after candidate validation, before simulated reload. The CLI accepted the file, skipped the orphaned Zine declaration and produced a matching marker and fresh inventory containing only stable. I restored the base immediately after the fresh read. One reload, no retry, and the applied inventory still lacked Zine. Its text remained in apps.toml, so the registry scan treated it as published. A deploy checking this body correctly stays pending.

The late scan requires a competing declaration. Include every intended route that fails the positive endpoint test in the fresh inventory, including zero declarations. This gap also exists at 63d6faa8 and leaves D8 recovery incomplete.

### 3. A check listing only another file's route can empty apps.toml

`lib/mjolnir/gateway/publisher.ex:121–137,169–175`, `lib/mjolnir/gateway/config.ex:269–272,294–300`, `test/mjolnir/gateway/cutover_test.exs:2010–2022`.

Start with one working generated route, subdomain zine under identikey.io. Between the initial and replacement reads, replace that apex with zine.identikey.io and declare a bare-apex route to a different IP in gateway.toml. Keep an unrelated apex declared. The real check skipped the orphaned candidate and listed exactly one route, sourced from gateway.toml. Restore the original base immediately after that check. HEAD treated the foreign route as a conflict, dropped the only generated route, checked a header-only candidate, renamed it and reloaded an empty inventory. At 63d6faa8 the same first publication returned `:route_not_in_check`, kept the original file and made zero reloads.

Verify that each expected generated declaration actually appears at its own endpoint and source before classifying competing declarations. A genuinely contested name with both declarations can still be removed while unrelated routes publish. The existing empty-hosts test covers no declarations anywhere. It misses this nonempty inventory with zero generated declarations.

### 4. Publication can return confirmed well after the absolute deadline

`lib/mjolnir/gateway/publisher.ex:64–78,124–134,152–173`, `lib/mjolnir/gateway/config.ex:253–261,270–271,294–304`.

I rendered 2,100 valid appN.example.com registry routes to one running VM, with the real gateway CLI and a 10,000 ms deadline. Reload started at 7,320 ms and the marker was ready at 7,671 ms. The publisher returned **confirmed at 19,314 ms**. The parent publisher completed the same fixture in 1,274 ms. Timing varies with load. The last clock check precedes the entire late scan. On a clean body each contested check filters and normalizes the full inventory twice per route. Settlement also does a third scan for intended routes.

Index declarations once per inventory, check the remaining budget during large passes and before rewriting, and gate the final confirmation after computing omissions. Expiry before rename must preserve the live file. After reload it must yield pending so a late result cannot authorize a stop.

## Can-follow

- **Repeated reloads for stable registry omissions predate this diff.** `lib/mjolnir/gateway/publisher.ex:48–61,177–189`, `lib/mjolnir/gateway/route_reconciler.ex:33–36,105–108,223–229,305–309`, `lib/mjolnir/gateway/routes.ex:82–99,388–449,582–605`. A nonempty registry domain absent from the rendered names retries every 30 seconds even after a successful reload. This includes an intentionally stopped or dormant VM with no running intent, failed or gone VMs, missing row inputs, invalid or reserved names, an undeclared apex and the sites apex. Booting and intended-running VMs count as reachable. Each successful pass gets a new ID, digest and reload. I observed distinct repeated publications for stopped and statically reserved registry rows on both versions. A stopped or already reserved extra alone and a clean extra each produced one reload on both. Persistent ordinary conflicts become initial reservations on the next pass. The wider list adds retries for races, with no new endless loop for those fixed inputs. Consider separating rechecking from reloading unchanged omissions and correct the comment about identical bytes.
- **Negative first-deploy coverage is missing.** `test/mjolnir/gateway/cutover_test.exs:2075–2095`, `lib/mjolnir/deploy/runtime.ex:578–596`. Returning success immediately for a missing previous ID passed all 55 cutover tests. Temporary negative cases on restored HEAD verified that missing, wrong-IP, wrong-port and mixed declarations all yield pending with zero stops on first and same-VM deploys. Keep those cases in the suite.

## Stop and settlement checks

- `lib/mjolnir/deploy/runtime.ex:559–615,630–701`, `lib/mjolnir/deploy/registry.ex:256–289`. Omission is name-specific. The new live IP and all matching route endpoints are checked before first/same-VM success. A distinct previous VM still requires no registry or extra reference at displacement, a complete body, and no TCP declaration for its live IP on any port. Unknown TCP backends fail closed. Aliases and unrelated Unix sockets do not identify guests. The bound process supplies the previous address under the canonical VM lock. Epoch and count are read last inside that predicate. I found no weakened reference guard. Finding 4 concerns the timeliness of the confirmation supplied to it.
- `lib/mjolnir/gateway/publisher.ex:55–61,121–150,289–294`. Each recursive pass drops at least one route, so at most N+1 candidate checks run with one deadline. There is no publisher rewrite between the final successful check and rename. The three-pass test compared the installed bytes with the last checked bytes. Ordinary TCP conflicts preserved stable. I separately forced a second rewrite permission error, a failed third check and deadline expiry at the third check. All three propagated errors, preserved the prior file and skipped reload. These guarantees apply before rename. A reload failure occurs after installation.

## Verification

Read D7, D8, review 6 and `git diff 63d6faa8..8097a85e -- lib test`. Built with `cd native && cargo build --offline --locked -p mjolnir-gateway`. Used a temporary archive of HEAD with local dependencies and helper binaries. Ran `mix test test/mjolnir/gateway test/mjolnir/deploy --include gateway_binary --seed 729` after restoration. **464 passed, 2 excluded.** No EnvHandoff failures in this selection.

Ran eight independent mutations against the 55 cutover tests. Removing settled extras or late conflicts independently failed line 2024. Skipping the final recheck failed 1986. Removing same-VM success failed 2075. Accepting any matching route failed six tests including 1011. Bypassing generation failed seven including 982. Ignoring a missing candidate route failed 2010. Unconditional first-deploy success survived. Restored the sources and compared them to the checkout.

Additional probes used temporary TOML, real offline config checks, simulated reload and digest marker, a real reconciler with 80 ms retries and no boot sweeps, and a parent Publisher control. VM operations were simulated. No external server, CA or DNS calls. No commit.
