from pathlib import Path
import hashlib,subprocess,json,tarfile,os
h=lambda b:hashlib.sha256(b).hexdigest()
def sha(p):
 with open(p,'rb') as f: return hashlib.file_digest(f,'sha256').hexdigest()
def git(p,*a):return subprocess.check_output(['git','-C',str(p),*a])
for name in ('c2-gate','c2-gate2'):
 p=Path('/home/dorje')/name
 print('FIXTURE',name)
 rows=[line.split(None,1) for line in (p/'manifest.sha256').read_text().splitlines()]
 with tarfile.open(p/'src.tar') as t:
  bad=[f for s,f in rows if h(t.extractfile(f.removeprefix("./")).read())!=s]
 print('archive files',len(rows),'mismatches',bad,'manifest',sha(p/'manifest.sha256'))
 drift=[(f,sha(p/'src'/f)) for s,f in rows if sha(p/'src'/f)!=s]
 print('materialized source deltas',json.dumps(drift))
 for f in sorted(p.glob('*.log')): print('LOG',f.name,sha(f))
 carry=p/'src/native/.moq-carry'
 tree='205fc771098e7e2a73aac400d9466a9f7c6adf61'
 rows=git(carry,'ls-tree','-rz',tree).split(b'\0'); bad=[]; count=0
 for row in rows:
  if not row:continue
  meta,file=row.split(b'\t');mode,typ,oid=meta.split(); file=file.decode(); q=carry/file
  if typ!=b'blob':continue
  count+=1
  data=os.readlink(q).encode() if mode==b"120000" else q.read_bytes(); actual=hashlib.sha1(b'blob '+str(len(data)).encode()+b'\0'+data).hexdigest()
  if actual!=oid.decode() or (mode!=b"120000" and bool(q.stat().st_mode&0o111)!=(mode==b'100755')):bad.append(file)
 print('carry consumed blobs/modes',count,'mismatches',bad)
 print('carry untracked',git(carry,'ls-files','--others','--exclude-standard').decode().strip())
 print('vector JSON',sha(carry/'drafts/moq-e2ee-01-wip.json'),'carry lock',sha(carry/'Cargo.lock'))
p=Path('/home/dorje/c2-gate2')
for f in (p/'bin').iterdir():print('BINARY',f.name,sha(f))
cert='/tmp/mjC2-run.0QOVjG/relay.pem'
print('CERT',subprocess.check_output(['openssl','x509','-in',cert,'-noout','-dates','-ext','subjectAltName','-fingerprint','-sha256'],text=True))
print('CERT DER SHA256',h(subprocess.check_output(['openssl','x509','-in',cert,'-outform','DER'])))
print('CERT KEY', '\n'.join(x.strip() for x in subprocess.check_output(['openssl','x509','-in',cert,'-noout','-text'],text=True).splitlines() if 'Public Key Algorithm' in x or 'ASN1 OID' in x))
for d in ('wapVXX','mVTzQx','vSy7yk'):
 p=Path('/tmp/mjC2-run.'+d)
 f=p/'native-read-browser.json'
 print('I2 native result',d,f.read_text() if f.exists() else 'absent')
 print('CROSS LOG',d,(p/'cross.log').read_text()[-2500:])
print('FIREFOX',Path('/home/dorje/.cache/ms-playwright/firefox-1511/firefox/application.ini').read_text().split('[Gecko]')[0])
for base in ('/home/dorje/work/WorldTree/Dreamball/node_modules/playwright','/tmp/mjolnir-hang-pw/node_modules/playwright'):
 p=Path(base)/'package.json'
 if p.exists():print('PLAYWRIGHT',str(p),json.loads(p.read_text())['version'])
