# Rehearsal of `add-one-certificate-store`

2026-12-30, 14:50 to 17:21 UTC, in the Mjolnir VM `VyZZgiYCybEnNJDxKkPv7y` (Ubuntu 24.04, systemd, 2 cores, 8 GB). Tree a1d6fab4. No product code was changed and nothing on the host outside that VM's directory was touched.

**Result.** The empty-allow-list deploy and its way back passed. TR1, TR2, TR3, TR5 and TR7 to TR13 passed. No finding blocks the deploy. One finding (F1) should be closed before a name is requested in production.

## Findings

| | Grade | Finding |
|---|---|---|
| F1 | BLOCKS-PROOF | With a requests file that cannot be read, the nightly run renews nothing, exits 0 and says nothing in any journal |
| F2 | NOTE | The check of step A2, "the nightly timer's next run renews or reports 'none due' as before", cannot be read anywhere: "none due" is printed by neither release |
| F3 | NOTE | After an owner is removed, the controller can release the name before the operator calls `withdraw/1` again; that call then answers `{:error, :not_requested}` and not `:complete` |
| F4 | NOTE | `remove_automatic_owner/3` has more refusals than the text names: a suffix that does not cover the name answers `:unrelated_suffix`, a wildcard `:not_a_hostname`; `:no_such_apex` needs a suffix that covers the name and is not declared |
| F5 | NOTE | Not from this change: when the tree behind `/opt/mjolnir` is switched before the restart, `ExecStop` of `mjolnir.service` fails |

**F1.** D4 and `steer.md` points 39 and 43 promise "one logged error" and `{:ok, :none}`. The error is written by `none_renewed/1` (`lib/mjolnir/api/certs.ex:213`) as the last thing before the call returns. Under `rpc` a log event goes to the calling node, which halts when the call returns, and the line is lost. Lines written earlier in the run do arrive: "cert renew: issuing …" is in the unit's journal. So the loss is one of timing at the end of the run; that cause is inferred from which lines arrive, and was not traced further.

- Reproduction: stop the controller; `echo '{' > /etc/mjolnir/cert-requests.json`; start the controller; have a `[[cert]]` block with nine days left; `systemctl start mjolnir-cert-renew.service`.
- Seen in 4 runs of 4: rc 0, no order, no "cert renew" line in the journal of the unit or of the controller. The same call typed by an operator, 3 of 3: no output, rc 0.
- What does show it: one line of the controller at its start, `Gateway.CertRequests: /etc/mjolnir/cert-requests.json cannot be used (not JSON); nothing is written until it is repaired or moved`, `status/0` (`value: {:unresolved, :unreadable}`), and `503 certificate_requests_unresolved` from the API.
- Consequence: every `[[cert]]` block stops renewing and the unit stays green. It needs a requests file, so it cannot arise in the empty-list deploy with no file.
- A possible fix: let `renew_due!/1` raise when the value is unresolved, so that the unit fails. This changes point 39's `:none`.

**F2.** 42 runs of the unit in this VM, on both releases; "none due" is in the journal of none. The evidence to use for A2 instead: the unit ends with rc 0, `status/0` is `dormant`, and a due block is replaced.

**F3.** Seen in both runs of TR13 and in the overlap of TR11. The call of `remove_automatic_owner/3` reloads the gateway, and the next observation completes the withdrawal by itself. `status/0` is the check, as D10 says; the runbook (A6) should say that `:not_requested` is a normal answer here.

**F5.** Two releases built apart have different cookies. After the switch, `bin/mjolnir stop` is the new tree's: `Connection attempt from node … rejected. Invalid challenge reply`, `Control process exited, code=exited, status=1/FAILURE`, then systemd's SIGTERM stops the node in order (`SIGTERM received - shutting down`). `scripts/release_control.py` also replaces the link (line 37) and then restarts (line 255), so production probably does the same at every deploy; that was read and not observed there.

`ConfigBinaryTest` (`{:ok, :local}` for an unreadable configuration): no wrong classification was seen in the work with real units. It was not provoked on purpose.

## What ran

| Name | Build | SHA-256 |
|---|---|---|
| new gateway | release, a1d6fab4, `cargo build --release --locked` | `ab8033275c734812…` |
| saved gateway | release of the live build; its gateway source equals 980bce60 | `9be4535cffa2f77f…` |
| new gateway, gates | debug, same sources | `120656fd01cd93e4…` |
| saved gateway, gates | debug, 980bce60 | `0bc82da2429be6d8…` |
| `tr-new`, `tr-base` | `MIX_ENV=prod mix release` of a1d6fab4 and of 980bce60 | |

The services are the units of the repository: `mjolnir-gateway.service`, `mjolnir.service`, `mjolnir-cert-renew.service`. The configuration has production's shape: its `gateway.toml` with the six-name pin, its `[[domain]]` blocks and drop-ins, and 27 `[[cert]]` blocks with certificates made in the VM. `mjolnir` had production's ids, 999 and 988.

**No way out.** `unreachable 0.0.0.0/1` and `unreachable 128.0.0.0/1`; a connection to 1.1.1.1 and to a Let's Encrypt address answers "No route to host"; the names of Let's Encrypt and of the Cloudflare API resolve to 127.0.0.1. The stand-in CA (`ca.py`, 107 orders) gives distinct tokens and accounts, fetches the answer on port 80 and requires the right one. Its event log, which names the account of each order, is the evidence for "who ordered".

**What differs from production, and what was not shown.**

- TR8, TR11, TR12 and TR13 use the debug builds, because a release has no gates. TR9's first part uses it for the one-shot. Everything else uses the release builds.
- The one-shot of a release build has Let's Encrypt's address in it. It reached the stand-in because its output directory was given an account of the stand-in first (`seedacct.py`).
- "The clock moved past the time the names were due" was done by raising `renew_before_secs` above what the certificates had left, not by moving a clock. The gateway caps the lead at a third of a certificate's life, so the fixture certificates carry an earlier `notBefore`. Positive control: with the same lever the saved gateway orders a due name that its own pin has (`lead 60: gateway=0`, `lead 36000: gateway=1`). The wait afterwards was 65 to 75 seconds.
- The nightly unit was started by hand. The timer was not enabled.
- Of `build-release.sh`, `mix hex.audit`, the QUIC helper and the call page were not run. Postgres was off, the guest has no iptables (a stub answered), and there were no guests to re-attach.
- Starts take 13 to 15 seconds here. That is this VM and says nothing about production.

**Runs that were thrown away**, each for a fault of the scripts: the first pass from TR1 on (the lever did not make the certificate due, and without a token file the saved gateway's issuer was off, so TR3 proved nothing); TR11's first safe run (its gate wrote where the unit's sandbox forbids it, and every final write failed; the controller kept both names claimed and refused the post throughout); TR10's second run once, for a missing comparison. The first logs are in `/srv/tr/rec-first`.

## The deploy, with an empty allow-list and no requests file

**A0, A1: the new gateway beside the live controller. PASS** (`plan1.sh`)

```
config check: names equal True 6 | digest equal True | other keys equal True | added keys ['certificates', 'http01'] | version 1
certificates rows ('manual', 'cert'): 29, (None, 'domain'): 9, ('dns-01', 'pin'): 6
every fingerprint of A0 served
requests.in_force source="missing" sha256="-" count=0
issuance state="idle" detail="no certificate is due"
GET /api/certs of the live controller equal
publication 1798643788631027485522 confirmed by socket at generation 1
orders by the daemon since A1: []
P1+P2 HOLD
```

Ten operations of the old path gave the same answers before and after: an unknown name (404), a wildcard and an empty name (400), an issue and a repeat (200), the nightly unit with nothing due (no order), an issue with ten days of life, the nightly unit with one due (one order, the served certificate changed), the list and the app status. The only difference was the length of the list, by the two blocks the run itself had added.

**A2: the new controller, `MJOLNIR_CERT_STORE_NAMES` unset. PASS** (`plan2.sh`)

| Start, seconds to an answer of the API | 1 | 2 | 3 |
|---|---|---|---|
| 980bce60 | 15.45 | 13.47 | 13.20 |
| new | 14.39 | 14.93 | 14.69 |

The unit was active after 0.7 to 0.9 seconds with both. Three starts each show no difference beyond their spread.

```
Gateway.CertRequests: dormant, MJOLNIR_CERT_STORE_NAMES holds []
%{value: :dormant, state: :dormant, requested: [], claimed: [], allow_list: [], outranked: [], base_held: [], durability: :ok}
claim, unresolved, list: {nil, nil, []}
ls: cannot access '/etc/mjolnir/cert-requests.json'
the 29 entries of A0 equal: True
publication … confirmed by socket at generation 11
every fingerprint of A0 served
```

The ten operations, begun 30 seconds after the start, equal those of 980bce60, the renewal of a due block included, except for the order of the keys in the JSON objects and the length of the list. There was no requests file at the end either.

**`remove_automatic_owner/3` by `rpc`, as D10 writes it. PASS** (`plan3.sh`)

```
("mimir.worldtree.network", :pin)                              => {:ok, :removed}   one entry gone, no other byte changed, mode and owner kept
                                                                  gateway: config.reloaded; the name: declared_by domain, reason not_in_pin; its certificate still served
the same again                                                 => {:ok, :absent}            file unchanged
("mimir.worldtree.network", :pins)                             => {:error, :unknown_owner}      file unchanged
("mimir.worldtree.org", {:apex, "worldtree.org"})              => {:error, :no_such_apex}       file unchanged
("mimir.worldtree.network", {:apex, "worldtree.org"})          => {:error, :unrelated_suffix}   file unchanged
("*.vm.worldtree.network", :pin)                               => {:error, :not_a_hostname}     file unchanged
("park.worldtree.network", {:apex, "park.worldtree.network"})  => {:ok, :removed}   one line added: certificates = "none"
pin of one exact name: ("worldtree.network", :pin)             => {:error, :last_pin_entry}     file unchanged
```

With the six names as they are, `:last_pin_entry` cannot be reached: two entries are wildcards, which the function does not remove. The last line used a pin of one name.

**The way back from it. PASS** (`plan4.sh`). Zero-claims gate: `dormant`, no claimed name, no file. The saved gateway starts, serves every fingerprint, and the new controller's publication is confirmed by its socket. Then the saved controller: the ten operations as at A0.

## The rehearsal lines

**TR1. PASS** (`tr1.sh snap`, `tr1.sh end`). Requested by `POST /api/certs/issue`: `200 installed`; the file `root:mjolnir 640`; one order from the gateway's account; served for its name; `http-01`, `declared_by request`. Renewed 90 seconds later with the timer inactive and no call: `gateway=2 one-shot=0`. `gateway.toml` byte for byte unchanged. The snapshot was taken there. In the second run `withdraw/1` returned `:complete`, a new request answered `409 name_has_stored_directory`, the certificate (end 16:00:47) was served until the listener refused it at 16:00:38, inside the ten-second window of the fixture, and the name then got the default certificate. Orders after the withdrawal: 0.

**TR2. PASS** (`tr2.sh`). The setup first, as above. A name off the allow-list: one order, seen at the stand-in; ten days of life; the nightly unit replaced it with ninety days (`caa466986da03f39 -> 0ee67f860455fad6`); a second run ordered nothing. No requests file. Watch 8, the wrong answer: `validated … right: False`, `refused`, `500 cert_issue_failed`, no block and no files.

**TR3. PASS** (`tr3.sh`). The saved gateway starts with the requests file, `authority`, `provenance.json` and `store.lock` present, serves the proof name's bundle, writes no hand-over line, and with the name due orders nothing in 75 seconds. Its issuer was at work: `state="idle" detail="no certificate is due"`. The bundle is unchanged.

**TR4** is not used.

**TR5. PASS** (`tr5.sh`). The saved controller issued `old5` on the old path (`gateway=0 one-shot=1`); the gateway renewed the proof name when due (`gateway=1 one-shot=0`); the requests file is unchanged.

**TR7. PASS** (`tr7.sh`). List emptied: still claimed. `withdraw/1`: `:complete`. 3a: `claimed: []`. Saved release, issue on the old path: block selected. After the completion: `gateway=0 one-shot=1`.

**TR8. PASS** (`tr8.sh held`, `tr8.sh refused`). *Reload held:* both orders open; with the block on disk and the reload held, the running gateway still declared the request and served the stored certificate; handed over, it is `manual`, the block is served, also after the gateway's own order completed, and there is no further order for it. The saved release renewed another block. The new controller, with the row still there, reported `outranked: ["proof1.example.net"]`, renewed the other block and left this one out. *Reload refused* (a drop-in the gateway's user cannot read): `config reload failed, keeping previous`; the stored certificate served and renewed; on disk `manual` and `requested: true`; hand-over lines 2 before and after. *By hand*, both parts: controller inactive, file removed and synced, a new invocation whose first line is `source="missing" count=0`; then `outranked: []`.

**TR9. PASS** (`tr9a.sh`, `tr7.sh post`). *First:* the one-shot outlived the controller's restart; the request answered `409 name_has_old_path_files` while it ran and after it ended; one account ordered. *Second:* a post at every step of TR7: `409 name_has_certificate_request` after step 1 and during the withdrawal, taken by the old path after the completion and on the saved release; `gateway=0 one-shot=2`.

**TR10. PASS** (`tr10a.sh`, `tr10b.sh`). *First:* withdrawals, zero claims, saved gateway, saved release, issue on the old path; `gateway=0 one-shot=1`; a publication confirmed by the saved gateway's socket. *Second:* saved gateway first: no hand-over line, none after a restart; forward again: `source="file" count=1`; by hand: invocation `745b0a03… -> 5e4e9611…`, first line `source="missing" count=0`; then both saved builds; `gateway=0 one-shot=1`. In both the running executable has the digest of the saved binary.

**TR11. PASS** (`tr11.sh`, `tr11o.sh`). N by an apex, P by a pin entry with a due block; both declarations seen on disk and in the running gateway. *The safe order:* `withdraw/1` gave `:base_held` for both, `[{"proof1…", "http-01", "domain"}, {"p2…", "dns-01", "pin"}]`. The owners were removed under the lock while a base order for N was open. The final write of P was held at its sync: file without P, P still claimed, post refused, renewal run without an order. The gateway was restarted with N's order still open, and the final write of N held in the same way: post refused. 3a: `claimed: []`, resolved, durable; neither name has an automatic owner on disk or in the answer. Saved gateway, saved release: the post ran the one-shot, the renewal replaced P's block, and with both stored certificates due: N `gateway=0 one-shot=1`, P `gateway=0 one-shot=1`. Between P's release and step 3b no renewal was run: D10 allows this controller's old path to take a released name. *The overlap:* the gateway held at its fetch and the one-shot after its order: both accounts at the CA (`gateway=1 one-shot=1`). D10's checks afterwards: no automatic owner, no claim, no order since the restart, the served fingerprints and the expiries read.

The saved gateway reads a `gateway.toml` with `certificates = "none"` in it without complaint.

**TR12. PASS** (`tr12.sh safe`, `tr12.sh counter`). With reload A held between its two reads and B behind it, `outranked` was the same before and after the apex became `http-01`. *Safe:* restart, first line read, then the withdrawal: `:pending` while the gateway's order was open, `:base_held` when it had ended; every post refused; `gateway=1 one-shot=0`. *Counterexample:* without the restart A handed over the withdrawal with N reserved, N was released (`claim` nil), B handed over the owner, and the post overlapped the gateway's order: `gateway=1 one-shot=1`.

**TR13. PASS** (`tr13.sh install`, `removal`, `shell`). The second writer was seen in `:global.set_lock/4` under `remove_automatic_owner/3`, and in the other run under `Certs.ensure/2`, and had read nothing while the first was held:

```
17:16:52.699 removal of p2: reads the base file        17:17:38.422 removal let go        17:17:43.885 install of u13: reads the base file
```

Both orders end with U's new paths and without P's entry in one file, the six other entries as they were. After the rollback the saved gateway names the six, serves U's renewed certificate, and P has `gateway=0`. *Counterexample:* the entry removed from a shell while the install was held was back afterwards, and P was `dns-01` by `pin` again.

**The answers of `withdraw/1`** (`steer.md`, point 48) seen with real units: `:complete`, `:base_held`, `:pending`, `{:error, :not_requested}`. `{:error, :unknown}` was not seen.

## What is left in the VM

`/srv/tr` (37 MB): `bin` has the scripts named above and `lib.sh`, `rec` the logs and the journals (`journal.gz`), `run/ca/events.jsonl` the CA's events, `snap/tr1` the snapshot of TR1, `last` the state at the end, `orig` what was there before. `/opt/mjolnir-releases/tr-new` and `tr-base` (5.0 GB). `/srv/mj` was synced to a1d6fab4 and its gateway builds renewed.

Put back and compared equal: `/etc/mjolnir`, `/var/lib/mjolnir-gateway`, `/var/lib/mjolnir`, `/usr/local/bin/mjolnir-gateway`, `/etc/hosts`. The gateway's unit file was copied back, the ids of `mjolnir` are 997 again, and the routes and the added units, drop-ins and the iptables stub are gone. `restore.sh` is the list.

No process of the rehearsal runs. `mjolnir-gateway` ran before and is **stopped**: its configuration there names Let's Encrypt's address, and the VM has its way out again.
