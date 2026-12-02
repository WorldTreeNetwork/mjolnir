# Local runner input for the pinned quest nixpkgs.
# Copies that tree, refuses any other launcher hash, then applies
# --inode-file-handles=never on every share this launcher starts.
# Does not bump flake.lock. No capability, seccomp, or mount change.
# Readonly host store and 0700 private scratch both stay on O_PATH.
# This test does not migrate virtiofsd. cache=always holds one O_PATH
# fd per indexed nix-store inode; scratch shares use cache=auto (1s).
{ bootPkgs, nixpkgs }:
bootPkgs.runCommand "nixpkgs-nix-store-inode-handles"
  {
    preferLocalBuild = true;
    expectedLauncher = "ec687673bed4d229c69f4faafbc2d184897ada61bd6598d23ec8704eacd6c1d3";
    patch = ./virtiofsd-nix-store-handles.patch;
  }
  ''
    cp -a ${nixpkgs} "$out"
    chmod -R u+w "$out"
    launcher="$out/nixos/modules/virtualisation/run-virtiofsd-qemu/run_virtiofsd_qemu/__init__.py"
    got=$(sha256sum "$launcher" | cut -d' ' -f1)
    if [ "$got" != "$expectedLauncher" ]; then
      echo "run-virtiofsd-qemu __init__.py hash drift: $got" >&2
      exit 1
    fi
    patch --fuzz=0 -p1 -d "$out" < "$patch"
  ''
