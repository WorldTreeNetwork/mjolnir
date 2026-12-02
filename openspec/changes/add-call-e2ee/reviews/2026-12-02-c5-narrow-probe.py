import pathlib, subprocess, tempfile, shutil, hashlib, os
repo=pathlib.Path.cwd()
root=pathlib.Path(tempfile.mkdtemp(prefix='c5-review-'))
print('scratch',root,flush=True)
def run(args,cwd,timeout=15):
 print('$',' '.join(map(str,args)),flush=True)
 try:
  p=subprocess.run(args,cwd=cwd,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=timeout)
  print(p.stdout.decode(),flush=True);print('exit',p.returncode,flush=True)
 except subprocess.TimeoutExpired as e:
  print((e.stdout or b'').decode(),flush=True);print('TIMEOUT',timeout,flush=True)
subprocess.run(['git','archive','29a6bd6b','clients/call-crypto'],stdout=open(root/'src.tar','wb'),check=True)
subprocess.run(['tar','-xf',str(root/'src.tar'),'-C',str(root)],check=True)
src=root/'clients/call-crypto'
shutil.copytree(repo/'clients/call-crypto/node_modules',src/'node_modules')
run(['bash','scripts/pinned-deps.sh','verify'],src)
run(['bun','test','c5-tamper.pinned.test.ts'],src)
# Independent stronger observations, only in scratch.
test=src/'c5-tamper.pinned.test.ts'; original=test.read_text()
extra=original.replace('assert.notEqual(w.dec.applied(epoch), HIGH);', '''assert.equal((w.events.find(e => e.kind === "track_failed" && e.track === "bridge.tracks") as any).error, "Failure:authentication");
    assert.equal(w.dec.policy.inspect().tracks.find(t => t.name === "bridge.tracks")!.resubs, 1);
    assert.notEqual(w.dec.applied(epoch), HIGH);''')
extra=extra.replace('if (g) seen.push(g.start);','''if (g) { seen.push(g.start); if (g.start === 30_000n) {
        const f = await g.readFrame(); assert.ok(f); assert.ok(new TextDecoder().decode(f.payload).includes(":video:30000:0:"));
    }}''')
test.write_text(extra)
run(['bun','test','c5-tamper.pinned.test.ts'],src)
test.write_text(original)
# Retain invalid-timestamp negative control; then change ONLY timestamp to valid.
p=src/'owned-reader.ts'; base=p.read_text()
needle='''        throw e;
      }
      if (gen !== this.#gen'''
assert base.count(needle)==1
for valid in (False,True):
 timestamp='Time.Timestamp.fromMillis(1)' if valid else 'undefined'
 replacement='''        if ((e as any)?.code === "authentication" && this.#slot.index !== undefined) {
          return Object.freeze({group: this.start, index: this.#slot.index, timestamp: TIMESTAMP,
            plaintext: new TextEncoder().encode('{}')});
        }
        throw e;
      }
      if (gen !== this.#gen'''.replace('TIMESTAMP',timestamp)
 p.write_text('import { Time } from "@moq/net";\n'+base.replace(needle,replacement))
 print('MUTANT timestamp',timestamp,flush=True)
 run(['bun','test','c5-tamper.pinned.test.ts','-t','T3 high'],src)
 if valid:
  for row in ['T1 wrong', 'T2 POSITIVE', 'T2 wrong', 'T4 high']:
   run(['bun','test','c5-tamper.pinned.test.ts','-t',row],src)
p.write_text(base)
# Pin JSON and source together in original vector-relative layout.
vec=root/'vectors'; (vec/'js/e2ee').mkdir(parents=True);(vec/'drafts').mkdir()
shutil.copytree(src/'node_modules/@moq/e2ee/src',vec/'js/e2ee/src')
os.symlink(src/'node_modules',vec/'node_modules')
moq=pathlib.Path.home()/'.cargo/git/checkouts/moq-71b39088639cef96/4a6f522'
data=subprocess.check_output(['git','-C',str(moq),'show','4a6f522483168ace392718d68b58a402533c897d:drafts/moq-e2ee-01-wip.json'])
(vec/'drafts/moq-e2ee-01-wip.json').write_bytes(data)
print('vector JSON SHA256',hashlib.sha256(data).hexdigest(),flush=True)
run(['bun','test','js/e2ee/src/vectors.test.ts'],vec)
