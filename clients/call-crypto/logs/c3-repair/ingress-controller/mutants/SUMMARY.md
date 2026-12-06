# Ingress controller mutants (each: exact diff + raw `mix test test/mjolnir/call_ingress_test.exs` output and rc)

| id | mutation | rc | result |
|---|---|---|---|
| I01 | omitted Host port resolves to the configured port (substitution) | 2 | killed (30/31) |
| I02 | adapter port agreement removed (absolute-form port override) | 2 | killed (30/31) |
| I03 | body/upgrade deny without `connection: close` (drain + tail dispatch) | 2 | killed (27/31; the Expect case is also closed by Bandit itself, I04 covers Expect) |
| I04 | `Expect` not refused | 2 | killed (30/31) |
| I05 | nonzero `Content-Length` not refused | 2 | killed (30/31) |
| I06 | adapter host agreement removed (absolute-form host override) | 2 | killed (30/31) |
| I07 | release unlinks without the inode guard | 2 | killed (30/31) |
| I08 | existing own socket unlinked without the live probe | 2 | killed (30/31) |
| I09 | symlink ancestors accepted | 2 | killed (30/31) |
| I10 | sealed directory 0755 (others traverse) | 2 | killed (28/31) |
| I11 | group/world-writable non-sticky ancestors accepted | 2 | killed (30/31) |
| I12 | existing directory open to group-write/others accepted | 2 | killed (30/31) |
