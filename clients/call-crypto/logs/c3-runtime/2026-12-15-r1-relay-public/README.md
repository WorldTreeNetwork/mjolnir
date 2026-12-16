# C3 R1, third run: relay with a publicly issued certificate (2026-12-15, Framework)

Follows `../2026-12-15-r1-relay-ca/`. Same pinned gateway (`393a22fe…dd329`), same staged page
build (`6f148e2777fde335c73b`), same PATCHED harness (`b6fcba5d…d5d5`, not the accepted C2 bytes),
source `cb6317fd` clean, `R1_RELAY_KIND=public`. Overall rc=1. Not independently reviewed.

## Result

| | Page trust | Relay trust | Execution |
|---|---|---|---|
| Chromium 158 | normal (run-local CA in the profile) | **normal**, first attempt, no flags | 32 pass, 1 fail, 6 notes |
| Firefox 157 | normal (run-local CA in the profile) | **normal**, first attempt, no pref | 22 pass, 12 fail, 7 notes |

- Both browsers open the WebTransport session with ordinary certificate verification. Nothing is
  imported for the relay; only its name is mapped to 127.0.0.1 inside the loopback-only namespace.
- Firefox needs no pref even though the page's run-local CA is in the same profile.
- Execution results are the same as the `ca` run: Chromium proves both AudioWorklets; Firefox
  proves the capture worker and its negatives; Firefox audio stays `audio_idle` (all 12 Firefox
  failures); Chromium's one failure is the unreported script-src refusal.

## The certificate

- Name `c3-r1-relay.vm.worldtree.network`, Let's Encrypt, not after 2027-03-15. Kept for reuse,
  not revoked (owner decision 2026-12-15: reissuing per run would spend Let's Encrypt limits).
- Issued on `45.76.77.97` with `mjolnir-gateway cert issue --domain <name> --email <relay ACME
  email> --out /var/lib/mjolnir/c3-r1-acme/<name>` under `systemd-run --uid=mjolnir` (HTTP-01;
  every name under `vm.worldtree.network` already reaches that gateway). No route, no `[[cert]]`,
  no restart. That directory (0700 `mjolnir`) is the source copy.
- Framework copy: `/var/tmp/c3-r1/pubtls/{fullchain,privkey}.pem`, 0600. The name is routed
  nowhere; the key must not be given to anything that is.

## Rerun

```sh
sudo env PATH="$PATH" MIX_HOME="$HOME/.mix" HEX_HOME="$HOME/.hex" \
  R1_STAGE=/var/tmp/c3-r1/stage/call R1_PW=/var/tmp/c3-r1/pw R1_NODE=/usr/bin/node \
  R1_HARNESS=/var/tmp/c3-r1/bin/harness-tlspair \
  R1_EXPECT_HARNESS_SHA256=b6fcba5d180fdd98ce3975750e8c1dfe6b9a40a5a1b42df7168a8f5ccd63d5d5 \
  R1_RELAY_KIND=public R1_RELAY_HOST=c3-r1-relay.vm.worldtree.network \
  R1_RELAY_CERT=/var/tmp/c3-r1/pubtls/fullchain.pem R1_RELAY_KEY=/var/tmp/c3-r1/pubtls/privkey.pem \
  scripts/c3/r1-browser-exec.sh run OUT
```

`PATH` needs mise's Elixir 1.20.4 and OTP 27.3.4.19 `bin` directories.
