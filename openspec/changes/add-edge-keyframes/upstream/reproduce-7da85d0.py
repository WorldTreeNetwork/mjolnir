"""Cheap exact-watch race probe; uses existing compiled dependencies, no Cargo build.
Usage: python3 reproduce-7da85d0.py [--repo /tmp/moq-upstream] [--target /tmp/moq-target]
The barrier exposes a legal preemption after the answer check. A second scratch-only
variant constructs Notified before the check to demonstrate the narrow repair.
Neither variant changes the upstream checkout.
"""
from pathlib import Path
import argparse, subprocess, tempfile
args = argparse.ArgumentParser()
args.add_argument('--repo', default='/tmp/moq-upstream')
args.add_argument('--target', default='/tmp/moq-target')
args.add_argument('--toolchain', default='1.96.0')
opts = args.parse_args()
src=subprocess.check_output(['git','-C',opts.repo,'show','7da85d0c2bf0520713a920d9f849df67f80d435c:rs/moq-webrtc/src/session.rs'],text=True)
part=src[src.index('struct RefreshWatch {'):src.index('\nfn pli_accepted(')]
needle='\t\t\ttokio::select! {\n\t\t\t\tbiased;\n\t\t\t\tend = cancel.changed()'
assert part.count(needle)==1
part=part.replace(needle,'''\t\t\t// Test-only barrier exposes a valid worker-thread interleaving.
            if !HOOKED.swap(true, std::sync::atomic::Ordering::SeqCst) {
                let (arrived, resume) = BARRIERS.get().unwrap();
                arrived.wait();
                resume.wait();
            }
'''+needle)
pre='''use std::sync::{Arc,Mutex,Barrier,OnceLock,atomic::AtomicBool};
use std::collections::HashSet;
use tokio::sync::Notify;
static HOOKED: AtomicBool = AtomicBool::new(false);
static BARRIERS: OnceLock<(Barrier, Barrier)> = OnceLock::new();
'''
post='''
fn group(track: &moq_net::track::Producer, start:u64) {
 let mut g=track.create_group(start.into()).unwrap();
 let t=moq_net::Timestamp::unscaled(start);
 g.write_frame(t,&b"key"[..]).unwrap(); g.write_frame(t,vec![0u8;13]).unwrap(); g.finish().unwrap();
}
#[tokio::test(flavor="multi_thread", worker_threads=2)]
async fn answer_between_check_and_wait_loses_later_join() {
 BARRIERS.set((Barrier::new(2),Barrier::new(2))).unwrap();
 let b=moq_net::broadcast::Info::new().produce();
 let track=b.unique_track("v",moq_net::track::Info::default().with_refresh(moq_net::track::Refresh::default().with_ratio(4)));
 group(&track,1); let _first=track.subscribe(None);
 let mid=str0m::media::Mid::from("v");
 let pending=Arc::new(Mutex::new(HashSet::new())); let answered=Arc::new(Mutex::new(HashSet::new()));
 let wake=Arc::new(Notify::new()); let answered_wake=Arc::new(Notify::new());
 let (cancel,rx)=tokio::sync::watch::channel(());
 let task=tokio::spawn(watch_refresh(RefreshWatch{demand:track.demand(),mid,pending:pending.clone(),wake,cancel:rx,_life:Arc::new(()),answered:answered.clone(),answered_wake:answered_wake.clone()}));
 BARRIERS.get().unwrap().0.wait();
 assert!(pending.lock().unwrap().remove(&mid));
 // Session appends the answering group and executes note_answered in the gap.
 group(&track,2); answered.lock().unwrap().insert(mid); answered_wake.notify_waiters();
 let _later=track.subscribe(None);
 BARRIERS.get().unwrap().1.wait();
 tokio::time::sleep(std::time::Duration::from_millis(50)).await;
 tokio::time::timeout(std::time::Duration::from_millis(50),track.demand().refresh()).await.unwrap().unwrap();
 assert!(pending.lock().unwrap().is_empty(),"later join is lost despite ready Demand");
 assert!(answered.lock().unwrap().contains(&mid),"answer remains stranded");
 // A subsequent unrelated answer wake rescues the stranded watcher.
 answered_wake.notify_waiters();
 tokio::time::sleep(std::time::Duration::from_millis(50)).await;
 assert!(pending.lock().unwrap().contains(&mid));
 drop(cancel); tokio::time::timeout(std::time::Duration::from_millis(50),task).await.unwrap().unwrap();
}
'''
deps = Path(opts.target) / 'debug/deps'
# These exact cache artifacts are the independently rerun 135-test build.
externs = {'tokio': '2c5f647e448ed557', 'moq_net': 'dd01982c1493e034', 'str0m': '7c24276ade662227'}
with tempfile.TemporaryDirectory(prefix='refresh-review-') as tmp:
    for fixed in (False, True):
        body, tests = part, post
        if fixed:
            body = body.replace('if answered.lock()', 'let answer_ready = answered_wake.notified();\n            if answered.lock()')
            body = body.replace('_ = answered_wake.notified()', '_ = answer_ready')
            tests = tests.replace('assert!(pending.lock().unwrap().is_empty(),"later join is lost despite ready Demand");',
                                  'assert!(pending.lock().unwrap().contains(&mid),"later join now delivered");')
            tests = tests.replace('assert!(answered.lock().unwrap().contains(&mid),"answer remains stranded");',
                                  'assert!(!answered.lock().unwrap().contains(&mid),"answer consumed");')
        source = Path(tmp) / 'probe.rs'
        binary = Path(tmp) / 'probe'
        source.write_text(pre + body + tests)
        command = ['rustc', '+' + opts.toolchain, '--edition=2024', '--test', str(source),
                   '-L', 'dependency=' + str(deps), '-o', str(binary)]
        for name, suffix in externs.items():
            command += ['--extern', f'{name}={deps}/lib{name}-{suffix}.rlib']
        subprocess.run(command, check=True)
        print('Scratch control with pre-created Notified' if fixed else 'Exact watcher with scheduling barrier', flush=True)
        subprocess.run([str(binary), '--nocapture'], check=True)
