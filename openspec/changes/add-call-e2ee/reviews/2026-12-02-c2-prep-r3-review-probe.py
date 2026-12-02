"""Review-only probes: real children/TCP, injected deadline tick, mocked runner. No browser/build.
The DEBUG trap deterministically models the clock reaching the deadline after the loop
condition and before remaining is computed. It does not alter lib.sh or mock curl.
"""
import shutil, time
import os, socket, subprocess, tempfile, threading, signal
from pathlib import Path
ROOT = Path(__file__).resolve().parents[4]
lib = ROOT / 'clients/call-crypto/browser/lib.sh'
s=socket.socket(); s.bind(('127.0.0.1',0)); s.listen(); s.settimeout(.1)
stop=threading.Event(); peers=[]
def serve():
    while not stop.is_set():
        try: peers.append(s.accept()[0])
        except socket.timeout: pass
t=threading.Thread(target=serve); t.start()
try:
    with tempfile.TemporaryDirectory() as tmp:
        script='''set -euo pipefail
source "$1"
P=$2
trap reap_owned EXIT
sleep 60 & own vite $!
set -T
trap 'if [[ "$BASH_COMMAND" == remaining=* ]]; then SECONDS=$deadline; fi' DEBUG
set -x
wait_page vite "$3" 1
'''
        p=subprocess.Popen(['bash','-c',script,'probe',str(lib),tmp,f'http://127.0.0.1:{s.getsockname()[1]}/'],stdout=subprocess.PIPE,stderr=subprocess.STDOUT,text=True,start_new_session=True)
        expired=False
        try: out,_=p.communicate(timeout=4)
        except subprocess.TimeoutExpired:
            expired=True; os.killpg(p.pid,signal.SIGKILL); out,_=p.communicate()
        print('deadline-boundary watchdog:', expired, 'accepted connections:',len(peers))
        print(out)
        assert expired and '--connect-timeout 0 --max-time 0' in out and peers
finally:
    stop.set(); t.join(); s.close()
    for peer in peers: peer.close()

# Independently check cleanup BEFORE the watchdog/final safety cleanup can mask survivors.
with tempfile.TemporaryDirectory(prefix="r3-owned-review-") as tmp:
    script = r'''set -euo pipefail
source "$1"
P=$2
trap reap_owned EXIT
for name in a b; do
  python3 -c 'import signal,time,pathlib,sys; signal.signal(signal.SIGTERM,signal.SIG_IGN); pathlib.Path(sys.argv[1]).write_text("ready"); time.sleep(60)' "$P/$name.ready" & own "$name" $!
  wait_file "$name" "$P/$name.ready" 2
done
exit 17
'''
    p=subprocess.Popen(['bash','-c',script,'probe',str(lib),tmp], stdout=subprocess.PIPE, stderr=subprocess.STDOUT,text=True,start_new_session=True)
    begin=time.monotonic()
    try:
        out,_=p.communicate(timeout=7)
        pids=[int(f.read_text()) for f in Path(tmp).glob('*.pid')]
        live=[]
        for pid in pids:
            try: os.kill(pid,0); live.append(pid)
            except ProcessLookupError: pass
        print(f'two TERM-ignoring children: status={p.returncode}, elapsed={time.monotonic()-begin:.3f}s, live-before-safety-cleanup={live}')
        assert p.returncode==17 and len(pids)==2 and not live
    finally:
        try: os.killpg(p.pid,signal.SIGKILL)
        except ProcessLookupError: pass
        p.wait(timeout=2)

subprocess.run(['python3', str(lib.with_name('lifecycle.test.py')), '-v'],check=True)
# Select existing honest, early-fixture-failure, bad-fixture-exit cases in scratch.
with tempfile.TemporaryDirectory(prefix='r3-runner-review-') as tmp:
    scratch=Path(tmp)
    for name in ('lib.sh','i2-cross.sh','drive.mjs','events.mjs','index.html','runner.test.sh'):
        shutil.copyfile(lib.with_name(name),scratch/name)
    runner=scratch/'runner.test.sh'
    keep=('probe honest ', 'probe fixture-dies-early ', 'probe fixture-bad-exit ')
    runner.write_text('\n'.join(line for line in runner.read_text().splitlines() if not line.startswith('probe ') or line.startswith(keep))+'\n')
    env=dict(os.environ,TMPDIR=tmp,TEST_PORT='18998')
    subprocess.run(['bash',str(runner)],env=env,check=True,timeout=40)
