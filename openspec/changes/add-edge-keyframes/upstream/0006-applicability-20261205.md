# 0006 GNU patch applicability

Review 15e3529d accepted the sole `host: "127.0.0.1"` behavior. The header-only hunk `@@ -75,8 +75,8 @@` still included the `logLevel` context line and failed GNU `patch --fuzz=0` on the exact source (`Hunk #1 FAILED at 75`). That file was not modified. Reject kept. SHA-256 of the failing patch: `5d267b3cc9d8a1cba93fb0fb61f1cd7cbe746aaa818431f9354a2bf0f34d3114`.

Regenerated hunk drops that line. Header `@@ -76,7 +76,7 @@`. First context line is `root: dir,` (source line 76). The only text change is `server: { host: "127.0.0.1", port: 0, ws: false }`. SHA-256 `84846d34b8d7f1e539da09a52aea5edf628482a09119c038f0802b6c5c871fbf`. `ci-allshare-run.sh` pins that hash.

Exact pre-image: `/tmp/moq-nix-store/allshare-full-r2-src/js/common/worklet.test.ts` (same bytes as `/tmp/moq-allshare-base` and the staged copy), 121 lines, no CR.

Proof, `patch --fuzz=0 -p1`:

- Framework host GNU patch 2.8.1: status 0.
- ubuntu:24.04 image `sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b`, GNU patch 2.7.6 after `apt-get install patch`: status 0. `HOST_PIN` count 1.

`diff -u` of the post-image against that pre-image is the same seven-line hunk. No other line changed. Hunks that still include line 75 (`logLevel: "silent"`) fail on this GNU patch even when the bytes match; starting at line 76 applies.
