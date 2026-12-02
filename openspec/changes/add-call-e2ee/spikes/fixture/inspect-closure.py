#!/usr/bin/env python3
"""Fixture dependency-closure gate (mjolnir-rurh.9.9 R1). Metadata only: no compilation.

usage: inspect-closure.py <fixture-root> <repo-root> [--features F]

Runs `cargo metadata --locked --offline --format-version 1` (never drops --locked), then fails
unless, in the RESOLVED graph (resolve.nodes, i.e. selected packages):
  * each shared MoQ crate resolves to exactly one package, from <repo>/native/.moq-carry/rs/...;
  * moq-webrtc resolves once, from <repo>/native/vendor/moq-webrtc;
  * no selected package comes from git+https://github.com/moq-dev/moq;
  * iroh-live packages (if any) are at 747b1bd0567d2f6b019a89633c04e6561ccac460;
  * the carry tree at <repo>/native/.moq-carry is git tree 205fc771...;
  * the carry API the local mjolnir-relay library imports exists in the resolved carry source.
Prints a JSON record (lock hash, features, selected ids) and exits non-zero on any failure.
"""
import hashlib, json, os, re, subprocess, sys

SHARED = ["hang", "kio", "kio-macros", "moq-auth", "moq-congestion", "moq-crypto", "moq-e2ee", "moq-json",
          "moq-loc", "moq-msf", "moq-mux", "moq-net", "moq-pattern", "moq-quic", "moq-relay", "moq-sock",
          "moq-stats", "moq-tokio", "moq-uring", "qmux",
          # Used only through iroh-live native-media (spike root); absent from the harness graph.
          "moq-audio", "moq-video"]
CARRY_TREE = "205fc771098e7e2a73aac400d9466a9f7c6adf61"
IROH_LIVE = "747b1bd0567d2f6b019a89633c04e6561ccac460"
# Symbols native/mjolnir_relay/src/enforce.rs imports or calls (review c8de554b R1).
API = [("rs/moq-net", r"\btrait\s+Reserve\b"), ("rs/moq-relay", r"\btrait\s+SetupHold\b"),
       ("rs/moq-relay", r"\bAdmitFail\b"), ("rs/moq-relay", r"\bAdmitRoot\b"),
       ("rs/moq-relay", r"\bfn\s+set_account_of\b"),
       # enforce.rs:243 calls moq_net::stats::Session::observer_account
       ("rs/moq-net", r"\bfn\s+observer_account\b")]

def fail(msg, rec):
    rec["ok"] = False
    rec.setdefault("errors", []).append(msg)

def main():
    root, repo = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
    feats = sys.argv[sys.argv.index("--features") + 1] if "--features" in sys.argv else ""
    carry = os.path.join(repo, "native/.moq-carry")
    vendor = os.path.join(repo, "native/vendor/moq-webrtc")
    rec = {"root": os.path.relpath(root, repo), "features": feats, "ok": True}
    cmd = ["cargo", "metadata", "--locked", "--offline", "--format-version", "1"] + (["--features", feats] if feats else [])
    rec["command"] = " ".join(cmd)
    p = subprocess.run(cmd, cwd=root, capture_output=True, text=True)
    lock = os.path.join(root, "Cargo.lock")
    rec["lock_sha256"] = hashlib.sha256(open(lock, "rb").read()).hexdigest() if os.path.exists(lock) else None
    rec["manifest_sha256"] = hashlib.sha256(open(os.path.join(root, "Cargo.toml"), "rb").read()).hexdigest()
    if p.returncode != 0:
        fail(f"cargo metadata exit {p.returncode}: {p.stderr.strip().splitlines()[-1] if p.stderr.strip() else ''}", rec)
        print(json.dumps(rec, indent=1)); sys.exit(1)
    doc = json.loads(p.stdout)
    pkgs = {pk["id"]: pk for pk in doc["packages"]}
    selected = [pkgs[n["id"]] for n in doc["resolve"]["nodes"]]
    tree = subprocess.run(["git", "-C", carry, "write-tree"], capture_output=True, text=True).stdout.strip()
    rec["carry_tree"] = tree
    if tree != CARRY_TREE:
        fail(f"carry tree {tree} != {CARRY_TREE}", rec)
    rec["selected"] = {}
    for name in SHARED + ["moq-webrtc"]:
        rows = [pk for pk in selected if pk["name"] == name]
        rec["selected"][name] = [os.path.relpath(os.path.dirname(pk["manifest_path"]), repo) for pk in rows]
        if name == "moq-webrtc":
            if len(rows) > 1 or any(not os.path.dirname(pk["manifest_path"]).startswith(vendor) for pk in rows):
                fail(f"moq-webrtc not a single vendored identity: {rec['selected'][name]}", rec)
            continue
        if len(rows) > 1:
            fail(f"{name}: {len(rows)} identities", rec)
        for pk in rows:
            if pk.get("source") or not os.path.dirname(pk["manifest_path"]).startswith(carry + os.sep):
                fail(f"{name} not from the carry tree: {pk['id']}", rec)
    gitmoq = [pk["id"] for pk in selected if "github.com/moq-dev/moq" in (pk.get("source") or "")]
    if gitmoq:
        fail(f"git-source moq packages selected: {gitmoq}", rec)
    live = [pk for pk in selected if "iroh-live" in (pk.get("source") or "")]
    rec["iroh_live"] = sorted({pk["source"] for pk in live})
    if any(IROH_LIVE not in pk["source"] for pk in live):
        fail("iroh-live rev drift", rec)
    rec["selected_count"] = len(selected)
    for sub, pattern in API:
        hits = 0
        for dirpath, _, files in os.walk(os.path.join(carry, sub, "src")):
            for f in files:
                if f.endswith(".rs") and re.search(pattern, open(os.path.join(dirpath, f), encoding="utf-8").read()):
                    hits += 1
        if not hits:
            fail(f"carry API missing: {sub} {pattern}", rec)
    rec["api_checked"] = len(API)
    print(json.dumps(rec, indent=1))
    sys.exit(0 if rec["ok"] else 1)

main()
