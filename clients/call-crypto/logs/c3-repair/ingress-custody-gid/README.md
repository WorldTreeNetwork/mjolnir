# .9.11.3 — "foreign group" permission control (macOS) — receipts

Finding: TEST ASSUMPTION, not a product bug. `Custody.seal` re-stats after chown/chgrp and
requires uid, gid and mode to match (`owned?/3`); it verified a group that really was set.

Cause: the old control used the first gid in 0..400 not in `id -G` (0 = wheel on this Mac) and
assumed chgrp to it must fail. macOS gives new files their parent directory's group, so under a
temp tree inheriting from `/private/tmp` (gid 0) the socket was ALREADY gid 0; chgrp to the
current group is permitted for the owner and is a no-op. stat-errno.log (uid 501):

    tmp tree gid 0:  chgrp 0 -> :ok (0 -> 0)        chgrp 1/29 -> eperm, gid unchanged
    tmp tree gid 20: chgrp 0/1/29 -> eperm, gid 20 unchanged

| run | tree | result |
|---|---|---|
| HEAD test :936 | gid 0 (`<tmp-wheel>`) | 0/1, rc 2 (reproduces the parent's failure) |
| HEAD test :936 | gid 20 (user T) | 1/1, rc 0 |
| fixed file | gid 0 | 43/43, rc 0 |
| fixed file | gid 20 | 43/43, rc 0 |
| C1 mutant (seal ignores chown/chgrp errors AND gid) | gid 0 / gid 20 | 0/1 rc 2 / 0/1 rc 2 |

Fix: the control measures a gid the OS actually refuses — a real chgrp of a sibling file in the
same directory tree, skipping the inherited gid, requiring `{:error, :eperm}` and an unchanged gid
— and uses that for the failing start. No skip or waiver: if no gid is refused (a privileged
identity can chgrp to any gid) the test fails with the attempts listed. That identity is the
Linux distinct-identity custody run, still owed for .9.11.

Note: an over-long TMPDIR (socket path past the OS sun_path limit) fails most of this file with
`einval` at bind; that is environmental and unrelated.
