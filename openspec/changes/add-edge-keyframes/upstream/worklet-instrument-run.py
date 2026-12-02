#!/usr/bin/env python3
"""Run all four controls; refuse unknown inputs before any test starts."""
import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tarfile
import tempfile

IDENTITIES = [
    ("base", "d49d055e53bebfd6a374ea6696f5e015d287c405", "cb40f4dcfb637a59b6ac724769f4425d29949e82"),
    ("port", "7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5", "7e3712eca9000316576381f2141dfbd217f8007e"),
]
LOCKS = {
    "bun.lock": "89dd8ff5177a200e2165f16ee45814c0d03e2bdfeb2648e65f8255b5d4f82061",
    "flake.lock": "e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9",
}
HERE = Path(__file__).resolve().parent


def output(args, cwd=None):
    return subprocess.check_output(args, cwd=cwd, text=True, timeout=15).strip()


def prepare(root, identity):
    label, commit, tree = identity
    root = Path(root).resolve(strict=True)
    if output(["git", "rev-parse", "HEAD"], root) != commit:
        raise ValueError(f"{label}: unexpected commit")
    if output(["git", "rev-parse", "HEAD^{tree}"], root) != tree:
        raise ValueError(f"{label}: unexpected tree")
    if output(["git", "status", "--porcelain", "--untracked-files=no"], root):
        raise ValueError(f"{label}: tracked changes")
    for name, expected in LOCKS.items():
        if hashlib.sha256((root / name).read_bytes()).hexdigest() != expected:
            raise ValueError(f"{label}: changed {name}")
    if not (root / "node_modules").is_dir():
        raise ValueError(f"{label}: frozen dependencies missing; prepare them separately")
    # Run resolution from the exact test's directory, not the runner's directory.
    script = '''for (const name of ["vite", "rolldown"]) {
      const path = import.meta.resolve(name + "/package.json");
      const pkg = await Bun.file(new URL(path)).json();
      console.log(JSON.stringify({name, path, version: pkg.version}));
    }'''
    dependencies = output(["bun", "--no-env-file", "-e", script], root / "js/common")
    return root, {"label": label, "commit": commit, "tree": tree, "locks": LOCKS, "dependencies": dependencies}


def run(root, label, instrumented, logs):
    name = label + ("-instrumented" if instrumented else "-control")
    with tempfile.TemporaryDirectory(prefix="moq-worklet-") as tmp:
        work = Path(tmp)
        archive = work / "source.tar"
        with archive.open("wb") as stream:
            subprocess.run(["git", "archive", "HEAD"], cwd=root, stdout=stream, check=True, timeout=30)
        with tarfile.open(archive) as source:
            source.extractall(work, filter="data")
        archive.unlink()
        # Preserve workspace package resolution, including nested frozen installs.
        for directory, dirs, _ in os.walk(root, followlinks=False):
            dirs[:] = [name for name in dirs if name not in (".git", "target", "result")]
            if "node_modules" in dirs:
                dirs.remove("node_modules")
                modules = Path(directory) / "node_modules"
                dest = work / modules.relative_to(root)
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.symlink_to(modules.resolve(), target_is_directory=True)
        with (logs / (name + ".log")).open("x") as log:
            if instrumented:
                with (HERE / "0004-instrument-worklet-listen.patch").open("rb") as patch:
                    subprocess.run(["patch", "--batch", "--fuzz=0", "-p1"], cwd=work, stdin=patch,
                                   stdout=log, stderr=subprocess.STDOUT, check=True, timeout=15)
            process = subprocess.Popen(["bun", "--no-env-file", "test", "js/common/worklet.test.ts"],
                                       cwd=work, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
            try:
                status = process.wait(timeout=60)
            except subprocess.TimeoutExpired:
                status = 124
            finally:
                # Includes child servers, even if the test process has already exited.
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.wait(timeout=5)
            log.write(f"\nPROCESS_STATUS={status}\n")
            return {"run": name, "status": status, "process_timeout_seconds": 60}


def main():
    if len(sys.argv) != 4:
        raise ValueError("usage: BASE PORT NEW_LOG_DIRECTORY")
    if output(["bun", "--version"]) != "1.4.4":
        raise ValueError("requires matched Bun 1.4.4")
    prepared = [prepare(root, identity) for root, identity in zip(sys.argv[1:3], IDENTITIES)]
    # Packages must resolve to the same versions; paths are retained independently.
    versions = [[(row["name"], row["version"]) for row in map(json.loads, meta["dependencies"].splitlines())]
                for _, meta in prepared]
    if versions[0] != versions[1]:
        raise ValueError("base/port dependency versions differ")
    logs = Path(sys.argv[3]).resolve()
    logs.mkdir(exist_ok=False)
    (logs / "inputs.json").write_text(json.dumps([meta for _, meta in prepared], indent=2) + "\n")
    results = []
    for root, meta in prepared:
        for instrumented in (False, True):
            try:
                results.append(run(root, meta["label"], instrumented, logs))
            except Exception as error:
                results.append({"run": meta["label"] + ("-instrumented" if instrumented else "-control"),
                                "status": "runner-error", "error": str(error)})
    (logs / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    return int(any(row["status"] != 0 for row in results))


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as error:
        sys.exit(f"refusing: {error}")
