# Managed blob isolation foundation

This standalone AGPL workspace initializes a private managed cache, validates
a separate metadata directory and builds a range-only B2 client. The binary
initializes offline and handles SIGTERM. Both listener addresses are checked
at startup. The binary opens no sockets for reads or ingest.

## Configuration contract

The unit template uses a dedicated, unprivileged service account. Its
configuration supplies the managed bucket and service key ID through
`blob-managed.env`, and the application key through systemd's
`LoadCredential=`. B2 endpoints are derived from the configured B2 region.
The SDK receives explicit credentials. Provision a dedicated, private,
versioned bucket with a bucket-scoped list/read/write service key. Keep the
separate list/delete key in operator custody for the future reclaim command.

The managed process receives a root-controlled reference file containing
the current guest bucket name, key ID, cache path, overlay IP and Btrfs root.
Refresh this file in the same deployment step as guest configuration or
credential changes. The process relies on this operator-supplied reference
and B2's key scope. An offline comparison of IDs can't establish B2 grants
or detect a stale reference. Both services use the existing object and proof
key layouts in their respective buckets.

The path checks assume systemd and the host operator control ancestor
directories and mounts. Provision both managed roots as separate, private
directories owned by the service account before starting the unit. The unit
uses explicit write paths and leaves directory creation and ownership to the
operator. Keep the credential directory
outside both trees. Existing managed entries must be service-owned regular
files or directories, with no symlinks, hardlinked files, or group/other
write access. Runtime path access relies on exclusive ownership and the
systemd sandbox. Use the default paths or carry the custom paths into both
units' sandbox rules.

## Local verification

From this directory, using cached Cargo dependencies:

```sh
cargo fmt --check
cargo test --locked --offline
cargo clippy --locked --offline --all-targets -- -D warnings
```

The tests use fake credentials, temporary directories and in-memory stores.
They check that unsafe paths and credentials fail before the cache is swept.
The legacy HTTP regression runs through the existing guest router with two
logical clients. It compares complete GET, HEAD and sidecar responses for a
managed-only root against an absent root. It also compares legacy PUT and
re-PUT behavior, checks cold and warm managed cache cases, counts managed
origin calls and verifies managed bytes and index fixtures after the guest PUTs.

## Integration and qualification

The templates are for a later Linux fixture. Create the paths referenced by
the guest drop-in before enabling it and keep them present for guest restarts.
Apply both units' sandbox rules before bringing managed data or credentials
onto that host. On the fixture, verify permissions by trying to open the
managed data and credential paths as UID 0 under the **guest unit's actual
sandbox**, and confirm the guest service can still use its own cache and
accept cross-guest uploads and reads. Repeat the guest regression after
removing the managed service. Verify the unit and drop-in with the fixture's
systemd version. Qualify list, read and write refusals in both directions
with separate test bucket keys before any production rollout.

The parent integration needs to connect the separate authenticated ingest
and read-only routers, wire the managed canonical writer and publication
metadata, and gate listener startup on that policy and storage readiness.
Update the offline unit network sandbox only during that integration. Verify
assigned overlay and loopback addresses, host gateway routing, and listener
role restrictions on the fixture. The live legacy unit and native workspace
manifests require any integration edits separately.
