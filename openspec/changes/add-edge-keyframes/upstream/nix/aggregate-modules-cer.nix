# Narrow overlay for nixpkgs aggregateModules at the pinned quest nixpkgs.
# Does not bump flake.lock. Attach it on the pkgs value the runner VM check
# imports (moq flake.nix `pkgs = import nixpkgs`), not only on overlayPkgs.
final: prev: {
  aggregateModules =
    modules:
    let
      aggregated = prev.aggregateModules modules;
      # Exact bash from pkgs/os-specific/linux/kmod/aggregator.nix at
      # 9996594bd38077de6a018ec17453ba3d99182787. Eight spaces, then ten.
      from = "        cp --no-preserve=mode,ownership --remove-destination \\\n          -- \"\$(readlink -f modules.cer)\" modules.cer";
      to = "        cert=\$(readlink -f -- modules.cer)\n        cp --no-preserve=mode,ownership -- \"\$cert\" modules.cer.moq-tmp\n        mv -f -- modules.cer.moq-tmp modules.cer";
    in
    aggregated.overrideAttrs (old: {
      postBuild =
        if builtins.match ".*remove-destination.*modules\\.cer.*" old.postBuild == null then
          throw "aggregateModules postBuild no longer contains the modules.cer copy this overlay replaces"
        else
          builtins.replaceStrings [ from ] [ to ] old.postBuild;
    });
}
