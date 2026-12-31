# Rollout record: two controller deploys, 2026-12-31

Run by the orchestrator under the grant on `mjolnir-08hs` and the owner's words of 2026-12-31 ("yes, as recommended", then "let's just do it now"). It records the deploys of `remove-elixir-gateway-parser` (controller half, A3), `add-registry-complete-load`, `add-domain-edit-on-current-row` and `add-serialised-vm-stop`. Times are UTC.

## Departures from the plan

- **Order.** The plan puts A3 of the parser change in a deploy of its own, before these. The owner chose two deploys: commit `a39be848` holds the parser's controller half, the registry load and the domain edit; `4b91a66f` holds the stop change alone.
- **Soak of the parser change (A2).** The gateway half was live for 13 hours, not a day; the owner waived the rest. No publication that had to write occurred: four redeploy attempts on production failed before any route change (`mjolnir-xpz6`, `mjolnir-z1ig`, `mjolnir-951i`). All publications of the day were confirmed as `unchanged`.
- **Second certificate read, deploy 1.** Not made. The driver script looked for the build unit's name in a truncated command line, never stopped the driver, and the deploy ran through. The store read `dormant`, no claims, no requests file, before the deploy and after it. Deploy 2 made the read as the plan has it.
- **Backups.** The daily backup timers of the host had run 9 to 14 hours earlier (`mjolnir-pg-tenants-backup`, `mjolnir-sites-backup`, `mjolnir-redis-backup`). No backup was taken for this rollout and no off-host copy was verified for it.

## R0, 14:20 to 14:36

- Test VM `W3VjvTTEWVYuyUiaNuHXVE` killed first. No rehearsal line was owed: the live release was `b66808ae612f-20261230T212742Z-85737`, as rehearsed.
- Certificate store: value `dormant`, `claimed: []`, `allow_list: []`; `MJOLNIR_CERT_STORE_NAMES` unset or empty; no `/etc/mjolnir/cert-requests.json`.
- Base line check: invocation `69360151b01a41e79eb0fe9b1506e568`, the same after the reads; journal read without error, first line 21:32:02 for a start at 21:31:56 (2026-12-30); matching lines 0; 21 registry files, all decoded, 21 different names equal to the 21 rows, each file named by its slug.
- Base line: 21 rows; 25 serving routes from `mjolnir-gateway serving`, answered by pid 3602636, the unit's `MainPID`; 25 guests, recorded last.
- Rollback set `/var/lib/mjolnir/rollback/controller-a39be848-2026-12-31/` (0700 root): live release path, registry copy, rows, routes, serving answer, guests, activation list (27 entries), status, `SUMS`.

## Deploy 1: `a39be848`

- R1. From a git worktree at `a39be84880fa67e621bfacc0ce7850efc5c92815`; `git status --porcelain` empty before and after; started 14:37:44; staged `.source-revision` `a39be84880fa`.
- R2. Fresh activation `1798728045611009437-3910753`: phase `verified`, candidate `/opt/mjolnir-releases/a39be84880fa-20261231T143747Z-12271`, previous the `b66808ae` release. `/opt/mjolnir` points at the candidate. Controller started 14:42:26, invocation `d332cfad8a064b0c97b1ea46d844625a`, first journal line 14:42:32, matching lines 0. Both units active; the same 25 guests, all running; rows equal field by field; registry files unchanged; routes equal; `apps.toml` unchanged (sha256 `aa4a6b2f…`); call page 200; three publications, all `unchanged`; no `untyped` line. **Row 4.**

## Deploy 2: `4b91a66f`

- R0 again, 14:44: the readings of deploy 1's R2 are its base line; retained release the `a39be848` one; set `/var/lib/mjolnir/rollback/controller-4b91a66f-2026-12-31/`.
- R1. Worktree at `4b91a66f2a035899be237a20d4f5b8f5e6adae7f`, clean before and after; started 14:44:57. Driver stopped 14:45:16 and seen in state `T`; its one `ssh` child, pid 42575, names the unit `mjolnir-build-4b91a66f2a03-20261231T144457Z-41135`, the same at both looks; status at 14:45:20 `dormant`, no claims, no file, live release still the `a39be848` one. Window proved, status passes; continued 14:45:20; driver ended 14:51:11 with exit 0.
- R2. Fresh activation `1798728474387801481-3915384`: phase `verified`, candidate `/opt/mjolnir-releases/4b91a66f2a03-20261231T144457Z-41135`, previous the `a39be848` release. Controller started 14:49:16, invocation `069085a3b3eb43429987f31fc8f1c8b0`, matching lines 0. Both units active; 25 guests as before; rows, registry files, routes and `apps.toml` equal; call page 200; three publications, all `unchanged`; `BaseFile.activity/0` answers a reference with counts 0 and 0. **Row 4.**

## Open

- **First use** of each change (R3): open when deploy 2 ended; seen since, in the last section.
- Not checked from A3 of the parser change: `GET /api/certs`. The domain edit and the redeploy that stops its previous VM are in the last section.
- R5 of the stop change (the displacement records one day after).
- Way back (R4): not used. Deploy 2's way back is the `a39be848` release; deploy 1's is the `b66808ae` release.

## Deploy 3 and first use, 2026-12-31

- **Deploy 3: `5c6b8b58`** (the ticket fix of `mjolnir-z1ig`; one line of `deploy/runtime.ex` and the new `deploy/ticket.ex`). Same steps. Set `/var/lib/mjolnir/rollback/controller-5c6b8b58-2026-12-31/`. Driver stopped 15:29:20, its `ssh` child named `mjolnir-build-5c6b8b58deb6-20261231T152902Z-11739`, status `dormant` with no claims at 15:29:24, continued. Fresh activation `1798731119517867740-3933673`, phase `verified`, previous the `4b91a66f` release. Controller started 15:33:21, invocation `f6356e3ebe9a44de838468f5e80ccbb0`; rows, routes, registry files and VM directories equal; 25 guests running; call page 200. Row 4.
- **First use (R3), 15:35 to 15:54.** `mj deploy` of `identikey-website` (custom domain `identikey.io`) from a copy of its live source with one comment line added to `README.md`. Release `deploy-09e6e4f1…`. The boot-time Iroh wait missed (15:54:25) and the deploy still got its ticket, which is the fix of deploy 3 at work. 15:54:40.287 `replaced 'identikey-website' service VM MUfMg6Jv4iJMrUYenv9qzW with WfwwUnFNNdktTivzQERp7X`; 15:54:40.696 publication `1798732480294988914316` **confirmed by socket at generation 1**; 15:54:41.318 `Deploy.Runtime: identikey-website previous VM MUfMg6Jv4iJMrUYenv9qzW stopped`. The row holds the new VM and keeps `custom_domain`; `identikey.io` is served from `10.208.114.131:3000` and answers 200. This is also the publication that had to write, which A2 of the parser change asked for, and the redeploy that stops its previous VM, of its A3.
- **Second redeploy, 16:03.** `taskmaster`, an upgrade to its repo head. 16:03:34 `replaced 'taskmaster' service VM HMdKh2XodEuZgoyr3etEuH with CmQhA8TN1RHu4A7zsvUr37`; 16:03:34.810 publication `1798733014419325451546` **confirmed by socket at generation 2**; 16:03:35.311 `Deploy.Runtime: taskmaster previous VM HMdKh2XodEuZgoyr3etEuH stopped`. `taskmaster.dev` answers.
- **First domain edit, 16:04:47.** `mj domain set taskmaster taskmaster.dev`, the value it had, answered 200 `{"app":"taskmaster","backend":"10.209.169.239:3000","fqdn":"taskmaster.dev","cert_present":true,"apex_registered":true}`. In the row file only `updated_at` changed (1798733014 to 1798733088). Publication `1798733088526227889674` confirmed by unchanged at generation 2.
- In both redeploys the previous VM was gone from `mj list` afterwards. Whether the deploy's JSON result had a `route` field was not captured: the `--json` output was not kept.
- Way back (R4): not needed for any of the three deploys.
- Not seen yet: a deploy that says `kept` or `unknown`.
