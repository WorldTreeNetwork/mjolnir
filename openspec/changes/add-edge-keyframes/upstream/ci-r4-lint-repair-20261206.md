# Parent r4 formatting and type repair

R4 exited 1 before nextest. Parent reconstructed original touched files from
7bdae500, applied accepted 0007/0008 into private scratch, and corrected the
two takeover assertions to use `(await reader.readFrame())?.payload.byteLength`.
The expected value remains 800: an absent frame still fails the assertion.
No production behavior or test budget changed.

Regenerated both patches from actual formatter output, using the retained
r4 Biome binary and pinned rustfmt 1.98.1 inside a network-none disposable
container, one CPU/1 GiB and 60-second command bound. Config, .gitignore and
both Grit plugins came from the same Git base. Initial scratch attempts lacked
the plugins and then .gitignore; neither was counted as a passing check.
Final rustfmt --check on server.rs and Biome check on all four JS files passed.
Biome fixed three files (import order/blank line); Rust changes are wrapping
and the extra blank line only. Both regenerated unified patches parse.

The scratch did not include the full JS workspace; its type check remains the
next required preflight on a fresh fully staged tree. No full CI ran in this
parent repair. Accepted coverage and assertion semantics remain unchanged.
