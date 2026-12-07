"""Finite local review controls for both varNames call sites. Run from repo root."""
import json, os, pathlib, subprocess, tempfile
repo = pathlib.Path.cwd()
here = pathlib.Path(__file__).resolve().parent
root = json.loads((here / 'inputs.json').read_text())['MOQ_ROOT']
base = (repo / 'clients/call-crypto/page/closure.test.mjs').read_text().split('test("positive:')[0]
cases = []
for context, wrap in [('function', lambda b: '(function(){'+b+'})()'), ('static', lambda b: 'class X{static{'+b+'}}')]:
 for label, accept, body in [
  ('nested function / assignment', False, '{function R(){}}R=0;'),
  ('nested function / loop', False, '{function R(){}}for(R of [0]){}'),
  ('nested function / update', False, '{function R(){}}R++;'),
  ('direct function declared later', True, 'R=0;function R(){}'),
  ('direct function / loop', True, 'function R(){}for(R of [0]){}'),
  ('write inside declaring block', True, '{R=0;function R(){}}'),
  ('nested var declared later', True, 'R=0;{var R}'),
  ('nested function var boundary', False, 'function f(){var R}R=0;'),
  ('nested class var boundary', False, 'class Y{static{var R}}R=0;'),
  ('switch function does not escape', False, 'switch(0){case 0:function R(){}}R=0;'),
  ('switch function local write', True, 'switch(0){case 0:function R(){}R=0;}'),
 ]:
  cases.append((context+' '+label, accept, wrap(body)))
body = '\nconst cases='+json.dumps(cases)+''';
let failures=0;
for(const [name,accept,suffix] of cases){
 const f=fixture();edit(f,'app-2.js',s=>s+';'+suffix);
 const errors=run(f).errors;
 // Import tiny controls as real ES modules; do not execute the browser fixture.
 const source='let R=()=>1;const before=R;'+suffix+';export default R!==before;';
 const {default:outerChanged}=await import('data:text/javascript,'+encodeURIComponent(source));
 const ok=(accept ? errors.length===0 : errors.some(e=>/hosted loader R is reassigned/.test(e))) && outerChanged===!accept;
 if(!ok) failures++;
 console.log(JSON.stringify({name,accept,ok,outerChanged,errors,suffix}));
}
for(const [name,accept,replacement] of [
 ['function site after nested declaration',true,'{function R(){}};'+R_SITE],
 ['function site before direct declaration',false,R_SITE+';function R(){}'],
 ['site inside declaring block',false,'{function R(){};'+R_SITE+'}'],
 ['function site after nested var',false,'{var R};'+R_SITE],
]){
 const f=fixture();edit(f,'app-2.js',s=>s.replace(R_SITE,replacement));
 const errors=run(f).errors;
 const ok=accept?errors.length===0:errors.some(e=>/loader R is shadowed at the site/.test(e));
 if(!ok) failures++;
 console.log(JSON.stringify({name,accept,ok,errors}));
}
console.log(JSON.stringify({cases:cases.length+4,failures}));
process.exitCode=failures?1:0;
'''
with tempfile.TemporaryDirectory(prefix='f4-function-review-') as tmp:
 checker=pathlib.Path(tmp)/'closure.mjs'
 checker.write_bytes(subprocess.check_output(['git','show','18c13cda:clients/call-crypto/page/closure.mjs']))
 script=base.replace('from "./closure.mjs"','from '+json.dumps(checker.as_uri()))+body
 p=pathlib.Path(tmp)/'probe.mjs';p.write_text(script)
 r=subprocess.run(['node',str(p)],env=dict(os.environ,MOQ_ROOT=root),capture_output=True,text=True,timeout=30)
 output=r.stdout+r.stderr+f'node exit={r.returncode}\n'
 (here/'function-controls.txt').write_text(output)
 print(output)
 raise SystemExit(r.returncode)
