> Current disposition (2026-12-06 UTC): **U1 strict local CI accepted** at r8
> tree `ca18549c80582889badf07088c727ff33d353f30`, independent review
> `f63d333d`. See [review-bb1f009a.md](review-bb1f009a.md) and
> [pr-draft.md](pr-draft.md) for the exact assembled series, limits and U2 draft.
> Everything below is preserved historical evidence, not current readiness.
> Nothing is published upstream.

> Historical checkpoint. Current classification is in `handoff.md` and the
> latest `ci-log.md` entries. User steer 2026-12-02 authorizes local repairs under
> `ci-repair-plan.md`; it does not turn any failed run below into a pass.

# CI readiness after the devshell run

Tree `2033974d06b1e6f91beb650c1b6fe8284ea31e93`. Export `8365537e9a97ba6e7ed92d24d047e83980cc242c`. Patch SHA-256 `8475ccfab38f9e728e33c8e7ab19f24a23d8146ac8bba829204abb4416ee0fc3`. U1 stays open. `just ci --all` is not green.

Logs kept on Framework: `/tmp/moq-nix-store/ci-first-8365537e.log` (exit 101, missing CA), `/tmp/moq-nix-store/ci.log` (exit 1, after Ubuntu `ca-certificates`), and `/tmp/moq-nix-store/ci-r3.log` (exit 1, kvm device plus the three io_uring allows). Container `moq-ci-8365537e` is exited. The slot is free. The third run is not green: stale `nix/Cargo.nix`, `ts_passthrough_crosses_a_relay_through_a_flagged_jump`, flake `modules.cer` cp, and the same worklet `ECONNREFUSED`. Detail is in `ci-log.md`. The io_uring test did not run. The worklet failure is still not a baseline comparison.

## JS

One failure in the rerun log, not a keyframe assertion. `bun test` of `js/common/api.test.ts`, `constructors.test.ts`, `deps.test.ts`, `worklet.test.ts`, `propagation.test.ts`, `release.test.ts` exited 1. The only `(fail)` line is `js/common/worklet.test.ts`: `the dev server serves hosted worklets where builds emit them` (166.31 ms). Stdout:

```
error: connect ECONNREFUSED 127.0.0.1:40271
   errno: -111,
 syscall: "connect",
    port: 40271,
 address: "127.0.0.1",
    code: "ECONNREFUSED"
      at afterConnect (node:net:2001:39)
      at connectError (node:net:963:21)
```

The same bun process reported `40 pass`, `1 fail`, 41 tests across 6 files. The ingest patch does not edit `js/common`. This was not re-run on the unpatched base in the same container, so it is not classified as a port regression. A baseline is the same `bun test` on `d49d055e` inside the same image after the slot is free. Do not weaken the test.

## io_uring

`moq-relay uring::tests::a_group_stopped_before_serving_joins` unwraps at `rs/moq-relay/src/uring.rs:1124`. Cause: `io_uring setup failed` / `Operation not permitted (os error 1)`. The test text says Docker's default seccomp blocks io_uring. Host kernel `7.2.14-arch1-1` is newer than the 6.12 floor the error names, so this is the container policy, not an old kernel.

The syscalls are `io_uring_setup`, `io_uring_enter`, and `io_uring_register`. Upstream GitHub CI runs `nix develop --command just ci --all` on the runner, not under this Docker seccomp. A later container may allow only those three by taking Docker's default profile and adding them to the allow list. A file that lists only those three would replace the default profile and is not the fix. No host firewall or global seccomp change. Not applied while 8PC owns the host.

## KVM

`/dev/kvm` exists on Framework5070, mode `0666`. It is not absent. `check flake` failed because the container had no device node. After the slot, `--device /dev/kvm` on the disposable container is enough for that check. No `--privileged`, no kernel or group change. Not run in this pass.

## Fixable versus blocked

| item | state |
| --- | --- |
| CA / uniffi SSL | fixed; `check cpp` passed on the rerun |
| io_uring | fixable in the CI container seccomp after the slot |
| flake KVM | fixable with `--device /dev/kvm` after the slot |
| JS worklet ECONNREFUSED | not shown to be the port; needs a same-environment base run before any code change |
| full `just ci` | not green; U1 stays open |
