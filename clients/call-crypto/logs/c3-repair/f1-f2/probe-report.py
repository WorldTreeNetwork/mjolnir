"""Bounded synthetic controls. Run at repository root; never edits source/build inputs."""
import hashlib, importlib.util, json, os, pathlib, shutil, subprocess, tempfile
R=pathlib.Path.cwd()
def load(path):
 s=importlib.util.spec_from_file_location('helper',path); m=importlib.util.module_from_spec(s); s.loader.exec_module(m); return m
check=load(R/'clients/call-crypto/scripts/check-page.py')
with tempfile.TemporaryDirectory(prefix='c3-independent-') as t:
 t=pathlib.Path(t)
 # Real release script, only mise/native helper mocked. Missing artifact needs no source tree.
 root=t/'root'; (root/'priv').mkdir(parents=True); (root/'scripts').mkdir()
 shutil.copy(R/'scripts/build-release.sh',root/'scripts/build-release.sh')
 (root/'scripts/build-reflect-quic.sh').write_text('exit 0\n')
 b=t/'bin'; b.mkdir()
 stub=load(R/'scripts/test_build_release_call_page.py').STUB
 (b/'mise').write_text(stub); (b/'mise').chmod(0o755)
 for key,val in [('OFF',''),('MJOLNIR_CALL_ORIGIN','https://call.example.test'),('MJOLNIR_CALL_TLS_INGRESS_SOCKET','/run/mjolnir-call/page.sock'),('MJOLNIR_REQUIRE_CALL_PAGE','1')]:
  calls=t/'calls'; calls.write_text('')
  env=dict(os.environ,PATH=str(b)+':'+os.environ['PATH'],BUILD_CALLS=str(calls),MJOLNIR_BUILD_CACHE=str(t/'cache'))
  for k in ['MJOLNIR_CALL_ARTIFACT','MJOLNIR_CALL_ORIGIN','MJOLNIR_CALL_TLS_INGRESS_SOCKET','MJOLNIR_REQUIRE_CALL_PAGE']: env.pop(k,None)
  if key!='OFF': env[key]=val
  p=subprocess.run(['bash',str(root/'scripts/build-release.sh'),str(root),'review'],env=env,capture_output=True,text=True,timeout=20)
  print('missing artifact',key,'rc',p.returncode,'compile reached', 'mix compile' in calls.read_text())
  # receipt copy: report, do not assert acceptance
 # Explicitly synthetic provenance: use existing bytes, assert current source identity without rebuilding.
 page=t/'page'; shutil.copytree(R/'priv/call',page)
 m=json.loads((page/'manifest.json').read_text()); m['graph']['sources_sha256']=check.sources_sha(str(R))
 (page/'manifest.json').write_text(json.dumps(m))
 art=t/'art'; art.mkdir(); tar=art/('call-page-'+m['build_id']+'.tar')
 subprocess.run(['python3',str(R/'clients/call-crypto/scripts/artifact.py'),'pack',str(page),str(tar)],check=True)
 sha=lambda p:hashlib.sha256(p.read_bytes()).hexdigest()
 prov={'schema':'mjolnir-call-artifact/1','mjolnir':{'rev':'0'*40,'tree':'0'*40,'sources_sha256':'not-the-source'},'moq':{'pin':'wrong','bun_lock_sha256':'wrong'},'tools':{'node':{'version':'wrong','binary_sha256':'wrong'}},'install':{'tree':'recorded-unpinned'},'page':{'build_id':m['build_id'],'manifest_sha256':sha(page/'manifest.json')},'archive':{'name':tar.name,'sha256':sha(tar),'size':tar.stat().st_size}}
 (art/'provenance.json').write_text(json.dumps(prov)); (art/'SHA256SUMS').write_text(sha(tar)+'  '+tar.name+'\n'+sha(art/'provenance.json')+'  provenance.json\n')
 dest=t/'staged'
 # receipt copy: the repaired CLI; strongest case, the caller is handed the FABRICATED provenance's own digest
 p=subprocess.run(['python3',str(R/'clients/call-crypto/scripts/artifact.py'),'stage',str(art),str(dest),'--expect-provenance-sha256',sha(art/'provenance.json'),'--repo',str(R)],capture_output=True,text=True,timeout=20)
 print('fabricated source/tool/install provenance stage rc',p.returncode,(p.stdout+p.stderr).strip())  # receipt copy: report
 p=subprocess.run(['python3',str(R/'clients/call-crypto/scripts/check-page.py'),str(dest),'--repo',str(R),'--require'],capture_output=True,text=True,timeout=20)
 print('fabricated provenance subsequent check rc',p.returncode,(p.stdout+p.stderr).strip())  # receipt copy: report
