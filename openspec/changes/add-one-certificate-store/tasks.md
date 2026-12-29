# Tasks

Design decisions are cited as D1 to D12. A test is done when it fails without the code it covers. Gateway tests run with `cd native && cargo test -p mjolnir-gateway` (unit tests and `tests/live_gateway` against the stand-in CA and stand-in Cloudflare). Controller tests run with `mix test`. Linux-only runs happen in a Mjolnir VM on the server, not on the host.

## Before the build

- [ ] P1 Review of this contract accepted (advise, other family)
- [ ] P2 `add-gateway-serving-query` has landed, and its author accepts a second reading operation on the socket (its design says "there is one operation"). Read its contract again as built; if its framing, limits or module names changed since `c76cf5b8`, bring D7 and the `gateway-serving-query` delta in line before starting

## Gateway (`native/mjolnir_gateway/`, `systemd/gateway.toml.example`)

- [ ] G1 Declared issuer of every name: the rule order of D2, the `certificates` key on `[[domain]]`, the pin unchanged
- [ ] G2 Requests file: location, parser, limits, behaviour when missing or unreadable, outside the digest (D4)
- [ ] G3 `owner` record and the order rule of D3, written through the store module only
- [ ] G4 HTTP-01 in the pass: order, challenge table, no token needed, one account (D1, D5)
- [ ] G5 Pass order and the ten-an-hour bound (D6)
- [ ] G6 `config check --json`: `http01`, `certificates`, `--requests` (D8)
- [ ] G7 `cert adopt plan | apply | verify` (D9)
- [ ] G8 Example configuration shows `certificates` and a manual `[[cert]]`
- [ ] G9 The `certificates` operation on the query socket, and the issuer's per-name state as a value only the issuer writes (D7)

## Controller (`lib/`, `config/`, `test/`, `scripts/`, `systemd/`)

- [ ] C1 `Mjolnir.Gateway.CertRequests`: one process owns the file; `request/2`, `withdraw/1`, `list/0`, `seed/0` (D4, D10 R3)
- [ ] C2 `Mjolnir.API.Certs.issue/2` as D7 steps 1 to 4; `cert_present` and `GET /api/certs` from the `certificates` operation, through the client module that `add-gateway-serving-query` adds
- [ ] C3 Remove `lib/mjolnir/gateway/certs.ex`, `renew_due` and the one-shot issue, `BaseFile.transact/1`, `systemd/mjolnir-cert-renew.{service,timer}`; `scripts/deploy.sh` disables the timer on the host and no longer installs it
- [ ] C4 `mj cert issue` prints a `pending` result without treating it as an error; `scripts/smoke-custom-domain.sh` asserts that the hash of `gateway.toml` is the same before and after an issue

## Tests that can fail

Gateway:

- [ ] T1 A requested name is issued over HTTP-01: `names/<name>/bundle.pem` and `owner` (`http-01`) exist, the name is served by SNI, and the base configuration and every drop-in are byte for byte unchanged
- [ ] T2 A renewal changes files only under `acme/names/<name>/` and `acme/account.json`: every other path under the configuration directory and the state directory keeps its hash
- [ ] T3 The CA refuses the renewal of a name with a usable stored certificate: the served leaf and the bundle bytes do not change, and the attempt record holds a wait of at least an hour
- [ ] T4 Three HTTP-01 names are due and the first is refused: the other two are stored in the same pass, and the next pass does not order the first before its wait ends (`mjolnir-l2g1`)
- [ ] T5a A request for a pinned name, and for a name of a `dns-01` apex: no HTTP-01 order reaches the CA, no file changes
- [ ] T5b A request for a `[[cert]]` host: no order, no directory created
- [ ] T5c A request for an undeclared name whose directory holds a bundle with no `owner`: no order, bundle bytes unchanged, state `held`; after the directory is removed and the gateway reloaded the name is ordered
- [ ] T5d Without the pin, a `[[cert]]` host under a `dns-01` apex and every name of an `http-01` or `none` apex: the stand-in Cloudflare sees no TXT record and the CA no DNS-01 order for them
- [ ] T5e An apex changed from `http-01` to `dns-01`: the DNS-01 issuer takes the name over when it is due; stopped between the `owner` write and the order, the old bundle is still served and `owner` reads `dns-01`
- [ ] T5f An `owner` file that is unreadable, and one that holds an unknown word: no issuer orders the name and its bundle is served
- [ ] T6 Request names `../x`, `a/b`, `UPPER.example.com`, `*.example.com`, `a.example.com.`, a 300-byte name and a name with an empty label are skipped: no order and no path created outside `names/`. Entry 1,001 of a file is ignored
- [ ] T7 A requests file that is not JSON: the gateway starts and serves; on reload the previous list stays, a route added in the same reload is live and `applied-config` holds the new digest
- [ ] T8 The challenge answer is served with status 200 while its order is open and 404 after the attempt ends; an unknown token is 404; the webroot directory stays empty
- [ ] T9 With no Cloudflare token an HTTP-01 name is issued and the DNS-01 names are skipped
- [ ] T10 Twelve new requested names in one pass: ten are ordered, two wait; a base-declared name that is due in the same pass is ordered before all of them
- [ ] T11 A configuration shaped like production (twelve `[[domain]]` blocks, the base routes, the keys of R3): with the pin, `names` is the six; without it, the eleven of D2; `certificates` gives each of the 22 names the issuer in D2's table
- [ ] T12 `cert adopt`: `plan` gives the verdicts of D9 for a single-name certificate, one with several names, a wildcard host, an expired one, a key that does not match and a name with no issuer after removal. `apply` stores a bundle whose leaf equals the source, leaves the source files and the configuration with the same bytes and modification time, and does nothing on a second run. A directory holding another certificate is refused and unchanged. Killed between the `owner` write and the bundle, and killed between two rows, a second run completes; at no kill point is there an HTTP-01 bundle without `owner`
- [ ] T13 `verify --candidate` exits non-zero and names the host when a block is removed for a name that was not adopted, and exits zero when every removed block was
- [ ] T14 Cutover and its undo: with adopted bundles, a reload without the blocks serves the same leaf for every host as before, and a reload with the blocks restored does too
- [ ] T15 Two distinct canonical names never share a directory, including `a--b.example.com` and `a-b.example.com`, and the directory name maps back to the name (`mjolnir-v8g6`)
- [ ] T16 With the pin set, the DNS-01 list equals the pin whatever `certificates` and `[[cert]]` say
- [ ] T17 The `certificates` operation: the catalog entries carry source, issuer, dates and leaf fingerprint and no key or path; with a host, `served` equals the certificate a TLS handshake for that name receives, for an exact `[[cert]]`, an exact stored name, a wildcard and the default; a certificate the issuer stores appears in the next answer with no reload and the same generation; a failed attempt shows `failed` and the CA's message
- [ ] T18 The operation keeps the socket's rules: a peer that is neither root nor the gateway's user receives nothing, and a client that never reads is dropped while proxied requests and a reload go on

Controller:

- [ ] T20 Issue writes `cert-requests.json` and nothing else: a write to the base configuration path, or under the certificate directories, fails the test. Query answers "served" gives 200 `installed`; "failed" gives 500; no answer in time gives 202 `pending`, and the name is still in the file
- [ ] T21 A name the gateway reports as declared by `pin`, `cert` or `domain`, and that is not in the file: 409 `name_managed_by_gateway`, file unchanged, no reload
- [ ] T22 `cert_present` follows the query and is `null` when the gateway cannot be asked; `GET /api/certs` is 503 then. An answer of `bad_request` (a gateway without the operation) counts as no answer, and an issue against it returns 202 `pending` with the name in the file
- [ ] T23 Fifty concurrent requests for fifty names leave fifty names in the file
- [ ] T24 A full file gives 503 `certificate_requests_full` and is unchanged; a gateway without `"http01": true` gives 503 `certificate_requests_unsupported`
- [ ] T25 `seed/0` adds a `[[cert]]` host that is an app domain or a live site alias, skips one that is neither, and skips and reports one whose alias index cannot be read
- [ ] T26 The refusals of `site-certs` (wildcard, scope, `name_not_found`, `host_routed_elsewhere`, `alias_index_unreadable`, `gateway_config_unreadable`) still hold and write no request
- [ ] T27 No code path starts `mjolnir-gateway cert issue`, and `BaseFile.transact/1` no longer exists

## Rollout (D10; each step needs the human's go-ahead for production)

- [ ] R0 Save the rollback material; record `not_after` and fingerprint of every public host by a TLS handshake from outside the host; `plan` shows no moved name under 7 days
- [ ] R0a Rehearsal in a Mjolnir VM with a copy of the production configuration: R1 to R5, then start the saved previous binary on the result and confirm that it starts and serves the moved names
- [ ] R1 Gateway deployed, configuration unchanged, every host serves its recorded fingerprint
- [ ] R2 Controller deployed, timer disabled
- [ ] R3 Requests seeded; `certificates` set on the apexes; `config check --json` reviewed
- [ ] R4 `apply`; no row "no issuer after removal"
- [ ] R5 `verify`, blocks removed, every host serves its recorded fingerprint
- [ ] R6 File the bead for deleting `/etc/mjolnir/certs/<slug>` and `issued/`
- [ ] R7 The ADR (number from the orchestrator), `docs/runbooks/application-releases.md`, CLAUDE.md and the deploying guide describe the new procedure and the rollback combinations of D10

## Not owed here

- Dropping the pin: `mjolnir-xies`, after R5 and after the previous gateway binary stops being a rollback target.
- Fold: the Purpose paragraphs of `gateway-certs` and `site-certs` still describe `[[cert]]` installs and need rewriting when this change is folded.
