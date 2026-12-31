# Rollout record: add-one-certificate-store

Host `45.76.77.97`. Times are UTC. Steps A0 to A2 were done by the orchestrator on 2026-12-30 under the owner's grant for this campaign ("deploy each change once it's accepted & tested"). A3 and later are the owner's.

## Before the rollout

- Reviews: gateway accepted at `053cfd78` (`reviews/2026-12-30-code-gateway-4.md`), controller at `a9ec7123` (`reviews/2026-12-30-code-controller-9.md`). Test-only commits after that: `1d0676c9`, `eeb56799`.
- Linux, OTP 27.3 (production's): six runs of the controller suites at `eeb56799` fail no test of this change. The suite as a whole is not green on that VM: it fails the same families of tests on the live release `980bce60` (bead `mjolnir-08hs.16`).
- Rehearsal: `rehearsal.md` (`b88df5b2`), TR1 to TR13 pass. Finding F1 (bead `mjolnir-08hs.18`) blocks A3.

## A0, saved state (17:20)

`/var/lib/mjolnir/rollback/cert-store-2026-12-30/` (mode 0700, root):

| File | What |
|---|---|
| `mjolnir-gateway` | the running gateway binary of `980bce60`, SHA-256 `a4cefdac43f115390fd7dc05762df9f9ebe91e1b3f2d24b1f3eb1a76aeac7fa3` |
| `mjolnir-gateway.service` | its unit file |
| `gateway.toml`, `gateway.d/` | configuration; `gateway.toml` SHA-256 `1093f3bc1b36043443388761987e4a2885bf2c462410e3381cc2f4b9b8e83fdc` |
| `controller-release.txt` | `/opt/mjolnir-releases/980bce60b4e0-20261229T231638Z-61439` |
| `fingerprints.txt` | SHA-256 fingerprint and expiry served on port 443 for 33 names: the six pinned names (wildcards probed as `probe.<apex>`) and the 27 `[[cert]]` hosts |
| `api-certs.json` | the body of `GET /api/certs` |

No requests file existed; `MJOLNIR_CERT_STORE_NAMES` is not set in the environment file.

## A1, gateway (active 17:37:53)

`./scripts/deploy.sh root@45.76.77.97 --gateway` from `b88df5b2`; build 8 min 39 s. Checks, all against A0:

- unit active, `NRestarts=0`; `mjolnir-gateway serving` answered by the unit's main process (pid 3417017)
- `config check --json`: the same six `names`; 42 certificate rows: 27 `manual` by `cert`, 6 `dns-01` by `pin`, 9 `[[domain]]` rows with no issuer; none requested; `http01` true
- issuer log: requests `source="missing"`, then `state="idle"`, "no certificate is due"; no order; nothing new under `acme/names/`
- all 33 fingerprints and expiries equal `fingerprints.txt`; hash of `gateway.toml` unchanged

The live controller `980bce60` ran beside this gateway from 17:37 to 17:53.

## A2, controller (active 17:53:17)

`deploy.sh --app-only` with the call page variables, from `b88df5b2`; staged tree `/opt/mjolnir-releases/b88df5b24f54-20261230T173831Z-39313`.

The activation stopped twice before its switch on `TimeoutError` in the guest check of `release_control.py` (`GET /api/vms/<id>`, limit 35 s). Nothing had changed. Cause: that call took 12 to 19 s for every VM and 31 to 33 s for the test VM of this campaign (`VyZZgiYCybEnNJDxKkPv7y`, 25 GB of builds). The VM was checkpointed as snapshot `gateway-restructure-test-vm-2026-12-30` and killed; the third activation passed (`/var/lib/mjolnir/releases/1798653112288418237-3424502`).

Checks:

- log at start: `Gateway.CertRequests: dormant, MJOLNIR_CERT_STORE_NAMES holds []`
- `CertRequests.status/0`: `value: :dormant`, `allow_list: []`, `requested: []`, `claimed: []`, `withdrawing: []`, `durability: :ok`
- `/etc/mjolnir/cert-requests.json` does not exist
- `GET /api/certs` is byte-identical to `api-certs.json`; all 33 fingerprints equal; hash of `gateway.toml` unchanged; gateway not restarted
- Reconcile attached the VMs; 26 listed; call page answers 200; `mj doctor` clean; the only `[error]` lines are the old release's Postgres stopping at 17:53:15
- `mjolnir-cert-renew.timer` next runs 2026-12-31 00:25; see "The renewal fix" for a run by hand.

## The renewal fix (active 19:19:40)

Rehearsal finding F1 (`mjolnir-08hs.18`): fixed in `dd7daa8e`, `67998f5a`, `7912a951`; review `reviews/2026-12-30-code-controller-10.md` accepts; Linux OTP 27 run at `7912a951` fails no test of this change. Deployed with `deploy.sh --app-only` from `d0e5289b`: release `/opt/mjolnir-releases/d0e5289b62df-20261230T191515Z-45687`, evidence `/var/lib/mjolnir/releases/1798658298121187223-3460052`. The test VM was killed first.

Checks after it: `status/0` `value: :dormant`, empty `allow_list`, nothing requested, claimed or withdrawing; no requests file; `GET /api/certs` byte-identical to `api-certs.json`; all 33 fingerprints equal; 26 VMs attached; call page 200.

The nightly unit, started by hand at 19:22 (no certificate is inside 30 days; the earliest expiry is 2027-02-02): `Result=success`, exit 0, and `cert renew: none due` in the journal of `mjolnir.service`. That is the line neither release printed before (rehearsal note F2), so the logging rule of steer point 49 works on production. This closes A2. The unresolved case was not provoked on production; it rests on the tests, the review and the local two-node runs.

## Amendment 8 (active 21:31:56)

Bead `mjolnir-08hs.22`: a requests file that was unreadable, or whose claims were still published, could go away and release its names without the gateway's evidence (`steer.md`, points 50 to 52). Contract amendment 8 accepted at its fourth text (`reviews/2026-12-30-advise-15.md`); code `94039d72`, review `reviews/2026-12-30-code-controller-11.md` accepts; Linux OTP 27 run at `56d9775b` fails no test of this change (940 of 945 twice, 2919 of 2931; the failures are those of `980bce60` on that VM). Deployed with `deploy.sh --app-only` from `b66808ae`: release `/opt/mjolnir-releases/b66808ae612f-20261230T212742Z-85737`, evidence `/var/lib/mjolnir/releases/1798666235237501145-3513460`. The test VM was killed first.

Checks after it: log at start `Gateway.CertRequests: dormant, MJOLNIR_CERT_STORE_NAMES holds []`; `status/0` `value: :dormant`, `allow_list: []`, nothing requested, claimed or withdrawing, `durability: :ok`; no requests file; `GET /api/certs` byte-identical to `api-certs.json`; all 33 fingerprints equal; 26 VMs attached; call page 200; the nightly unit by hand: `Result=success`, `cert renew: none due` in the journal of `mjolnir.service`.

To drop only amendment 8: `cutover-release.sh /opt/mjolnir-releases/d0e5289b62df-20261230T191515Z-45687`, with the gateway left as it is.

## Found during the rollout

- `bin/mjolnir rpc '…'` typed plainly as root answers `RPC failed with reason :noconnection` on production, on `980bce60` as well. It works with the unit's `RELEASE_NODE`, `RELEASE_COOKIE` and `RELEASE_DISTRIBUTION`. D10 writes the `remove_automatic_owner` call in the plain form, so the runbook (A6) has to give the working form before A3.
- `GET /api/vms/<id>` takes 12 s and more per VM on this host, which is what makes the activation's guest check fragile.

## Way back from here

Zero claims and no requests file, so step 3a of D10 holds without a withdrawal. D10's order ("restore both"): check `status/0` (resolved, durable, no claimed name); then the saved gateway binary and unit from the rollback set; then the saved controller release (`cutover-release.sh /opt/mjolnir-releases/980bce60b4e0-20261229T231638Z-61439`; to drop only the renewal fix, `…/b88df5b24f54-20261230T173831Z-39313`, with the gateway left as it is); then compare with `fingerprints.txt`. The procedure is in `docs/runbooks/application-releases.md`, "Roll back the certificate store". (An earlier text of this section gave the controller first; that was the orchestrator's error, found by the documentation task.)

## Proof names

A number is not used twice; the trial ends at sixteen. A row stays until the name's withdrawal is complete and its directory is removed.

| No. | Name | Binding (app or site) | Owner (a person) | Issued | Review date | State |
|---|---|---|---|---|---|---|
| 1 | `store.ishadai.org` | site `ishadai-store` of IdentiKey `5N6QezYt2LhQyrNDywUvsYoaVJEC2xWDV7QTnfGRH6rw` (placeholder page, `sites/ishadai-store/`) | Duke Jones | 2026-12-31 16:47:28 UTC | 2027-01-30 | requested, served |

## A3, the proof (2026-12-31)

- Before: `status/0` `dormant`, no claims; neither old-path directory for the name; `gateway.toml` SHA-256 `1093f3bc…83fdc`; no one-shot running. Saved: `/var/lib/mjolnir/rollback/cert-store-proof-2026-12-31/` (the env file before the edit, the digest, the names directory listing).
- Binding: site `ishadai-store` published 16:26 UTC with the park IdentiKey, alias `store.ishadai.org` set; the name answered 200 over HTTP before any certificate.
- 16:46:48 `MJOLNIR_CERT_STORE_NAMES=store.ishadai.org` appended to `/etc/mjolnir/env`, `systemctl restart mjolnir`. Journal: `Gateway.CertRequests: active, MJOLNIR_CERT_STORE_NAMES holds [store.ishadai.org]`. `status/0`: `resolved`, `active`, `acknowledged {:yes, 16:47:01}`. 25 guests re-attached; call page 200.
- 16:47:21 `mj cert issue store.ishadai.org` answered at 16:47:28: `{"status":"installed","fqdn":"store.ishadai.org","not_after":"2027-03-31T15:48:53Z"}`.
- After: handshake for the name returns issuer `Let's Encrypt, CN=YE1`, SAN `DNS:store.ishadai.org`, expiry 2027-03-31 15:48:53, SHA-256 fingerprint `77:D5:F4:88:D3:25:4A:8A:9B:D9:EC:16:13:25:17:0C:E2:8A:CB:1A:D5:8B:E8:5C:CB:3A:7B:1A:46:D0:8A:63`; `https://store.ishadai.org/` verifies and serves the placeholder. `status/0`: `requested ["store.ishadai.org"]`, `claimed [{"store.ishadai.org", :requested}]`, `acknowledged {:yes, 16:47:28}`, nothing outranked, withdrawing or held. `gateway.toml` digest unchanged. `cert authority show`: record `request`, declaration `http-01 (declared by request)`. `acme/names/store.ishadai.org/` holds `authority`, `bundle.pem`, `provenance.json`. Neither old-path directory exists. Five other hosts looked at served their own certificates as before; the 33 fingerprints of `fingerprints.txt` were not compared.
- **From now on:** one claim. No saved gateway or controller release is installed before the name is withdrawn; `gateway.toml` is not edited by hand.

## Not done

A4 (renewal on production, about sixty days after A3: around 2027-03-01) and A5 (a withdrawal to `complete`): the owner's.
