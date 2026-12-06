"""Run from repository root. Scratch-only finite probes; no product or dependency writes."""
from pathlib import Path
import shutil, subprocess, tempfile
root = Path.cwd()
review = root / 'openspec/changes/add-call-e2ee/reviews'
src = root / 'clients/call-crypto'
p = Path(tempfile.mkdtemp(prefix='c5-independent-'))
for f in src.glob('*.ts'):
    (p/f.name).write_bytes(subprocess.check_output(['git','show',f'b03b92b2:clients/call-crypto/{f.name}']))
(p/'node_modules').symlink_to(src/'node_modules', target_is_directory=True)
base = (p/'c5-order.pinned.test.ts').read_text()
fixture = (p/'pinned-support.ts').read_text()
def run(file, pattern=None):
    args = ['bun','test',file] + (['--test-name-pattern',pattern] if pattern else [])
    r = subprocess.run(args,cwd=p,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=30)
    print(r.stdout.decode(), flush=True)
    print('exit:',r.returncode,flush=True)
    return r.returncode
shutil.copy2(review/'2026-12-06-c5-boundary-probe.ts',p/'boundary.test.ts')
assert run('boundary.test.ts') == 0
s = base.replace('return async () => frames.shift();','return async () => { const f = frames.shift(); return f && { ...f, timestamp: ms(30000 + f.index) }; };')
assert s != base
(p/'current-timestamp.test.ts').write_text(s)
assert run('current-timestamp.test.ts','O1 |O4 ') == 0
# Scratch fixture metadata only. Read top before releasing older groups, retaining live subscriber.
(p/'pinned-support.ts').write_text(fixture.replace('{ timescale: ts as Time.Timescale | null }','{ timescale: ts as Time.Timescale | null, maxAge: null }'))
s=base.replace('r.release();\n      await until','await readFrames(sub, 1);\n      r.release();\n      await until')
s=s.replace('assert.ok(!mirror.has(outside),','assert.equal(mirror.get(outside)?.length ?? 0, 0,')
s=s.replace('assert.deepEqual([...mirror.keys()], [top],','assert.deepEqual([...mirror.keys()].sort((a,b) => a < b ? -1 : 1), [outside, boundary, inside],')
(p/'retention.test.ts').write_text(s)
assert run('retention.test.ts','O2 ') == 0
(p/'pinned-support.ts').write_text(fixture)
mutants=[
 ('M1','manifest.ts','if (name === MANIFEST || CATALOG_NAMES.has(name)) return 0n;','if (name === MANIFEST) return 0n;','O3 '),
 ('M2','manifest.ts','export const MEDIA_WINDOW_MS = 120n;','export const MEDIA_WINDOW_MS = 0n;','O2 |O3 '),
 ('M3','reader-policy.ts','group < this.#mark.group - this.window','group <= this.#mark.group - this.window','O2 '),
 ('M4','bridge.ts','if (r !== "deliver") return this.#emit({ kind: "frame_refused", track: MANIFEST','if (r !== "deliver" && r !== "too_old") return this.#emit({ kind: "frame_refused", track: MANIFEST','O4 '),
 ('M5','bridge.ts','if (r === "deliver") this.#write(lg, f, timestamp);','if (r === "deliver" || r === "too_old") this.#write(lg, f, timestamp);','O1 |O2 '),
]
for label,file,old,new,pattern in mutants:
    original=(p/file).read_text()
    assert original.count(old)==1
    print(label,flush=True)
    (p/file).write_text(original.replace(old,new))
    try: assert run('c5-order.pinned.test.ts',pattern) != 0
    finally: (p/file).write_text(original)
print('Scratch:',p)
