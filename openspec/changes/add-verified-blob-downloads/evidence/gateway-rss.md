# Gateway RSS with 32 stalled readers

Local qualification for `mjolnir-weew.4` on macOS 27.0.1 (26A434), arm64,
with Rust 1.96.0 and Cargo's debug test profile. The checkout started at
`ab43f56e` with concurrent worktree changes.

## Reproduce

Run each case in a separate test process. The commands use the locked workspace
and a populated Cargo cache.

```sh
cd /Users/dukejones/work/IdentiKey/mjolnir
for repeat in 1 2 3; do
  for case in stalled_proof_rss stalled_raw_rss stalled_mixed_rss; do
    cargo test --offline --locked --manifest-path native/Cargo.toml \
      -p mjolnir-blob-door --test gateway_rss -- "$case" --ignored --exact --nocapture || exit 1
  done
done
```

The initial nine runs used the default Axum TCP listener. The current harness
uses GatewayListener as described below. The test runs the production Axum router and `VerifiedProofs` on an ephemeral
IPv4 loopback port. A generated 16 MiB object has a real Bao outboard built
before the baseline. The fixture keeps only that 65,472-byte shared outboard
and allocates data chunks of at most 64 KiB on demand. A deterministic fixture
policy assigns four clients to each of eight principals.

Each HTTP/1.1 client requests a 16 MiB data interval, checks status and wire
length, and stops reading after receiving headers and initial body bytes.
The mixed case uses 16 proof and 16 raw range responses on the same router.
Each wave requires 32 live data streams and a full second without any new
data bytes pulled from the fixture. The first wave checks the principal limit
before filling the global limit, and then checks the global limit with an
unused principal. Both probes must return `503 busy` without starting another
data or index read. After the clients disconnect, all data streams must drop
and a second wave must admit all 32 connections, stall, and release them again.

## Measurements

The baseline is the minimum of five idle `ps` RSS samples after fixture
construction and listener startup. The peak is the maximum sampled RSS from
admission through both waves, with a 20 ms sampling delay during each phase
and a sample at phase boundaries. Cleanup is sampled after all data streams
have dropped, while the listener is still running. The threshold is
131,072 KiB of growth above baseline.

| Scenario | Run | Baseline KiB | Peak KiB | Growth KiB | First cleanup KiB | Second cleanup KiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Proof | 1 | 8,288 | 24,416 | 16,128 | 24,016 | 24,416 |
| Raw | 1 | 8,304 | 18,624 | 10,320 | 16,880 | 18,624 |
| Mixed | 1 | 8,320 | 23,488 | 15,168 | 21,136 | 23,488 |
| Proof | 2 | 8,304 | 25,200 | 16,896 | 24,160 | 25,200 |
| Raw | 2 | 8,320 | 17,808 | 9,488 | 17,712 | 17,808 |
| Mixed | 2 | 8,304 | 21,312 | 13,008 | 21,152 | 21,312 |
| Proof | 3 | 8,320 | 27,952 | 19,632 | 24,096 | 27,952 |
| Raw | 3 | 8,320 | 19,008 | 10,688 | 16,832 | 19,008 |
| Mixed | 3 | 8,304 | 24,160 | 15,856 | 21,376 | 24,160 |

All nine runs passed the RSS, pause, denial, and slot release assertions.
The largest observed increase was 19.2 MiB. The origin had produced 24 MiB
across 32 clients when it stalled in each wave, with one mixed wave producing
24 MiB plus one 64 KiB chunk. Cleanup RSS stayed elevated after the streams
dropped, and the second admission wave verified slot reuse independently of RSS.

## Scope and gaps

Sampled RSS can miss short-lived peaks between observations. It includes the
in-process fixture, runtime, and client tasks. Kernel TCP buffers are outside
process RSS. Results apply to this host and debug build, with Linux deployment
RSS still unmeasured. TLS, live policy, B2, cache behavior and origin faults remain outside this test.

## Production listener rerun

On 2026-12-23 the integration rerun used the binary's loopback-only
GatewayListener with the same generated origin. Each row ran in its own
process using the commands above. The fourth case can be run by substituting
`stalled_socket_timeout` as the test name.

| Test | Baseline KiB | Peak KiB | Growth KiB | Second cleanup KiB |
| --- | ---: | ---: | ---: | ---: |
| stalled_mixed_rss | 8,272 | 23,264 | 14,992 | 23,264 |
| stalled_proof_rss | 8,272 | 25,120 | 16,848 | 25,120 |
| stalled_raw_rss | 8,272 | 19,120 | 10,848 | 19,120 |
| stalled_socket_timeout | 8,304 | 23,248 | 14,944 | 23,248 |

For the timeout case the first 32 clients stayed connected without reading.
All origin streams were dropped 33.99 seconds after the stall check, before
the 60-second fixture grants expired. A second wave of 32 stalled clients
succeeded. This measures time until the last stream dropped across all
connections, not the duration of one blocked write.

## Linux rerun

On 2026-12-23 all four production listener cases passed on aarch64 Linux
in an isolated container with Rust 1.95, two Tokio workers, debug profile
and debug symbols disabled. The maximum RSS growth was 16,060 KiB. The
timeout case released 32 streams 28.98 seconds after the stall check.
The fixture and scope limitations above still apply.

| Scenario | Baseline KiB | Peak KiB | Growth KiB |
|---|---:|---:|---:|
| Raw | 4628 | 20688 | 16060 |
| Proof | 4644 | 14740 | 10096 |
| Mixed | 4640 | 17564 | 12924 |
| Socket timeout | 4640 | 17604 | 12964 |
