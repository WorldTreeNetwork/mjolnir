import hashlib,json,pathlib,subprocess,tempfile
R=pathlib.Path.cwd(); E=pathlib.Path(__file__).resolve().parent
x=json.loads((E/'inputs.json').read_text()); roots=[pathlib.Path.home()/'.npm/_npx'/h/'node_modules/typescript' for h in ['85a4f22d502a8066','f61aa909c8798349']]
rows=[]; maps=[]
for p in roots:
 m={str(f.relative_to(p)):hashlib.sha256(f.read_bytes()).hexdigest() for d in ['lib','bin'] for f in (p/d).rglob('*') if f.is_file()};maps.append(m)
 v=subprocess.check_output(['node',str(p/'bin/tsc'),'--version'],text=True).strip(); assert v=='Version 6.0.3'
 rows.append(f'{p}: {v}; {len(m)} files')
assert maps[0]==maps[1]; rows.append('Both cached lib/bin trees byte-identical. Not an enforced compiler digest pin.')
s=(R/'clients/call-crypto/scripts/typecheck-page.sh').read_text(); assert '[ "$v" = "Version 6.0.3" ]' in s
js=s.split('node - "$MOQ_ROOT" "$HERE" "$WORK/tsconfig.json" <<\'NODE\'\n')[1].split('\nNODE')[0]
w=pathlib.Path(tempfile.mkdtemp(prefix='f4-artifact-tsc-')); cfg=w/'tsconfig.json'
subprocess.run(['node','-',x['MOQ_ROOT'],str(R/'clients/call-crypto'),str(cfg)],input=js,text=True,check=True)
c=json.loads(cfg.read_text()); assert c['compilerOptions']['strict']; assert not any(f.endswith(('vite.config.ts','hosted-loaders.mjs')) for f in c['files'])
rows.append('Exact application config generator used; strict, skipLibCheck=true; config/helper excluded. This bypasses unavailable Git guard and is NOT a full guarded-script rerun.')
r=subprocess.run(['node',str(roots[0]/'bin/tsc'),'-p',str(cfg)],capture_output=True,text=True,timeout=60)
(E/'compiler.txt').write_text('\n'.join(rows)+'\n'+r.stdout+r.stderr+f'rc={r.returncode}\n'); assert r.returncode==0
(E/'application-tsconfig.json').write_text(cfg.read_text())
print('cached compiler and isolated strict application check pass')
