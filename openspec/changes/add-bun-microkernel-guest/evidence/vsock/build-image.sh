#!/bin/bash
set -euo pipefail
src=$(realpath "$1")
work=$(realpath "$2")
here=$(cd "$(dirname "$0")" && pwd)
test ! -e "$work/root.ext4"
cp -f --reflink=auto "$src/out/rootfs.ext4" "$work/root.ext4"
python3 - "$src/guest/init.c" "$work/init.c" <<'PY'
from pathlib import Path
import sys
text = Path(sys.argv[1]).read_text()
needle = '    setenv("HOME", "/root", 1);'
assert text.count(needle) == 1
text = text.replace("extern char **environ;", '#include "guest-probe.h"\nextern char **environ;')
text = text.replace(needle, '    if (receive_fixture() != 0) _exit(78);\n' + needle)
Path(sys.argv[2]).write_text(text)
PY
musl-gcc -I "$here" -Os -static -s "$work/init.c" -o "$work/init"
debugfs -w -R 'rm /init' "$work/root.ext4"
debugfs -w -R "write $work/init /init" "$work/root.ext4"
debugfs -w -R "write $here/service.js /app/spike.js" "$work/root.ext4"
