"""Bounded real-bundle loader-binding controls; no product source changes."""
import json, pathlib, subprocess, tempfile, shutil
repo=pathlib.Path.cwd(); here=pathlib.Path(__file__).resolve().parent
x=json.loads((here/'inputs.json').read_text()); raw=pathlib.Path(x['RAW']); app=next(raw.glob('app-*.js')); source=app.read_text()
sha=subprocess.check_output(['python3','clients/call-crypto/scripts/check-page.py','--sources',str(repo)],text=True).strip()
anchor='e.spawn(async()=>{if(!await e.race(BP(HN.url)'
assert source.count(anchor)==1
cases={
 'control':('', ''),
 'for-of-loader-write':('for(BP of [async()=>"/unmanifested/extensionless"]){};', ''),
 'for-of-destructured-loader-write':('for([BP] of [[async()=>"/unmanifested/extensionless"]]){};', ''),
 'top-level-block-var-redeclaration':('', '\nif(true){var BP=async()=>"/unmanifested/extensionless";}\n'),
 'assignment-control':('BP=async()=>"/unmanifested/extensionless";', ''),
}
for label,(prefix,suffix) in cases.items():
 with tempfile.TemporaryDirectory(prefix='f4-binding-') as tmp:
  tmp=pathlib.Path(tmp); shutil.copytree(raw,tmp/'raw'); mutated=source.replace(anchor,'e.spawn(async()=>{'+prefix+'if(!await e.race(BP(HN.url)')+suffix
  (tmp/'raw'/app.name).write_text(mutated)
  lines=[label,'anchor occurrences: 1', 'insert before actual render site: '+prefix,'append at program scope: '+suffix]
  (here/(label+'.mutation.json')).write_text(json.dumps({'anchor':anchor,'prefix':prefix,'suffix':suffix},indent=2)+'\n')
  cmd=['node','clients/call-crypto/page/finalize.mjs',str(tmp/'raw'),str(tmp/'out'),'--pin','4a6f522483168ace392718d68b58a402533c897d','--lock-sha','57106f14f04da60cf3627bb753d30139db54db11774751dad2a3caf44854c131','--sources-sha',sha,'--pin-root',x['MOQ_ROOT']]
  r=subprocess.run(cmd,capture_output=True,text=True);lines += [r.stdout,r.stderr,f'finalize rc={r.returncode}']
  if r.returncode==0:
   r=subprocess.run(['python3','clients/call-crypto/scripts/check-page.py',str(tmp/'out'),'--repo',str(repo),'--require'],capture_output=True,text=True);lines += [r.stdout,r.stderr,f'check-page rc={r.returncode}']
  # Independently parse actual modified complete chunk, then execute its original top-level loader,
  # the inserted write, and unchanged actual delivering site. Includes the write unlike builder probe.
  script=r'''
const fs=require('node:fs'),vm=require('node:vm'),{createRequire}=require('node:module');
const [file,moq,prefix,suffix]=process.argv.slice(1),s=fs.readFileSync(file,'utf8');
const acorn=createRequire(moq+'/package.json')('acorn');const ast=acorn.parse(s,{ecmaVersion:'latest',sourceType:'module'});
let init;for(const st of ast.body)if(st.type==='VariableDeclaration')for(const d of st.declarations)if(d.id.name==='BP')init=s.slice(d.init.start,d.init.end);
const site='BP(HN.url).then(async e=>(await o.audioWorklet.addModule(e),!0))';if(s.split(site).length!==2)throw Error('site not unique');
const delivered=[];const ctx={HN:{url:undefined},o:{audioWorklet:{addModule:async u=>delivered.push(u)}}};
vm.runInNewContext('var BP='+init+';'+suffix+'(async()=>{'+prefix+'return '+site+'})()',ctx).then(()=>console.log(JSON.stringify({delivered,site,loader:init})));
'''
  r=subprocess.run(['node','-e',script,str(tmp/'raw'/app.name),x['MOQ_ROOT'],prefix,suffix],capture_output=True,text=True);lines += [r.stdout,r.stderr,f'actual site + write observation rc={r.returncode}']
  text='\n'.join(lines).replace(str(tmp),'<tmp>');(here/(label+'.log')).write_text(text);print(text)
