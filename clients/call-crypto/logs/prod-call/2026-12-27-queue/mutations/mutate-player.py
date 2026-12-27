#!/usr/bin/env python3
"""mutate-player.py SPEC: every mutation of page/video-player.ts, applied alone, against
scripts/test-watch-pinned.sh (the tests that run on the real pinned @moq/watch).

Run from clients/call-crypto of a throwaway copy of the tree, with MOQ_ROOT, MOQ_GIT and BUN set as
that script needs them. A spec is a JSON list of [name, old text, new text]; the old text must occur
exactly once. Prints CAUGHT or SURVIVED with the first two failing tests."""
import json, subprocess, sys
F = 'page/video-player.ts'
for spec in sys.argv[1:]:
    print(f"## {spec.split('/')[-1]}: {F} against scripts/test-watch-pinned.sh", flush=True)
    orig = open(F).read()
    try:
        for name, old, new in json.load(open(spec)):
            if orig.count(old) != 1:
                print(f"SKIP {name}: old text found {orig.count(old)} times", flush=True); continue
            open(F, 'w').write(orig.replace(old, new))
            r = subprocess.run(['bash', 'scripts/test-watch-pinned.sh'], capture_output=True, text=True, timeout=300)
            fails = [l.strip() for l in (r.stdout + r.stderr).splitlines() if l.startswith('(fail)')]
            print(f"{'CAUGHT' if r.returncode else 'SURVIVED'} [{F}] {name}: {len(fails)} failing", flush=True)
            for f in fails[:2]: print("     ", f[:140], flush=True)
    finally:
        open(F, 'w').write(orig)
