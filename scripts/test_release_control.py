#!/usr/bin/env python3
"""Filesystem, activation failure, and actual deploy.sh orchestration regressions."""
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location('release_control', Path(__file__).with_name('release_control.py'))
release = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(release)
REPO = Path(__file__).resolve().parent.parent


class FakeHost:
    def __init__(self, active, fail=None, call_enabled=False):
        self.active = active
        self.call_enabled = call_enabled
        self.snapshots = 0
        self.fail = fail
        self.restarts = []
        self.verifies = []

    def call_origin_enabled(self):
        return self.call_enabled

    def snapshot(self):
        self.snapshots += 1
        if self.fail == 'baseline':
            raise RuntimeError('guest unavailable before activation')
        return {'release': 'old', 'processes': {'guest': 123}, 'guests': {'guest': {'BOOT': 'same'}}}

    def quiesce(self):
        if self.fail == 'transaction':
            raise RuntimeError('active database transaction')

    def install_unit(self, candidate):
        pass

    def restore_unit(self):
        pass

    def restart(self):
        self.restarts.append(self.active.resolve().name)
        if self.fail == 'restart' and len(self.restarts) == 1:
            raise RuntimeError('candidate did not start')

    def wait_ready(self, expected, before, candidate):
        self.verifies.append(expected)
        if expected == 'new' and self.fail in ['health', 'pid', 'boot', 'mount', 'dependency']:
            raise RuntimeError(self.fail)
        if self.fail == 'rollback' or (self.fail == 'baseline-mismatch' and expected == 'old'):
            raise RuntimeError('rollback unavailable')


class ActivationTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name).resolve()
        self.releases = self.base / 'releases'
        self.releases.mkdir()
        self.old = self.make_release('old')
        self.new = self.make_release('new')
        self.active = self.base / 'current'
        self.active.symlink_to(self.old)
        self.state = self.base / 'state'
        self.state.mkdir()

    def make_release(self, name):
        root = self.releases / name
        binary = root / '_build/prod/rel/mjolnir/bin/mjolnir'
        binary.parent.mkdir(parents=True)
        binary.write_text('#!/bin/sh\nexit 0\n')
        binary.chmod(0o755)
        (root / 'priv').mkdir()
        (root / 'priv/release_id').write_text(name)
        return root

    def activate(self, fail=None, candidate=None):
        host = FakeHost(self.active, fail)
        release.activate(candidate or self.new, self.active, self.releases, self.state, host)
        return host

    def test_success_changes_link_then_restarts_and_verifies(self):
        host = self.activate()
        self.assertEqual(self.active.resolve(), self.new)
        self.assertEqual(host.restarts, ['new'])
        self.assertEqual(json.loads((self.state / 'activation.json').read_text())['phase'], 'verified')

    def test_all_candidate_failures_restore_original_link_and_verify_rollback(self):
        for failure in ['restart', 'health', 'pid', 'boot', 'mount', 'dependency']:
            with self.subTest(failure=failure):
                release.atomic_link(self.active, self.old)
                host = FakeHost(self.active, failure)
                with self.assertRaises(RuntimeError):
                    release.activate(self.new, self.active, self.releases, self.state, host)
                self.assertEqual(self.active.resolve(), self.old)
                self.assertEqual(host.restarts, ['new', 'old'])
                self.assertEqual(host.verifies[-1], 'old')
                self.assertEqual(json.loads((self.state / 'activation.json').read_text())['phase'], 'rolled_back')

    def test_bad_baseline_or_active_transaction_never_switches_or_restarts(self):
        for failure in ['baseline', 'transaction']:
            host = FakeHost(self.active, failure)
            with self.assertRaises(RuntimeError):
                release.activate(self.new, self.active, self.releases, self.state, host)
            self.assertEqual(self.active.resolve(), self.old)
            self.assertEqual(host.restarts, [])

    def test_rollback_failure_remains_explicit_and_keeps_old_target(self):
        with self.assertRaises(RuntimeError):
            self.activate('rollback')
        self.assertEqual(self.active.resolve(), self.old)
        self.assertEqual(json.loads((self.state / 'activation.json').read_text())['phase'], 'rollback_requested')

    def add_page(self, root):
        page = root / '_build/prod/rel/mjolnir/lib/mjolnir-0.1.0/priv/call'
        page.mkdir(parents=True)
        (page / 'manifest.json').write_text('{}')

    def test_call_origin_enabled_refuses_a_target_without_a_page_before_any_change(self):
        # Audit G2 (candidate) and G3 (manual rollback is the same activation of an old release;
        # an automatic rollback would go to the running one).
        for name, paged in [('candidate', self.old), ('running release', self.new)]:
            with self.subTest(without_page=name):
                self.setUp()
                self.add_page(self.releases / paged.name)
                host = FakeHost(self.active, call_enabled=True)
                with self.assertRaisesRegex(ValueError, 'Refused, nothing changed.*no call page.*MJOLNIR_CALL_'):
                    release.activate(self.new, self.active, self.releases, self.state, host)
                self.assertEqual(self.active.resolve(), self.old)
                self.assertEqual((host.snapshots, host.restarts), (0, []))
                self.assertEqual(list(self.state.iterdir()), [])

    def test_call_origin_enabled_activates_and_rolls_back_between_paged_releases(self):
        self.add_page(self.old)
        self.add_page(self.new)
        host = FakeHost(self.active, call_enabled=True)
        release.activate(self.new, self.active, self.releases, self.state, host)
        self.assertEqual(self.active.resolve(), self.new)
        host = FakeHost(self.active, call_enabled=True)
        release.activate(self.old, self.active, self.releases, self.state, host)
        self.assertEqual(self.active.resolve(), self.old)

    def test_call_origin_off_ignores_the_page(self):
        self.add_page(self.old)
        self.activate()
        self.assertEqual(self.active.resolve(), self.new)

    def test_call_origin_state_follows_the_startup_check(self):
        env = self.base / 'env'
        self.assertFalse(release.call_origin_enabled(env))
        origin, sock = 'MJOLNIR_CALL_ORIGIN', 'MJOLNIR_CALL_TLS_INGRESS_SOCKET'
        for text, enabled in [
                ('', False), ('OTHER=1\n', False), ('MJOLNIR_CALL_RELAYS=https://r:443\n', False),
                (origin + '=\n', False), (origin + '=""\n' + sock + "=''\n", False),
                ('#' + origin + '=https://c\n', False), ('; ' + origin + '=https://c\n', False),
                ('X' + origin + '=https://c\n', False), (origin + '=https://c\n' + origin + '=\n', False),
                (origin + '=https://c\n', True), ('A=1\n  ' + origin + ' = "https://c"', True),
                (sock + '=/run/mjolnir-call/ingress.sock\r\n', True), (origin + '=not-an-origin\n', True),
                ('export ' + origin + '=https://c\n', True), (origin + '=\n' + origin + '=https://c\n', True),
                (origin + '=\\\nhttps://c\n', True)]:
            with self.subTest(text=text):
                env.write_text(text)
                self.assertEqual(release.call_origin_enabled(env), enabled)

    def test_call_state_command_reports_the_running_release(self):
        env = self.base / 'env'
        def state():
            return subprocess.run(['python3', '-', 'call-state', str(env), '--active', str(self.active)],
                                  input=(REPO / 'scripts/release_control.py').read_text(),
                                  capture_output=True, text=True, check=True).stdout
        self.assertEqual(state(), 'disabled\n')
        env.write_text('MJOLNIR_CALL_ORIGIN=https://call.example.test\n')
        self.assertEqual(state(), 'enabled-without-page\n')
        self.add_page(self.old)
        self.assertEqual(state(), 'enabled\n')

    def test_refuses_non_versioned_target(self):
        with self.assertRaises(ValueError):
            self.activate(candidate=self.base)
        self.assertEqual(self.active.resolve(), self.old)

    def test_refuses_legacy_directory(self):
        self.active.unlink()
        self.active.mkdir()
        with self.assertRaises(ValueError):
            self.activate()

    def test_refuses_missing_binary_or_stamp(self):
        (self.new / 'priv/release_id').unlink()
        with self.assertRaises(ValueError):
            self.activate()
        self.assertEqual(self.active.resolve(), self.old)

    def test_activation_lock_refuses_second_writer(self):
        with release.activation_lock(self.state):
            with self.assertRaises(BlockingIOError):
                with release.activation_lock(self.state):
                    self.fail('Concurrent activation acquired the lock')
        with release.activation_lock(self.state):
            pass

    def test_stage_is_a_copy_not_a_hardlink_and_never_overwrites_existing(self):
        (self.old / 'deps').mkdir()
        original = self.old / 'deps/dep'
        original.write_text('old')
        staged = release.stage(self.releases, self.active, 'staged')
        (staged / 'deps/dep').write_text('new')
        self.assertEqual(original.read_text(), 'old')
        self.assertNotEqual(original.stat().st_ino, (staged / 'deps/dep').stat().st_ino)
        with self.assertRaises(FileExistsError):
            release.stage(self.releases, self.active, 'staged')
        for invalid in ['../escape', '/absolute', 'two words', "x';bad"]:
            with self.assertRaises(ValueError):
                release.stage(self.releases, self.active, invalid)

    def test_stage_keeps_installed_helpers_without_copying_cargo_dependency_cache(self):
        for relative in ['bin/helper', 'native/target/release/mjolnir-agent', 'native/target/release/deps/huge']:
            path = self.old / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text('executable')
            path.chmod(0o755)
        staged = release.stage(self.releases, self.active, 'staged')
        self.assertTrue((staged / 'bin/helper').exists())
        self.assertTrue((staged / 'native/target/release/mjolnir-agent').exists())
        self.assertFalse((staged / 'native/target/release/deps/huge').exists())

    def test_new_vms_do_not_invalidate_preserved_baseline(self):
        host = release.Host(self.state, self.active)
        before = {'host_boot': 'host', 'processes': {'vm': 123}, 'guests': {'vm': {'BOOT': 'same'}}}
        with patch.object(host, 'health', return_value='new'), \
             patch.object(host, 'processes', return_value={'vm': 123, 'new-vm': 456}), \
             patch.object(host, 'guests', return_value=before['guests']) as guests, \
             patch.object(host, 'public_status', return_value={}), \
             patch.object(host, 'verify_runtime'), patch.object(Path, 'read_text', return_value='host'), \
             patch.object(release, 'run'):
            host.ready('new', before, self.new)
            guests.assert_called_once_with(before['processes'])

    def test_microkernel_guest_is_checked_by_app_port_not_exec(self):
        host = release.Host(self.state, self.active)
        calls = []

        def api(method, path, payload=None):
            calls.append((method, path))
            if path == '/api/vms/mk':
                return {'kind': 'bun-microkernel', 'state': 'running', 'guest_ip': '10.0.0.9', 'port': 3000}
            raise AssertionError('unexpected ' + path)

        with patch.object(host, 'api', side_effect=api), \
             patch.object(release.socket, 'create_connection') as connect:
            self.assertEqual(host.guests({'mk': 1}), {'mk': {'KIND': 'bun-microkernel', 'APP': 'up'}})
            connect.assert_called_once_with(('10.0.0.9', 3000), timeout=5)
        self.assertNotIn(('POST', '/api/vms/mk/exec'), calls)

        with patch.object(host, 'api', side_effect=api), \
             patch.object(release.socket, 'create_connection', side_effect=OSError('refused')):
            with self.assertRaises(RuntimeError):
                host.guests({'mk': 1})

    def test_public_endpoint_regression_fails_before_runtime_rpc(self):
        host = release.Host(self.state, self.active)
        before = {'host_boot': 'host', 'processes': {}, 'guests': {},
                  'http': {'https://example.com/': '200'}}
        with patch.object(host, 'health', return_value='new'), \
             patch.object(host, 'processes', return_value={}), \
             patch.object(host, 'guests', return_value={}), \
             patch.object(host, 'public_status', return_value={'https://example.com/': '502'}), \
             patch.object(Path, 'read_text', return_value='host'), patch.object(release, 'run') as command:
            with self.assertRaisesRegex(RuntimeError, 'Public endpoint regression'):
                host.ready('new', before, self.new)
            command.assert_not_called()

    def test_runtime_verifier_rejects_guest_pid_boot_mount_and_package_regressions(self):
        host = release.Host(self.state, self.active)
        before = {'processes': {'vm': 123}, 'host_boot': 'host',
                  'guests': {'vm': {'BOOT': 'boot', 'SECRETS': 'yes'}}}
        for case in ['health', 'pid', 'host', 'boot', 'mount', 'dependency']:
            with self.subTest(case=case), patch.object(host, 'health', return_value='wrong' if case == 'health' else 'new'), \
                 patch.object(host, 'processes', return_value={'vm': 456 if case == 'pid' else 123}), \
                 patch.object(host, 'guests', return_value={'vm': {'BOOT': 'wrong' if case == 'boot' else 'boot', 'SECRETS': 'no' if case == 'mount' else 'yes'}}), \
                 patch.object(Path, 'read_text', return_value='wrong' if case == 'host' else 'host'), \
                 patch.object(release, 'run', side_effect=lambda args, **kw: '' if args[0] == 'pg_isready' else 'RPC_FAILED'):
                with self.assertRaises(RuntimeError):
                    host.ready('new', before, self.new)


class DeployProcedureTests(unittest.TestCase):
    def invoke(self, flags=(), failure='', call_state='disabled', call_env=None):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        base = Path(temporary.name)
        calls = base / 'calls'
        calls.write_text('')
        # Execute the real deploy.sh; fake only remote transport/commands.
        stub = '''#!/usr/bin/env python3
import json,os,sys
with open(os.environ['CALLS'],'a') as f:f.write(json.dumps([os.path.basename(sys.argv[0]),*sys.argv[1:]])+'\\n')
command=' '.join(sys.argv[1:])
fail=os.environ.get('FAIL','')
if (fail=='layout' and 'test -L /opt/mjolnir' in command) or (fail=='build' and 'scripts/build-release.sh' in command) or (fail=='activation' and 'scripts/cutover-release.sh' in command) or (fail=='native' and 'scripts/build-native.sh' in command):sys.exit(1)
if os.path.basename(sys.argv[0])=='git':print('0123456789ab')
if 'python3 - stage' in command:sys.stdin.read()
if 'python3 - call-state' in command:
    sys.stdin.read()
    print(os.environ['CALL_STATE'])
if '/.call-artifact/' in command and 'cat > ' in command:
    with open(os.environ['CALLS']+'.sent','ab') as f:f.write(sys.stdin.buffer.read())
'''
        for name in ['ssh', 'rsync', 'git']:
            path = base / name
            path.write_text(stub)
            path.chmod(0o755)
        env = dict(os.environ, PATH=str(base) + os.pathsep + os.environ['PATH'], CALLS=str(calls), FAIL=failure, CALL_STATE=call_state)
        for name in ['MJOLNIR_CALL_ARTIFACT', 'MJOLNIR_CALL_ARTIFACT_SHA256']:
            env.pop(name, None)
        env.update(call_env or {})
        self.sent = Path(str(calls) + '.sent')
        result = subprocess.run(['bash', str(REPO / 'scripts/deploy.sh'), 'fixture', *flags],
                                env=env, capture_output=True, text=True)
        return result, [json.loads(line) for line in calls.read_text().splitlines()]

    def test_full_deploy_builds_before_activation_then_installs_sidecars(self):
        result, calls = self.invoke()
        self.assertEqual(result.returncode, 0, result.stderr)
        commands = [' '.join(call) for call in calls]
        build = next(i for i,c in enumerate(commands) if 'scripts/build-release.sh' in c)
        activate = next(i for i,c in enumerate(commands) if 'scripts/cutover-release.sh' in c)
        install = next(i for i,c in enumerate(commands) if 'install-blob-door.sh' in c)
        self.assertLess(build, activate)
        self.assertLess(activate, install)
        sync = next(call for call in calls if call[0] == 'rsync')
        self.assertIn(':/opt/mjolnir-releases/', sync[-1])
        self.assertNotIn(':/opt/mjolnir/', sync[-1])

    def assert_untouched(self, result, calls, message):
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(message, result.stderr)
        # Only the two read-only questions: the layout and the call origin state.
        self.assertEqual([call[0] for call in calls], ['ssh', 'ssh'], calls)
        self.assertIn('call-state /etc/mjolnir/env', calls[1][-1])

    def test_call_origin_enabled_refuses_without_a_verified_page_before_staging(self):
        digest = 'a' * 64
        with tempfile.TemporaryDirectory() as empty:
            for env, message in [
                    ({}, 'needs the call page'),
                    ({'MJOLNIR_CALL_ARTIFACT_SHA256': digest}, 'needs the call page'),
                    ({'MJOLNIR_CALL_ARTIFACT': empty}, 'needs MJOLNIR_CALL_ARTIFACT_SHA256'),
                    ({'MJOLNIR_CALL_ARTIFACT': empty, 'MJOLNIR_CALL_ARTIFACT_SHA256': 'A' * 64}, '64 lowercase hex'),
                    ({'MJOLNIR_CALL_ARTIFACT': empty, 'MJOLNIR_CALL_ARTIFACT_SHA256': digest}, 'provenance.json')]:
                for flags in [[], ['--agent'], ['--app-only'], ['--gateway', '--full']]:
                    with self.subTest(env=env, flags=flags):
                        self.assert_untouched(*self.invoke(flags, call_state='enabled', call_env=env), message)

    def test_running_release_without_the_page_or_unknown_state_refuses_before_staging(self):
        self.assert_untouched(*self.invoke(call_state='enabled-without-page'), 'rollback would not start')
        self.assert_untouched(*self.invoke(call_state=''), 'could not read the call origin state')

    def test_call_origin_off_builds_exactly_as_before(self):
        result, calls = self.invoke()
        self.assertEqual(result.returncode, 0, result.stderr)
        build = next(call[-1] for call in calls if 'scripts/build-release.sh' in call[-1])
        self.assertRegex(build, r"--unit='mjolnir-build-\S+' /bin/bash '\S+/scripts/build-release.sh' '\S+' '\S+'$")
        self.assertNotIn('MJOLNIR_CALL', str(calls))
        self.assertNotIn('.call-artifact', str(calls))

    def test_gateway_and_relay_only_deploys_do_not_ask_about_the_call_page(self):
        for flags in [['--gateway'], ['--relay']]:
            result, calls = self.invoke(flags, call_state='enabled')
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertNotIn('call-state', str(calls))

    # ARTIFACT_DIR as in test_build_release_call_page.py: a real artifact for this tree's sources.
    @unittest.skipUnless(os.environ.get('ARTIFACT_DIR'), 'ARTIFACT_DIR not set')
    def test_verified_page_is_sent_and_required_by_the_build(self):
        import hashlib
        artifact = Path(os.environ['ARTIFACT_DIR'])
        digest = hashlib.sha256((artifact / 'provenance.json').read_bytes()).hexdigest()
        env = {'MJOLNIR_CALL_ARTIFACT': str(artifact), 'MJOLNIR_CALL_ARTIFACT_SHA256': digest}
        for state in ['enabled', 'disabled']:  # disabled: the first rollout step, page before enabling
            with self.subTest(state=state):
                result, calls = self.invoke(['--agent'], call_state=state, call_env=env)
                self.assertEqual(result.returncode, 0, result.stderr)
                commands = [' '.join(call) for call in calls]
                sync = next(i for i, call in enumerate(calls) if call[0] == 'rsync')
                sends = [i for i, c in enumerate(commands) if 'cat > ' in c and '.call-artifact' in c]
                native = next(i for i, c in enumerate(commands) if 'build-native.sh' in c)
                self.assertEqual(len(sends), 3)
                self.assertLess(sync, sends[0])
                self.assertLess(sends[-1], native)
                tar = next(artifact.glob('call-page-*.tar'))
                self.assertEqual(self.sent.read_bytes(), b''.join(
                    path.read_bytes() for path in [artifact / 'SHA256SUMS', artifact / 'provenance.json', tar]))
                build = next(c for c in commands if 'scripts/build-release.sh' in c)
                self.assertRegex(build, r"--setenv=MJOLNIR_CALL_ARTIFACT='/opt/mjolnir-releases/\S+/.call-artifact' "
                                        r"--setenv=MJOLNIR_CALL_ARTIFACT_SHA256=" + digest +
                                        r" --setenv=MJOLNIR_REQUIRE_CALL_PAGE=1 /bin/bash ")
        env['MJOLNIR_CALL_ARTIFACT_SHA256'] = 'b' * 64
        self.assert_untouched(*self.invoke(call_state='enabled', call_env=env), 'not the expected artifact')

    def test_gateway_only_never_builds_or_activates_controller_or_sidecars(self):
        result, calls = self.invoke(['--gateway'])
        self.assertEqual(result.returncode, 0, result.stderr)
        text = str(calls)
        for unexpected in ['build-release.sh', 'cutover-release.sh', 'install-blob-door.sh', 'install-redis.sh']:
            self.assertNotIn(unexpected, text)
        self.assertIn('systemctl restart mjolnir-gateway', text)

    def test_app_only_uses_same_build_activation_without_sidecars(self):
        result, calls = self.invoke(['--app-only'])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('build-release.sh', str(calls))
        self.assertIn('cutover-release.sh', str(calls))
        self.assertNotIn('install-blob-door.sh', str(calls))

    def test_gateway_full_builds_and_activates_controller(self):
        result, calls = self.invoke(['--gateway', '--full'])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('cutover-release.sh', str(calls))
        self.assertIn('systemctl restart mjolnir-gateway', str(calls))

    def test_failed_build_never_activates_or_installs(self):
        result, calls = self.invoke(failure='build')
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn('cutover-release.sh', str(calls))
        self.assertNotIn('install-blob-door.sh', str(calls))

    def test_native_builds_are_bounded_and_finish_before_activation(self):
        result, calls = self.invoke(['--agent'])
        self.assertEqual(result.returncode, 0, result.stderr)
        commands = [' '.join(call) for call in calls]
        native = [i for i,c in enumerate(commands) if 'scripts/build-native.sh' in c]
        activate = next(i for i,c in enumerate(commands) if 'scripts/cutover-release.sh' in c)
        self.assertEqual(len(native), 3)
        for i in native:
            self.assertLess(i, activate)
            self.assertIn('systemd-run', commands[i])
            self.assertIn('CPUQuota=200%', commands[i])
            self.assertIn('MemoryMax=4G', commands[i])

    def test_native_failure_never_activates_or_installs_sidecars(self):
        for flags in [[], ['--agent'], ['--gateway']]:
            result, calls = self.invoke(flags, failure='native')
            self.assertNotEqual(result.returncode, 0)
            self.assertNotIn('cutover-release.sh', str(calls))
            self.assertNotIn('install-blob-door.sh', str(calls))
            self.assertNotIn('install -m755', str(calls))

    def test_failed_activation_stops_deploy_before_sidecars(self):
        result, calls = self.invoke(failure='activation')
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn('install-blob-door.sh', str(calls))

    def test_legacy_layout_fails_before_rsync(self):
        result, calls = self.invoke(failure='layout')
        self.assertNotEqual(result.returncode, 0)
        self.assertNotIn('rsync', str(calls))

    def test_ambiguous_options_fail_before_ssh(self):
        for flags in [['--gateway', '--agent'], ['--app-only', '--gateway'], ['--unknown']]:
            result, calls = self.invoke(flags)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(calls, [])


class BuildProcedureTests(unittest.TestCase):
    def test_native_dispatch_uses_staged_tree_and_one_cargo_job(self):
        for kind in ['agent', 'blob', 'gateway']:
            with self.subTest(kind=kind), tempfile.TemporaryDirectory() as temporary:
                base = Path(temporary)
                (base / 'native/mjolnir_gateway').mkdir(parents=True)
                stub = base / 'mise'
                stub.write_text('#!/usr/bin/env python3\nimport os,json,sys\nwith open(os.environ["NATIVE_CALLS"],"w") as f:json.dump({"args":sys.argv[1:],"jobs":os.environ["CARGO_BUILD_JOBS"],"cwd":os.getcwd(),"target":os.environ.get("CARGO_TARGET_DIR")},f)\n')
                stub.chmod(0o755)
                calls = base / 'calls.json'
                cache = base.parent / ('cache-' + kind)
                env = dict(os.environ, PATH=str(base) + os.pathsep + os.environ['PATH'],
                           NATIVE_CALLS=str(calls), CARGO_BUILD_JOBS='99',
                           MJOLNIR_CARGO_CACHE=str(cache))
                arguments = ['--no-iroh'] if kind == 'agent' else []
                result = subprocess.run(['bash', str(REPO / 'scripts/build-native.sh'), str(base), kind, *arguments],
                                        env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                call = json.loads(calls.read_text())
                self.assertEqual(call['jobs'], '1')
                self.assertTrue(Path(call['cwd']).is_relative_to(base.resolve()))
                self.assertIn('build-guest-agent.sh' if kind == 'agent' else 'cargo', ' '.join(call['args']))
                if kind == 'agent':self.assertIn('--no-iroh', call['args'])
                else:self.assertIn('--locked', call['args'])
                target = Path(call['target']).resolve()
                self.assertTrue(target.is_relative_to(cache.resolve()))
                self.assertFalse(target.is_relative_to(base.resolve()))

    def test_repeated_native_builds_reuse_the_external_cache(self):
        import hashlib
        import shutil
        import time
        with tempfile.TemporaryDirectory() as temporary:
            base = Path(temporary)
            release_root = base / 'release'
            (release_root / 'native').mkdir(parents=True)
            cache = base / 'cache'
            stub = base / 'mise'
            stub.write_text('''#!/usr/bin/env python3
import os, time
from pathlib import Path
cache = Path(os.environ["CARGO_TARGET_DIR"])
marker = cache / "deps-fingerprint"
binary = cache / "release" / "mjolnir-blob-door"
binary.parent.mkdir(parents=True, exist_ok=True)
started = time.perf_counter()
if marker.exists():
    time.sleep(0.05)
else:
    time.sleep(0.80)
    marker.write_text("deps")
    (cache / "release" / "deps" / "lib.rlib").parent.mkdir(parents=True, exist_ok=True)
    (cache / "release" / "deps" / "lib.rlib").write_text("object")
binary.write_text("blob-bytes")
binary.chmod(0o755)
Path(os.environ["TIMING"]).write_text(str(time.perf_counter() - started))
''')
            stub.chmod(0o755)
            timing = base / 'timing'
            env = dict(os.environ, PATH=str(base) + os.pathsep + os.environ['PATH'],
                       MJOLNIR_CARGO_CACHE=str(cache), TIMING=str(timing))

            def run_once():
                started = time.perf_counter()
                result = subprocess.run(['bash', str(REPO / 'scripts/build-native.sh'), str(release_root), 'blob'],
                                        env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                return time.perf_counter() - started

            cold = run_once()
            warm = run_once()
            self.assertLess(warm, cold * 0.5, 'warm {:.3f}s was not faster than cold {:.3f}s'.format(warm, cold))
            installed = release_root / 'native/target/release/mjolnir-blob-door'
            cached = cache / 'blob/release/mjolnir-blob-door'
            self.assertEqual(installed.read_text(), 'blob-bytes')
            self.assertNotEqual(installed.stat().st_ino, cached.stat().st_ino)
            self.assertEqual(hashlib.sha256(installed.read_bytes()).hexdigest(),
                             hashlib.sha256(cached.read_bytes()).hexdigest())
            cached.write_text('mutated-build-output')
            self.assertEqual(installed.read_text(), 'blob-bytes')
            shutil.rmtree(cache)
            self.assertEqual(installed.read_text(), 'blob-bytes')
            with self.assertRaises(ValueError):
                release.cargo_cache_dir('../escape', root=cache)

    def test_build_and_audit_failures_prevent_packaging(self):
        for failure in ['', 'deps.get', 'compile', 'findings']:
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as temporary:
                base = Path(temporary)
                (base / 'priv').mkdir()
                (base / 'scripts').mkdir()
                reflect = base / 'scripts/build-reflect-quic.sh'
                reflect.write_text('#!/bin/bash\nexit 0\n')
                reflect.chmod(0o755)
                stub = base / 'mise'
                stub.write_text('''#!/usr/bin/env python3
import json,os,sys
args=sys.argv[1:]
with open(os.environ['BUILD_CALLS'],'a') as f:f.write(' '.join(args)+'\\n')
fail=os.environ['BUILD_FAIL']
if fail and fail in args:sys.exit(1)
if 'hex.audit' in args:
 with open('.release-audit.json','w') as f:json.dump({'runs':[{'results':[{'ruleId':'retired'}] if fail=='findings' else []}]},f)
''')
                stub.chmod(0o755)
                calls = base / 'calls'
                env = dict(os.environ, PATH=str(base) + os.pathsep + os.environ['PATH'],
                           BUILD_CALLS=str(calls), BUILD_FAIL=failure, MJOLNIR_BUILD_CACHE=str(base / 'cache'))
                result = subprocess.run(['bash', str(REPO / 'scripts/build-release.sh'), str(base), 'new'],
                                        env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode == 0, failure == '', result.stderr)
                self.assertEqual('mix release' in calls.read_text(), failure == '')


if __name__ == '__main__':
    unittest.main()
