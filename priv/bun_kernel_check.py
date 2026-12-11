"""Check the actual vm.create request against the immutable pin manifest."""
from fnmatch import fnmatchcase
import hashlib
import json
from pathlib import Path
import sys


# violations() is from bun-microkernel scripts/features.py at a669167.
# MIT License
#
# Copyright (c) 2026 World Tree Network
#
# Permission is hereby granted, free of charge, to any person obtaining a copy
# of this software and associated documentation files (the "Software"), to deal
# in the Software without restriction, including without limitation the rights
# to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
# copies of the Software, and to permit persons to whom the Software is
# furnished to do so, subject to the following conditions:
#
# The above copyright notice and this permission notice shall be included in all
# copies or substantial portions of the Software.
#
# THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
# IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
# FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
# AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
# LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
# OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
# SOFTWARE.


def violations(table, cmdline, devices, vcpus=1, symbols=None):
    """Why this command line and device set cannot work, as a list of sentences.

    `devices` are the hypervisor devices attached, by the names the table uses.
    `symbols`, when given, is the kernel's symbol names; initcall_blacklist is checked
    against it."""
    words, devices, problems = cmdline.split(), set(devices), []
    driven = {f["device"] for f in table.values() if "device" in f}
    for device in sorted(devices - driven):
        problems.append(f"device {device}: no feature drives it, the kernel has no driver")

    def in_use(feature):
        return feature.get("required") or feature.get("device") in devices

    groups = {}
    for name, feature in table.items():
        if "group" in feature:
            groups.setdefault(feature["group"], []).append(name)
    for group, members in groups.items():
        chosen = [m for m in members if in_use(table[m])]
        if len(chosen) != 1:
            problems.append(f"{group}: needs exactly one of {', '.join(members)} "
                            f"(device {' or '.join(table[m]['device'] for m in members)}), "
                            f"got {', '.join(chosen) or 'none'}")

    for name, feature in table.items():
        fixed = feature.get("cmdline", [])
        keys = {w.split("=", 1)[0] + "=" for w in fixed if "=" in w}
        if in_use(feature):
            if feature.get("required") and "device" in feature and feature["device"] not in devices:
                problems.append(f"{name}: needs device {feature['device']}")
            for word in fixed:
                if word not in words:
                    problems.append(f"{name}: needs the word {word}")
            for word in words:
                if word not in fixed and any(word.startswith(k) for k in keys):
                    problems.append(f"{name}: {word} replaces a word the feature sets")
                if any(fnmatchcase(word, pattern) for pattern in feature.get("forbid", [])):
                    problems.append(f"{name}: {word} breaks the feature")
            if vcpus > feature.get("max_vcpus", vcpus):
                problems.append(f"{name}: {vcpus} vCPUs, the kernel starts at most "
                                f"{feature['max_vcpus']}")
        else:
            for word in words:
                if any(word.startswith(k) for k in [*keys, *feature.get("host_words", [])]):
                    problems.append(f"{name}: {word} needs device {feature['device']}")

    if symbols is not None:
        for word in words:
            if word.startswith("initcall_blacklist="):
                for call in filter(None, word.split("=", 1)[1].split(",")):
                    if call not in symbols:
                        problems.append(f"initcall_blacklist: the kernel has no {call}")
    return problems


def check(catalog, pin, expected_sha, payload):
    root = Path(catalog)
    with (root / "@base" / (pin + ".guest.json")).open() as stream:
        guest = json.load(stream)
    manifest = guest["kernel_manifest"]
    kernel = manifest["kernel"]
    directory = root / "@kernels" / pin
    path = directory / "vmlinux-min"
    if (guest["format"] != 2 or guest["pin"] != pin or kernel["format"] != "elf-pvh"
            or kernel["file"] != path.name or kernel["sha256"] != expected_sha
            or str(path) != payload["payload"]["kernel"]):
        return ["kernel identity differs from pin"]
    with path.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != expected_sha:
            return ["kernel digest differs from pin"]

    devices = set(payload) - {"cpus", "memory", "payload"}
    devices.add("rng")  # CH creates this device even when the field is absent.
    if payload.get("console") == {"mode": "Off"}:
        devices.discard("console")
    if "initramfs" in payload["payload"]:
        devices.add("initramfs")
    cpus = payload["cpus"]["max_vcpus"]
    if not 1 <= payload["cpus"]["boot_vcpus"] <= cpus <= manifest["max_vcpus"]:
        return ["vCPU count exceeds pin limit"]
    return violations(manifest["features"], payload["payload"]["cmdline"], devices, cpus,
                    set(manifest["initcall_blacklist"].split(",")))


if __name__ == "__main__":
    try:
        errors = check(*sys.argv[1:4], json.loads(sys.argv[4]))
    except (OSError, KeyError, TypeError, ValueError) as error:
        sys.exit(f"invalid kernel pin: {error}")
    if errors:
        sys.exit("\n".join(errors))
