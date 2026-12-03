#!/usr/bin/env python3
"""Read an installed run-virtiofsd-qemu __init__.py and check its argv."""

import ast
import pathlib
import sys

NEVER = "--inode-file-handles=never"
TAIL = [
    "--sandbox=none",
    "--seccomp=none",
    "--no-announce-submounts",
    "--translate-uid=host:65534:0:1",
    "--translate-gid=host:65534:0:1",
]


def subprocess_call(src: str) -> ast.Call:
    tree = ast.parse(src)
    funcs = [
        node
        for node in tree.body
        if isinstance(node, ast.AsyncFunctionDef) and node.name == "virtiofsd"
    ]
    if len(funcs) != 1:
        raise SystemExit(f"virtiofsd function count {len(funcs)}")
    found = []
    for node in ast.walk(funcs[0]):
        if (
            isinstance(node, ast.Call)
            and isinstance(node.func, ast.Attribute)
            and node.func.attr == "create_subprocess_exec"
        ):
            found.append(node)
    if len(found) != 1:
        raise SystemExit(f"virtiofsd create_subprocess_exec count {len(found)}")
    return found[0]


def constant(node: ast.AST) -> str:
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value
    raise SystemExit(f"argv entry is not a string constant: {ast.dump(node)}")


def verify(src: str) -> str:
    call = subprocess_call(src)
    if any(isinstance(arg, ast.IfExp) for arg in call.args):
        raise SystemExit("argv still has a conditional")
    if len(call.args) != 11:
        raise SystemExit(f"argv length {len(call.args)}")
    binary = constant(call.args[0])
    if not isinstance(call.args[3], ast.JoinedStr) or not isinstance(call.args[7], ast.JoinedStr):
        raise SystemExit("flag or cache is not an f-string")
    if constant(call.args[4]) != NEVER:
        raise SystemExit("missing unconditional never")
    tail_nodes = [call.args[5], call.args[6], call.args[8], call.args[9], call.args[10]]
    if len(tail_nodes) != len(TAIL):
        raise SystemExit("argv tail length")
    for node, text in zip(tail_nodes, TAIL):
        if constant(node) != text:
            raise SystemExit(f"argv tail {constant(node)} != {text}")
    if "tag ==" in src or "flag ==" in src:
        raise SystemExit("tag or flag gate still present")
    return binary


def main() -> None:
    path = pathlib.Path(sys.argv[1])
    binary = verify(path.read_text())
    print(binary)


if __name__ == "__main__":
    main()
