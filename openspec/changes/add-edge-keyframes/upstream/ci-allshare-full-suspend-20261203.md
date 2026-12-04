# Interrupted strict full CI, status 137

The run that started at `2026-12-03T08:10:41Z` did not finish. Parent stopped container `d2900dc57635` at `2026-12-04T00:13:47Z`. The waiter wrote `FULL_CONTAINER_STATUS 137` at `2026-12-04T00:13:48Z` and removed the held marker. No test failure is claimed. `rs`, `rs_cross`, and `c` had no terminal line.

## Preserved artifacts

Copied off the host before this note. Do not append or replace the host originals.

| File | SHA-256 |
|---|---|
| `ci-allshare-full.log` | `f91fba64bc6ffb25a896d17f116c7d97c3ec63cdefc22741aa77ca58662fe156` |
| `moq-allshare-full.status` | `f22215de08e810795be20b72754dde56d998f718a00fed357f8c9784660fae6f` |
| `ci-allshare-full-identity.txt` | `39efa881b0589ffb7c1623945c648e163b3d6eb5ddb8c3e7d48fa768c456b51d` |
| `ci-allshare-launcher.log` | `d50b0f7fffa70f4a0b27c781e1a013fc08e0f64676d4fce310d808796a6b7478` |
| `ci-allshare-startup.log` | `c493afbedaf818401776f91dbe4a7111b392663a759ce307c77c07e90cd86957` |
| `ci-allshare-vm.log` | `95d06ed0c431c857e459d2e1f4cc7228732a5c8e6ac04ea2c71007f8842cc3c6` |
| installed `__init__.py` | `30211b2b5799fa916f613cf1a48265d700976cfa68473f45c09c201e88b6899a` |

Log markers: `check py` passed in 945s, `test py` passed in 56510s, `check dart` passed in 112s, `check cargo_nix` passed in 11s, `check c` started. `check rs` and `check rs_cross` had started and had no pass or fail line.

## Why `sleep 7200` was still waiting at 16h

Read-only on `framework5070` at `2026-12-04T00:15:19Z`.

Journal for `systemd-suspend.service`:

- `Dec 03 00:27:01` local (`2026-12-03T08:27:01Z`): `Performing sleep operation 'suspend'...`
- `Dec 03 16:08:29` local (`2026-12-04T00:08:29Z`): `System returned from sleep operation 'suspend'.`
- Same unit reports `Consumed 3.189s CPU time over 59.142s wall clock time`. That figure is the unit's own timer, not the gap between those two journal lines.

`/usr/bin/sleep` is GNU coreutils 9.12. The waiter was `( sleep 7200; docker kill "$name" )`. At the same moment `python3` reported `time.monotonic()` 89782 and `time.clock_gettime(CLOCK_BOOTTIME)` 146674. The difference is 56892s, about 15.8h, which matches the journal gap of 15h 41m. `CLOCK_BOOTTIME` includes suspend. `CLOCK_MONOTONIC` does not. GNU `sleep` waits on the monotonic clock, so the 7200s killer did not elapse while the machine was suspended. The container was still up when the parent inspected it after resume, and the parent `docker kill` produced status 137.

NTP is inactive and the system clock is not synchronized. The UTC timestamps above are the kernel clock as journald recorded them, corroborated by the boot-time versus monotonic gap. No other cause is claimed.

## Replacement bound

The rerun stores an absolute UTC deadline and a `CLOCK_BOOTTIME` deadline before `docker run`. The waiter checks both every 15s, including the first check, and kills only the container id it started. A setup failure still releases the slot from the trap installed immediately after the claim. `systemd-inhibit --what=sleep --mode=block` wraps the waiter when that command is permitted. The interrupted log and status 137 are not opened for write.
