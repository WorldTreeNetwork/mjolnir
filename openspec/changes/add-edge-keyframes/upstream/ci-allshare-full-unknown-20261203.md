# Strict full CI: unknown terminal state

Checked once at 2026-12-03T11:34:49Z. No second job was started and no watcher was left running.

## Last verified running state

At 2026-12-03T08:13:12Z SSH to `dorje@100.121.90.25` showed:

- Container `moq-allshare-full` id `d2900dc57635`, status Up.
- Waiter PID `2321869`, elapsed about 2m30s. Its body is `sleep 7200` then `docker kill` of that name only, then `docker wait`, `docker rm`, write `/tmp/moq-allshare-full.status`, and release `/tmp/mj132-slot-held`.
- Slot file: `held 2026-12-03T08:10:41Z allshare-full`.
- Status file absent.
- Log `/tmp/moq-nix-store/ci-allshare-full.log` contained `FULL_START 2026-12-03T08:10:41Z`, Nix 2.31.2, `PREFLIGHT_GIT` git 2.56.0, `PREFLIGHT_TREE 7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5 7e3712eca9000316576381f2141dfbd217f8007e`, rustc 1.98.1, bun 1.4.4, then `CI_STRICT=1` and `just ci --all` with `check py`, `check rs`, and `check rs_cross` started.
- Historical `/nix/src` was still present. The failed host precondition remains the earlier `test -d` of `/tmp/moq-nix-store/home/.nix-profile`, a symlink to `/nix/var/...` that does not resolve on the host.

## Deadline

The grant was 7200s from `FULL_START 2026-12-03T08:10:41Z`, so the owned killer was due at 2026-12-03T10:10:41Z. This check is after that time.

## This check

`framework5070` (`100.121.90.25`) is Tailscale-offline, last seen about 3h before 11:34Z (relay `sfo`). One SSH with `BatchMode` and `ConnectTimeout=8` returned exit 255, `Operation timed out`. Waiter `2321869`, container `d2900dc57635`, the status file, and the log tail were not read. Whether the 7200s killer ran is unknown because the machine has not answered since about 08:33Z, before the deadline.

## Result

Unknown terminal state. No exit code. No log hash from the finished run. U1 and U2 stay open. Bead `mjolnir-rurh.12.1.1` stays open. Do not start a second `moq-allshare-full`. On the next live connection, read the status file and the container before any new run. If that same container is still up after the deadline, stop only `moq-allshare-full` and keep the log.
