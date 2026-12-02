#!/bin/bash
# Pinned evaluation of the modules.cer overlay plus negative controls.
# Does not build a VM. Expects the retained Nix store mounted at /nix
# and the overlay at /opt/aggregate-modules-cer.nix.
set -eu
SRC=/nix/store/yybxs0zhrxq9qi496m0p1pk4iaalva1q-source
OVERLAY=/opt/aggregate-modules-cer.nix
test -s "$SRC/pkgs/os-specific/linux/kmod/aggregator.nix"
test -s "$OVERLAY"
export HOME=/nix/home
# shellcheck disable=SC1091
. "$HOME/.nix-profile/etc/profile.d/nix.sh"
export PATH="/usr/bin:/bin:$HOME/.nix-profile/bin:$PATH"
cat > /tmp/eval-overlay.nix <<'NIX'
{ nixpkgsPath, overlayPath, mode, postBuildFile ? null }:
let
  raw = import nixpkgsPath { system = "x86_64-linux"; };
  overlay = import overlayPath;
  postBuild = if postBuildFile == null then "" else builtins.readFile postBuildFile;
  prev =
    if mode == "pinned" || mode == "bare" then
      raw
    else
      raw
      // {
        aggregateModules =
          modules:
          raw.stdenvNoCC.mkDerivation {
            name = "fake-aggregate";
            inherit postBuild;
            dontUnpack = true;
            installPhase = "mkdir $out";
          };
      };
  drv =
    if mode == "pinned" then
      (raw.extend overlay).aggregateModules [ raw.emptyFile ]
    else
      (overlay raw prev).aggregateModules [ ];
in
if mode == "pinned" then
  builtins.unsafeDiscardStringContext drv.postBuild
else if mode == "bare" then
  builtins.unsafeDiscardStringContext (raw.aggregateModules [ raw.emptyFile ]).postBuild
else
  (builtins.tryEval drv.postBuild).success
NIX
export SRC OVERLAY
python3 - <<'PY'
import json, os, pathlib, subprocess
src = os.environ["SRC"]
overlay = os.environ["OVERLAY"]

def nix_eval(mode, post_file=None, raw=False):
    expr = (
        "(import /tmp/eval-overlay.nix) { "
        f"nixpkgsPath = {src}; overlayPath = {overlay}; mode = \"{mode}\";"
    )
    if post_file:
        expr += f" postBuildFile = {post_file};"
    expr += " }"
    cmd = [
        "nix", "--extra-experimental-features", "nix-command",
        "eval", "--impure", "--expr", expr,
    ]
    if raw:
        cmd.append("--raw")
    return subprocess.run(cmd, text=True, capture_output=True)

def raw_text(mode):
    proc = nix_eval(mode, raw=True)
    if proc.returncode != 0:
        raise SystemExit(proc.stderr)
    return proc.stdout

pinned = raw_text("pinned")
bare = raw_text("bare")
frag = "\n    cp --no-preserve=mode,ownership --remove-destination \\\n      -- \"$(readlink -f modules.cer)\" modules.cer"
positive = {
    "case": "positive",
    "fragment_in_bare": frag in bare,
    "has_mktemp": "mktemp ./modules.cer.moq-XXXXXX" in pinned,
    "old_copy_absent": "remove-destination" not in pinned,
}
print(json.dumps(positive))
if not all(positive[k] for k in ("fragment_in_bare", "has_mktemp", "old_copy_absent")):
    raise SystemExit("positive evaluated postBuild check failed")
cases = {
    "zero": bare.replace(frag, "\n    echo different\n", 1),
    "indent": bare.replace(frag, frag.replace("\n    cp ", "\n        cp ", 1), 1),
    "command": bare.replace("readlink -f modules.cer", "readlink -f modules.cer.other", 1),
    "duplicate": bare.replace(frag, frag + frag, 1),
}
for name, text in cases.items():
    path = pathlib.Path(f"/tmp/case-{name}.txt")
    path.write_text(text)
    proc = nix_eval("fake", str(path), raw=False)
    out = proc.stdout.strip()
    threw = proc.returncode == 0 and out in {"false", "(false)"}
    print(json.dumps({
        "case": name,
        "threw": threw,
        "status": proc.returncode,
        "stdout": out[:200],
        "stderr": proc.stderr.strip()[:300],
    }))
    if not threw:
        raise SystemExit(f"negative case {name} did not throw")
PY
