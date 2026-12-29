READER: codex gpt-6.3-astra high
PART A VERDICT: accept
PART B VERDICT: send-back

# Closing review of c28ee3f4

A1, B1 and the B2 nested-apex disagreement are closed. The new document path can raise on a valid input under the controller unit's filesystem restrictions. That is the reason for sending Part B back. I found no incorrect VM stop in the replays or cutover tests.

## Part A

### A1 · Closed · macOS wildcard order

`native/mjolnir_gateway/src/config.rs:640–660,681–714,2179–2226` and `native/mjolnir_gateway/src/main.rs:2302–2304,2362–2364`

With a static certificate and one parked apex, check passed for HTTP on `0.0.0.0:56689` followed by TLS on `[::]:56689`. The daemon reached ready. IPv4 returned HTTP 307 and IPv6 completed a TLS 1.3 handshake with certificate verification. The 9088dcfd loader and its two Tokio binds held both sockets. Reinstating the parent wildcard rule failed the real-bind test on exactly that order.

In reverse order check passed, then the daemon exited 1 at the second bind with Darwin error 48. The production binds failed the same way. The loader accepts that configuration in both versions. The non-Linux check still leaves this startup failure to the OS. An identical IPv4 wildcard and port twice failed check and the production second bind. Linux policy tests passed on Darwin. I did not run Linux kernel binds.

## Part B

### B3 · Must-fix · A valid document can raise before the gateway runs

`lib/mjolnir/gateway/classify.ex:54–66,92–113` and `systemd/mjolnir.service:12–21,25–35,50–52`

The unit uses `ProtectSystem=strict` with `PrivateTmp=no`. It makes `/tmp/mjolnir` writable, while the parent `/tmp` and working directory `/opt/mjolnir` remain read-only. The unit itself sets no temporary directory. An operator using the release console to check a candidate can hit this when the environment file supplies no writable temporary path. `System.tmp_dir!()` runs before the error handling. It does not look for writable children of `/tmp`.

I modeled those permissions with a macOS sandbox, cleared `TMPDIR`, `TMP` and `TEMP`, and kept a service subdirectory writable. With routing enabled, a listener, parked `example.com` and an explicit `app.example.com` route, `for_host/1` returned local. Both `classify/2` with the route in the base and `classify/3` with it in a drop-in raised “could not get a writable temporary directory”. The same calls under 9088dcfd returned `{:ok, :local}`. Setting only `TMPDIR` to the writable child made both calls pass at HEAD. The certificate caller uses `for_host/1` at `lib/mjolnir/api/certs.ex:96`. I did not inspect the live environment file or run systemd.

Use a directory the controller can write, such as its service runtime directory. Handle unavailable storage through the existing `{:error, :gateway_config_unreadable}` result. Cover both the writable-child case and the case with no usable directory.

### B1 · Closed · Stop during a render and busy VMs

`lib/mjolnir/vm.ex:722–727,2671,2703`, `lib/mjolnir/gateway/routes.ex:631–657,670–671` and `lib/mjolnir/gateway/route_reconciler.ex:186–190,223–235`

I kept the app row, called `VM.stop/1` on a registered GenServer and had its termination callback delete running intent and emit `:vm_stopped`. I held it for 750 ms across the default 500 ms debounce. In a separate run I withheld the first applied marker, delivered the stop, observed `again: true` and released the marker during a 120 ms hold. A queued `:get_state` in the terminating process confirmed that each pass actually overlapped teardown.

I supplied recovered /32s through `Network.recover_tap/2` and `VM.attach_control_state/2`. The departing VM had `10.241.188.230` and its sibling held the departing ID's allocation, `10.209.63.22`. In both races 25fe1128 confirmed both names at the sibling on port 3000 with no retry. HEAD retained only the sibling, matched a fresh CLI digest and scheduled a retry for the omitted name. The old PID was dead and its record absent. Immediate exit also removed the name. Production removed it in all three cases. Its synchronous reconciler debounced the event queued during reload and has no immediate follow-up worker.

With 17 silent registered VMs and a healthy sibling, HEAD confirmed the healthy route and the busy VM with running intent in 2,085 ms. The busy VMs with no record and with stopped intent were both omitted. Production emitted the same set in 10,025 ms. The parent retained both unwanted routes. Removing the intent union in isolation lost the wanted busy route and failed the assertion. Restoration passed in 2,101 ms.

`lib/mjolnir/deploy/runtime.ex:559–614,630–674` and `lib/mjolnir/vm.ex:506–525` still require a separate live endpoint and a guarded stop of the same PID. The omitted-domain, intervening adoption, changed process, address and port tests passed.

### B2 · Closed · Nested apex and supplied documents

`lib/mjolnir/gateway/classify.ex:58–71,90–128`, `lib/mjolnir/gateway/config.ex:505–512` and `native/mjolnir_gateway/src/config.rs:847–859,895–905`

For parked `example.com` and `team.example.com` with an explicit `shop.team` route under the parent, disk, base and drop-in calls all returned local. The parent returned local, parked, parked. Production returned parked for all three. A disk-only route stayed out of the supplied documents. The child environment replaced the conflicting `GATEWAY_CONFIG_D`, and the Rust classify loader independently uses the base's sibling directory. With routes off and a missing binary, the Elixir parser still ran.

The directory had a 16-hex-digit random suffix and mode 0700 before documents were written. I observed 0644 files and a 0755 inner directory behind that boundary. All 13 sorted files from `000000.toml` to `000012.toml` matched the input bytes in order. Six non-string list entries tested individually returned the documented error. Bad TOML in a drop-in was skipped. A bad base, missing executable, non-string entry, successful return and injected exception all left the temporary root empty.

### B4 · Can-follow · Abrupt cancellation leaves private files

`lib/mjolnir/gateway/classify.ex:92–114`

Killing the caller while the child was paused left a complete 0700 tree after the child finished. With the unwrapped binary, three tasks brutally shut down after a 5 ms wait left three complete trees even after a later successful call. Production finished all three calls in memory and left none. A cancelled console task can leave candidate copies until temporary storage is cleaned. I saw no cross-call reuse, disclosure or incorrect classification. The API has no guarantee after a forced kill. A separate owner monitoring the caller could clean up on caller death. Limit recursive removal to directories this invocation successfully created. The current `after` also runs if the initial mkdir fails. I observed no random name collision.

## Verification

- `cd native && cargo test -p mjolnir-gateway --offline` passed 159 library, 62 binary, 70 live and one TLS error-path test using the requested shared target.
- `mix test test/mjolnir/gateway test/mjolnir/deploy --include gateway_binary` passed 477 with two excluded on seeds 108732 and 243953. `mix test test/mjolnir/vm_list_test.exs` passed four.
- Restoring the parent controller modules failed both focused tests at `test/mjolnir/gateway/config_binary_test.exs:58` and `test/mjolnir/gateway/cutover_test.exs:2277`. I byte-compared the three restored source files.
- Local replays used the production loader compiled with the shared dependencies, earlier Elixir modules loaded in isolated BEAMs, the real StateStore, EventBus, reconciler and offline CLI, fixture VM processes and a simulated reload with an independently checked digest. Boot sweeps were disabled. Network access was restricted to local sockets and loopback. No external server, CA or DNS API was contacted.
