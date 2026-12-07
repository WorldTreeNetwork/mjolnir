"""Local fixture and runtime checks; no product edits or network access."""
import json, os, pathlib, subprocess, tempfile
repo = pathlib.Path.cwd()
here = pathlib.Path(__file__).resolve().parent
root = json.loads((here / 'inputs.json').read_text())['MOQ_ROOT']
base = (repo / 'clients/call-crypto/page/closure.test.mjs').read_text().split('test("positive:')[0]
cases = [
 ('nested function var stays nested', False, 'class X{static{function f(){var R}for(R of [0]){}}}'),
 ('nested class var stays nested', False, 'class X{static{class Y{static{var R}}for(R of [0]){}}}'),
 ('sibling static block var stays separate', False, 'class X{static{var R}static{for(R of [0]){}}}'),
 ('static var does not hide later program write', False, 'class X{static{var R}}for(R of [0]){}'),
 ('nested block function stays block-local', False, 'class X{static{{function R(){}}for(R of [0]){}}}'),
 ('nested block function does not hide assignment', False, 'class X{static{{function R(){}}R=0;}}'),
 ('direct static function is local', True, 'class X{static{function R(){}for(R of [0]){}}}'),
 ('nested var is static-local', True, 'class X{static{{var R}for(R of [0]){}}}'),
]
body = '\nconst cases=' + json.dumps(cases) + ''';
let mismatches=0;
for (const [name,accept,suffix] of cases) {
 const f=fixture();edit(f,"app-2.js",s=>s+";"+suffix);
 const errors=run(f).errors;
 const ok=accept ? errors.length===0 : errors.some(e=>/hosted loader R is reassigned/.test(e));
 if(!ok)mismatches++;
 // Execute only the small ordinary-JS scope control, never the page fixture.
 const outerChanged = Function('"use strict";let R=()=>1;const before=R;'+suffix+';return R!==before;')();
 console.log(JSON.stringify({name,expected:accept?'accept':'refuse',ok,errors,outerChanged,suffix}));
}
console.log(JSON.stringify({cases:cases.length,mismatches}));
process.exitCode=mismatches?1:0;
'''
with tempfile.TemporaryDirectory(prefix='static-scope-review-') as tmp:
 for label, revision in [('current','5dfdf4ec'),('parent','5dfdf4ec^')]:
  checker=pathlib.Path(tmp)/'closure.mjs'
  checker.write_bytes(subprocess.check_output(['git','show',revision+':clients/call-crypto/page/closure.mjs']))
  script=base.replace('from "./closure.mjs"','from '+json.dumps(checker.as_uri()))+body
  path=pathlib.Path(tmp)/'probe.mjs';path.write_text(script)
  result=subprocess.run(['node',str(path)],env=dict(os.environ,MOQ_ROOT=root),capture_output=True,text=True)
  output=result.stdout+result.stderr+f'node exit={result.returncode}\n'
  (here/('boundaries-'+label+'.txt')).write_text(output)
  print(label+'\n'+output)
