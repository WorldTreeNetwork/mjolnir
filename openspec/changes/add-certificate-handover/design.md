# Design

**Provisional draft, not reviewed.** This design is to be completed after `add-one-certificate-store` has issued and renewed proof names on production. Sections D1 to D6 were moved, close to word for word, out of revision 3 of `add-one-certificate-store` when that change was split (its `steer.md`, points 9 and 10). The second review of that change (`../add-one-certificate-store/reviews/2026-12-29-advise-2.md`) read exactly this text and found five things that must be fixed before it is built. They are listed at the end, under "Owed from review round 2 of add-one-certificate-store", and are **not solved here**. Where a section below is known to be insufficient, it says so and names the owed item.

Written for a reader who has not seen the campaign. It builds on the design of `add-one-certificate-store`, cited as "the store design" with its decision numbers: the declared issuer of every name (D2), authority and provenance with the store lock (D3), the requests file and its reconciliation (D4), the scheduler (D6), the request path and the `certificates` operation (D7), the allow-list (D9).

## Terms

The terms of the store design, and:

- **An inventory row** is one `[[cert]]` block of the base configuration as it stands at the handoff. The old nightly renewal serves every row whose host is not a wildcard.
- **The old path** is the controller's one-shot issue that installs a `[[cert]]` block, and `mjolnir-cert-renew.timer`, which renews one block a night.
- **The handoff** is the sequence H1 to H5 of D3, in which the old path is stopped and the rows move.

## What exists when this change starts

`add-one-certificate-store` is built and folded. The gateway issues HTTP-01 certificates for requested names into the store. The controller admits a request only for a name on its allow-list and answers for every other name with the code that predates it. Production has, measured on 2026-12-29: 27 `[[cert]]` blocks, at least one of them a Cloudflare origin certificate that no ACME issuer produced; the pin, listing six worldtree names; twelve `[[domain]]` blocks; and whatever proof names the first change left requested.

The brief for the campaign says the 27 blocks point under `/var/lib/mjolnir-gateway/issued`. The code writes them under `/etc/mjolnir/certs/<slug>/` and uses `issued/<slug>` only as the output directory of the one-shot. Nobody connected to production for this draft. The design does not depend on which is true: every step reads the paths from the blocks themselves.

## D1. Adoption: the existing certificates move by copy

`mjolnir-gateway cert adopt` has three verbs. It reads the `[[cert]]` blocks from the raw text of the base file, not from the loaded configuration, because the loader drops blocks it cannot use (a wildcard host, for one) and the plan has to show those too.

**`plan`** writes nothing. One row for each `[[cert]]` block: host, paths, the names in the certificate, the issuing organisation, `not_after`, the instant the gateway would begin refusing it, whether the old nightly renewal serves the row (every host that is not a wildcard), the issuer and authority the name would have **if its block were removed**, an action, and **the renewal owner after the handoff**.

- Action `adopt` needs: a certificate that is valid now, whose only name is the host, whose key matches, and a declaration after removal of `http-01` by the base configuration (authority `http-01`) or by a request (authority `request`).
- Everything else is `keep`, with the reason: several names, a wildcard host, not valid, key mismatch, unreadable, `dns-01` after removal, or no declaration after removal.
- The renewal owner is `gateway http-01`, `gateway dns-01`, `operator` (a kept block: the operator replaces its files, as for the Cloudflare origin certificate), or **`none`**. A row the old timer serves must not end as `none`: keeping its block does not give it a renewer. `plan` exits non-zero while such a row exists, unless the operator names it with `--accept-unrenewed <host>`, which the plan then prints with the date the certificate ends. The other ways out are a request for the name or a `certificates` key on its apex.
- The plan prints the earliest refusal instant over all rows and the abort instant derived from it (D3).

**`apply`** runs as the gateway's user, with the gateway running. For each `adopt` row:

1. It refuses the row before writing anything if the name's directory exists in the store in any form. The one exception is a directory that already holds the same leaf and the authority this row would write: that row is `already adopted`. The same leaf under another authority, or with no authority record, is refused as a conflict and reported; the operator settles it with `cert authority set`.
2. It builds the whole directory in a staging place beside `names/` on the same filesystem (`acme/adopt-staging/`): `authority`, `provenance.json` with `by: "adopted"`, and `bundle.pem` written in the layout the issuer writes (key, then the full chain). Each file and the staging directory are synced.
3. It reads the staged bundle back through the store's reader, the same parser the previous binary uses, and compares the key and every certificate of the chain with the source files. A difference refuses the row.
4. It publishes the directory with a rename that fails if the destination exists (`renameat2` with `RENAME_NOREPLACE` on Linux). There is no moment at which it can replace anything: if the daemon, or a second `apply`, created the directory after step 1, the rename fails, the row is refused, and what the other writer put there is untouched.
5. It syncs `names/` and `acme/`. A sync that fails makes the row `not durable` and the exit status non-zero. A second run finds the row `already adopted`, syncs again, and reports success only when the sync succeeds.

Because the directory appears complete or not at all, there is no instant at which the store holds an adopted bundle without its authority. Leftovers in the staging place are removed at the start of the next run. `apply` never touches the files of the block, the configuration, or `issued/`.

The store design gives the store one lock, held by the issuer in its start and commit sections and by `cert authority set`. `apply` has to take a place in that order: this draft was written before the lock existed and relies on the no-replace rename alone. Whether `apply` takes the lock for its check and its publication is owed with item 10 below.

**`verify --candidate FILE`** runs as the gateway's user and compares the live base file with an edited one, using the requests file the gateway will actually read (or `--requests FILE`). For every `[[cert]]` host the candidate no longer has, all of these must hold, and it names each host that fails and exits non-zero:

- the candidate loads under the strict loader, and ACME is enabled in it (with ACME off the gateway serves nothing from the store);
- the name has a declared issuer in the candidate, `dns-01` or `http-01`, and the store's authority record is the word that issuer acts under, so the name is neither held nor blocked;
- the catalog built from the candidate and the store, by the function the daemon uses, selects for that host the stored entry of that exact name, usable now, and its leaf equals the leaf of the removed block;
- key and full chain in the store equal the source files, read through the store's reader.

"No declaration after removal" is the row that prevents the loss of renewal that review 1 of `add-gateway-apex-certs` found (its finding 3), and the renewal-owner column extends the same check to the blocks that stay.

A certificate with several names cannot be adopted. To move such a host later, the operator obtains a single-name certificate with the one-shot `cert issue`, points the block at it, and adopts that.

*Rejected: the daemon adopts a block when the requests file names its host.* A tenant request could then make the gateway copy the key of an operator's manual certificate into the store.

*Rejected: `apply` writes through the issuer's bundle writer.* That writer replaces the destination and can report success without durability; a commit by the daemon after `apply` looked could be overwritten.

*Rejected: ordering fresh certificates instead of copying.* About 25 orders at one moment, each needing its name to reach port 80 right then, for certificates that are already valid.

## D2. The freeze

The controller has one new setting, `MJOLNIR_CERT_INSTALLS`, with two values. `open` is normal operation and is what an unset value means, so a new host issues certificates without anyone having to find the setting. `frozen` refuses a certificate request for a name that has none yet: `POST /api/certs/issue` answers `503 certificate_installs_frozen`, with a `detail` that says new certificate installs are paused while a certificate migration can still be rolled back, that certificates already installed keep being served and renewed, and when the pause is due to end. A value that is set and is neither word is treated as `frozen` and logged as an error at start, so a misspelt `frozen` cannot open the door. Names that already have a request, and names the base configuration declares, are answered as usual, because they add nothing. Requests are not withdrawn while frozen. Setting an app's domain is not frozen: it creates a route, which the previous release understands. `MJOLNIR_CERT_INSTALLS_FROZEN_UNTIL` holds the planned end as text for the message; once it has passed and the setting is still `frozen`, the controller logs an error every hour.

**The running controller says which mode it is in.** Because the default is `open`, the handoff cannot rely on the file `/etc/mjolnir/env`; it has to hear it from the process. `Mjolnir.Gateway.CertRequests.status/0`, which the store design already gives the operator, also returns the mode in force in the running process (`open` or `frozen`) and the stated end. The controller logs one line with the mode when it starts. Step H1 calls `status/0` after the new release is active and does not go on to H2 unless the answer is `frozen`.

The freeze is what is meant to make a plain restore sufficient: every name that has a certificate at the freeze is an inventory row, no row is added afterwards, and so the base file saved at the handoff contains a block for every one of them. The review showed two ways in which that sentence is not yet true (an install in flight across H1, and a request admitted before the mode was checked); see owed item 5.

## D3. The handoff, one order

The rule: the old nightly renewal keeps running until the handoff, and from the handoff until the rollback window is closed nothing may enter that the rollback could not carry back.

| Step | Change | Who serves an inventory row | Who renews it | New installs | Undo |
|---|---|---|---|---|---|
| R0 | Save gateway binary and unit, the controller release, `gateway.toml`, `gateway.d`, and the two timer units with their enabled state. Run `plan` from the staged new binary, not an installed one. Rehearsal R0a | block | nightly timer | old path, and the request path for names on the allow-list | nothing changed |
| R1 | The gateway of this change (it adds `cert adopt`), configuration unchanged | block | nightly timer | as R0 | restore binary |
| R3 | Gate, no change: every inventory row is at least seven days from refusal (a row that is not is renewed through the old controller's rpc first); `plan` gives every row a renewal owner; the new controller release is built and staged | block | nightly timer | as R0 | |
| H1 | **Handoff begins.** Set `MJOLNIR_CERT_INSTALLS=frozen` and the end time in `/etc/mjolnir/env` (the old release ignores both). Stop and disable the timer; confirm its service is not running and no `cert issue` process is running; activate the new controller. **Check: `CertRequests.status/0` on the running controller answers `frozen`. If it does not, stop here** | block | nobody, for at most two hours | refused, 503 | activate the saved release, restore the timer units and their state |
| H2 | Baseline: save `gateway.toml` again. For every row, handshake with the origin address directly, with the row's host as server name, and record fingerprint and `not_after`. Where an edge fronts the name, record the public result separately; it is not evidence about the origin | block | nobody | refused | as H1 |
| H3 | Seed: `CertRequests.seed/0` and the operator requests decided in R3. Set `certificates` on the apexes of D6. Reload, and wait for the gateway to report the list in force. `plan` again: no row is `none` | block | nobody. A base name set to `http-01` with no block and no certificate is ordered now | refused | remove the keys, reload, then as H1. Seeded rows are inert while blocks exist; the seed is recorded apart from ordinary requests |
| H4 | `apply` | block (the copy in the store is shadowed) | nobody | refused | as H3; the copies are inert under their blocks |
| H5 | `verify --candidate`, remove the adopted blocks, `config check`, reload. Probe every row at the origin as in H2 | store for adopted rows, block for kept rows | the gateway's issuer for adopted rows; the owner named in `plan` for kept rows | refused | procedure RB |
| W | Rollback window. Nothing changes | as H5 | as H5 | refused | procedure RB |
| R6 | **Close.** Set `MJOLNIR_CERT_INSTALLS=open`. The human's go-ahead: after this the saved release and the saved base file are no longer rollback targets for certificates | as H5 | as H5 | request path, every name | none; repairs go forward |
| R7 | Later, a bead of its own: delete `/etc/mjolnir/certs/<slug>` of adopted rows and `issued/`. Only paths in the inventory that no block references, and only after R6 | store | issuer | request path | none; this is the deletion |
| R8 | `mjolnir-xies`: drop the pin, after the previous gateway binary is no longer a rollback target and the candidate name sets were compared, Mimir included | | | | restore the pin, reload |

Revision 3 had a step R2, a proof of one HTTP-01 name on production. That proof is now the whole of `add-one-certificate-store`, and this change starts with it done.

**Two fingerprint rules.** The copy must be *equal*: `apply` and `verify` compare key and full chain with the block's files, and nothing else is accepted. Live serving after H5 may show a *verified successor*: a row that was already inside its renewal lead is renewed by the issuer as soon as the reload makes it the name's renewer, possibly before the probe. The probe at H5 therefore accepts either the fingerprint recorded at H2, or a certificate that the gateway's answer lists as the stored entry for that exact name with the fingerprint the handshake returned, a single name equal to the host, and a later `not_after`. Anything else fails the step. A matching fingerprint proves that serving continued and does not prove who renews; see owed item 6.

**Abort times.**

- H5 must pass within two hours of H1. If it has not, or any check from H1 to H5 fails, the handoff is undone in reverse order and the timer runs again. Two hours without a renewer is safe because R3 required seven days on every row.
- Let E be the earliest refusal instant of any inventory row at H2, counted on the certificates in the blocks' files, because those are what a rollback puts back. The window is planned at 48 hours. It ends, by R6 or by RB, no later than the earlier of seven days after H1 and E minus 48 hours. The 48 hours are the recovery time: restoring the files and the release, then renewing the rows nearest their end through the old rpc one at a time, with room for a refused order's one-hour wait.
- The abort instant is printed by `plan`, written into the rollout bead as the due date of R6, and put into `MJOLNIR_CERT_INSTALLS_FROZEN_UNTIL` at H1, after which the controller's hourly error is the monitor. H1 sets a value that is measured only at H2; see owed item 5.

## D4. Procedure RB: what restores renewal for every name present at the freeze

RB is one procedure, whichever program is being rolled back, and it is allowed only between H5 and R6.

1. Restore the base file saved at H2, run `config check`, reload. Every inventory row has its block again, pointing at files nothing has touched.
2. Activate the saved controller release and restore the two timer units and their enabled state. That release lists blocks, and every name that had a certificate at the freeze has one.
3. If the gateway is being rolled back as well, install the saved binary and unit now, after step 1, and restart.
4. Run the old renewal rpc, one certificate per run, until no row is within fourteen days of its end; then confirm the old `GET /api/certs` lists every row and the origin probes pass.

What stays true on each path:

| Rolled back | Serves a row | Renews a row | Notes |
|---|---|---|---|
| controller and base file; gateway stays new | the block, while its certificate is usable; otherwise the stored bundle, by the existing selection order | the old nightly timer, through the block | the new gateway sees a block for every row, so each is `manual` and it orders nothing for them. Requests left in the file are inert under the blocks |
| controller, base file and gateway | the same | the old nightly timer | the old binary ignores `certificates`, the requests file, `authority`, `provenance.json`, the lock file and the staging place, and keeps serving single-name bundles from the store with ACME on |
| gateway only | | | **not an allowed state.** The old binary renews the pin and nothing else, so adopted rows would have no renewer. A gateway rollback inside the window always includes steps 1 and 2 |
| controller only | | | **not an allowed state** for longer than it takes to do step 1. The old controller reads blocks, so it would report an adopted row as absent and its timer would not renew it; the new gateway still does |

A block restored by RB can hold an older certificate than the store, because the issuer renewed the row during the window. The block is selected while it is usable, so the older certificate is served, and it is valid. Step 4 brings it forward. If the block's certificate has become unusable, the selection passes it over and serves the stored one.

After R6, a new name has only a request, and no restore of old files gives it a block. Rolling back either program is then a forward repair, not this procedure.

RB as written does not hold; see owed items 6 (it re-enables writers without confirming what the gateway has loaded), 7 (step 4 cannot make progress past a failing row), 8 (nothing says how to try the handoff again afterwards) and 9 (steps 2 and 3 ignore the unit lifecycle of `add-gateway-serving-query`).

## D5. Rehearsal R0a

In a Mjolnir VM, with a copy of the shape of the production configuration, the stand-in CA issuing short-lived certificates, and the real previous binaries of gateway and controller:

1. R1 to H5 forward, with one row already inside its renewal lead at H5: the issuer renews it and the probe accepts the successor, and refuses an unrelated certificate.
2. An install attempted in the window is refused with `certificate_installs_frozen`. With the setting left out at H1, `status/0` answers `open` and the handoff stops before H2.
3. RB with the gateway kept: the old timer renews a row through its next due date, and the old list shows every row.
4. RB with both programs: the previous gateway starts on the result (authority and provenance files, requests file, lock file and staging place present), serves every row, and the old timer renews a row through its next due date.
5. A paused handoff: H1 done and H5 not reached in time. The undo runs and the old timer renews a row that is due.
6. The uid, mode and readability of every file `apply` reads and writes, as the gateway's user.

The mechanics of steps 3 to 5 are owed with item 11: the old renewal's rpc passes no directory argument and its one-shot defaults to a public CA.

## D6. What changes in the controller and the configuration at the handover

**Admission opens.** The allow-list of the store design (its D9) ends: `MJOLNIR_CERT_STORE_NAMES` is removed, and `POST /api/certs/issue` takes the request path of the store design's D7 for every name. The one-shot issue is no longer started by the controller.

**Reads come from the gateway for every name.** `cert_present` and `cert_state` are the gateway's answer for every host. `GET /api/certs` is built wholly from the `certificates` operation: one entry for each distinct `host` of a `cert` or `stored` entry, and when both exist for a host, the one the gateway reports as `selected`, or the block's when neither is. With no answer from the gateway the list is `503 gateway_unavailable`, because an empty list would be a false statement; the `partial` field of the store design goes. The operator then also sees the DNS-01 names in the list.

**Seeding.** `CertRequests.seed/0` adds a request for each `[[cert]]` host that is an app domain or a live site alias, with binding and reference as the lookup resolves them and `seed` as the caller. A block host that resolves to neither is not seeded; the operator decides it by hand. The store design's row format gains the binding word `operator` and the caller word `seed`.

**Removed.** `lib/mjolnir/gateway/certs.ex`, `renew_due` and the one-shot issue in `lib/mjolnir/api/certs.ex`, `Mjolnir.Gateway.BaseFile.transact/1`, `remove_acme_pin/1`, the two timer units, and their installation in `scripts/deploy.sh`, which instead disables the timer on the host. Dropping the pin becomes an operator edit checked with `config check` (`mjolnir-xies`).

**The operator's edit at H3.** Without the pin, production yields 22 names today. With `certificates = "http-01"` on seven foreign apexes and on `park.worldtree.network`, and `"none"` on `startupcentral.build`, the names fall out as follows.

| Names | Declared issuer | Why |
|---|---|---|
| `worldtree.network`, `mimir.worldtree.network`, `vm.worldtree.network`, `*.vm.worldtree.network`, `sites.worldtree.network`, `*.sites.worldtree.network` | `dns-01` | the six pinned names; unchanged |
| `alice`, `api`, `bob`, `conduit-web`, `downloads` under `vm.worldtree.network` | `dns-01` once the pin is dropped; reserved without an issuer while it is set | base routes or aliases of a `dns-01` apex |
| `identikey.me`, `identikey.io`, `zine.identikey.io`, `hypersigil.world`, `intentional.agency`, `mutualdream.net`, `provisions.coop`, `taskmaster.dev`, `park.worldtree.network` | `http-01`, or `manual` for as long as the name keeps a `[[cert]]` block | apex set to `"http-01"`; `mjolnir-xies` says these are served by HTTP-01 `[[cert]]` pairs today, and the adoption plan confirms each before it is moved |
| `*.identikey.me` | reserved, no issuer | no issuer can order it; it has none today either |
| `startupcentral.build` | `manual` while its block stays, otherwise reserved | Cloudflare origin certificate |

So the derived DNS-01 list is eleven names, not six: the six of the pin and the five exact names under `vm.worldtree.network`. The orchestrator accepted this (`steer.md` of the store change, point 2). It holds on two conditions the first review named: the base file declares those routes and aliases as this table assumes, and none of the eleven has a `[[cert]]` block. Both are read from `config check --json` on the host before the pin is touched. Which of the nine HTTP-01 names really are HTTP-01 certificates today is read from the adoption plan on the host, not assumed.

**`mjolnir-nq5x` after the handover.** With admission open, the two points the store design lists as changes for the worse apply to every tenant: a failed request persists and is retried up to once a day until an operator withdraws it, and the limit of 1,000 names is global. Whether the entitlement check has to land before this change is a decision for the orchestrator when the draft is completed.

## Owed from review round 2 of add-one-certificate-store

The reviewer was `gpt-6.3-astra` on commit `51462c22`; the file is `../add-one-certificate-store/reviews/2026-12-29-advise-2.md`. Items 5 to 9 of its "must fix before build" are about this change. They are given here in substance, with the reviewer's citations, and with the section of this draft they hit. References to D, G and T lines in the review are to revision 3 of the store change, whose text is D1 to D6 above. **None of them is solved in this draft.**

**5. Close admission across H1 and derive the deadline from the frozen inventory** (hits D2 and D3).

- Checking once that no `cert issue` process is running misses an old API call that is between the end of the one-shot and its two PEM writes or its rename of the TOML (`lib/mjolnir/api/certs.ex:214–229,349–369`, `lib/mjolnir/gateway/certs.ex:345–363`). Activation quiesces database transactions only (`scripts/release_control.py:228–236,294–307`).
- A new release that reports `open` can already have accepted a request before the check. Restarting it frozen leaves that row eligible without a block in the H2 file.
- Required: gate issue traffic before draining, through installation, and keep it gated through the live check of the mode. Reconcile any request that exists before the handoff and is outside the inventory before going on. This now includes the proof names of the store change.
- Make the H3 exception explicit: seeding the inventory, and the operator's additions, while frozen. Evaluate declarations **with the host's own block removed**, or `seed/0` as tested (TC23) skips every manual row.
- R3 needs a candidate plan with the prospective keys and seeds, because neither exists yet at R3.
- Recheck the margin and the owners at H2, then confirm the actual deadline in the running process. H1 can only have a provisional value.
- Rehearse: an install in progress, an admission during a failed activation, and a changed earliest row.

**6. Prove the effective configuration at H5 and on undo** (hits D3 and D4).

- A reload only signals (`systemd/mjolnir-gateway.service:15–18`). A refused reload leaves the previous table and the blocks live (`native/mjolnir_gateway/src/main.rs:1876–1879,1911–1914`). Then every H2 fingerprint still matches and H3's requests digest is unchanged, yet the rows are still `manual` and the timer is disabled: the handoff passes with nobody renewing.
- RB has the inverse ambiguity and can re-enable the old timer while the gateway still orders.
- Required: after the change, confirm the digest of the intended base file and drop-ins, and the effective source, declaration and renewable authority for each moved name, and the expected owner for each retained one. Check the restoration before reactivating writers.
- Give an explicit undo for a failure after the blocks were removed and before H5 passes, including when the new gateway cannot answer. RB as written begins only after H5.
- Rehearse rejected and delayed reloads with identical leaf bytes on both sides. Use the confirmed load evidence of `add-gateway-serving-query` where it is available.

**7. Make recovery progress per row** (hits D3's abort times and D4, step 4).

- Restore two leaves that are within fourteen days. If the earliest row that is not an app has an unreadable alias index, or its order fails, every call of the old rpc chooses it again (`lib/mjolnir/api/certs.ex:160–186,300–312,390–397`). The second row never gets a turn. The old one-shot has no attempt journal and no guaranteed retry after an hour.
- A kept manual row needs its actual operator procedure.
- Required: bounded recovery per host, for example a targeted old issue with domain insertion disabled for the eligible HTTP hosts, independent retries, and explicit escalation before refusal. Check deadlines against the refusal instant as well as expiry. Check the old slug destinations for collisions (`lib/mjolnir/gateway/certs.ex:256–262,315–319`).
- Rehearse one persistent failure with another row due, recording which rows remain uncovered. Restoring a timer and renewing one healthy row does not establish the recovery that D4 claims.

**8. Specify how to resume after an allowed undo** (hits D1 and D4).

- H4 publishes a copy; H5's undo or RB restores the block; then the old timer renews that block. At the next H4 the directory holds a different leaf, so `apply` must refuse. The reverse difference occurs when the gateway renewed the row during W. `cert authority set` cannot repair either, and `verify` requires full equality.
- Required: keep the create-only guarantee, and give the operator a tested procedure to enter again with a divergent shadow copy while the restored block is confirmed live, or state that a separate forward migration is needed before a retry. Include an interrupted H4 followed by an old renewal and another rollout.
- Reconcile the proof name with H2. A name declared for HTTP-01 before the handoff is saved at H2 and still renews with the new gateway after RB. Define the inventory guarantee as "the rows the timer served", with separate, stated outcomes for the pinned names and for the proof names. (The store change now says what serves and renews a proof name on each of its own rollback paths; this change has to say it for RB.)

**9. Compose rollback with the sibling's unit lifecycle** (hits D3's undo column and D4, steps 2 and 3).

- D3 and D4, and `scripts/deploy.sh:121–122`, say "restore and restart". For the gateway binary `899b72c6` as a target, `add-gateway-serving-query` measured that restoring the old unit before stopping the service leaves the socket behind and prevents the next bind (its `design.md`, rollout). Also, the unit that is running at R0 may already be that change's.
- Required: identify both saved versions, and use that change's order (stop, verify the socket is removed, restore, daemon-reload, start) whenever the rollback crosses that boundary. Test the return to the socket-enabled version after the rehearsal of RB with both programs.
- The two "not an allowed state" rows of D4 are prohibitions in a runbook only. Independent deploys and controller rollbacks remain possible (`scripts/deploy.sh:106–123`, `scripts/release_control.py:298–311`). Say how the window excludes independent changes, or detects and repairs them promptly, activation failure included. The hourly error about a late freeze checks neither program's version.

Two "can follow" items of that review also belong here.

**10. Adoption implementation** (can follow 1; hits D1). Give each run of `apply` a private staging place and clean only abandoned work. Exempt that cleanup from the requirement that `apply` changes no file that existed before it ran. Sync the relevant parents on both sides of the publication, including the state root if `acme` was created (`native/mjolnir_gateway/src/store.rs:95–111`). Fail closed where the no-replace rename is not supported. Treat the "same leaf, same authority" shortcut as insufficient evidence for the final verification. Correct the wording of TG28 so that only the provenance says `adopted`. And, new with the store design: place `apply` in the order of the store lock.

**11. Rehearsal mechanics** (can follow 3; hits D5). For rehearsal steps 3 to 5, use isolated test accounts already configured for the stand-in CA in each old output directory, or demonstrate an equivalent isolated setup first. The old rpc passes no directory argument (`lib/mjolnir/api/certs.ex:325–347`), the one-shot defaults to a public CA, and the override is test-only (`native/mjolnir_gateway/src/main.rs:2119–2126`, `hooks.rs:1–8`). Saved credentials take a different path (`native/mjolnir_gateway/src/acme.rs:506–531`). Prove that the observed order reached the stand-in and that a renewed fixture can leave the old thirty-day window.

The review's table of test coverage names these assertions for the requirements that moved here: `plan` writes nothing; `apply` skips every `keep` row; resume after an undo; the frozen message and its stated end.

**12. A first-issue count that survives a restart** (review round 3 of `add-one-certificate-store`, "For the owner" 1; its `steer.md`, point 20). In that change the count of first certificates for requested names is in memory: a restart releases another ten distinct starts and clears the account hold, while renewals and pinned names share the CA's capacity. Persist the count before admission is widened beyond proof names.

## Owed to the spec deltas once add-one-certificate-store is folded

The deltas under `specs/` hold only what can be written against the living specs of today: two removals, and the added requirements for adoption, the renewal owner, the freeze and the end of controller writes. The following changes are to requirements that `add-one-certificate-store` adds or modifies, so they can be written, and given their base stamps, only after that change is folded.

- `gateway-certs`, "Certificate requests are admitted only for names on the store allow-list": removed.
- `gateway-certs`, "A request for an allow-listed name writes only the requests file": replaced by "The controller does not write the base gateway configuration", which is in this draft's delta as an added requirement for now.
- `gateway-certs`, "The controller reports a certificate when the gateway serves it": for every name, without the clause about names that are not on the list.
- `gateway-certs`, "The store records what produced each stored certificate": the word `adopted` is written.
- `site-certs`, the four requirements that change modified with a rule scoped to the allow-list: the scoped rule becomes the rule; the `[[cert]]` install and the `partial` field go; with no answer from the gateway the list is `503 gateway_unavailable`.
- `site-certs`, "A name on the store allow-list is issued by request": merged into "Certificate lookup prefers an app, then a live site alias".
- The Purpose paragraphs of both capabilities.
