# 0024. Gateway apex certificates

One certificate per name. The gateway stores each under
`acme/names/<name>/bundle.pem` and never writes or deletes the legacy
`fullchain.pem`, `privkey.pem`, or `metadata.json`. An old binary can still
start from those three files. The combined certificate is served only until a
stored name replaces it.

`config check` hashes file bytes, not parsed values. The preimage is
`mjolnir-gateway-config-v1`, a newline, `gateway.toml`, a newline, the base
length as a little-endian `u64`, the base bytes, then each drop-in in sorted
source-name order as the name, a newline, the length, and the bytes. The
digest is lowercase hex SHA-256. A comment that carries a new publication id
changes it. One publisher writes the route table, the certificate catalog, and
`<state directory>/applied-config` (mode `0644`, digest plus a newline). It
stages the marker, swaps both values, then renames the marker into place. An
unchanged digest does not rewrite the marker. A failed stage keeps the live
state. A failed rename puts the previous state back. Startup replaces a stale
marker and retries a failed replace without exiting.

Issuance runs on its own thread. Each pinned name is one order. The issuer
sends the stored certificate to the publisher and does not write the catalog.
The accept loop only loads the current state. The legacy
`fullchain.pem` / `privkey.pem` / `metadata.json` triple stays readable for an
older binary and is never written by this daemon. Leave `acme/names` in place
until that older binary is no longer the rollback target.

`config check --json` prints one object, version 1, with `digest`, `apexes`
(`suffix`, `fallthrough`, `wildcard`), `names`, and `hosts` (`fqdn`, `kind`,
`source`, `backend`). `config classify` prints `local`, `iroh`, `parked`, or
`reject`. Neither command reads `GATEWAY_CONFIG`.
