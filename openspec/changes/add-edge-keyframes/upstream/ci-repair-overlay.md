# Narrow modules.cer overlay and worklet instrument

Prepared 2026-12-02. Not applied to a checkout. Not built. No flake.lock change.
No nixpkgs rev change. C2 still owns the heavy slot, so this pass did not run
Nix or a container. The actual base-tree build of the failing derivation was
not run. The notes below are the cached input and the failed log.

## Derivation

Pinned nixpkgs is quest's input, github `9996594bd38077de6a018ec17453ba3d99182787`,
narHash `sha256-5q5/viwCcXSA4S2cSaKdjdYrHhk64qFbjLhCMlJnyeM=`. Same on the port
tree `7bdae500` / `7e3712ec`.

Failing drv in the retained store:
`qy7jbf61jm4758zldy1297zn3lsvv7hf-linux-6.18.64-modules.drv`.
Output path it wanted: `mg2msa3870565ndbrpj1acsca3gzg1ca-linux-6.18.64-modules`.
That output was not produced. `postBuild` is
`pkgs/os-specific/linux/kmod/aggregator.nix` from store source
`yybxs0zhrxq9qi496m0p1pk4iaalva1q-source`. That file's sha256 is
`46d333e85e76ce9d654e2e70f547f827c26fa75f37e0d0fd1df8c0aa2092bc0f`, and it
matches github `nixpkgs` at `9996594` path
`pkgs/os-specific/linux/kmod/aggregator.nix`. Attribute:
`aggregateModules` in `pkgs/top-level/all-packages.nix`.

`ci-r4.log` line: `cp: '/nix/store/ms6rscmzsqnir7klaldcx77av70gs5s6-linux-6.18.64-modules/lib/modules/6.18.64/modules.cer' and 'modules.cer' are the same file`.

That store path is a regular file, mode `0444`, 1896180 bytes, not a symlink.
It is the kernel modules output the aggregator links in. GNU `cp` then sees
the destination name and `readlink -f` of it as one inode, and
`--remove-destination` does not get past that check. The following
`cat >> modules.cer` never runs, so external module certificates are not appended.

The runner check uses `pkgs` from `flake.nix` `import nixpkgs { overlays = [ rust-overlay ]; }`,
then `nix/runner/checks.nix`. `overlayPkgs` is a later extend and does not feed
that check. The overlay has to sit on that import.

## Patch

`0003-narrow-modules-cer-overlay.patch` adds `nix/aggregate-modules-cer.nix`
and one overlays entry. It does not edit `flake.lock`.

The replacement copies the certificate bytes to `modules.cer.moq-tmp`, then
`mv -f` replaces the name. A symlink into the input becomes a regular file in
`$out`. A file that is already regular is replaced with the same bytes. The
existing `sed | xargs cat >> modules.cer` is unchanged, so external `.ko.cer`
entries are still appended into this output and not into the input path.
If the `cp --remove-destination` text is gone, evaluation throws instead of
silently leaving the old command.

Not included until review. A build of `.#checks.x86_64-linux.github-runner-vm`
is the experiment, once, after C2 releases. Not an unchanged full `just ci`.

## Worklet instrument

`0004-instrument-worklet-listen.patch` prints, after `listen()` and before the
first fetch:

- `server.httpServer.address()`
- `server.resolvedUrls`
- `dns.lookup` of that hostname with `all: true` and `verbatim: true`
- each HTTP `request` url
- on fetch failure, `code`, `address`, and `port`

It does not set `server.host` and does not change the expected status. The
assertions stay. `worklet-instrument-run.sh` refuses any bun other than
`1.4.4`, copies `js/common`, applies the patch in a temp tree, and runs that
file. Host `node_modules` is absent on the Framework trees, and this Mac's bun
is not 1.4.4, so the script was not run.
