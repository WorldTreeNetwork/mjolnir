import hashlib,json,os,pathlib,re,subprocess,tempfile
R=pathlib.Path.cwd(); E=pathlib.Path(__file__).resolve().parent
S=pathlib.Path('/tmp/claude-501/-Users-dukejones-work-IdentiKey-mjolnir/dfed2848-5b81-4d06-80f6-b339e527dbd8/scratchpad')
A=S/'refresh/producer/art'; L=R/'clients/call-crypto/logs/c3-repair/f4-refresh'; W=pathlib.Path(tempfile.mkdtemp(prefix='f4-finite-audit-'))
M=S/'moqws/moq'; env=dict(os.environ,MOQ_ROOT=str(M),ARTIFACT_DIR=str(A),REPO=str(R),ARTIFACT_REV='16983248c74e1512477f9d9a92c5710328ac8930',CALL_PAGE_DIR=str(W/'call'))
def sha(p): return hashlib.sha256(p.read_bytes()).hexdigest()
def run(name,args,expected=0,extra=None):
 p=subprocess.run(args,env=dict(env,**(extra or {})),capture_output=True,text=True,timeout=90)
 (E/(name+'.txt')).write_text(json.dumps(args)+'\n'+p.stdout+p.stderr+f'\nrc={p.returncode}\n')
 assert p.returncode==expected,(name,p.returncode,p.stderr[-1000:]); return p.stdout
out=[]
def note(s): out.append(s)
prov=json.loads((A/'provenance.json').read_text())
expected=re.search(r'provenance sha256 ([0-9a-f]{64})',(L/'producer/acceptance/P0.log').read_text())[1]
assert expected=='322beef265c35491540cabc87a156d3e3d3d6f7f8572f1f7d1888c5fd83b8474'
assert sha(A/'provenance.json')==expected
assert (A/'provenance.json').read_bytes()==(L/'producer/artifact-provenance.json').read_bytes()==(L/'producer/acceptance/provenance.json').read_bytes()
for line in (L/'producer/artifact-SHA256SUMS').read_text().splitlines():
 h,n=line.split(); assert sha(A/n)==h; note(f'{n}: {h}')
rev=prov['mjolnir']['rev']; assert subprocess.check_output(['git','rev-parse',rev+'^{tree}'],text=True).strip()==prov['mjolnir']['tree']
assert not subprocess.check_output(['git','diff','18c13cda',rev,'--','clients/call-crypto'])
assert not subprocess.check_output(['git','diff',rev,'--','clients/call-crypto/page','clients/call-crypto/scripts','scripts/build-release.sh','scripts/test_build_release_call_page.py'])
note('Accepted closure 18c13cda -> source '+rev+': client tree identical; current checker/tooling matches source revision.')
assert run('sources',['python3','clients/call-crypto/scripts/check-page.py','--sources',str(R)]).strip()==prov['mjolnir']['sources_sha256']
for case in ['P0','P1','P2','P3','P4','P5','P6','P7','P7b','P8','S']:
 rc=int((L/f'producer/acceptance/{case}.rc').read_text()); assert rc==(0 if case in ['P0','P1','P2','P8','S'] else 1)
 if case in ['P0','P1','P2','P8']: assert expected in (L/f'producer/acceptance/{case}.log').read_text()
 note(f'INSPECTED {case} recorded rc={rc}')
run('stage',['python3','clients/call-crypto/scripts/artifact.py','stage',str(A),str(W/'call'),'--expect-provenance-sha256',expected,'--repo',str(R)])
run('wrong-digest',['python3','clients/call-crypto/scripts/artifact.py','stage',str(A),str(W/'wrong'),'--expect-provenance-sha256','0'*64,'--repo',str(R)],1)
assert not (W/'wrong').exists()
run('check-page',['python3','clients/call-crypto/scripts/check-page.py',str(W/'call'),'--repo',str(R),'--require'])
bid='6f148e2777fde335c73b'; man=json.loads((W/'call/manifest.json').read_text()); assert man['build_id']==bid
assets=W/'call/assets'/bid; app=next(assets.glob('app-*.js')).read_text()
for n in ['capture-worker.js','capture-worklet.js','render-worklet.js']:
 assert n in [a['name'] for a in man['assets']]
 assert app.count('/call/assets/'+bid+'/'+n)==1
 assert (assets/n).read_bytes()==(S/'f4n/raw/assets'/n).read_bytes()
 note(f'{n}: {sha(assets/n)}; exact absolute target once; normalized raw bytes equal')
assert '__MJOLNIR' not in app
assert not re.search(r'new URL\([\"\'][^\"\']*(?:capture-worker|capture-worklet|render-worklet)',app)
old=S/'f4n/producer/stage/call'; new=W/'call'
oldfiles={p.relative_to(old) for p in old.rglob('*') if p.is_file()}; newfiles={p.relative_to(new) for p in new.rglob('*') if p.is_file()}; assert oldfiles==newfiles
changed=[str(p) for p in sorted(oldfiles) if (old/p).read_bytes()!=(new/p).read_bytes()]; assert changed==['manifest.json']
om=json.loads((old/'manifest.json').read_text()); assert om['graph'].pop('sources_sha256')!=man['graph'].pop('sources_sha256'); assert om==man
assert (new/'security-headers.json').read_bytes()==(R/'clients/call-crypto/page/security-headers.json').read_bytes()
assert not subprocess.check_output(['git','diff','138358a0',rev,'--','clients/call-crypto/page/security-headers.json','clients/call-crypto/page/policy.mjs'])
note('All 20 staged files equal previous artifact except manifest graph.sources_sha256; policy equals repository and unchanged since 138358a0.')
(E/'audit.txt').write_text('\n'.join(out)+'\n')
(E/'inputs.json').write_text(json.dumps({'reviewed':'1bc47fb855599d7557cc1115383547134c72cd61','source':rev,'artifact':str(A),'MOQ_ROOT':str(M),'stage':str(W/'call'),'expected_from':'producer/acceptance/P0.log','expected':expected},indent=2)+'\n')
run('stage-suite',['python3','-m','unittest','-v','clients/call-crypto/scripts/test_artifact.py'])
run('release-suite',['python3','-m','unittest','-v','scripts/test_build_release_call_page.py'])
run('build-policy',['node','--test','clients/call-crypto/page/build.test.mjs','clients/call-crypto/page/policy.test.mjs'])
run('closure-plugin',['node','--test','clients/call-crypto/page/closure.test.mjs','clients/call-crypto/page/hosted-loaders.test.mjs'])
run('typecheck-guard-unavailable',['bash','clients/call-crypto/scripts/typecheck-page.sh'],1,{'MOQ_GIT':'/tmp/moq-hist','TSC':'node /Users/dukejones/.npm/_npx/85a4f22d502a8066/node_modules/typescript/bin/tsc'})
print('All bounded artifact checks complete; typecheck guard unavailable separately recorded. Evidence:',E)
