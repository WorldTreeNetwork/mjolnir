import json,pathlib,subprocess,os,tempfile,hashlib
repo=pathlib.Path.cwd(); evidence=repo/'openspec/changes/add-call-e2ee/reviews/2026-12-07-f4-138358a0-evidence'; x=json.loads((evidence/'inputs.json').read_text());env=dict(os.environ,**x,REPO=str(repo)); work=pathlib.Path(tempfile.mkdtemp(prefix='f4-independent-'));(evidence/'work-path.txt').write_text(str(work)+'\n')
def run(name,cmd,expected=0):
 r=subprocess.run(cmd,env=env,capture_output=True,text=True);(evidence/(name+'.log')).write_text(r.stdout+r.stderr+f'\nrc={r.returncode}\n');print(name,r.returncode,flush=True);return r
sha=subprocess.check_output(['python3','clients/call-crypto/scripts/check-page.py','--sources',str(repo)],text=True).strip()
for group in ['control','negative','base']:
 run('real-'+group,['node','clients/call-crypto/logs/c3-repair/f4-normalized/real-probe.mjs',x['RAW'],str(work/group),str(evidence/group),group,'--repo',str(repo),'--moq-root',x['MOQ_ROOT'],'--sources-sha',sha])
expected='cd1a938fc779b61f973cbae2be439b7db7f704aae8d03d4bca485ab47aa50a24'
run('stage',['python3','clients/call-crypto/scripts/artifact.py','stage',x['ARTIFACT_DIR'],str(work/'stage'),'--expect-provenance-sha256',expected,'--repo',str(repo)])
run('check-page',['python3','clients/call-crypto/scripts/check-page.py',str(work/'stage'),'--repo',str(repo),'--require'])
run('stage-wrong',['python3','clients/call-crypto/scripts/artifact.py','stage',x['ARTIFACT_DIR'],str(work/'wrong'),'--expect-provenance-sha256','0'*64,'--repo',str(repo)])
run('stage-suite',['python3','clients/call-crypto/scripts/test_artifact.py'])
run('release-suite',['python3','-m','unittest','scripts/test_build_release_call_page.py'])
env.update(MOQ_GIT='/tmp/moq-hist',TSC='node /Users/dukejones/.npm/_npx/85a4f22d502a8066/node_modules/typescript/bin/tsc')
run('typecheck-page',['bash','clients/call-crypto/scripts/typecheck-page.sh'])
