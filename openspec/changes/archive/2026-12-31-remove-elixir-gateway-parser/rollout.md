# Rollout of remove-elixir-gateway-parser

Record of the rollout lines of `tasks.md`, as carried out by the orchestrator of campaign `mjolnir-08hs`. Times are UTC.

## Before

- Contract accepted in advise round 5 (`reviews/2026-12-30-advise-5.md`); code accepted in code review 2 at `be2bfd87` (`reviews/2026-12-30-code-2.md`).
- Linux, OTP 27, Elixir 1.20.5, at `be2bfd87`, hooked gateway binary required: gateway, deploy and API suites 1341 of 1347 (seed 1) and 1342 of 1347 (seed 2); full tree 3049 of 3062 (seed 3); Rust gateway 541 passed, none failed. Every failing test is in a family that also fails on the live release in that VM, plus `test/reconcile_test.exs:266`, which answered `:skipped` in the full run and passes alone (30 of 30, three runs); it was not run at the base commit. No test of this change failed.
- Rehearsal TR0 to TR5: all pass, with stand-in previous VMs ([`rehearsal.md`](rehearsal.md)).

## A0, 2026-12-31 01:16

Rollback set `/var/lib/mjolnir/rollback/gateway-parser-2026-12-30/` (0700 root):

| File | What |
|---|---|
| `mjolnir-gateway` | the running binary, built from `b88df5b2`, sha256 `3571dc72…` |
| `mjolnir-gateway.service`, `gateway.toml`, `gateway.d/` | the unit and the configuration |
| `controller-release.txt` | `/opt/mjolnir-releases/b66808ae612f-20261230T212742Z-85737` |
| `serving.json`, `serving.pid.txt`, `mainpid.txt` | the serving answer; answering pid 3417017, equal to `MainPID` |
| `check.json` | `config check --json` of the live files, digest `37de58e0…`, equal to `applied.digest` |
| `fingerprints.txt` | 33 public names, equal to the set of `cert-store-2026-12-30` |
| `cert-status.txt`, `cert-requests.txt` | `CertRequests.status/0`: `dormant`, `claimed: []`; no `cert-requests.json` |
| `SUMS` | sha256 of the above |

This set replaces the runbook's older example directory for a rollback of the gateway. The campaign's test VM was killed before it; its snapshot is kept.

## A1, the gateway, 2026-12-31 01:25

`./scripts/deploy.sh root@45.76.77.97 --gateway` from `4d4d4068`, exit 0; the release build took 8 min 38 s. The controller was not touched and stays release `b66808ae`.

| Check | Result |
|---|---|
| Effective unit | active since 01:25:26, `NRestarts=0`, no drop-in, unit text equal to the saved one; binary sha256 `c7cd1a01…` |
| The wire | the saved binary and the installed one, one after the other on the live files, no requests file in either run: both digests `37de58e0…`; the installed output without `tcp` and `unix` is byte-equal to the saved binary's (`jq -S`); `version` 1 |
| Every route typed | 26 hosts: 25 routes, each with `tcp` or `unix`; 1 alias (`zine.identikey.io`), which has no endpoint by design |
| The table | `applied.apexes` and `applied.hosts` equal to those saved in A0 |
| The process | new `instance`; answering pid 3602636 equal to `MainPID`; at rest, `rejected` null; `applied.digest` equal to the check's digest |
| Public hosts | all 33 fingerprints as saved |
| Controller | active; call page 200; 25 VMs running |

Open in A1: the live controller's next publication confirmed under this gateway. The last confirmation before the deploy was at 01:15:45 (`unchanged`).

## A2

Soak: one day, or one controller publication that had to write, whichever is later. Not before 2026-12-31 01:25 plus one day.

## Way back from A1

Confirm zero claims (`CertRequests.status/0`), then install `mjolnir-gateway` from the set and `systemctl restart mjolnir-gateway`; compare with `fingerprints.txt`. The controller needs no change: it ignores the added keys.

## A2 and A3, 2026-12-31

A2 was ended by the owner after 13 hours, with no publication that had to write. A3 went out at 14:42 UTC inside the deploy of `a39be848`, together with the registry load and the domain edit. Record: [`../2026-12-31-add-registry-complete-load/rollout.md`](../2026-12-31-add-registry-complete-load/rollout.md). Not checked: `GET /api/certs`, a domain edit, a redeploy that stops its previous VM.
