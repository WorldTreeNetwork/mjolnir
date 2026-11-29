#!/usr/bin/env python3
"""Exact-hash review probes; temporary source, existing vendor build cache only.

The shared target can retain the scratch test binary. Before testing the original
checkout afterward, cargo clean -p moq-webrtc with this manifest and target-dir.
This clears only this package's artifacts, retaining dependency builds.
"""
import os
from pathlib import Path
import subprocess
import tempfile
import sys

ROOT = Path(__file__).resolve().parents[4]
REV = '34e078dcce209f7a1dfdd11e963d286c93ad33e9'
VENDOR = 'native/vendor/moq-webrtc'

def git(*args):
    return subprocess.check_output(['git', '-C', str(ROOT), *args])

def source(rev, name):
    return git('show', f'{rev}:{VENDOR}/{name}').decode()

with tempfile.TemporaryDirectory(prefix='review-34e078d-') as tmp:
    work = Path(tmp)
    for name in git('ls-tree', '-r', '--name-only', REV, VENDOR).decode().splitlines():
        relative = Path(name).relative_to(VENDOR)
        dest = work / relative
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(git('show', f'{REV}:{name}'))
    session = work / 'src/session.rs'
    h264 = work / 'src/codec/h264.rs'
    current = session.read_text()
    env = dict(os.environ, CARGO_BUILD_JOBS='1',
               CARGO_TARGET_DIR=str(ROOT / VENDOR / 'target'))
    cmd = ['cargo', '+stable', 'test', '--locked', '--offline', '--lib',
           '--manifest-path', str(work / 'Cargo.toml')]
    if '--legacy' in sys.argv:
        session.write_text(current + Path(__file__).with_name('reproduce-1491c33.rs').read_text())
        subprocess.run(cmd + ['independent_review'], env=env, check=True)
        print('GREEN: prior nine independent regressions against exact reviewed runtime', flush=True)
        sys.exit(0)
    # Keep the exact new test, swap only the runtime back to the direct parent.
    parent = source(REV + '^', 'src/session.rs')
    session.write_text(parent.split('#[cfg(test)]', 1)[0] + '#[cfg(test)]' +
                       current.split('#[cfg(test)]', 1)[1])
    h264.write_text(source(REV + '^', 'src/codec/h264.rs'))
    red = subprocess.run(cmd + ['a_field_sps_moves_the_join_watch_onto_the_new_track'],
                         env=env, capture_output=True, text=True)
    print(red.stdout, red.stderr, flush=True)
    assert red.returncode == 101 and 'left: 0' in red.stdout and 'right: 1' in red.stdout
    print('RED: exact new SPS test fails at held 0 versus 1 on parent runtime', flush=True)
    h264.write_text(source(REV, 'src/codec/h264.rs'))
    # Strengthen the existing replacement test: queue old high demand, replace
    # without attach_demand, exercise observe_joins detection, verify task abort.
    start = current.index('\t\tasync fn replacing_the_track_rebases_before_the_next_join()')
    end = current.index('\n\t\t/// A real publisher socket', start)
    test = current[start:end]
    test = test.replace('*track.lock().unwrap() = replacement.clone();', '''let old = track.lock().unwrap().clone();
            let old_task = session.demand_tasks[&mid].abort_handle();
            over_ratio(&old);
            let _old_subscriber = old.subscribe(None);
            tokio::task::yield_now().await;
            assert!(!session.demand_rx.is_empty(), "old demand notification is queued");
            *track.lock().unwrap() = replacement.clone();''')
    test = test.replace('session.attach_demand(mid, policy);', '''session.observe_joins(policy);
            assert_eq!(session.demand_names[&mid], replacement.name());
            assert_ne!(session.demand_tasks[&mid].id(), old_task.id());
            tokio::task::yield_now().await;
            assert!(old_task.is_finished(), "old watcher is aborted");''')
    session.write_text(current[:start] + test + current[end:])
    subprocess.run(cmd + ['demand_watch'], env=env, check=True)
    print('GREEN: 10 demand tests, including automatic replacement with stale queued old demand', flush=True)
