# Loopback diagnostic, 2026-12-01

Not an artifact acceptance. Preserved from the run that compiled the repair tree and then failed the book.

`consumer-graph.sh` copies production `native/mjolnir_relay`. That `IrohSessions::admit` calls `Server::new().handshake` and then `handshake.with_publisher(serving).with_subscriber(publish).ok()`. It does not call `moq_relay::account_session` or `with_stats`. Production has no observer wiring on purpose. The accepted `cf83d67b` recipe applied, on a scratch relay only:

| Patch | SHA-256 | What the failed consumer omitted |
|---|---|---|
| `spikes/mjolnir-admission-observe.patch` | `9e4026776283cbba155ef604bfa473ed85c75ac0b4cdec7443c742d0f31c765e` | `Guard` / `AdmitError` export. Current `lib.rs` also dropped `Guard` from the crate root. |
| `spikes/mjolnir-account-owner.patch` | `d33850750cb193991f26417b17bdb4e03a26b0487676643692e01389c5ed258a` | `owner_of_root` export |
| `spikes/mjolnir-lite06-iroh.patch` | `c87c324b46c43d34b14d7027d06b80863ddc171034bc116870e05e6226658aa4` | `lite06_only` ALPN and versions, `account_session(&billed)`, `publish`/`serving`/`handshake` `with_stats` |
| `spikes/mjolnir-iroh-quota-gate.patch` | `75f9b4951ace18acc3ac0161604490a045b455b75058435e5a588deb5ef05d2b` | `SessionGate::hold` across `run` |

Those four do not apply cleanly onto today's `iroh_sessions.rs`. [`test-consumer.patch`](test-consumer.patch) is the named replacement for this scratch consumer. It is not applied to production.

Runtime `account_session` is still in `runtime.patch`: installed book, then `set_account_of`, then `Session::observer_account`. Nothing in production calls it from Iroh.

`LOOP_STATUS=101` `2026-12-01T16:51:05Z`–`16:53:01Z`, 11.75s, after a scratch `pub use` that was not committed. One reader received the payload and one missed. Then:

```
assertion `left == right` failed
  left: []
 right: [32]
```

at ingress reserve. The trace was three untracked rows, account `Some(0)`, empty path, `permit_tracked: Some(false)`, outcomes `send_ok`, `send_ok`, `injected_presend`. That is the missing adapter, not a measured Iroh 1.5.0 behavior change. The remote log was `/tmp/mj132-r4-loop2.log`.

The following run applied `test-consumer.patch` and did not change this failed log. `LOOP_STATUS=0` `2026-12-01T16:59:22Z`–`17:00:54Z`, 11.70s. The host file `/tmp/mj132-r4-loop3.log` was removed at slot release. The stored success file [`loopback-2026-12-01-ok.log`](loopback-2026-12-01-ok.log) is an unverified reconstructed summary, not an authenticated raw tee. Pre-payload `account_session` was nonzero. Ids 2 and 3 were account `Some(1)`, slots 5 and 3, `permit_tracked: Some(true)`, path `t/4K2V1kpVycZ6qSFsNdz2FtpNxnJs17eBNzf9rdCMcKoe/grams`. Id 1 stayed the untracked dialer upstream. `tracked` stayed false on every row. Book assertions were not weakened. Not artifact acceptance.
