#!/usr/bin/env python3
"""mutate.py SPEC...: every mutation of every spec, applied alone, against the seven node suites.

Run from clients/call-crypto of a throwaway copy of the tree, never the working tree and never
while scripts/test.sh or a browser driver is running:

    git archive <commit> clients/call-crypto | tar -x -C /tmp/copy
    cd /tmp/copy/clients/call-crypto && python3 <path>/mutate.py <path>/*.json

A spec is a JSON list of [name, old text, new text]. The file mutated is the one source file of
FILES in which the old text occurs exactly once; a mutation whose old text is in none (the code it
changed is gone) is printed as SKIP. Prints CAUGHT or SURVIVED with the first two failing tests.

The fifth repair's copy of ../../2026-12-27-repair-4/mutations/mutate.py (5 s per test, 150 s per
run, the whole process group ended at that limit). One difference: the old and new text of a
mutation may each be a list of the same length, for a change that needs two places at once (the
review of repair 4's "a start that was given up asks anyway" is one). Every old text must occur
exactly once in the same one file."""
import subprocess, sys, json, os, signal
FILES=['call/encode-probe.ts','page/encoder-gate.ts','call/codec-policy.ts','call/session.ts','page/peer-view.ts','page/ports.ts','page/copy.ts','call/media-state.ts','page/app.ts','page/call-session.ts']
TESTS=['call/call.test.ts','call/encode-probe.test.ts','call/session.test.ts','page/copy.test.ts','page/encoder-gate.test.ts','page/peer-view.test.ts','page/ports.test.ts']
for spec in sys.argv[1:]:
    print(f"## {os.path.basename(spec)}", flush=True)
    for name, old, new in json.load(open(spec)):
        olds, news = (old, new) if isinstance(old, list) else ([old], [new])
        hits=[f for f in FILES if all(open(f).read().count(o)==1 for o in olds)]
        if len(hits)!=1:
            print(f"SKIP {name}: old text found once in {len(hits)} files", flush=True); continue
        f=hits[0]; orig=open(f).read()
        changed=orig
        for o, n in zip(olds, news): changed=changed.replace(o, n)
        try:
            open(f,'w').write(changed)
            p=subprocess.Popen(['node','--test','--test-timeout=5000',*TESTS],stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,text=True,start_new_session=True)
            try:
                out,_=p.communicate(timeout=150)
            except subprocess.TimeoutExpired:
                os.killpg(p.pid,signal.SIGKILL)
                out,_=p.communicate()
                out=(out or '')+'\n✖ TIMEOUT\n'
        finally:
            open(f,'w').write(orig)
        failed=[l.strip() for l in out.splitlines() if l.startswith('✖') and 'failing tests' not in l]
        seen=[]
        for x in failed:
            k=x.split(' (')[0]
            if k not in seen: seen.append(k)
        print(f"{'CAUGHT' if seen else 'SURVIVED'} [{f}] {name}: {len(seen)} failing", flush=True)
        for x in seen[:2]: print("     ", x[:140], flush=True)
