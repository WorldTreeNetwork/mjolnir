"""Fresh finite scope controls. Extract existing fixture, never modify product files."""
import pathlib, json, os, subprocess, tempfile, sys
repo=pathlib.Path.cwd();here=pathlib.Path(__file__).resolve().parent
x=json.loads((here/'inputs.json').read_text())
base=(repo/'clients/call-crypto/page/closure.test.mjs').read_text().split('test("positive:')[0]
base=base.replace('from "./closure.mjs"', 'from '+json.dumps((repo/'clients/call-crypto/page/closure.mjs').as_uri()))
cases=[
 ('program object-pattern for-of',False,'for(var {x:R} of [{x:0}]){}'),
 ('program rest-pattern for-of',False,'for(var [...R] of [[0]]){}'),
 ('program destructured for-in',False,'for(var [R] in {a:1}){}'),
 ('nested if/while var',False,'if(true){while(false){var R=0}}'),
 ('switch var',False,'switch(0){case 0:var R=0;}'),
 ('try/finally var',False,'try{}finally{var {x:R}=o}'),
 ('classic loop var',False,'for(var R=0;false;){}'),
 ('unshadowed nested function loop',False,'function f(){for({x:R} of [{x:0}]){}}'),
 ('static block outward loop',False,'class X{static{for(R of [0]){}}}'),
 ('block lexical object loop',True,'{let R;for({x:R} of [{x:0}]){}}'),
 ('loop lexical destructuring',True,'for(let {x:R} of [{x:0}]){}'),
 ('loop const destructuring in',True,'for(const [R] in {a:1}){}'),
 ('catch parameter loop',True,'try{}catch({x:R}){for(R of [0]){}}'),
 ('switch lexical loop',True,'switch(0){case 0:let R;for(R of [0]){}}'),
 ('function hoisted nested var',True,'function f(){for(R of [0]){};if(false){var R}}'),
 ('arrow var',True,'(()=>{for(var [R] of [[0]]){}})()'),
 ('method var',True,'class X{f(){for(var {x:R} of [{x:0}]){}}}'),
 ('static block var for-of',True,'class X{static{for(var R of [0]){}}}'),
 ('static block destructured var for-of',True,'class X{static{for(var {x:R} of [{x:0}]){}}}'),
 ('static block hoisted nested var',True,'class X{static{for(R of [0]){};if(false){var R}}}'),
 ('static block var for-in',True,'class X{static{for(var R in {a:1}){}}}'),
 ('static block let for-of',True,'class X{static{for(let R of [0]){}}}'),
]
script=base+'\nconst cases='+json.dumps(cases)+''';
let failures=0;
for(const [name,accept,suffix] of cases){
 const f=fixture();edit(f,"app-2.js",s=>s+';'+suffix);
 const errors=run(f).errors;
 const ok=accept ? errors.length===0 : errors.some(e=>/hosted loader R is (reassigned|declared more than once)/.test(e));
 if(!ok)failures++;
 console.log(JSON.stringify({name,expected:accept?'accept':'refuse',ok,suffix,errors}));
}
console.log(JSON.stringify({cases:cases.length,failures}));
process.exitCode=failures?1:0;
'''
with tempfile.TemporaryDirectory(prefix='f4-scope-review-') as tmp:
 if '--baseline' in sys.argv:
  baseline=pathlib.Path(tmp)/'closure.mjs'
  baseline.write_bytes(subprocess.check_output(['git','show','9f4443cf:clients/call-crypto/page/closure.mjs']))
  script=script.replace((repo/'clients/call-crypto/page/closure.mjs').as_uri(),baseline.as_uri())
 p=pathlib.Path(tmp)/'probe.mjs';p.write_text(script)
 r=subprocess.run(['node',str(p)],env=dict(os.environ,MOQ_ROOT=x['MOQ_ROOT']),capture_output=True,text=True)
 (here/('scope-baseline.txt' if '--baseline' in sys.argv else 'scope.txt')).write_text(r.stdout+r.stderr);print(r.stdout+r.stderr);print('scope rc=',r.returncode)
