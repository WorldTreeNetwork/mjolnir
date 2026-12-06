from pathlib import Path
import subprocess,tempfile
src=Path.cwd()/'clients/call-crypto'; out=Path('/tmp/c5-r2-review'); scratch=Path(tempfile.mkdtemp(prefix='c5-r2-scratch-'))
for p in src.glob('*.ts'):
 (scratch/p.name).write_bytes(subprocess.check_output(['git','show','da8d895e:clients/call-crypto/'+p.name]))
(scratch/'node_modules').symlink_to(src/'node_modules',target_is_directory=True)
def run(label,pattern):
 r=subprocess.run(['bun','test','c5-order.pinned.test.ts','--test-name-pattern',pattern],cwd=scratch,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=45)
 (out/(label+'.log')).write_bytes(r.stdout);(out/(label+'.rc')).write_text(str(r.returncode)+'\n')
 print(label,'rc',r.returncode,flush=True);return r
p=scratch/'c5-order.pinned.test.ts';orig=p.read_text()
a='r.retime.set(heldStart, (index) => ms(30_000 + index));';b='r.retime.set(heldStart, (index) => ms(Date.now() + index));'
assert orig.count(a)==1;p.write_text(orig.replace(a,b));assert run('O7-current-epoch','O7 ').returncode==0;p.write_text(orig)
mutants=[
('M2','manifest.ts','export const MEDIA_WINDOW_MS = 120n;','export const MEDIA_WINDOW_MS = 0n;','O2 '),
('M4','bridge.ts','if (r !== "deliver") return this.#emit({ kind: "frame_refused", track: MANIFEST','if (r !== "deliver" && r !== "too_old") return this.#emit({ kind: "frame_refused", track: MANIFEST','O7 '),
('M5','bridge.ts','if (r === "deliver") this.#write(lg, f, timestamp);','if (r === "deliver" || r === "too_old") this.#write(lg, f, timestamp);','O6 '),
('M6','bridge.ts','m = { out: es.route!.broadcast.createTrack(name, init(meta)),','m = { out: es.route!.broadcast.createTrack(name, { ...init(meta), maxAge: Duration.millis(0) }),','O2 .*maxAge null|O2 .*maxAge 30'),
('M7','bridge.ts','m = { out: es.route!.broadcast.createTrack(name, init(meta)),','m = { out: es.route!.broadcast.createTrack(name, { ...init(meta), maxAge: null }),','O2 .*maxAge 0'),
]
for name,file,old,new,pattern in mutants:
 p=scratch/file;s=p.read_text();assert s.count(old)==1;p.write_text(s.replace(old,new))
 try:
  r=run(name,pattern);assert r.returncode!=0 and (b'AssertionError' in r.stdout or b'error: timeout:' in r.stdout)
 finally:p.write_text(s)
print('scratch',scratch)
