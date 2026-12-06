# r5 failure diagnosis

No full CI. No timeout change. No CPU budget change. 0007 and 0008 were not edited. The retained test binary was not rewritten.

## What the quota actually limits

r5 host config: `NanoCpus` 2000000000, `CpuQuota` 0, `CpusetCpus` empty, memory and swap 8589934592. A fresh container with the same flags showed `/sys/fs/cgroup/cpu.max` = `200000 100000`, `cpuset.cpus.effective` = `0-15`, affinity `0-15`. Ubuntu `nproc` was 16. Inside the pinned dev shell, `nproc` was 2, `std::thread::available_parallelism` was 2, and Go 1.27.3 reported `NumCPU` 16 with `GOMAXPROCS` 2. The quota is CFS bandwidth. It does not hide CPUs from affinity or from `runtime.NumCPU`.

`just ci` uses `CHECK_JOBS` default 3 (`sh/dispatch.sh`). `profile.ci` sets slow-timeout 60s and retries 0. It does not set `test-threads`. The r5 command was `cargo nextest run --locked --tests` via `sh/rs/nextest.sh`, cargo-nextest 0.9.149, run `0675efe8-27ab-4e32-8587-291dfea7669e`. The only explicit 4 in-tree is `sh/rs/coverage.sh` (`NEXTEST_TEST_THREADS` default 4) and the io-uring test group `threads-required = 4`. Neither is the r5 invocation. When this test failed, nextest printed `Cancelling due to test failure: 3 tests still running`.

GitHub workflows for this tree use `ubuntu-latest` or `ubuntu-24.04`. This harness is a 2-CPU quota with 16 CPUs visible and three lanes. That is oversubscribed against the quota. It is not a reason to waive either failure.

Idle container cpu.stat: `nr_throttled 0`. Two extra SHA-256 processes in the same quota produced `nr_throttled 91` and `throttled_usec 8923516` by the end of the Go rerun. Memory events stayed 0. No oom.

## Rust

Binary `/nix/allshare-full-r2-src/target/debug/deps/moq-c8136d4a11a90367`, SHA-256 `62b93fd5c20d84c7c8f6e116fd30286b76cee8c8f9c950525b59e0f47a35b553`, unchanged after both reruns. The sibling `moq-11a7f12bc76da208` is `ae8e33ca2ccc5f93db724a154d0e9b507e9a039c01b7495f6608592e6f10d974` and does not contain this test.

r5: `publish::tests::ts_passthrough_crosses_a_relay_through_a_flagged_jump` panicked at `rs/moq-cli/src/publish.rs:2094` on `moq-lite-06` with `both copies crossed`, wall 1.982s. That line is `assert!(output.len() > KYRION.len())`. The recording subscription uses `RECORDING_MAX_AGE` of 30s, so a 1.982s run did not hit that expiry. The later 10s late-join budget is after this assert.

Same binary, `KIO_DENY_HOST_TIMERS=1`, `--test-threads=1`, full filter name, `MOQ_CONNECT` and `MOQ_HOP` unset:

- alone: `ok`, 0.49s, `nr_throttled 0`
- two burners in the same quota: `ok`, 0.78s, throttling had started

The both-copies assert held on both runs. No source change.

## Go

`sh/go/check.sh` ends with `CGO_ENABLED=1 GOFLAGS=-mod=mod go test -race ./...` in the staged wrapper. `testTimeout` is 10s. `TestDecodeVideoFrame` runs `cpu` then `surface`. The cpu failure is `decoder.Next(ctx)` at `moq_test.go:510`, `context deadline exceeded`. The subtest wall was 16.70s. Setup before `Next` had succeeded. Software H264, `Kind: SoftwareEncoder()`, 320x240.

Same staged module, same quota, `-race -count=1 -run TestDecodeVideoFrame$/cpu`:

- alone: PASS, subtest 0.53s, package 1.542s, `nr_throttled 0`
- two burners: PASS, subtest 1.01s, package 2.020s

Not a hung pipeline and not a cold-init failure of this binary. Two burners were not enough to miss 10s. The r5 miss sat inside the 299s `check go` lane while the dispatcher still had other lanes (`check swift` had just started, then `check drafts`).

## Proposal

No patch. The assert is intact because the contract still holds when this binary runs alone. Parent decides any accounting change. A later run can set `CHECK_JOBS=1` under this same 2-CPU quota so a lane cannot be blamed on its neighbors. That is not a larger CPU budget and it was not applied here.
