import pathlib,subprocess,json,tempfile,re
repo=pathlib.Path.cwd();e=repo/'openspec/changes/add-call-e2ee/reviews/2026-12-07-f4-138358a0-evidence';x=json.loads((e/'inputs.json').read_text());tmp=pathlib.Path(tempfile.mkdtemp(prefix='f4-tsc-'));tsc='/Users/dukejones/.npm/_npx/85a4f22d502a8066/node_modules/typescript/bin/tsc'
s=(repo/'clients/call-crypto/scripts/typecheck-page.sh').read_text();js=s.split('node - "$MOQ_ROOT" "$HERE" "$WORK/tsconfig.json" <<\'NODE\'\n')[1].split('\nNODE')[0]
r=subprocess.run(['node','-',x['MOQ_ROOT'],str(repo/'clients/call-crypto'),str(tmp/'tsconfig.json')],input=js,text=True,capture_output=True);assert r.returncode==0,r.stderr
r=subprocess.run(['node',tsc,'-p',str(tmp/'tsconfig.json')],capture_output=True,text=True);(e/'strict-app-local.log').write_text('Exact config generator from typecheck-page.sh; retained workspace; source Git guard unavailable, NOT full script success.\n'+r.stdout+r.stderr+f'rc={r.returncode}\n');print('strict app',r.returncode,r.stdout[-1500:])
# Isolate config and helper beside existing pinned node_modules. No repo source edits.
import shutil
shutil.copy2(repo/'clients/call-crypto/page/vite.config.ts',tmp/'vite.config.ts');shutil.copy2(repo/'clients/call-crypto/page/hosted-loaders.mjs',tmp/'hosted-loaders.mjs');(tmp/'node_modules').symlink_to(pathlib.Path(x['MOQ_ROOT'])/'node_modules',target_is_directory=True)
conf={'compilerOptions':{'strict':True,'noEmit':True,'target':'ES2024','module':'ESNext','moduleResolution':'bundler','skipLibCheck':True,'types':['node']},'files':['vite.config.ts']};(tmp/'config.json').write_text(json.dumps(conf))
r=subprocess.run(['node',tsc,'-p',str(tmp/'config.json')],capture_output=True,text=True);(e/'strict-config-local.log').write_text(r.stdout+r.stderr+f'rc={r.returncode}\n');print('strict config',r.returncode,r.stdout)
