# Tasks

Design decisions are cited as D1 to D12. A test is done when it fails without the code it covers. Gateway tests (TG) run with `cd native && cargo test -p mjolnir-gateway` (unit tests and `tests/live_gateway` against the stand-in CA and stand-in Cloudflare). Controller tests (TC) run with `mix test`; client tests with `cargo test -p mjolnir-client`. Rehearsal tests (TR) and every Linux-only run happen in a Mjolnir VM on the server, not on the host. Numbering was redone in revision 2; "Answers to review round 1" in `design.md` cites these numbers.

## Before the build

- [ ] P1 Review of this contract accepted (advise, other family)
- [ ] P2 `add-gateway-serving-query` has landed. Its contract as amended (`3e226057`) was read and this contract brought in line with it in revision 3 (`design.md`, "After the sibling's amend"). Read it once more as built: `Mjolnir.Gateway.Serving.fetch` and its seams (`:serving`, `:unit_pids`), the operation table of the gateway's `serving` module, the meaning of `bad_request`, and the limits. If any differs from what D7 assumes, bring D7 and the `gateway-serving-query` delta in line before starting

## Gateway (`native/mjolnir_gateway/`, `systemd/gateway.toml.example`)

- [ ] G1 Declared issuer of every name: the rule order of D2, the `certificates` key on `[[domain]]`, reserved names, the tie rule for two apexes, the pin unchanged
- [ ] G2 Requests file: location, bounded reader, limits, version, behaviour when missing or unreadable, outside the configuration digest, the digest of the accepted bytes (D4)
- [ ] G3 Authority record: the reading table, claim, transfer, held, blocked, and the second look at snapshot and record before a certificate is stored (D3). Written through the store module only
- [ ] G4 Provenance record keyed by the leaf's fingerprint, written before its bundle, at most two entries, read only for reporting (D3)
- [ ] G5 HTTP-01 in the pass: order, challenge table with removal on every ending, one account; token, zone lookup, TXT and TXT cleanup confined to the DNS-01 path; the token out of the account's identity (D1, D5)
- [ ] G6 Choice of the next name after every attempt, the cursor, the wake times, the first-issue allowance per process, account state kept apart from name state (D6)
- [ ] G7 `config check --json`: `http01`, a row for every declared, reserved and requested name, `--requests`. `config classify --json <host>` on the tolerant loader (D8)
- [ ] G8 `cert adopt plan | apply | verify`: raw block inventory, renewal owner, staging and publication that cannot replace, read-back through the store's reader, sync of the ancestors (D9)
- [ ] G9 `cert authority show | set` (D3)
- [ ] G10 The `certificates` operation in the operation table of the gateway's `serving` module: one snapshot of the catalog, the issuer's per-name, account and allowance state as values only the issuer writes, `kind` words in place of messages, no use of the prepared `applied` bytes and no touch of the status counters (D7)
- [ ] G11 Example configuration shows `certificates` and a manual `[[cert]]`
- [ ] G12 `systemd/mjolnir-gateway.service` is not edited by this change: no command added, no `KillMode=`, no `Delegate=`; the serving gateway starts no child process (the peer check of `add-gateway-serving-query` D16 rests on it)

## Controller and client (`lib/`, `config/`, `test/`, `scripts/`, `systemd/`, `native/mjolnir_client/`)

- [ ] C1 `Mjolnir.Gateway.CertRequests`: one process owns the file; durable replacement with its own writer; the fault state; reconciliation against the gateway's digest at start, after a change and on a timer; `request/2` with binding and caller, `withdraw/1`, `list/0`, `seed/0` (D4, D10 H3, D11)
- [ ] C2 `Mjolnir.API.Certs.issue/2` as D7 steps 1 to 5, with the one loader call of D8. Every read of the socket is `Mjolnir.Gateway.Serving.fetch` with the second request line and the checked fields of D7; no other code opens the socket, and the peer check, deadline and bounds of that function are not changed
- [ ] C3 The projections of D7: `cert_present` as a boolean with `cert_state` beside it, `GET /api/certs` from the `certificates` operation with today's filter and string forms, and the router's mapping of 200, 202, 409, 500 and 503
- [ ] C4 `MJOLNIR_CERT_INSTALLS` (`open`, `frozen`; unset means `open`; any other set value means `frozen` and is logged as an error) and `MJOLNIR_CERT_INSTALLS_FROZEN_UNTIL`, the refusal and its message, the hourly error once the time has passed; `CertRequests.status/0` and the line at start that report the mode in force in the running process (D10)
- [ ] C5 Remove `lib/mjolnir/gateway/certs.ex`, `renew_due` and the one-shot issue, `BaseFile.transact/1`, `systemd/mjolnir-cert-renew.{service,timer}`; `scripts/deploy.sh` no longer installs the timer and disables it on the host
- [ ] C6 `mj`: `cert issue` prints a hint with a `pending` result; `domain` and `apps` print `cert_state` when present. `scripts/smoke-custom-domain.sh` asserts that the hash of `gateway.toml` is the same before and after an issue, and probes the origin with the server name apart from the public probe

## Tests that can fail

Gateway:

- [ ] TG1 A requested name is issued over HTTP-01: `bundle.pem`, `authority` (`request`) and a provenance entry for the leaf exist, the name is served by SNI, and the base configuration and every drop-in are byte for byte unchanged
- [ ] TG2 A renewal changes files only under `acme/names/<name>/` and `acme/account.json`: every other path under the configuration directory and the state directory keeps its hash
- [ ] TG3 The CA refuses the renewal of a name with a usable stored certificate: the served leaf and the bundle bytes do not change, and the attempt record holds a wait of at least an hour
- [ ] TG4 Three HTTP-01 names are due and the first is refused: the other two are stored in the same pass, and the first is not ordered before its wait ends (`mjolnir-l2g1`)
- [ ] TG5 A request for a pinned name, for a name of a `dns-01` apex, and for a `[[cert]]` host: no HTTP-01 order reaches the CA, no file changes, no directory is created
- [ ] TG6 Request names `../x`, `a/b`, `UPPER.example.com`, `*.example.com`, `a.example.com.`, a 300-byte name and a name with an empty label are skipped while a valid name beside them is wanted; no path is created outside `names/`. Name 1,001 of a file is ignored. A file of exactly 1,048,576 bytes is accepted and one of 1,048,577 is refused, through the bounded reader
- [ ] TG7 A file with `version` 2, and one that is a directory or a FIFO: the previous list stays in force and the refusal is reported
- [ ] TG8 A requests file that is not JSON: the gateway starts and serves; on reload the previous list stays, a route added in the same reload is live and `applied-config` holds the new digest. A valid new request leaves `applied-config` unchanged and changes the reported requests digest
- [ ] TG9 An HTTP-01 attempt sends no request to the stand-in Cloudflare, with a token present. With no token an HTTP-01 name is issued, the DNS-01 names are skipped, and the stand-in Cloudflare received no request of any kind, TXT cleanup included
- [ ] TG10 A requested name that is due: a `[[cert]]` for it is added and the gateway reloaded, no order is created; the block is removed and the gateway reloaded, the name is renewed. The same with a held authority in place of the block
- [ ] TG11 A parent apex with a base route equal to the suffix of a child apex, the two with different `certificates` values: the child's value decides with the blocks in either order, and `config check` warns
- [ ] TG12 With the pin set, a base route the pin omits is reserved: a request for it orders nothing. A name of a `none` apex with a request orders nothing. Both are reported as reserved, and a third, undeclared, requested name is ordered
- [ ] TG13 A configuration shaped like production (twelve `[[domain]]` blocks, the base routes, the keys of H3): with the pin, `names` is the six; without it, the eleven of D2; `certificates` has a row for each of the 22 names with the issuer or the reason in D2's table
- [ ] TG14 An apex changed from `http-01` to `dns-01` while an HTTP-01 order for the name is held open at a test gate: the order completes, its certificate is not stored, the next order is DNS-01. The CA refuses that one: after a restart the authority reads `dns-01`, the earlier bundle has the same bytes and is served. The apex is changed back: the authority returns to `http-01` and the name is renewed when due
- [ ] TG15 The same in the other direction, `dns-01` to `http-01`
- [ ] TG16 A request for an undeclared name whose directory holds a bundle with authority `dns-01`, with `http-01`, and with no record: no order, bundle bytes unchanged, state `held`, served. After `cert authority set <name> request` the name is ordered when due; a refused order leaves the incumbent served
- [ ] TG17 Reading the record: an empty directory and one with only an attempt record are unclaimed and are claimed by the declared issuer; a bundle with no record reads `dns-01`; a record that is unreadable, a directory, an unknown word, or 65 bytes long blocks every issuer and the bundle is served
- [ ] TG18 A transfer whose record cannot be written: no order in that pass, state `blocked`, the incumbent served, and the next pass transfers and orders
- [ ] TG19 Provenance: reported for the served leaf only when a recorded fingerprint equals it; killed between the provenance entry and the bundle, the served leaf keeps its earlier provenance; a bundle from before this change is `unknown`; changing the authority does not change the provenance. `cert authority set` during an open order makes that order's certificate be dropped
- [ ] TG20 Twelve new requested names, one requested name due for renewal and one base-declared name due: the base name is ordered first, the renewal second, ten first issues follow and two are `deferred`
- [ ] TG21 Twenty-five requested names without a certificate, the second refused every time, with a test clock: the first twenty-five orders fall in three windows (ten, ten, five) in file order, and the second name's next order comes only after all of them
- [ ] TG22 After ten first orders and a restart: five untried names are ordered, and none of the ten is ordered before its recorded wait ends
- [ ] TG23 An attempt that never completes ends at its five-minute limit, uses one place, and the pass goes on to the next name
- [ ] TG24 Two deferred names are ordered within the stated bound once the first place frees, with no reload and a pass interval of twelve hours
- [ ] TG25 A renewal that becomes due while a first issue is open is the next order. A renewal that becomes due while the issuer is idle is ordered within the stated bound with no reload. A failed name is ordered when its wait ends and not before
- [ ] TG26 The CA refuses the account registration with three HTTP-01 names due: no order, no attempt record, no place used, the account's wait reported with its end and no name reported failed; the names are ordered when the wait ends. One refused order: only that name waits and no account wait is reported
- [ ] TG27 `cert adopt plan`: the verdicts of D9 for a single-name certificate, one with several names, an expired one, a key that does not match, and a wildcard host that the loader skips (read from the raw block). A row the old renewal served with no declaration after removal has renewal owner `none` and `plan` exits non-zero; with a request it becomes `adopt`; with `--accept-unrenewed` the exit is zero and the row is printed. The earliest refusal instant and the abort instant are printed
- [ ] TG28 `apply` stores a directory whose key and full chain equal the source through the store's reader, with authority and provenance `adopted`; the source files and the configuration keep their bytes and modification time; a second run changes nothing
- [ ] TG29 Competing commits: the gateway creates the name's directory after `apply` inspected and before it publishes, and the row is refused with the gateway's files unchanged; two `apply` processes at once publish each row exactly once
- [ ] TG30 An injected sync failure on the staged files, on `names/` and on `acme/`: the row is `not durable`, the exit is non-zero, and a rerun with a working sync succeeds
- [ ] TG31 A directory holding the same leaf with no authority, and with another authority, is a conflict and nothing is written; a directory holding another certificate is refused and unchanged; an empty directory is refused
- [ ] TG32 `apply` killed at every step: `names/` never holds part of a directory or a bundle without its authority, the staging place is cleaned by the next run, and that run completes
- [ ] TG33 `verify --candidate` exits non-zero and names the host when a block is removed for a name that was not adopted, when ACME is disabled in the candidate, when the adopted name's authority would be held, when the selection for the host is not the stored exact entry, and when the chain in the store differs from the block's; it exits zero when every removed block passes
- [ ] TG34 The `certificates` operation: entries carry the lookup host apart from the names (a `[[cert]]` whose certificate names only a wildcard), source, dates, fingerprint, the CA's name, authority and provenance, and no key or path
- [ ] TG35 With a host, `served` equals the certificate a TLS handshake for that name receives, for an exact `[[cert]]`, an exact stored name, a wildcard and the default. With no TLS listener configured, and with no usable certificate at all, `served` is null and the host is neither covered nor exact
- [ ] TG36 The operation keeps the socket's rules: a caller that is neither root nor the gateway's user receives nothing; a client that never reads is dropped at the deadline while proxied requests and a reload go on; the whole answer with 1,000 requested names, each with a failed last attempt, is within the answer limit; an answer for one host holds that host's entries only; a request over the request limit gets the socket's size error
- [ ] TG37 A certificate the issuer stores appears in the next answer with no reload, and `started`, `finished` and `generation` of the serving answer are what they were before the store and before the `certificates` request. Two names refused in the same second have different attempt numbers; after a restart the instance differs and no last attempt is reported. The requests digest follows an accepted file and stays, with `refused` and its kind, after a bad one. The account wait with its kind and the used-up allowance are reported
- [ ] TG38 The challenge answer is served with status 200 while its attempt runs and 404 after it ends by success, refusal, timeout, a dropped certificate and a panic; an unknown token is 404; the webroot directory stays empty
- [ ] TG39 While an HTTP-01 order is open, a file in the webroot is still served at its token path, so `cert issue` and the relay's script work during issuance
- [ ] TG40 `config check --json --requests FILE` reports the candidate's names; `certificates = "tls-alpn"` fails the check; `config classify --json` with a drop-in that does not parse exits zero, and with a missing base file prints class `reject`, `http01` false and a null declaration; without `--json` it prints the one word it prints today
- [ ] TG41 The site alias of a requested name is deleted while its order is open: the order completes and the certificate is stored
- [ ] TG42 Two distinct canonical names never share a directory, including `a--b.example.com` and `a-b.example.com`, and the directory name maps back to the name (`mjolnir-v8g6`)
- [ ] TG43 With the pin set, the DNS-01 list equals the pin whatever `certificates` and `[[cert]]` say
- [ ] TG45 No message text: the CA refuses a validation with a message that quotes a marker string served by the name's own server, the loader refuses a requests file, and the account registration is refused with a message; the answer holds `validation`, the refusal kind and the account kind, and the marker and the messages appear nowhere in it. An `issuer_dn` with a control byte and 400 bytes is cut and made printable
- [ ] TG44 Cutover and its undo: with adopted bundles, a reload without the blocks serves the same leaf and chain for every host as before, and a reload with the blocks restored does too

Controller and client:

- [ ] TC1 Issue writes `cert-requests.json` and nothing else: a write to the base configuration path, or under the certificate directories, fails the test. The row holds binding, reference and caller
- [ ] TC2 A name the loader reports as `manual` or reserved: 409 `name_managed_by_gateway`, file unchanged, no reload. A name the base configuration declares with `http-01`: no request written, and the answer follows what the gateway serves
- [ ] TC3 Fifty concurrent requests for fifty names leave fifty names in the file
- [ ] TC4 A full file gives 503 `certificate_requests_full` for a new name and is unchanged; a loader without `--json`, or with `http01` false, gives 503 `certificate_requests_unsupported`
- [ ] TC5 The owning process is stopped after the rename and before the reload: at its next start it reloads until the gateway reports the file's digest, with no API call
- [ ] TC6 The gateway refuses the reload: the process retries on its timer and stops when the digests are equal
- [ ] TC7 A withdrawal whose first reload is lost is retried until the gateway reports the digest of the file without the name
- [ ] TC8 A request for a name already in a full file: not `certificate_requests_full`, file bytes unchanged, and the digest comparison runs
- [ ] TC9 A file that is not JSON, has `version` 2, or has a row without `name`: every request and withdrawal is 503 `certificate_requests_unreadable` and the file keeps its bytes. A row with a field the controller does not know keeps that field through a rewrite
- [ ] TC10 An injected failure of the file sync, and of the directory sync after the rename: the caller gets 503 `certificate_requests_unwritable`, and the process's list is what the disk holds
- [ ] TC11 With no answer from the gateway the process reloads once per change and once at start, and reports the list as not acknowledged
- [ ] TC12 `unchanged` when the look before the write saw the name served exactly; `installed` when it did not and a later answer does; 202 `pending` when the time runs out, with the name still in the file
- [ ] TC13 500 `cert_issue_failed` only for a failed attempt that is newer than the look before the write: a higher attempt number in the same instance, or another instance. A failure already reported before the call, in the same second or earlier, gives `pending`. Without the earlier answer a failure is never attributed
- [ ] TC14 A host is not counted as served when the answer says the TLS listener is not bound, when `served` is null, or when only the default certificate would be selected
- [ ] TC15 Through the router: 200, 202, 409, 500 and each 503 with its error word; `not_after` is a string in today's form or null; the body has `fqdn`, `status`, `not_after` and no PEM. A 500 has `reason` equal to the gateway's kind word, and neither the body nor the log holds text of the CA
- [ ] TC16 With the setting unset, and with `open`, a new name is admitted and written. With `frozen` a new name is 503 `certificate_installs_frozen` with the message and nothing written, while a name already requested and a base-declared name are answered as when open. With `frozzen` the controller behaves as frozen and logs the value as an error at start. After the stated end the hourly error is logged
- [ ] TC17 Frozen: `withdraw/1` is refused; setting an app's domain still works
- [ ] TC18 `cert_present` is true, or false, never null, for an app with a custom domain and in the answer to setting a domain, in every state of the gateway; `cert_state` is `served`, `absent` or `unknown`. The answers parse with the response types of the `mj` client as deployed today (a test that pins those types)
- [ ] TC19 `GET /api/certs`: `host` is the lookup host (a block whose certificate names only a wildcard), today's filter holds for the operator, an owner, an alias and an unreadable alias index, the fields are strings, and no answer from the gateway gives 503 `gateway_unavailable`
- [ ] TC20 A site alias with a drop-in that does not parse: the request is added and the call ends 200 or 202, end to end with the real loader
- [ ] TC21 A missing base file gives 503 `certificate_requests_unsupported`; a base file that cannot be read gives 503 `gateway_config_unreadable`; neither adds a request
- [ ] TC22 The controller refuses, on its own, a write that would exceed 1,000 names or 1 MiB, independent of the gateway's limits
- [ ] TC23 `seed/0` adds a `[[cert]]` host that is an app domain or a live site alias, with binding, reference and caller `seed`; skips one that is neither or that the base configuration declares; skips and reports one whose alias index cannot be read
- [ ] TC24 The refusals of `site-certs` (wildcard, scope, `name_not_found`, `host_routed_elsewhere`, `alias_index_unreadable`, `gateway_config_unreadable`) still hold and write no request
- [ ] TC25 No code path starts `mjolnir-gateway cert issue`, and `BaseFile.transact/1` no longer exists
- [ ] TC26 `mj cert issue` against a 202 prints `pending` and exits zero; against 409 and 503 it exits non-zero with the body. `mj domain` prints `unknown` for `cert_state` `unknown`
- [ ] TC27 A second request for a name through another binding or caller updates the row's binding fields, keeps the name, and causes no order
- [ ] TC28 No answer, four ways, through the `:serving` and `:unit_pids` seams: a peer outside the gateway's unit, no entry at the path, a reply that fails a check, and `bad_request`. In each, `cert_state` is `unknown`, an issue returns `pending`, the list is 503, and the log names which of the four it was. With `bad_request`, a publication in the same test is still confirmed through the socket and not by inference. With the publication setting `off`, certificate reads are still made and answered
- [ ] TC29 The checks on a certificate answer: a field of the wrong type, a word outside its list, a name with a slash, 101 names, an `issuer_dn` of 256 bytes, and `covered` true beside a null `served`, each make the reply unusable; an unknown extra key is dropped and the reply used; no atom is made and the log holds no bytes of a reply. A test that fails when any module but `Mjolnir.Gateway.Serving` opens the socket
- [ ] TC30 `CertRequests.status/0` reports the mode in force in the running process, the stated end, the number of requests and the acknowledgement: a controller started without the setting reports `open` although the environment file has since gained `frozen`, and reports `frozen` after a restart. The line at start names the mode

Rehearsal (D10, R0a), in a Mjolnir VM with the previous binaries of gateway and controller and short-lived certificates from the stand-in CA:

- [ ] TR1 R1 to H5 forward, with one row inside its renewal lead at H5: the issuer renews it, the probe accepts that successor and refuses an unrelated certificate; every other row serves the fingerprint of H2
- [ ] TR2 An install attempted between H1 and R6 is refused with `certificate_installs_frozen`. With the setting left out at H1, `status/0` answers `open` and the handoff stops before H2 with nothing seeded or copied
- [ ] TR3 Procedure RB with the gateway kept: the old timer renews a row through its next due date, the old list shows every inventory row, and the new gateway creates no order for a row
- [ ] TR4 Procedure RB with both programs: the previous gateway starts on the result, with authority and provenance files, the requests file and the staging place present, serves every row, and the old timer renews a row through its next due date
- [ ] TR5 A paused handoff: H1 done and H5 not reached within the limit; the undo runs and the old timer renews a row that is due
- [ ] TR6 The uid, mode and readability of every file `apply` reads and writes, as the gateway's user, on a tree copied with production's ownership

## Rollout (D10; each step needs the human's go-ahead for production)

- [ ] R0 Save the rollback material, the timer units and their enabled state included; run `plan` from the staged new binary
- [ ] R0a Rehearsal: TR1 to TR6 pass
- [ ] R1 Gateway deployed, configuration unchanged; `config check --json` gives the same `names` as before; every row serves at the origin
- [ ] R2 Proof: one operator name with no certificate today is issued over HTTP-01 into the store on production
- [ ] R3 Gate: every row at least seven days from refusal; every row has a renewal owner; the new controller release is staged
- [ ] H1 `MJOLNIR_CERT_INSTALLS=frozen` and the end time set; timer stopped and disabled, nothing in flight; new controller active. `CertRequests.status/0` on the running controller answers `frozen`, or the handoff stops here
- [ ] H2 Baseline: base file saved; fingerprint and `not_after` of every row from the origin with the server name; the public result recorded apart
- [ ] H3 Requests seeded and acknowledged; `certificates` set on the apexes; `plan` has no row `none`
- [ ] H4 `apply`
- [ ] H5 `verify`, adopted blocks removed, `config check`, reload; every row serves its H2 fingerprint or a verified successor. Reached within two hours of H1, or the handoff is undone
- [ ] W The abort instant is the due date of R6 and the value of `MJOLNIR_CERT_INSTALLS_FROZEN_UNTIL`
- [ ] R6 Close: installs `open`, by the abort instant. The human's go-ahead
- [ ] R7 File the bead for deleting `/etc/mjolnir/certs/<slug>` of adopted rows and `issued/`
- [ ] R9 ADR `docs/decisions/0026`, `docs/runbooks/application-releases.md`, CLAUDE.md and the deploying guide describe the new procedure, the freeze setting, procedure RB and `cert authority set`

## Not owed here

- R8, dropping the pin: `mjolnir-xies`, after R6, after the previous gateway binary stops being a rollback target, and after the candidate name sets were compared, Mimir included.
- Entitlement, automatic withdrawal and an allocation per owner: `mjolnir-nq5x` (D11).
- A durable first-issue count and cursor, and the account key inside one commit point: `mjolnir-08hs.3` (D12).
- Fold: the Purpose paragraphs of `gateway-certs` and `site-certs` still describe `[[cert]]` installs and need rewriting when this change is folded.
