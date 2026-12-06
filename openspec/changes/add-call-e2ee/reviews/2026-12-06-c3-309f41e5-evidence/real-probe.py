"""Review-only: private copies of retained raw output; no rebuild or source edits."""
import pathlib, json, tempfile, shutil, subprocess, hashlib
R=pathlib.Path.cwd(); E=pathlib.Path(__file__).resolve().parent
I=json.loads((E/'inputs.json').read_text()); S=pathlib.Path(I['ARTIFACT_DIR']).parents[1]
P=json.loads((S/'f4b/art/provenance.json').read_text())
sha=subprocess.check_output(['python3',str(R/'clients/call-crypto/scripts/check-page.py'),'--sources',str(R)],text=True).strip()
cases=[
 ('control',None,None),
 ('initializer','new URL(`./`,``+import.meta.url)','new URL(`/unmanifested/`,``+import.meta.url)'),
 ('member','AA(TA.url)','AA(o.url)'),
 ('setter-shadow','constructor(e,t){let n=new URL(`./`,``+import.meta.url);','constructor(e,t){const EA=()=>{};let n=new URL(`./`,``+import.meta.url);'),
 ('setter-reassign','EA(n),UN(n);','EA=()=>{};EA(n),UN(n);'),
 ('binding-reassign','EA(n),UN(n);','n=new URL(`/unmanifested/`,import.meta.url);EA(n),UN(n);'),
 ('mutable-initializer','EA(n),UN(n);','n.pathname=`/unmanifested/`;EA(n),UN(n);'),
 ('mutable-holder-read','EA(n),UN(n);','EA(n),UN(n);TA.url.pathname=`/unmanifested/`;HN.url.pathname=`/unmanifested/`;'),
 ('guard-side-effect','if(t.href!==new URL(`.`,t).href)','if((t.pathname=`/unmanifested/`,false))'),
 ('generator-setter',';set(e){let t=new URL(e,document.baseURI);',';*set(e){let t=new URL(e,document.baseURI);'),
]
with tempfile.TemporaryDirectory(prefix='f4-independent-') as td:
 for label,old,new in cases:
  raw=pathlib.Path(td)/label;out=pathlib.Path(td)/(label+'-out');shutil.copytree(S/'f4/raw',raw)
  app=next(raw.glob('app-*.js'));src=app.read_text()
  if old:
   assert src.count(old)==1,(label,src.count(old));src=src.replace(old,new);app.write_text(src)
  print('\nCASE',label,'replacement',repr(old),'->',repr(new),'app sha256',hashlib.sha256(src.encode()).hexdigest(),flush=True)
  cmd=['node',str(R/'clients/call-crypto/page/finalize.mjs'),str(raw),str(out),'--pin',P['moq']['pin'],'--lock-sha',P['moq']['bun_lock_sha256'],'--sources-sha',sha,'--pin-root',I['MOQ_ROOT']]
  p=subprocess.run(cmd,capture_output=True,text=True,timeout=30);print(p.stdout,p.stderr,'finalize rc=',p.returncode,flush=True)
  if p.returncode==0:
   p=subprocess.run(['python3',str(R/'clients/call-crypto/scripts/check-page.py'),str(out),'--repo',str(R),'--require'],capture_output=True,text=True,timeout=30);print(p.stdout,p.stderr,'check-page rc=',p.returncode,flush=True)
   if label in ['control','mutable-initializer','mutable-holder-read','guard-side-effect']:
    # Execute the exact extracted holder, setters and initialization statements only.
    # Actual emitted factories use new URL(hosted, holder.url).href; capture that URL.
    import re
    holder=re.search(r'hA=class\{#e;.*?get url\(\)\{return this\.#e\}\}',src).group()
    init=re.search(r'constructor\(e,t\)\{(let n=new URL\(`\./`,``\+import.meta.url\);.*?)let r=',src).group(1)
    init=init.replace('import.meta.url',json.dumps('https://same.example/call/assets/'+json.loads((out/'manifest.json').read_text())['build_id']+'/'+app.name))
    js='const document={baseURI:"https://same.example/call/"};var '+holder+';var TA=new hA,HN=new hA;function EA(e){TA.set(e)}function UN(e){HN.set(e)};'+init+';console.log(JSON.stringify([new URL("capture-worker.js",TA.url).href,new URL("capture-worklet.js",TA.url).href,new URL("render-worklet.js",HN.url).href]));'
    p=subprocess.run(['node','--input-type=module','-e',js],capture_output=True,text=True);print('extracted chain runtime URLs:',p.stdout,p.stderr,'rc=',p.returncode,flush=True)
