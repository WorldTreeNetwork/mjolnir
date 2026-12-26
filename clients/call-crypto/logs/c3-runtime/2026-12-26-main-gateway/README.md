# C3 R3 and R1 on the gateway from `main`: NOT RUN (2026-12-26)

**Neither gate ran. Both are still owed.** The Framework laptop, the only run host for these gates,
was unreachable. This directory holds the gateway delta, the moved pins, a macOS check of the crate
tests, and the commands to run once the host is back. It holds no R3 or R1 result.

## Why

SSH to all three known addresses (home LAN, the second LAN address, Tailscale) failed with rc=255 on
each of three attempts, the last at 00:43 CST. Tailscale listed the host as offline, last seen eight
days earlier. The staged page, Playwright browsers, relay harness and relay TLS pair exist only
there, so none of their hashes was re-checked. No other host was substituted.

## Gateway delta, `b2916b50` to `main`

| item | 2026-12-15 runs | `main` at `dc784196` |
|---|---|---|
| `native/mjolnir_gateway` tree | `d14eac00f68692fdfe6cdfd3002f8ee59878d349` | `03a379bd1005bb0a31867ccf8f5594f7ddb0d0c8` |
| `native/Cargo.lock` blob | `7c465016e061004daf0583f2b15fb011d887bca5` | `2aefd1bfe89ee9ee6e6bd3a511399cec9116689c` |

Identical in both: `src/config.rs`, the gateway `Cargo.toml`, `native/mjolnir_protocol`, and
`spikes/c3-ingress` (the accepted ingress tests). `native/Cargo.toml` changed only its `exclude` list.

### Source: one commit, one file

`7748f64d` (2026-12-08, "stamp the peer address as X-Forwarded-For") changes `src/main.rs`.
**It touches the accepted call ingress path.** `handle_connection` now replaces `X-Forwarded-For`
with the peer IP in the first header block, directly after the existing `X-Forwarded-Proto` rewrite
and before `classify`. So the first request sent to the `unix:` backend differs from the bytes that
were reviewed. Later requests on the connection are still copied raw, including any client
`X-Forwarded-For`.

| accepted behaviour | code changed? |
|---|---|
| `unix:` backend dial, one dial, no fallback | no; the header block handed to it gains or replaces one header |
| `require_tls` and config loading of these keys | no (`config.rs` identical) |
| plaintext denial | no; the stamp runs before it, but the denial sends fixed bytes and never dials |
| SNI/Host check | no; it runs before the stamp |
| 502 on unreachable backend | no |

By source, `CallIngress.Plug` never reads `Forwarded` or `X-Forwarded-*`, and its accepted suite has
a test for that. **No R3 row asserts the new header on the unix route**, so an R3 pass will not show
the stamp or the replacement there. The gateway's own tests assert it on a TCP backend only.

### Lock: seven commits

`ec532a9c`, `5f45b113`, `5ea29a01`, `8de6a044`, `7e50ebe6`, `d7d6b92e`, `dc784196`. Most entries belong
to other crates. Comparing `cargo tree --locked -p mjolnir-gateway -e normal,build` for
`x86_64-unknown-linux-gnu` at both revisions, the gateway's own closure changes as follows:

| crate | from | to |
|---|---|---|
| `rustls` | 0.23.36 | 0.23.48 |
| `rustls-webpki` | 0.103.9 | 0.103.17 |
| `aws-lc-rs` / `aws-lc-sys` | 1.17.0 / 0.41.0 | 1.20.0 / 0.48.0 |
| `h2` | 0.4.13 | 0.4.16 |
| `libc` | 0.2.180 | 0.2.192 |
| `webpki-roots` (1.x) | 1.0.5 | 1.0.12 |
| added | | `pkg-config` 0.3.32, `socket2` 0.5.10, `syn` 1.0.109 |
| removed | `fs_extra` 1.3.0 | |

`rustls` and `aws-lc` sit under the TLS listener that serves the call page. No ingress source changed
for this, but the TLS code that R3 and R1 exercise did.

## Pins

Moved in `ac4ffa8a`, in `scripts/c3/r3-gateway-bandit.sh` and in the runtime packet §4. The refusal
logic is unchanged: `build` at `b2916b50` now exits 3 with `REFUSED`. The script's refusal message
still says "accepted"; the new tree has not been reviewed.

## macOS check, not a gate

`r3-gateway-bandit.sh build` at `ac4ffa8a` on the Mac (rustc 1.96.0): `build rc=0`,
`test --no-run rc=0`, `lib unix_ rc=0` (6 passed), `bin gateway_ingress rc=0` (6 passed). The binary
is a macOS one, sha256 `fa0bc018…3fb7`, and must not be used for R3 or R1. There is no Linux binary
hash yet.

## Proven and not proven

- Proven: the pinned tree and lock build with `--locked` on macOS, and the accepted crate-level
  ingress tests pass there.
- Not proven: anything about this gateway on Linux, in front of the real Bandit ingress, or with a
  browser. The 2026-12-15 results still apply only to gateway `393a22fe…dd329`.

## To run

On the Framework, in `~/work/IdentiKey/mjolnir`, clean, at `ac4ffa8a` or later with the same two
pins, with mise's Elixir 1.20.4 and OTP 27.3.4.19 `bin` directories on `PATH`:

```sh
OUT=$HOME/c3-r3-out-main-20261226     # new directory; keep ~/c3-r3-out
scripts/c3/r3-gateway-bandit.sh build "$OUT"      # background, two-hour limit
sudo env PATH="$PATH" MIX_HOME="$HOME/.mix" HEX_HOME="$HOME/.hex" \
  scripts/c3/r3-gateway-bandit.sh run "$OUT"
sudo env PATH="$PATH" MIX_HOME="$HOME/.mix" HEX_HOME="$HOME/.hex" \
  R1_STAGE=/var/tmp/c3-r1/stage/call R1_PW=/var/tmp/c3-r1/pw R1_NODE=/usr/bin/node \
  R1_HARNESS=/var/tmp/c3-r1/bin/harness-tlspair \
  R1_EXPECT_HARNESS_SHA256=b6fcba5d180fdd98ce3975750e8c1dfe6b9a40a5a1b42df7168a8f5ccd63d5d5 \
  R1_RELAY_KIND=public R1_AUDIO=null-sink R1_RELAY_HOST=c3-r1-relay.vm.worldtree.network \
  R1_RELAY_CERT=/var/tmp/c3-r1/pubtls/fullchain.pem R1_RELAY_KEY=/var/tmp/c3-r1/pubtls/privkey.pem \
  scripts/c3/r1-browser-exec.sh run "$OUT"
```
