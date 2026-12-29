READER: codex gpt-6.3-astra high
VERDICT: accept

# Controller review of 40552d65

B3 is closed. I found no reproduced regression requiring send-back under the stated criteria and no direct D6–D8 violation in the lib and test diff.

## B3 · Closed · Read-only temporary directory

`lib/mjolnir/gateway/classify.ex:92–117`

I cleared TMPDIR, TMP and TEMP in separate macOS sandbox runs. The working directory and /tmp were read-only, and I asserted that System.tmp_dir() returned nil. One profile allowed writes to /tmp/mjolnir. The other allowed no scratch writes. Neither used the process override. With routes enabled, a listener, parked example.com and an explicit app.example.com route, for_host/1 returned local in every run. Both classify/2 with the route in the base and classify/3 with it in a drop-in produced the following results.

| Controller | Writable child | No usable directory |
| --- | --- | --- |
| Production 9088dcfd | local | local |
| Parent c28ee3f4 | raised | raised |
| 40552d65 | local | `{:error, :gateway_config_unreadable}` |

The parent raised “could not get a writable temporary directory” twice per profile. Production parsed in memory. The current no-storage result is the explicitly requested error for the file-based CLI. I modeled the permissions locally and did not run systemd or inspect a deployed host.

## Directory creation, access and cleanup · Can-follow · Parent ownership

`lib/mjolnir/gateway/classify.ex:93–105,115,119–134` and `systemd/mjolnir.service:10–17,51–52`

Only a successful mkdir selects a path for writing and cleanup. An existing final name, including a symlink at that name, fails mkdir and is skipped. The 16 random hex characters distinguish calls. The code applies 0700 before writing either document. A wrapper checked the directory owner against the executing UID, mode 0700 and readability of both files, then executed the real gateway CLI. It returned local. Success, malformed base, invalid second drop-in and missing executable left no classification directory. The after block attempts removal and ignores its return value.

This verifies operation with a controller-owned parent. The fallback order assumes trusted parents. The unit uses mkdir -p for /tmp/mjolnir and provides a systemd-managed runtime directory with mode 0750. Prefer the managed directory among the service fallbacks or enforce service ownership and permissions when provisioning the temporary parent. I did not test adversarial parent replacement or verify live parent ownership.

## Test portability · Can-follow

`test/mjolnir/gateway/config_binary_test.exs:65–83`

The locked-only assertion depends on mode 0555 preventing mkdir. A privileged test runner can bypass those permissions. The writable-child assertion also passed with the parent module because that module used the ordinary temporary directory. A regular file as the unusable parent would give a deterministic failure even as root. Checking the selected path during the call would prove the child was used. I ran the suite unprivileged.

## Verification

- `mix test test/mjolnir/gateway --include gateway_binary` passed 179 tests with seed 199493 using the existing shared debug gateway.
- I substituted c28ee3f4's Classify in an isolated BEAM. The focused file failed only at `test/mjolnir/gateway/config_binary_test.exs:79`, returning local instead of the error. A fresh BEAM with 40552d65 passed all six tests and both sandbox replays.
- Runs used local fixtures with external network access blocked. No server, CA or DNS API was contacted. I removed the temporary build, fixture directories and shared target link.
