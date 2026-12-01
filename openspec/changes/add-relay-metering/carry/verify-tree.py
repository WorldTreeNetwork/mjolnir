#!/usr/bin/env python3
"""Compare archived files, modes and symlink text to an immutable Git tree."""
import hashlib
import os
from pathlib import Path
import stat
import subprocess
import sys


def verify(repo, tree, destination):
    root = Path(destination)
    records = subprocess.check_output(['git', '-C', str(repo), 'ls-tree', '-rz', tree])
    expected = {}
    directories = set()
    for record in records.split(b'\0'):
        if not record:
            continue
        header, name = record.split(b'\t', 1)
        mode, kind, oid = header.split()
        path = os.fsdecode(name)
        if kind != b'blob' or mode not in (b'100644', b'100755', b'120000'):
            raise ValueError(f'unsupported Git entry: {path} ({mode!r}, {kind!r})')
        expected[path] = (mode, oid.decode())
        parent = Path(path).parent
        while parent != Path('.'):
            directories.add(str(parent))
            parent = parent.parent
    found = set()
    for current, dirs, files in os.walk(root, followlinks=False):
        for name in dirs + files:
            full = Path(current) / name
            relative = str(full.relative_to(root))
            metadata = full.lstat()
            if stat.S_ISDIR(metadata.st_mode):
                if relative not in directories:
                    raise ValueError(f'unexpected directory: {relative}')
                continue
            if relative not in expected:
                raise ValueError(f'unexpected entry: {relative}')
            mode, oid = expected[relative]
            if mode == b'120000':
                if not stat.S_ISLNK(metadata.st_mode):
                    raise ValueError(f'expected symlink: {relative}')
                content = os.readlink(os.fsencode(full))
            else:
                if not stat.S_ISREG(metadata.st_mode):
                    raise ValueError(f'expected regular file: {relative}')
                executable = bool(metadata.st_mode & 0o111)
                if executable != (mode == b'100755'):
                    raise ValueError(f'executable mode differs: {relative}')
                content = full.read_bytes()
            actual = hashlib.sha1(b'blob ' + str(len(content)).encode() + b'\0' + content).hexdigest()
            if actual != oid:
                raise ValueError(f'blob differs: {relative}')
            found.add(relative)
    if found != set(expected):
        raise ValueError(f'missing entries: {sorted(set(expected) - found)}')


if __name__ == '__main__':
    try:
        verify(*sys.argv[1:])
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        print(error, file=sys.stderr)
        sys.exit(1)
