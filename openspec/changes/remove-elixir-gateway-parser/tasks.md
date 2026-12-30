# Tasks

A box is work this change owes. `D1` to `D11` are the decisions in [`design.md`](design.md), and the rules are stated there only. Nothing here is built before the six forks of that document are taken; a fork taken against the recommendation changes the lines marked with its number. Each test line names the code without which it fails.

## Gateway (`native/mjolnir_gateway/`)

- [ ] G1 `CheckHost` prints the endpoint of `CheckedHost` as `tcp` or `unix` (D3, fork 5). `version` stays 1. Replace the test `check_json_host_is_the_four_fields_from_0b0029e3`.
- [ ] TG1 For a TCP route, an IPv4-mapped route, a route with a scope id that is not zero, one with scope id zero, one to port 0, a unix route and an alias: the printed endpoint is the one D3 describes, and it equals, field for field, the endpoint of the same declaration in the socket's answer of a gateway started on the same files. Fails without G1.
- [ ] TG2 The digest, `apexes`, `names`, `http01`, `certificates` and the four existing fields of every host are byte-equal to the output of the binary before G1, over the fixture configurations of the serving contract's task G1. Fails if G1 changes anything but the added keys.
- [ ] TG3 `config check --json --replace` prints the endpoints of the candidate's routes. Fails without G1 on that path.

## Controller (`lib/`, `test/`)

- [ ] C1 The module of D4: the row type, the three questions and the per-name listing, moved from `serving.ex:703–795` and `config.ex:290–358`; the untyped rule and "may be anywhere" (forks 2 and 4); addresses compared as tuples.
- [ ] C2 The check decoder builds rows and refuses a body that D4 calls unusable.
- [ ] C3 `%Route{}` keeps the address and port it was built from; `render_toml/2` formats them (D4).
- [ ] C4 `Publisher`: `listed`, `rivals`, `unserved` and the expected endpoints of the unchanged pass ask rows (D2 e, f). One log word `untyped` per pass (D6).
- [ ] C5 `Deploy.Runtime`: `SQ` rows 5 and 9 and `conflict/6` ask rows; the VM's own address is parsed with `:inet` (D5). No other line of the stop decision changes.
- [ ] C6 `Serving` uses the moved questions. Its public functions, checks and budgets are unchanged.
- [ ] C7 Deletions of D8. `Classify` is `for_host/1` and its seam (D7, fork 3).
- [ ] C8 Tests that got a class from the Elixir reader set it through a seam: `classify_test.exs`, `test/support/old_cert_path.ex`, `router_test.exs`. The fixture `test/fixtures/certs/old_path.json` is not regenerated and still passes byte for byte.
- [ ] C9 `test/test_helper.exs` and `test/support/gateway_binary.ex`: D10 (fork 6).

Tests:

- [ ] TC1 *Rows from a check body.* Typed, untyped, and each unusable shape of D4 (both `tcp` and `unix`, an alias with either, a port or scope out of range, an `ip` that does not parse or holds `%`, typed and untyped mixed). Fails without C2.
- [ ] TC2 *Both readers, one corpus.* Before C7: every backend of the gateway's fixture configurations, plus port 0, scope zero and not zero, a mapped address, a port with leading zeroes and a unix path, is loaded by the real binary (`:gateway_binary`) and judged by `parse_backend/1` and by the rows of C1, for *served alone* and *points to*. Any difference outside the table of D5 fails. The outcomes are recorded as a fixture. This test and `parse_backend/1` are deleted together in C7.
- [ ] TC3 *The recorded outcomes.* The fixture of TC2 as a table test of the questions, without the old reader. Fails for a change to a question of D4.
- [ ] TC4 *The stop.* The cutover tests run unchanged in outcome on both paths with typed bodies (`cutover_test.exs`, the `:check` seam emitting typed hosts). Added lines: port 0 keeps (fork 4); a scope that is not zero keeps; scope zero at another address stops, which is the relaxation of D5; a body of the earlier binary keeps every displaced VM and confirms the publication (fork 2). Each fails without C5.
- [ ] TC5 *The publisher.* Our routes are recognised in a typed and in an untyped candidate; a second declaration of a wanted name at the same endpoint under another spelling is no rival when typed and a rival when untyped; a wanted name with a rival is left out. Fails without C4.
- [ ] TC6 *Classification against the real binary* (`:gateway_binary`): a local route, an alias, an Iroh fallthrough, a parked name, a rejected name, a route under a nested apex, a unix route, a missing base file. `Classify.for_host/1` gives the word `config classify` prints. With routes disabled and no seam it gives `{:error, :gateway_config_unreadable}` and starts no process. Fails without C7.
- [ ] TC7 *No answer* (D6), one line per caller a to g: no binary, a timeout, a non-zero exit, an unusable body. The result is the one D6 names, and no caller ever sees `:local` or a class it was not given. Fails for a default.
- [ ] TC8 *The line of D1.* A test over `lib/` fails when a file other than the two exceptions of D1 matches a table header pattern or reads a `backend` field as text, and when `parse_backend`, `normalize_addr` or `Classify.classify` is referenced anywhere. Fails without C7.
- [ ] TC9 *The helper* (D10): with the binary absent the tagged tests are excluded and one line is printed; with `MJOLNIR_REQUIRE_GATEWAY_BINARY=1` and no binary, or a binary older than its sources, the run fails before a test. Fails without C9.
- [ ] TC10 The suites `test/mjolnir/gateway/` and `test/mjolnir/deploy/` pass on macOS and, as root and as an unprivileged user, on Linux OTP 27 with the binary required. A failure that bead `mjolnir-08hs.16` already lists for the live release is recorded, not fixed here.

## Rehearsal

In a Mjolnir VM from the snapshot `gateway-restructure-test-vm-2026-12-30`, with `mjolnir-gateway.service` and the controller release under systemd, a copy of the production configuration and a test app with a custom domain. Every confirmation is forced with a route difference, as in rehearsal R2a of the serving contract.

- [ ] TR1 The gateway of G1 under the controller that is live on production: a publication is confirmed, a redeploy stops its previous VM. Recorded: the controller's commit.
- [ ] TR2 Gateway and controller of this change: confirmed as `socket`; a second pass `unchanged`; a redeploy stops its previous VM; a drop-in that routes another name to the previous VM's address keeps it.
- [ ] TR3 The gateway rolled back alone to the binary saved in A0, controller of this change: a publication is confirmed and logs `untyped`; a redeploy goes live and keeps its previous VM (fork 2). Then the gateway of G1 again: the next redeploy stops its previous VM.
- [ ] TR4 The controller rolled back alone to the release saved in A0, gateway of G1: as TR1.
- [ ] TR5 Before and after, `sudo -u mjolnir mjolnir-gateway config check --json | jq 'del(.hosts[].tcp, .hosts[].unix)'` is byte-equal on the copy of the production configuration.

## Rollout

Run by the owner, or by the orchestrator under the grant on `mjolnir-08hs`, once the review has accepted and TC10 and TR1 to TR5 pass.

- [ ] A0 Save a rollback set `/var/lib/mjolnir/rollback/gateway-parser-<date>/`: the running gateway binary with its sha256, the unit, the path of the live controller release. Record `CertRequests.status/0`. Kill the campaign's test VM (bead `mjolnir-08hs.20`).
- [ ] A1 **Gateway.** `./scripts/deploy.sh root@45.76.77.97 --gateway`. Check: the effective unit (P2 of the runbook); TR5's comparison against the output recorded in A0; every route has `tcp` or `unix`; the serving answer and every public host as recorded; the live controller's next publication is confirmed.
  *Rollback:* the certificate store's rule first (zero claims in `status/0`), then the saved binary by the runbook's gateway rollback lines. The earlier controller needs nothing from G1.
- [ ] A2 Leave A1 live for one day, or for one controller publication that had to write, whichever is later. `ASK` before A3.
- [ ] A3 **Controller.** `MJOLNIR_CALL_ARTIFACT=… MJOLNIR_CALL_ARTIFACT_SHA256=… MJOLNIR_REQUIRE_CALL_PAGE=1 ./scripts/deploy.sh root@45.76.77.97 --app-only`. Check: `apps.toml` unchanged apart from its id; passes confirmed as `unchanged` or `socket`; no `untyped` in the journal; `GET /api/certs` and a domain edit answer as before; a redeploy of the owner's test app stops its previous VM.
  *Rollback:* activate the release saved in A0 (`scripts/cutover-release.sh` on that tree). It needs nothing from this change.
- [ ] A4 After A3, a gateway rollback: fork 2 decides. Under (a), the gateway may be rolled back alone as in A1; every replaced VM is then kept, so restore the gateway of G1 within the day and stop the kept VMs by hand from the deploy log. Under (b), roll back A3 first, then A1.

## Documents

- [ ] O1 `docs/runbooks/application-releases.md` and `CLAUDE.md`: the fields of `config check --json`; the word `untyped`; how tests get the binary.
- [ ] O2 Close on `mjolnir-5lbe` the two `Classify` notes and the `hosts` part of item 4; on `mjolnir-08hs.16` the `ConfigBinaryTest` line.

## Not owed by this change

Design, section "Non-goals". The untyped row type can be deleted when no gateway binary without G1 is a rollback target; that is a line for whichever change next edits the module of D4.
