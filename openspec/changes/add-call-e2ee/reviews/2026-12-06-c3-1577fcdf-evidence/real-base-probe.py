"""No build: copy retained raw bundle, replace only its base, run current finalizer."""
import pathlib, json, tempfile, shutil, subprocess, hashlib
R=pathlib.Path.cwd(); E=pathlib.Path(__file__).resolve().parent
inputs=json.loads((E/'inputs.json').read_text()); scratch=pathlib.Path(inputs['ARTIFACT_DIR']).parents[1]
prov=json.loads((scratch/'f3/art/provenance.json').read_text())
with tempfile.TemporaryDirectory(prefix='c3-base-review-') as td:
 for label in ['control','wrong-base']:
  raw=pathlib.Path(td)/label; out=pathlib.Path(td)/(label+'-out'); shutil.copytree(scratch/'f4/raw',raw)
  app=next(raw.glob('app-*.js')); src=app.read_text(); old='new URL(`./`,``+import.meta.url)'; new='new URL(`/unmanifested/`,``+import.meta.url)'
  assert src.count(old)==1
  print(label, app.name, 'original sha256',hashlib.sha256(src.encode()).hexdigest(),flush=True)
  if label=='wrong-base':
   app.write_text(src.replace(old,new)); print('replace',old,'=>',new,flush=True)
  cmd=['node',str(R/'clients/call-crypto/page/finalize.mjs'),str(raw),str(out),'--pin',prov['moq']['pin'],'--lock-sha',prov['moq']['bun_lock_sha256'],'--sources-sha',prov['mjolnir']['sources_sha256'],'--pin-root',inputs['MOQ_ROOT']]
  p=subprocess.run(cmd,capture_output=True,text=True,timeout=30); print(p.stdout,p.stderr,'finalize rc=',p.returncode,flush=True)
  if p.returncode==0:
   p=subprocess.run(['python3',str(R/'clients/call-crypto/scripts/check-page.py'),str(out),'--repo',str(R),'--require'],capture_output=True,text=True,timeout=30)
   print(p.stdout,p.stderr,'check-page rc=',p.returncode,flush=True)
