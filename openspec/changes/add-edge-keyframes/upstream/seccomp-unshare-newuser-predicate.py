#!/usr/bin/env python3
"""Narrow check for the disposable CI unshare profile. Does not load it into the kernel."""

import hashlib
import json
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
ORIG = HERE / "seccomp-docker29.9.2-iouring.json"
DERIVED = HERE / "seccomp-docker29.9.2-iouring-unshare-newuser.json"
ORIG_SHA = "b14b3e4eaeff6c9f538b32a047a6b1e1548ae5eb24962b83474ab5b6aae76d86"
CLONE_NEWUSER = 268435456  # 0x10000000

def load(path):
    return json.loads(path.read_text())

def decide(profile, name, arg0, sys_admin):
    """First structural match. Cap-gated rules apply only when that cap is held."""
    for rule in profile["syscalls"]:
        if name not in rule["names"]:
            continue
        caps = rule.get("includes", {}).get("caps", [])
        if caps and not (sys_admin and "CAP_SYS_ADMIN" in caps):
            continue
        excluded = rule.get("excludes", {}).get("caps", [])
        if sys_admin and "CAP_SYS_ADMIN" in excluded:
            continue
        args = rule.get("args") or []
        if args and not all(arg_match(arg, arg0) for arg in args):
            continue
        if rule["action"] == "SCMP_ACT_ALLOW":
            return "allow"
        return "errno"
    if profile["defaultAction"] != "SCMP_ACT_ERRNO":
        raise SystemExit("unexpected default")
    return "errno"

def arg_match(arg, arg0):
    if arg["index"] != 0:
        return False
    op = arg["op"]
    value = arg["value"]
    if op == "SCMP_CMP_EQ":
        return arg0 == value
    if op == "SCMP_CMP_MASKED_EQ":
        return (arg0 & value) == value
    raise SystemExit(f"unhandled op {op}")

def main():
    got = hashlib.sha256(ORIG.read_bytes()).hexdigest()
    if got != ORIG_SHA:
        raise SystemExit(f"original profile moved: {got}")
    orig = load(ORIG)
    derived = load(DERIVED)
    if orig["defaultAction"] != "SCMP_ACT_ERRNO" or orig["defaultErrnoRet"] != 1:
        raise SystemExit("default is not EPERM")
    if derived["defaultAction"] != orig["defaultAction"] or derived["defaultErrnoRet"] != orig["defaultErrnoRet"]:
        raise SystemExit("derived default changed")
    if derived["syscalls"][:-1] != orig["syscalls"]:
        raise SystemExit("derived profile changes more than the last rule")
    added = derived["syscalls"][-1]
    if added["names"] != ["unshare"] or added["action"] != "SCMP_ACT_ALLOW":
        raise SystemExit(f"added rule is not an unshare allow: {added}")
    if "includes" in added or "excludes" in added:
        raise SystemExit("added rule carries a capability condition")
    if added["args"] != [{"index": 0, "value": CLONE_NEWUSER, "op": "SCMP_CMP_EQ"}]:
        raise SystemExit(f"added args are not exact CLONE_NEWUSER: {added['args']}")
    watched = {"clone", "clone3", "mount", "setns", "unshare"}
    for name in watched:
        before = [rule for rule in orig["syscalls"] if name in rule["names"]]
        after = [rule for rule in derived["syscalls"][:-1] if name in rule["names"]]
        if before != after:
            raise SystemExit(f"{name} rules changed")

    admin = False
    if decide(derived, "unshare", CLONE_NEWUSER, admin) != "allow":
        raise SystemExit("exact CLONE_NEWUSER was refused")
    refused = [
        0,
        0x20000,  # CLONE_NEWNS
        0x20000000,  # CLONE_NEWPID
        0x40000000,  # CLONE_NEWNET
        CLONE_NEWUSER | 0x20000,
        CLONE_NEWUSER | 0x20000000,
        CLONE_NEWUSER | 0x40000000,
        CLONE_NEWUSER | 0x20000 | 0x40000000,
    ]
    for value in refused:
        if decide(derived, "unshare", value, admin) != "errno":
            raise SystemExit(f"unshare flags {value:#x} were allowed without CAP_SYS_ADMIN")
        if decide(orig, "unshare", value, admin) != "errno":
            raise SystemExit(f"original profile already allowed {value:#x}")
    if decide(orig, "unshare", CLONE_NEWUSER, admin) != "errno":
        raise SystemExit("original profile already allows bare CLONE_NEWUSER")
    print("PREDICATE_OK")
    return 0

if __name__ == "__main__":
    sys.exit(main())
