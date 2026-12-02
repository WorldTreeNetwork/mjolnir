#!/usr/bin/env python3
"""Separate, explicit frozen install. Never invoked automatically by the experiment."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import signal
import subprocess
import sys

spec = importlib.util.spec_from_file_location("runner", Path(__file__).with_name("worklet-instrument-run.py"))
runner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)
root = Path(sys.argv[1]).resolve(strict=True)
commit = runner.output(["git", "rev-parse", "HEAD"], root)
tree = runner.output(["git", "rev-parse", "HEAD^{tree}"], root)
if (commit, tree) not in [(c, t) for _, c, t in runner.IDENTITIES]:
    sys.exit("refusing unknown source")
if runner.output(["git", "status", "--porcelain", "--untracked-files=no"], root):
    sys.exit("refusing tracked dirt")
if runner.output(["bun", "--version"]) != "1.4.4":
    sys.exit("requires Bun 1.4.4")
for name, digest in runner.LOCKS.items():
    if hashlib.sha256((root / name).read_bytes()).hexdigest() != digest:
        sys.exit("refusing changed lock: " + name)
receipt = root / ".worklet-frozen-install.json"
receipt.unlink(missing_ok=True)  # an unsuccessful preparation cannot leave an old success
log_path = root / ".worklet-frozen-install.log"
command = ["bun", "install", "--frozen-lockfile", "--ignore-scripts"]
with log_path.open("w") as log:
    process = subprocess.Popen(command, cwd=root, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
    try:
        status = process.wait(timeout=300)
    except subprocess.TimeoutExpired:
        status = 124
    finally:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        process.wait(timeout=5)
if status:
    sys.exit(status)
if runner.output(["git", "status", "--porcelain", "--untracked-files=no"], root):
    sys.exit("install changed tracked source; no receipt")
record = {"commit": commit, "tree": tree, "locks": runner.LOCKS, "bun": "1.4.4", "command": command,
          "status": 0, "log_sha256": hashlib.sha256(log_path.read_bytes()).hexdigest()}
receipt.write_text(json.dumps(record, indent=2) + "\n")
print(receipt)
