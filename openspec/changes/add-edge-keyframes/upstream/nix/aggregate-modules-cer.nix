# Narrow overlay for nixpkgs aggregateModules at the pinned quest nixpkgs.
# Does not bump flake.lock. Attach it on the pkgs value the runner VM check
# imports (moq flake.nix `pkgs = import nixpkgs`), not only on overlayPkgs.
final: prev: {
  aggregateModules =
    modules:
    let
      aggregated = prev.aggregateModules modules;
      # Match the evaluated postBuild (Nix strips source indentation).
      from = "\n    cp --no-preserve=mode,ownership --remove-destination \\\n      -- \"$(readlink -f modules.cer)\" modules.cer";
      to = "\n    cert=$(readlink -f -- modules.cer)\n    cert_tmp=$(mktemp ./modules.cer.moq-XXXXXX)\n    cp --no-preserve=mode,ownership -- \"$cert\" \"$cert_tmp\"\n    mv -f -- \"$cert_tmp\" modules.cer";
    in
    aggregated.overrideAttrs (old: {
      postBuild =
        if builtins.length (prev.lib.splitString from old.postBuild) != 2 then
          throw "aggregateModules: expected exactly one pinned modules.cer copy"
        else
          builtins.replaceStrings [ from ] [ to ] old.postBuild;
    });
}
