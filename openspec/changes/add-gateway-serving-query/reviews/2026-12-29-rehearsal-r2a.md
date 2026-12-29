# Rehearsal R2a: add-gateway-serving-query

Run 2026-12-29 by the test sub-agent, on the script of `design.md`, "Rollout", step 2, eight lines, in that order. Times below are the guest's clock, which jumped forward by about an hour during the preparation (21:35 to 22:31). No product code was changed.

**Result: every line that requires an outcome passed.** Line 6 is a record. The Linux peer tests of C5b passed. Two other tests in the same two files failed in the guest; neither shows a defect in the gateway or the controller, and both are described under C5b.

| # | Line | Result | Evidence |
|---|---|---|---|
| 1 | Forward, controller of this change on `auto` | pass | forced difference confirmed by `socket` at generation 2; second pass `unchanged`; P2 holds |
| 2 | Controller of `87eec25f` against the new gateway | pass | `{:ok, :confirmed, body}`; marker equals check |
| 3 | Rollback lines 1 to 5, controller of this change | pass | nothing at `/run/mjolnir-gateway` after line 2; P2 holds; confirmed by `inference` |
| 4 | The same rollback, controller of `87eec25f` | pass | `{:ok, :confirmed, body}`; marker equals check |
| 5 | Forward again, `deploy.sh` sequence | pass | confirmed by `socket` at generation 1 of the new instance |
| 6 | Wrong order | recorded | directory and `serving.lock` left, no socket; next publication confirmed by `inference` |
| 7 | Forced leftover | pass | unconfirmed (`connect`); marker not opened by the controller; after line 2 `inference` |
| 8 | Line 2 refuses | pass | refused another entry and an open socket, removed nothing |

## Environment

- Guest `VyZZgiYCybEnNJDxKkPv7y`: Ubuntu 24.04, systemd 255.4-1ubuntu8 as process 1, Linux 6.12.8+, cgroup v2, 2 cores, 8 GB.
- **New gateway**: release build without the test-hook feature, `cargo build --release --locked -p mjolnir-gateway` in the guest from `/srv/mj` (commit 40f26d57; `47b1672d` changes only a review file), rustc 1.98.0. sha256 `9be4535cffa2f77fc1d68c69ebabd5b68249b1b7f26604a8b39d28cb65b21d5d`. Unit: `systemd/mjolnir-gateway.service`, sha256 `902fa348…`.
- **Old gateway**: the binary and unit saved as step 0 in `/var/lib/mjolnir/rollback/gateway-serving-query-2026-12-29/`. Binary sha256 `53561a5e15c9083e1b1f995c78b3a3c2d461b9b5f0aa1d182c64f4f1fedc4c27`. Unit sha256 `e19d88e8…`, equal to the unit in `899b72c6`.
- **The path in the design is wrong.** `design.md` names `/var/lib/mjolnir/rollback/gateway-2026-12-29`. That binary (sha256 `c163b599…`, 2026-12-28 07:00) is older than `899b72c6`: run in the guest, it has no `config` subcommand, and it does not contain the string `applied-config`. With it installed, neither controller could publish. It was not used for any line.
- Erlang/OTP 27.3.4.19 and Elixir 1.20.5 through `mise` (already in the image), the versions of `scripts/bootstrap-host-ubuntu.sh`; hex dependencies fetched in the guest.

## Configuration copy

`gateway.toml`, `gateway.d/` and `gateway.env` of production. They were looked at first and hold no secret value: the token and the private keys are paths. `config check --json` over the unmodified copy gives digest `9971da48dc0ae09aacdd053be16e309f265384e331178bb7050a2913720068e5`, which is the content of the `applied-config` saved from production, so the copy is what production runs.

Changed in the guest's `/etc/mjolnir`:

- `[acme]`: `enabled = false`; `email` a placeholder; `directory` `https://127.0.0.1:9/directory`; `cloudflare_api_token_file` a path that does not exist. `domains` kept. The log says `ACME is off; not ordering`.
- `[tls]` added, with a self-signed certificate: a TLS listener without ACME needs one.
- Every `[[cert]]` path kept, with a self-signed certificate made in the guest at each. No certificate or key was copied.
- `gateway.env` (ignored while `gateway.toml` exists): `GATEWAY_ACME=disabled`, `GATEWAY_ACME_EMAIL` a placeholder.
- `apps.toml`: one more route, the test app `rehearsal.vm.worldtree.network`, written by the controller.

Routes, aliases, apexes, `[sites]`, `[quic]` and the other drop-ins are as in production. `/etc/mjolnir` is `mjolnir:mjolnir 0755`, as on the host.

The gateway also opens an Iroh endpoint. In a dry run before the recorded lines it connected, as an ordinary client with a new identity, to production's relay `edge.worldtree.network`. A blackhole route to `45.76.77.97` in the guest ended that, and was in place for every recorded line; the endpoint then used the public n0 relays.

## The two controllers

| | Sources | Setting |
|---|---|---|
| This change | `/srv/mj` (40f26d57) | `MJOLNIR_GATEWAY_SERVING_QUERY` unset: `serving query mode is auto` |
| Earlier | `/srv/ctl-old` (`git archive 87eec25f`) | none |

Both were compiled with `MIX_ENV=prod mix compile` and started as root, one at a time, as a transient unit:

    systemd-run --unit=rehearsal-ctl-<new|old> --collect -p WorkingDirectory=<sources> \
      -E MIX_ENV=prod -E HOME=/root -E LANG=C.UTF-8 -E PATH=... \
      elixir --sname ctl@localhost --cookie rehearsal -S mix run \
        --no-start --no-compile --no-deps-check --no-halt /srv/rehearsal/bin/controller.exs

`controller.exs` starts, in the order of `Mjolnir.Application`, `Mjolnir.StateStore`, the `Mjolnir.VMRegistry` registry, `Mjolnir.VMSupervisor`, `Mjolnir.EventBus`, `Mjolnir.DormantRegistry`, `Mjolnir.Deploy.Supervisor` (the app registry) and `Mjolnir.Gateway.RouteReconciler`, with no options. The configuration is the repository's `config.exs`, `prod.exs` and `runtime.exs`. No path was overridden and nothing between the registry and the gateway is a stub: the default files, `/usr/local/bin/mjolnir-gateway config check`, `systemctl reload mjolnir-gateway`, the default socket and the default `cgroup.procs`.

Not started: Postgres, the API, the call page, Forge, reconciliation of VMs. No VM process ran. A VM counts as reachable through its real `StateStore` record with the intent `running`, which is the code's own path for a VM that is resuming. The rows and records are test data: for each of the 15 names in production's `apps.toml`, a VM id whose derived guest address is the address in that file. The first render therefore gave production's file, apart from the id and the test app.

A **forced route difference** is `Registry.put("rehearsal", …port + 1…)` followed by `RouteReconciler.publish()`, in the running controller (`flip.exs`). The scripts of every line are in the guest under `/srv/rehearsal/bin`, their full output under `/srv/rehearsal/rec`.

## P1 and P2

Checked by `p2.sh` on the effective unit after every start under a changed unit, except where noted: baseline (old), step 1 (new), lines 1 and 2 (new), line 3 after rollback line 4 (old), line 4 restored (new) and rolled back (old), line 5 (new), line 6 wrong order (old), line 7 rolled back (old). All held. Not repeated after the reset at the end of line 6, whose unit and sequence are those of line 5. Held again in the final forward state.

    P1 gateway.env and process environment: no GATEWAY_CONFIG, no GATEWAY_CONFIG_D; gateway.toml exists
    ControlGroup=/system.slice/mjolnir-gateway.service  KillMode=control-group  Delegate=no  DropInPaths=
    ExecStart: /usr/local/bin/mjolnir-gateway    ExecReload: /bin/kill -HUP $MAINPID
    ExecStop, ExecStartPre, ExecStartPost, ExecStopPost, ExecCondition: nothing
    cgroup2fs; cgroup.procs == MainPID; no child group

`systemctl show` on production gave the same values for the unit properties the same day.

## Baseline and rollout step 1

Production's present state first: old gateway, old unit, controller of `87eec25f`. `RouteReconciler.publish()` was confirmed. Then the sequence of `deploy.sh:122` (install binary, copy unit, `daemon-reload`, `restart`, `is-active`) with the new gateway:

    /run/mjolnir-gateway mjolnir:mjolnir 750 directory
    /run/mjolnir-gateway/serving.lock mjolnir:mjolnir 600 regular empty file
    /run/mjolnir-gateway/serving.sock mjolnir:mjolnir 600 socket
    applied-config = config check = f1c3211c99d1ea4fb723aac183a772192fb6e278035d766e013d16f5e1032dd3

- `mjolnir-gateway serving` as root: exit 0, that digest, 27 hosts, the same names as `config check --json`. It prints the process id on stderr: `89745`, equal to `MainPID`.
- `systemctl reload`: generation 0 to 1, `started` 1, `finished` 1; marker still equal to the check.
- As `nobody`, and as `nobody` in group `mjolnir`: `Permission denied`.
- Certificate fingerprint by SNI for 26 names, HTTP status for 6, and the QUIC listener: as recorded under the old gateway. Checked again after the rollbacks of lines 3, 4 and 7 and after line 5: the same. The status was asked only for names that do not go to a guest address.

## The eight lines

### 1. Forward: pass

First pass after the start of the controller, then a forced difference (port 3000 to 3001), then a pass with nothing changed:

    22:34:49.238 [info] Gateway.Routes: publication 1798583688622643487338 confirmed by unchanged at generation 1
    22:34:55.543 [info] Gateway.Routes: publication 1798583693999237788466 confirmed by socket at generation 2
    22:34:59.465 [info] Gateway.Routes: publication 1798583699030498296594 confirmed by unchanged at generation 2
    publish() = {:ok, :confirmed, body, [], {:socket, "6a2b1032…", 2, "16bc678f…"}}     1547 ms
    publish() = {:ok, :confirmed, body, [], {:unchanged, "6a2b1032…", 2, "16bc678f…"}}   439 ms
    applied-config = config check = 16bc678f63c668a3a843a3cf7b6f6a8cc0fad4a300befb641427a75a3f6f572c

The unchanged pass wrote nothing: `apps.toml` still carried `1798583693999237788466`. P2 holds.

### 2. Controller of 87eec25f against the gateway of this change: pass

Port 3001 to 3002. `publish() = {:ok, :confirmed, %{"digest" => "cbe08c78…"}}` in 1797 ms. `applied-config` = `config check` = `cbe08c78e3fa21104a6655e481fe31ec6a1c32df50ed2b8f16646b059a71f63f`; `apps.toml` carries port 3002. The socket was in place. P2 holds. This controller logs no line for a confirmation, as the design says.

### 3. Rollback, controller of this change: pass

The controller ran throughout.

1. `systemctl stop mjolnir-gateway`: `ls: cannot access '/run/mjolnir-gateway'`.
2. `line2: nothing at /run/mjolnir-gateway`.
3. Saved binary and unit put back, `daemon-reload`.
4. `systemctl start`: active, binary `53561a5e…`; P2 holds; hosts as recorded; `applied-config` = `config check` = `cbe08c78…`.
5. Port 3002 to 3003:

       22:36:00.263 [warning] Gateway.Routes: serving socket absent at /run/mjolnir-gateway/serving.sock; confirming by inference
       22:36:01.431 [info] Gateway.Routes: publication 1798583759779620082234 confirmed by inference
       publish() = {:ok, :confirmed, body}     1657 ms
       applied-config = config check = d4cd79c8f403235aff90080d4a7be6d77e00fa186d3fcdcca90767ca479ebc0f

   A pass of the reconciler's own timer, four seconds earlier, was confirmed by `inference` as well.

### 4. Rollback, controller of 87eec25f: pass

Forward state restored first (new unit, new gateway, socket in place, P2 holds). Lines 1 to 4 as in line 3: nothing left, P2 holds, hosts as recorded, `applied-config` = `config check` = `3d2da903…`. Line 5, second form, port 3003 to 3004: `{:ok, :confirmed, %{"digest" => "f408e954…"}}` in 1537 ms; `applied-config` = `config check` = `f408e95498c55ec148f0908787871b620a0a3e61a4bfd78710dd1a275e4ee011`.

### 5. Forward again: pass

The `deploy.sh` sequence, with the controller of this change running. Port 3004 to 3005:

    22:37:20.996 [info] Gateway.Routes: publication 1798583839138982933482 confirmed by socket at generation 1
    {:socket, "90ad49cd36158c7703edd29dd1e3d8ae", 1, "49b3096f…"}     1861 ms
    applied-config = config check = 49b3096f732f2b81666c9bc847f278509d5ad8c7249edb298432f40da1e6eec1

Directory, socket and lock as in step 1. P2 holds; hosts as recorded.

### 6. Wrong order: recorded

Old binary, old unit and `daemon-reload` before the restart. Left behind, with the old gateway active:

    drwxr-x--- mjolnir mjolnir  /run/mjolnir-gateway
    -rw------- mjolnir mjolnir  serving.lock          (no serving.sock)

P2 holds and `applied-config` equals the check. The next publication (port 3005 to 3006) was confirmed by `inference`. A later `systemctl stop` left the directory and the lock file. This is what the design expects of an orderly stop. A killed gateway was not tried here; line 7 covers a socket that stays. Reset: stopped, directory removed by hand, new gateway deployed, port 3006 to 3007 confirmed by `socket` at generation 1.

### 7. Forced leftover: pass

Rolled back in the right order first (nothing at the path, P2 holds). Root created the directory, `mjolnir:mjolnir 0750`; as `mjolnir`, `serving.sock` was bound and closed and an empty `serving.lock` made. `fuser` and `lsof` named no process, and `/proc/net/unix` had no such path. Port 3008 to 3009:

    22:38:47.623 [warning] Gateway.Routes: publication 1798583926582306138122 was not confirmed (connect); leaving both generations running
    publish() = {:ok, :pending}     1044 ms

**Inference was not used**: no line of it, and `applied-config` equalled `config check` (`d100cb02…`) afterwards, so the inference would have confirmed.

**The marker was not read.** `inotifywait` on the state directory saw one open of `applied-config` during this publication. A bare `systemctl reload` with no controller running gives the same one open, by the gateway. The case was then repeated with `strace -f` on the controller's process (port 3011 to 3012, again `not confirmed (connect)`): no open of `applied-config`, two connects to `serving.sock`, both `ECONNREFUSED`. The same trace over an `inference` control shows opens of `applied-config` (4, over two publications). `strace` was attached for that repeat and its control only.

Then line 2 with its safeguards and a forced difference, port 3009 to 3010:

    line2: removed serving.sock, serving.lock and the directory
    22:38:54.762 [info] Gateway.Routes: publication 1798583933256809986282 confirmed by inference
    applied-config = config check = 27a5f91fed0981c04ea463fb38444476694763113fbe580b7abcf04f6a09540b

### 8. Line 2 refuses: pass

`line2.sh` is line 2 written out as a script for this rehearsal; the repository has none.

- Another entry: `REFUSED: another entry: /run/mjolnir-gateway/other`, exit 1, all three entries still there. Without it: removed.
- A socket that a process listens on: `REFUSED: a process has the socket open: u_str LISTEN … users:(("python3",pid=93102,fd=3))`, exit 1, both entries still there. `/proc/93102/fd/3` read `socket:[4007579]`, and the path was found with `ss -xl` and in `/proc/93102/net/unix`. With the process gone: removed.
- Beyond the script: a socket bound without `listen`, and `serving.lock` held open, are refused too. `ss -xl` alone does not list the first; `ss -xa` and `/proc/net/unix` do.

## C5b, the Linux peer test

Forward state, no rehearsal controller running, as root, against `mjolnir-gateway.service` with the new release binary:

    MIX_ENV=test MJOLNIR_TEST_REQUIRE_LINUX_FIXTURES=1 mix test --trace \
      test/mjolnir/gateway/serving_client_test.exs test/mjolnir/gateway/serving_query_test.exs

Both Linux peer tests passed in both of two full runs, and neither was skipped:

- "Linux: the default reader finds the service and refuses a copy started by hand" (`serving_client_test.exs:463`)
- "the real control group reader finds the unit on Linux" (`serving_query_test.exs:239`)

The files as a whole were not green: 53 of 54 in the first run, 52 of 54 in the second.

1. **"large unknown fields inside a refusal do not leave with it"** (`serving_client_test.exs:229`) failed in both runs and in five runs alone: `:binary.referenced_byte_size(text) < 100`, left 256. The guest has OTP 27.3.4.19, the version the repository pins. There that function returns eight times the size for a binary of up to 64 bytes: a plain `:binary.copy/1` of 5, 32, 63, 64, 65 and 200 bytes gives 40, 256, 504, 512, 65 and 200. On the Mac with OTP 29 it gives 5, 32, 63, 64, 65 and 200, and the test passes. The copy holds only its own bytes; the assertion cannot hold on the pinned runtime.
2. **"the largest answers are checked, or refused with the word heap"** (`:138`) passed in the first run and failed in the second: `{:unavailable, "deadline"}`. It decodes an answer near 8 MiB within the default budget of one second, on a guest with two slow cores. The answer for production's configuration is about 5 KB. That the budget, not the size, can be the limit on a slow host is what D7 states; the test assumes a faster one.

One case, a refused `lstat` of the kernel, says `skipped` because the run was as root.

## G1, `config check --json` against the old binary

Both binaries take the same arguments: `<binary> config check --json --config <dir>/gateway.toml`, with an emptied environment apart from `NO_COLOR=1`. Neither needs a setting. Old is `53561a5e…`, new is `9be4535c…`; stdout compared with `cmp`. (`tasks.md` names the binary of `0b0029e3`; the one here is production's, from `899b72c6`.)

| Configuration | Exit old/new | Bytes | |
|---|---|---|---|
| Production copy, unmodified | 0/0 | 3996 | equal |
| The guest's live configuration | 0/0 | 4114 | equal |
| `more.rs` `t13_wanted_names_…`, rebuilt: drop-in, alias, shadowed alias | 0/0 | 678 | equal |
| `more.rs` nested, parked and sites apexes, rebuilt | 0/0 | 775 | equal |
| Mixed, after C5h and G6: unix, scoped and mapped IPv6, port 0, a port with 1,025 zeroes, duplicate, contested | 0/0 | 2088 | equal |
| A backend that is not an address (route dropped) | 0/0 | 199 | equal |
| `config.rs` `check_json_host_is_the_four_fields_…`, its three fixtures after listeners and a certificate | 0/0 | 306, 241, 336 | equal |
| Not TOML | 1/1 | 0 | equal (nothing on stdout) |

G1 is not ticked here.

## Not run as written

- The old binary and unit come from `/var/lib/mjolnir/rollback/gateway-serving-query-2026-12-29/` and not from the directory the design names (above).
- Each controller is the modules of a publication and not the whole application (above). The deploy path (`Deploy.Runtime`, the question before a stop) is not part of the eight lines and was not run.
- "Every public host answers as recorded" was checked by certificate for all names and by status for six, because no backend exists in the guest.

## For the operator of the real deploy

- Correct the rollback path in `design.md`, "Rollout", step 2, before anyone follows it.
- The rollback of step 1 needs line 2 as commands. `ss -xl` misses a socket that is bound and not listening; use `ss -xa` or `/proc/net/unix`.
- `mjolnir-gateway serving` prints the table as one line on stdout and the process id on stderr.
- After a controller start, its own renders run at about 0.5, 15, 60 and 180 seconds. The controller of `87eec25f` writes a new file and reloads each time, so a comparison of `applied-config` with `config check` that falls into one of them differs for a moment. It did once in the baseline. Compare again before calling it a failure.
- Under the old gateway the controller of this change logs a warning on every publication (`serving socket absent … confirming by inference`). That is expected after a rollback.
- A gateway started by hand or in a guest from production's configuration joins production's Iroh relay as a client.

- Two tests of `serving_client_test.exs` fail or can fail on the pinned OTP 27 and on a slow host (C5b above). They need a follow-up in the tests.

## Left in the guest

Running: `mjolnir-gateway.service`, the new release binary under the new unit. Both controllers are stopped. Added: user `mjolnir`; `/etc/mjolnir/{gateway.toml,gateway.env,gateway.d,certs}`; `/var/lib/mjolnir-gateway`; `/var/lib/mjolnir/{state,deploy}`; `/srv/rehearsal`, `/srv/ctl-old`; `/srv/mj/{deps,_build}` and `/srv/mj/native/target/release`; Erlang and Elixir in `mise`, hex and rebar in `/root/.mix`; the packages `psmisc`, `lsof`, `inotify-tools`, `strace`; the blackhole route (lost at a reboot). The mode of `/etc/mjolnir/iroh.key` is now 0600.
