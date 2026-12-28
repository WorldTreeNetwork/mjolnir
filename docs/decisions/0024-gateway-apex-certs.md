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
changes it. The server writes that digest and a newline to
`<state directory>/applied-config` at mode `0644` only after the route table
swap. A failed write removes the file. Startup removes a marker left by an
earlier process before the first swap.

Issuance runs on its own thread. It reads one configuration snapshot per pass
and tells the accept loop when a name was stored. The accept loop is the only
writer of the certificate catalog, so a reload cannot be overwritten by an
older snapshot.

`config check --json` prints one object, version 1, with `digest`, `apexes`
(`suffix`, `fallthrough`, `wildcard`), `names`, and `hosts` (`fqdn`, `kind`,
`source`, `backend`). `config classify` prints `local`, `iroh`, `parked`, or
`reject`. Neither command reads `GATEWAY_CONFIG`.
