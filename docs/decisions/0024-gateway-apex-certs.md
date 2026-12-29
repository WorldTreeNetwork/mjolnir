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
`<state directory>/applied-config` (mode `0644`, digest plus a newline). The
marker never names a table that is not live. For a new digest the publisher
stages the marker, removes the old one, swaps both values, then renames the
staged file into place. An unchanged digest swaps and does not touch the
marker. A marker that cannot be staged or removed refuses the reload and the
previous table stays live. A rename that fails leaves the new table live with
no marker, and the publisher tries the write again every two seconds while it
goes on taking reloads and certificates. Startup removes a marker left by an
earlier process before it loads anything. Serving an issued certificate changes
no route and does not touch the marker.

Issuance runs on its own thread. Each pinned name is one order. The issuer
sends the stored certificate to the publisher and does not write the catalog.
The accept loop only loads the current state.

A pass works in this order. It reads the token and lists the store; a store
that cannot be listed orders nothing. It deletes TXT records left by earlier
attempts, at most four and within one deadline for the whole pass. It works out
which names are due: no usable stored certificate, one that is not valid yet,
or one inside the renewal lead. With nothing due it contacts neither the CA nor
Cloudflare. For each due name it honours the recorded wait, looks up the zone,
and only then opens the account, so a zone the token cannot see creates neither
an account nor an order. The attempt record is written before the order
exists. The certificate is stored and handed to the publisher before its TXT
record is deleted.

When the account cannot be opened, no name is ordered until one shared time.
The wait is an hour when the request may have reached the CA's registration,
the CA's `Retry-After` if that is longer, and five minutes when the CA was not
reached. It survives reloads and a restart of the issuer's runtime; it is held
in memory, so a restart of the process tries once more. A changed directory,
email or token is a new request and may be tried at once.

The legacy
`fullchain.pem` / `privkey.pem` / `metadata.json` triple stays readable for an
older binary and is never written by this daemon. Leave `acme/names` in place
until that older binary is no longer the rollback target.

`config check --json` prints one object, version 1, with `digest`, `apexes`
(`suffix`, `fallthrough`, `wildcard`), `names`, and `hosts` (`fqdn`, `kind`,
`source`, `backend`). `config classify` prints `local`, `iroh`, `parked`, or
`reject`. Neither command reads `GATEWAY_CONFIG`.

Tests: `cd native && cargo test -p mjolnir-gateway`. That one command runs the
unit tests and `tests/live_gateway`, which starts the built binary against a
local stand-in CA and a stand-in Cloudflare with the relay off. The seams those
tests need (addresses of the stand-ins, short timings, a barrier in the
publisher) are the feature `issuance-test-hooks`. The crate lists itself as a
dev-dependency with that feature, so every test build has it and no other
build does. A release build with the feature does not compile, so
`cargo test --release` fails by design, and the test harness does not compile
without it. The live tests need no network and no root.
