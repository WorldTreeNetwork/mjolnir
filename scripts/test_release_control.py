#!/usr/bin/env python3
"""Release, activation, call-origin and gateway safety (call delivery review 2026-12-26).

The real scripts/release_control.py and scripts/deploy.sh run here. Only the transport is
replaced: `systemd-run`, `systemctl` and `ssh` are small stand-ins on PATH. A model release is a
directory whose `bin/mjolnir eval` answers the call settings check from the environment it was
given, and a model controller starts or stays down from the settings file and the active link,
read independently of the code under test.

RealPreflightTests run the packaged Elixir check itself (Mjolnir.CallPage.Preflight with
config/runtime.exs) when the test build is present. MJOLNIR_GATEWAY_BIN runs the real gateway
binary. ARTIFACT_DIR is a real call page artifact for this tree's sources.
"""
import fcntl
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location('release_control', Path(__file__).with_name('release_control.py'))
release = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(release)
REPO = Path(__file__).resolve().parent.parent
HELPER = REPO / 'scripts/release_control.py'

# The fixtures below use only what a release helper has always had (Host, activate, atomic_link,
# activation_lock, stage), so this suite also loads and runs against an older helper: each new
# test then fails on its own assertion, not on a missing fixture.
RELEASE_BIN = '_build/prod/rel/mjolnir/bin/mjolnir'
ORIGIN, RELAYS, SOCKET, OWNER, GROUP, PEERS = (
    'MJOLNIR_CALL_' + name for name in ('ORIGIN', 'RELAYS', 'TLS_INGRESS_SOCKET', 'TLS_INGRESS_OWNER',
                                        'TLS_INGRESS_GROUP', 'INGRESS_PEERS'))
SECRET = 'hunter2-never-printed'
PLAIN = 'MJOLNIR_BISCUIT_KEY=' + SECRET + '\nMJOLNIR_PG_ENABLED=true\n'
RELAY_VALUE = 'https://relay.example.test:443'
CALL_LINES = (ORIGIN + '=https://call.example.test\n' + RELAYS + '=' + RELAY_VALUE + '\n'
              + GROUP + '=990\n' + OWNER + '=0\n' + SOCKET + '=/run/mjolnir-call/ingress.sock\n')
ENABLED = PLAIN + CALL_LINES
BUILD, OTHER_BUILD = '6f148e2777fde335c73b', 'aaaaaaaaaaaaaaaaaaaa'
PROVENANCE, OTHER_PROVENANCE = 'c' * 64, 'd' * 64
ENABLE = {'origin': 'https://call.example.test', 'relays': RELAY_VALUE, 'socket': '/run/mjolnir-call/ingress.sock',
          'owner': '0', 'group': '990', 'build_id': BUILD, 'provenance': PROVENANCE}

# What a release answers. Shared by the model launcher (bin/mjolnir eval) and the model controller.
MODEL = r'''
import hashlib, json, re
NAMES = ('INGRESS_PEERS', 'ORIGIN', 'RELAYS', 'TLS_INGRESS_GROUP', 'TLS_INGRESS_OWNER', 'TLS_INGRESS_SOCKET')


def model_report(meta, env):
    get = lambda name: env.get('MJOLNIR_CALL_' + name) or ''
    enabled = bool(get('ORIGIN') or get('TLS_INGRESS_SOCKET'))
    page = 'ok' if meta.get('build') else 'absent'
    relay = r'https://[a-z0-9.-]+:[0-9]+'
    relays = ('unset' if not get('RELAYS') else
              'ok' if re.fullmatch(relay + '(,' + relay + '){0,3}', get('RELAYS')) else 'invalid')
    socket = get('TLS_INGRESS_SOCKET')
    custody = get('TLS_INGRESS_OWNER').isdigit() and get('TLS_INGRESS_GROUP').isdigit()
    ingress = 'disabled' if not socket else 'ok' if custody else 'error:invalid_owner'
    origin = re.fullmatch(r'https://([a-z0-9.-]+)', get('ORIGIN'))
    startable = (not enabled or (page == 'ok' and relays == 'ok')) and not ingress.startswith('error')
    text = ''.join('MJOLNIR_CALL_%s=%s\n' % (name, get(name)) for name in NAMES if get(name))
    report = {
        'contract': 1, 'enabled': enabled, 'applied': True,
        'settings_sha256': hashlib.sha256(text.encode()).hexdigest(), 'startable': startable,
        'complete': bool(enabled and startable and origin and ingress == 'ok' and not get('INGRESS_PEERS')),
        'origin': 'ok' if origin else 'invalid' if get('ORIGIN') else 'unset',
        'host': origin[1] if origin else None, 'port': 443 if origin else None,
        'page': page, 'build_id': meta.get('build'), 'relays': relays, 'ingress': ingress,
        'socket': socket if ingress == 'ok' else None,
        'owner': int(get('TLS_INGRESS_OWNER')) if ingress == 'ok' else None,
        'group': int(get('TLS_INGRESS_GROUP')) if ingress == 'ok' else None,
        'peers': 'set' if get('INGRESS_PEERS') else 'unset'}
    report.update(meta.get('report', {}))
    return report
'''
exec(MODEL)  # noqa: defines model_report

LAUNCHER = '#!/usr/bin/env python3' + MODEL + r'''
import os, sys
from pathlib import Path
meta = json.loads((Path(__file__).resolve().parents[5] / 'model.json').read_text())
if sys.argv[1:2] != ['eval'] or not os.path.isdir(os.path.dirname(os.environ.get('RELEASE_TMP', '/'))):
    sys.exit(64)
if meta.get('crash'):
    sys.exit(1)
if meta.get('silent'):
    sys.exit(0)
print('some launcher noise')
print('MJOLNIR_CALL_PREFLIGHT ' + json.dumps({'contract': 0} if meta.get('contract', 1) < 1 else model_report(meta, os.environ)))
'''

# systemd-run: read each EnvironmentFile= (plain NAME=value lines only) and run the command with
# exactly that environment. FAKE_SYSTEMD_SET stands for systemd reading the file differently.
FAKE_SYSTEMD_RUN = r'''#!/usr/bin/env python3
import json, os, re, sys
args, env, index = sys.argv[1:], {'PATH': os.environ['PATH'], 'HOME': os.environ.get('HOME', '/')}, 0
while index < len(args) and args[index].startswith('--'):
    key, _, value = args[index].partition('=')
    name, _, value = value.partition('=')
    if key == '--property' and name == 'EnvironmentFile':
        try:
            text = open(value.lstrip('-'), 'rb').read().decode()
        except OSError:
            if not value.startswith('-'):
                sys.exit(203)
            text = ''
        for line in re.split(r'\r\n|\r|\n', text):
            match = re.fullmatch(r'([A-Za-z_][A-Za-z0-9_]*)=(.*)', line)
            if match:
                env[match[1]] = match[2]
    elif key == '--property' and name == 'Environment':
        env.update(item.split('=', 1) for item in value.split() if '=' in item)
    index += 1
env.update(json.loads(os.environ.get('FAKE_SYSTEMD_SET', '{}')))
if os.environ.get('FAKE_SYSTEMD'):
    with open(os.path.join(os.environ['FAKE_SYSTEMD'], 'run-calls'), 'a') as log:
        log.write(json.dumps(args) + '\n')
for name in ('MJOLNIR_TEST_BUILD', 'MJOLNIR_TEST_RUNTIME', 'MJOLNIR_TEST_SKIP_RUNTIME'):
    if name in os.environ:
        env[name] = os.environ[name]
os.execvpe(args[index], args[index:], env)
'''

# systemctl: `show <unit>` prints $FAKE_SYSTEMD/<unit>.show. Everything else is recorded.
FAKE_SYSTEMCTL = r'''#!/usr/bin/env python3
import os, sys
directory, args = os.environ.get('FAKE_SYSTEMD'), sys.argv[1:]
if directory:
    with open(os.path.join(directory, 'calls'), 'a') as log:
        log.write(' '.join(args) + '\n')
    if args[:1] == ['show']:
        try:
            sys.stdout.write(open(os.path.join(directory, args[1] + '.show')).read())
        except OSError:
            sys.exit(1)
'''

FAKES = None


def setUpModule():
    global FAKES
    FAKES = Path(tempfile.mkdtemp(prefix='mjolnir-fakes-'))
    for name, text in [('systemd-run', FAKE_SYSTEMD_RUN), ('systemctl', FAKE_SYSTEMCTL)]:
        (FAKES / name).write_text(text)
        (FAKES / name).chmod(0o755)
    os.environ['PATH'] = str(FAKES) + os.pathsep + os.environ['PATH']
    for name in ('FAKE_SYSTEMD', 'FAKE_SYSTEMD_SET'):
        os.environ.pop(name, None)


def tearDownModule():
    os.environ['PATH'] = os.environ['PATH'].split(os.pathsep, 1)[1]
    shutil.rmtree(FAKES, ignore_errors=True)


def environment(data):
    """What systemd hands a process for the plain files these tests install. Not the code under test."""
    values = {}
    for line in re.split(r'\r\n|\r|\n', data.decode()):
        match = re.fullmatch(r'([A-Za-z_][A-Za-z0-9_]*)=(.*)', line)
        if match:
            values[match[1]] = match[2]
    return values


def stamp_of(root):
    return (root / 'priv/release_id').read_text().strip()


def directive(text, key):
    return [word for line in text.splitlines() if line.startswith(key + '=') for word in line.split('=', 1)[1].split()]


def unit_text(env_file, runtime='mjolnir mjolnir-call', extra=''):
    return ('[Service]\nType=exec\nExecStart=/opt/mjolnir/_build/prod/rel/mjolnir/bin/mjolnir start\n'
            '# MJOLNIR_CALL_ settings live only in the environment file.\n'
            'EnvironmentFile=%s\nUnsetEnvironment=RELEASE_ROOT\nRuntimeDirectory=%s\n%s' % (env_file, runtime, extra))


class ModelHost(release.Host):
    """A host whose controller starts, or stays down, from the settings file and the active link."""

    def __init__(self, fixture, fail=None):
        super().__init__(fixture.state, fixture.active)
        self.env_file = fixture.env
        self.unit = fixture.units / 'mjolnir.service'
        self.dropins, self.inline, self.passed, self.other_files = [], '', '', []
        self.load_state, self.loads_env_file, self.show_fails = 'loaded', True, False
        self.fail, self.faults, self.http, self.on_quiesce = fail, set(), {}, None
        self.log, self.pid, self.running, self.sockets = [], 1000, None, set()
        self.start()

    def start(self):
        root = self.active.resolve()
        self.running, self.sockets = None, set()
        if 'stale-socket' in self.faults:
            self.sockets.add('/run/mjolnir-call/ingress.sock')
        try:
            env = environment(self.env_file.read_bytes())
        except OSError:
            return  # A required EnvironmentFile that is missing: the unit cannot start.
        report = model_report(dict(json.loads((root / 'model.json').read_text()), report={}), env)
        if 'down' in self.faults or not report['startable'] or ('down-when-enabled' in self.faults and report['enabled']):
            return
        self.pid += 1
        self.running = {'stamp': stamp_of(root), 'env': env}
        if report['socket'] and 'no-socket' not in self.faults:
            self.sockets.add(report['socket'])

    def restarts(self):
        return [entry.split(':', 1)[1] for entry in self.log if entry.startswith('restart:')]

    # --- What the guard reads. ---

    def unit_show(self):
        if self.show_fails:
            raise RuntimeError('Command failed: systemctl')
        files = ([str(self.env_file) + ' (ignore_errors=no)'] if self.loads_env_file else []) + self.other_files
        runtime = ' '.join(directive(self.unit.read_text(), 'RuntimeDirectory'))
        return '\n'.join(['LoadState=' + self.load_state, 'FragmentPath=' + str(self.unit),
                          'DropInPaths=' + ' '.join(str(path) for path in self.dropins),
                          'Environment=' + self.inline, 'PassEnvironment=' + self.passed,
                          'UnsetEnvironment=RELEASE_ROOT', *('EnvironmentFiles=' + entry for entry in files),
                          'RuntimeDirectory=' + runtime, 'MainPID=%d' % (self.pid if self.running else 0)]) + '\n'

    def process_call_environment(self, properties):
        if not self.running:
            return None
        return {name: value for name, value in self.running['env'].items() if name.startswith('MJOLNIR_CALL_')}

    def preflight(self, target, environment_files, environment=()):
        self.log.append('preflight:' + target.name)
        return super().preflight(target, environment_files, environment)

    # --- Health and activation steps. ---

    def health(self):
        if not self.running:
            raise RuntimeError('controller is down')
        return self.running['stamp']

    def snapshot(self):
        self.log.append('snapshot')
        if self.fail == 'baseline':
            raise RuntimeError('guest unavailable before activation')
        return {'release': self.health(), 'host_boot': 'boot', 'processes': {'guest': 123},
                'guests': {'guest': {'BOOT': 'same'}}, 'http': dict(self.http)}

    def quiesce(self):
        self.log.append('quiesce')
        if self.fail == 'transaction':
            raise RuntimeError('active database transaction')
        if self.on_quiesce:
            self.on_quiesce()

    def install_unit(self, candidate):
        shutil.copyfile(self.unit, self.state / 'mjolnir.service.previous')
        shutil.copyfile(candidate / 'systemd/mjolnir.service', self.unit)
        self.log.append('unit:' + candidate.name)

    def restore_unit(self):
        shutil.copyfile(self.state / 'mjolnir.service.previous', self.unit)
        self.log.append('unit:restored')

    def restart(self):
        first = not self.restarts()
        self.log.append('restart:' + self.active.resolve().name)
        if self.fail == 'restart' and first:
            raise RuntimeError('candidate did not start')
        self.start()

    def ready(self, expected, before, candidate):
        if self.health() != expected:
            raise RuntimeError('Release health mismatch')
        for url, status in (before.get('http') or {}).items():
            if self.http.get(url) != status:
                raise RuntimeError('Public endpoint regression: ' + url)

    def wait_ready(self, expected, before, candidate):
        self.log.append('verify:' + expected)
        if expected == 'new' and self.fail in ['health', 'pid', 'boot', 'mount', 'dependency']:
            raise RuntimeError(self.fail)
        if self.fail == 'rollback':
            raise RuntimeError('rollback unavailable')
        self.ready(expected, before, candidate)

    def database(self):
        self.health()

    def ingress(self, report):
        if report['socket'] not in self.sockets or 'ingress' in self.faults:
            raise RuntimeError('Call ingress did not serve the page to the gateway identity')

    def socket_present(self, path):
        return path in self.sockets


class FakeGateway(getattr(release, 'Gateway', object)):  # object: so the suite still loads against an older helper
    def __init__(self, state, directory, verdict=None):
        directory.mkdir(exist_ok=True)
        super().__init__(state, directory / 'mjolnir-gateway', directory / 'mjolnir-gateway.service',
                         directory / 'gateway.toml')
        self.log, self.verdict, self.outcomes, self.stable_results = [], verdict, [], []

    def check(self, binary=None, config=None):
        binary = Path(binary or self.binary)
        self.log.append(('check', binary.read_text() if binary.exists() else None, config and Path(config).read_text()))
        if self.verdict:
            raise release.Refusal(self.verdict)
        return {'apexes': 1, 'routes': 2, 'unix_routes': 1}

    def journal_cursor(self):
        return 'cursor-%d' % len(self.log)

    def reload(self):
        self.log.append(('reload', self.config.read_text()))

    def reload_outcome(self, cursor):
        return self.outcomes.pop(0) if self.outcomes else 'swapped'

    def daemon_reload(self):
        self.log.append(('daemon-reload',))

    def restart(self):
        self.log.append(('restart', self.binary.read_text(), self.unit_file.read_text()))

    def stable(self):
        return self.stable_results.pop(0) if self.stable_results else True


class HostFixture(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name).resolve()
        self.releases = self.base / 'releases'
        self.releases.mkdir()
        self.env = self.base / 'env'
        self.env.write_text(PLAIN)
        self.env.chmod(0o640)
        self.units = self.base / 'units'
        self.units.mkdir()
        (self.units / 'mjolnir.service').write_text(unit_text(self.env))
        self.old = self.make_release('old')
        self.new = self.make_release('new')
        self.active = self.base / 'current'
        self.active.symlink_to(self.old)
        self.state = self.base / 'state'
        self.state.mkdir()
        sleep = patch.object(release.time, 'sleep')
        sleep.start()
        self.addCleanup(sleep.stop)

    def make_release(self, name, build=None, provenance=PROVENANCE, unit=None, **meta):
        root = self.releases / name
        binary = root / RELEASE_BIN
        binary.parent.mkdir(parents=True)
        binary.write_text(LAUNCHER)
        binary.chmod(0o755)
        (root / 'priv').mkdir()
        (root / 'priv/release_id').write_text(name)
        (root / 'systemd').mkdir()
        (root / 'systemd/mjolnir.service').write_text(unit if unit is not None else unit_text(self.env))
        (root / 'model.json').write_text(json.dumps(dict(meta, build=build)))
        (root / '_build/prod/rel/mjolnir/lib/mjolnir-0.1.0').mkdir(parents=True)
        if build:
            self.package_page(root, build, provenance)
        return root

    def package_page(self, root, build, provenance=PROVENANCE):
        """The page as build-release.sh leaves it: staged, packaged, and sealed by the real code."""
        manifest = json.dumps({'build_id': build, 'files': ['index.html']}).encode()
        for directory in [root / 'priv/call', root / '_build/prod/rel/mjolnir/lib/mjolnir-0.1.0/priv/call']:
            directory.mkdir(parents=True)
            (directory / 'manifest.json').write_bytes(manifest)
            (directory / 'index.html').write_text('<!doctype html>')
        (root / '.stage.json').write_text(json.dumps({
            'build_id': build, 'provenance_sha256': provenance, 'manifest_sha256': hashlib.sha256(manifest).hexdigest(),
            'archive_name': 'call-page-%s.tar' % build, 'archive_sha256': 'e' * 64}))
        record = release.seal_call_page(root, '.stage.json')
        (root / '.stage.json').unlink()
        return record

    def paged(self, env=ENABLED):
        """Both releases carry the page and the settings file enables calls."""
        shutil.rmtree(self.releases)
        self.releases.mkdir()
        self.old = self.make_release('old', build=BUILD)
        self.new = self.make_release('new', build=BUILD)
        self.env.write_text(env)
        if self.state.exists():
            shutil.rmtree(self.state)
            self.state.mkdir()

    def packaged(self, root):
        return root / '_build/prod/rel/mjolnir/lib/mjolnir-0.1.0/priv/call'

    def assert_silent(self, text):
        """A refusal never prints a setting's value."""
        for value in (SECRET, 'call.example.test', 'relay.example.test', '990'):
            self.assertNotIn(value, str(text))

    def assert_no_secret_left(self, directory=None):
        for path in (directory or self.state).rglob('*'):
            if path.is_file():
                self.assertNotIn(SECRET.encode(), path.read_bytes(), path)


class SettingsFileTests(unittest.TestCase):
    """Finding 2: detection does not guess."""

    def test_reviewer_reproductions_and_every_unclear_form_are_indeterminate(self):
        on = ORIGIN + '=https://c\n'
        cases = {
            'an export line cannot clear the first assignment in systemd': on + 'export ' + ORIGIN + '=\n',
            'an empty assignment inside another quoted multiline value': on + 'OTHER="a\n' + ORIGIN + '=\nb"\n',
            'the same inside a single-quoted value': on + "OTHER='a\n" + ORIGIN + "=\nb'\n",
            'a lone export': 'export ' + ORIGIN + '=https://c\n',
            'an inline comment is value text to systemd': on + RELAYS + '=https://r:443 # primary\n',
            'double quotes': ORIGIN + '="https://c"\n',
            'single quotes': ORIGIN + "='https://c'\n",
            'paired empty quotes': ORIGIN + '=""\n',
            'spaces around the name': '  ' + ORIGIN + ' = https://c\n',
            'a duplicate, even an identical one': on + on,
            'a duplicate that clears': on + ORIGIN + '=\n',
            'a continued value': ORIGIN + '=\\\nhttps://c\n',
            'a continuation on the line before': 'OTHER=x\\\n' + on,
            'a comment that continues before v254': '# note \\\n' + on,
            'a commented-out assignment': '#' + ORIGIN + '=https://c\n',
            'a semicolon comment': '; ' + ORIGIN + '=https://c\n',
            'an unknown call variable': 'MJOLNIR_CALL_FUTURE=1\n',
            'the name inside another name': 'X' + ORIGIN + '=https://c\n',
            'the name inside another value': 'NOTE=see_' + ORIGIN + '\n',
            'a NUL byte': on + 'A=\0\n',
            'an escape in the value': ORIGIN + '=https://c\\x\n',
        }
        for why, text in cases.items():
            with self.subTest(why=why):
                with self.assertRaises(release.Indeterminate) as caught:
                    release.parse_call_settings(text.encode())
                self.assertNotIn('https://c', str(caught.exception))
        with self.assertRaises(release.Indeterminate):
            release.parse_call_settings(ORIGIN.encode() + b'=https://c\n\xff\n')

    def test_one_plain_assignment_per_variable_is_the_supported_form(self):
        for text, mentioned, enabled in [
                ('', False, False), (PLAIN, False, False),
                # No call variable anywhere: quoting and export elsewhere are none of our business.
                ('FOO="multi\nline"\nexport BAR=1\nBAZ=a\\\nb\n', False, False),
                (RELAYS + '=' + RELAY_VALUE + '\n', True, False), (ORIGIN + '=\n', True, False),
                (ORIGIN + '=https://c\n', True, True), (ORIGIN + '=not-an-origin\n', True, True),
                (SOCKET + '=/run/mjolnir-call/ingress.sock\r\n', True, True),  # The socket alone enables.
                (PLAIN + ORIGIN + '=https://c', True, True), (ENABLED.replace('\n', '\r\n'), True, True),
                ('# comment\n; other\n\n' + CALL_LINES, True, True)]:
            with self.subTest(text=text):
                settings = release.parse_call_settings(text.encode())
                self.assertEqual((settings.mentioned, settings.enabled), (mentioned, enabled))
        settings = release.parse_call_settings(ENABLED.encode())
        self.assertEqual(settings.values[RELAYS], RELAY_VALUE)
        text = ''.join('%s=%s\n' % (name, settings.values[name]) for name in sorted(settings.values))
        self.assertEqual(settings.digest(), hashlib.sha256(text.encode()).hexdigest())

    def test_missing_unreadable_or_irregular_settings_file_is_indeterminate(self):
        with tempfile.TemporaryDirectory() as temporary:
            base = Path(temporary)
            with self.assertRaisesRegex(release.Indeterminate, 'missing'):
                release.read_settings(base / 'env')
            with self.assertRaisesRegex(release.Indeterminate, 'not a regular file'):
                release.read_settings(base)
            (base / 'real').write_text(PLAIN)
            (base / 'link').symlink_to(base / 'real')
            self.assertEqual(release.read_settings(base / 'link'), PLAIN.encode())
            with self.assertRaisesRegex(release.Indeterminate, 'not a regular file'):
                release.read_settings(base / 'link', follow=False)
            if os.geteuid():
                (base / 'real').chmod(0)
                with self.assertRaisesRegex(release.Indeterminate, 'cannot be read'):
                    release.read_settings(base / 'real')

    def test_rewriting_touches_only_call_lines(self):
        hand = 'A=1\r\n#' + ORIGIN + '=x\nexport ' + RELAYS + '=y\n' + ORIGIN + '="z"\nB="q r"\n'
        self.assertEqual(release.without_call_lines(hand.encode()), b'A=1\r\nB="q r"\n')
        self.assertEqual(release.without_call_lines(ENABLED.encode()), PLAIN.encode())
        values = release.parse_call_settings(ENABLED.encode()).values
        written = release.with_call_lines(b'A=1', dict(values, **{RELAYS: ''}))
        self.assertEqual(written, ('A=1\n' + ''.join('%s=%s\n' % (name, values[name]) for name in sorted(values)
                                                     if name != RELAYS)).encode())
        self.assertEqual(release.parse_call_settings(release.with_call_lines(ENABLED.encode(), values)).values, values)
        for bad in ['https://c # x', 'https://c d', '"https://c"', 'https://c\nA=1', 'a\\', "'x'", 'a;b', 'a$b']:
            with self.subTest(bad=bad), self.assertRaises(release.Refusal):
                release.with_call_lines(b'', {ORIGIN: bad})
        with self.assertRaises(release.Refusal):
            release.with_call_lines(b'', {'MJOLNIR_CALL_FUTURE': '1'})
        # A line that swallows the next one cannot be cut around safely.
        with self.assertRaises(release.Indeterminate):
            release.without_call_lines(('A="open\n' + ORIGIN + '=x\n').encode())

    def test_unit_properties(self):
        show = release.parse_show('LoadState=loaded\nEnvironmentFiles=/etc/a (ignore_errors=no)\n'
                                  'EnvironmentFiles=/etc/b c (ignore_errors=yes)\nEnvironment=\n')
        self.assertEqual(release.environment_files(show), [('/etc/a', False), ('/etc/b c', True)])
        with self.assertRaises(release.Indeterminate):
            release.environment_files({'EnvironmentFiles': ['garbage']})
        text = 'RuntimeDirectory=mjolnir\n# RuntimeDirectory=x\nRuntimeDirectory=mjolnir-call\n'
        self.assertEqual(release.unit_file_directives(text, 'RuntimeDirectory'), ['mjolnir', 'mjolnir-call'])
        self.assertEqual(release.unit_file_directives(text + 'RuntimeDirectory=\n', 'RuntimeDirectory'), [])
        self.assertFalse(release.unit_mentions_call('# ' + ORIGIN + ' lives in the env file\n; ' + ORIGIN + '\n'))
        self.assertTrue(release.unit_mentions_call('Environment=' + ORIGIN + '=https://c\n'))


class ActivationTests(HostFixture):
    def activate(self, fail=None, candidate=None, host=None, expect=None):
        host = host or ModelHost(self, fail)
        release.activate(candidate or self.new, self.active, self.releases, self.state, host, *([expect] if expect else []))
        return host

    def refused(self, pattern, host=None, candidate=None, expect=None, kind=None):
        """Refused before any cutover step: nothing is snapshotted, stopped, switched or written."""
        host = host or ModelHost(self)
        unit = host.unit.read_bytes()
        settings = self.env.read_bytes() if self.env.is_file() else None
        target = self.active.resolve()
        with self.assertRaisesRegex(kind or release.Refusal, pattern) as caught:
            release.activate(candidate or self.new, self.active, self.releases, self.state, host, *([expect] if expect else []))
        message = str(caught.exception)
        self.assertIn('Refused before cutover', message)
        self.assertIn('scripts/call-origin.sh', message)
        self.assert_silent(message)
        self.assertEqual(self.active.resolve(), target)
        self.assertEqual([entry for entry in host.log if not entry.startswith('preflight:')], [], host.log)
        self.assertEqual(host.unit.read_bytes(), unit)
        self.assertEqual(self.env.read_bytes() if self.env.is_file() else None, settings)
        self.assertFalse((self.state / 'activation.json').exists())
        self.assert_no_secret_left()
        return host

    # --- The activation sequence itself (as before the call guards). ---

    def test_success_changes_link_then_restarts_and_verifies(self):
        host = self.activate()
        self.assertEqual(self.active.resolve(), self.new)
        self.assertEqual(host.restarts(), ['new'])
        self.assertEqual(json.loads((self.state / 'activation.json').read_text())['phase'], 'verified')

    def test_all_candidate_failures_restore_original_link_and_verify_rollback(self):
        for failure in ['restart', 'health', 'pid', 'boot', 'mount', 'dependency']:
            with self.subTest(failure=failure):
                release.atomic_link(self.active, self.old)
                host = ModelHost(self, failure)
                with self.assertRaises(RuntimeError):
                    release.activate(self.new, self.active, self.releases, self.state, host)
                self.assertEqual(self.active.resolve(), self.old)
                self.assertEqual(host.restarts(), ['new', 'old'])
                self.assertEqual(host.log[-1], 'verify:old')
                self.assertEqual(json.loads((self.state / 'activation.json').read_text())['phase'], 'rolled_back')

    def test_bad_baseline_or_active_transaction_never_switches_or_restarts(self):
        for failure in ['baseline', 'transaction']:
            host = ModelHost(self, failure)
            with self.assertRaises(RuntimeError):
                release.activate(self.new, self.active, self.releases, self.state, host)
            self.assertEqual(self.active.resolve(), self.old)
            self.assertEqual(host.restarts(), [])

    def test_rollback_failure_remains_explicit_and_keeps_old_target(self):
        with self.assertRaises(RuntimeError):
            self.activate('rollback')
        self.assertEqual(self.active.resolve(), self.old)
        self.assertEqual(json.loads((self.state / 'activation.json').read_text())['phase'], 'rollback_requested')

    def test_refuses_non_versioned_target(self):
        with self.assertRaises(ValueError):
            self.activate(candidate=self.base)
        self.assertEqual(self.active.resolve(), self.old)

    def test_refuses_legacy_directory(self):
        self.active.unlink()
        self.active.mkdir()
        with self.assertRaises(ValueError):
            release.activate(self.new, self.active, self.releases, self.state, None)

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

    # --- Default off: an ordinary host is asked nothing more than its settings file and unit. ---

    def test_ordinary_host_runs_no_packaged_check_and_ignores_pages(self):
        self.old = self.make_release('paged-old', build=BUILD)
        release.atomic_link(self.active, self.old)
        (self.new / 'model.json').write_text(json.dumps({'crash': True, 'contract': 0}))
        log = self.base / 'systemd'
        log.mkdir()
        with patch.dict(os.environ, FAKE_SYSTEMD=str(log)):
            host = self.activate()
        self.assertEqual(self.active.resolve(), self.new)
        self.assertEqual(host.log, ['snapshot', 'quiesce', 'unit:new', 'restart:new', 'verify:new'])
        self.assertEqual(list(log.iterdir()), [])  # No transient unit, no systemctl.
        journal = json.loads((self.state / 'activation.json').read_text())
        self.assertEqual(journal['call_origin'], 'disabled')
        self.assertEqual(sorted(path.name for path in self.state.iterdir()),
                         ['activation.json', 'mjolnir.service.previous'])

    def test_missing_or_unreadable_settings_file_refuses_on_every_host(self):
        self.env.unlink()
        host = ModelHost(self)
        host.running = {'stamp': 'old', 'env': {}}  # Started before the file was deleted.
        self.refused('missing', host, kind=release.Indeterminate)
        self.env.mkdir()
        self.refused('not a regular file', host, kind=release.Indeterminate)

    # --- Finding 1: both releases are asked, with the settings that will be in effect. ---

    def test_paged_releases_are_both_asked_before_the_baseline(self):
        self.paged()
        host = self.activate(expect={'build_id': BUILD, 'provenance_sha256': PROVENANCE})
        self.assertEqual(self.active.resolve(), self.new)
        self.assertEqual(host.log, ['preflight:new', 'preflight:old', 'snapshot', 'quiesce', 'unit:new',
                                    'restart:new', 'verify:new'])
        self.assertEqual(json.loads((self.state / 'activation.json').read_text())['call_origin'], 'enabled')
        self.assertIn('/run/mjolnir-call/ingress.sock', host.sockets)
        self.assert_no_secret_left()

    def test_failed_paged_cutover_rolls_back_to_a_working_call_origin(self):
        for failure in ['restart', 'health', 'dependency']:
            with self.subTest(failure=failure):
                self.paged()
                release.atomic_link(self.active, self.old)
                (self.new / 'systemd/mjolnir.service').write_text(unit_text(self.env, extra='# new unit\n'))
                host = ModelHost(self, failure)
                with self.assertRaises(RuntimeError):
                    release.activate(self.new, self.active, self.releases, self.state, host)
                self.assertEqual(self.active.resolve(), self.old)
                self.assertEqual(host.log, ['preflight:new', 'preflight:old', 'snapshot', 'quiesce', 'unit:new',
                                            'restart:new'] + (['verify:new'] if failure != 'restart' else []) +
                                 ['unit:restored', 'restart:old', 'verify:old'])
                journal = json.loads((self.state / 'activation.json').read_text())
                self.assertEqual((journal['phase'], journal['call_origin']), ('rolled_back', 'enabled'))
                # The rollback target really runs, with the call settings and its ingress socket.
                self.assertEqual(host.health(), 'old')
                self.assertEqual(host.running['env'][RELAYS], RELAY_VALUE)
                self.assertEqual(host.sockets, {'/run/mjolnir-call/ingress.sock'})
                self.assertNotIn('# new unit', host.unit.read_text())
                self.assertEqual(self.env.read_text(), ENABLED)

    def test_relay_edit_on_disk_is_refused_while_the_old_process_still_answers(self):
        # The review's finding 1: both releases have the page, the process started with valid
        # relays, the file was then emptied or broken. Health still answers.
        for edit in [ENABLED.replace(RELAY_VALUE, ''), ENABLED.replace(RELAY_VALUE, 'relay.example.test'),
                     ENABLED.replace(RELAYS + '=' + RELAY_VALUE + '\n', '')]:
            with self.subTest(edit=edit):
                self.paged()
                release.atomic_link(self.active, self.old)
                host = ModelHost(self)
                self.env.write_text(edit)
                self.assertEqual(host.health(), 'old')
                self.refused('differ from .*edited by hand', host, kind=release.Indeterminate)
                self.assertEqual(host.log, [])  # Not even a packaged check: the file is not trusted.
                # The same file with no controller to compare against: each release says it would not start.
                host.running = None
                refused = self.refused('would NOT start with these call settings .*relays: (unset|invalid)', host)
                self.assertEqual(refused.log, ['preflight:new'])

    def test_rollback_target_that_would_not_start_is_refused(self):
        self.paged()
        self.old = self.make_release('unpaged', build=None)
        release.atomic_link(self.active, self.old)
        host = ModelHost(self)  # Down: an unpaged release does not start with calls on.
        host.running = {'stamp': 'unpaged', 'env': environment(ENABLED.encode())}
        self.refused('an automatic rollback returns to, unpaged would NOT start .*page: absent', host)
        self.assertEqual(host.log, ['preflight:new', 'preflight:unpaged'])

    def test_file_and_delivered_environment_disagreement_is_indeterminate(self):
        self.paged()
        with patch.dict(os.environ, FAKE_SYSTEMD_SET=json.dumps({RELAYS: 'https://other.example.test:443'})):
            self.refused('received call settings that differ', kind=release.Indeterminate)
        for meta, pattern in [({'report': {'applied': False}}, 'did not load its settings'),
                              ({'crash': True}, 'failed while loading its settings'),
                              ({'silent': True}, 'did not answer'),
                              ({'report': {'enabled': False}}, 'received call settings that differ')]:
            with self.subTest(meta=meta):
                (self.new / 'model.json').write_text(json.dumps(dict(meta, build=BUILD)))
                self.refused(pattern, kind=release.Indeterminate)

    def test_settings_or_unit_edited_after_the_baseline_stop_before_the_switch(self):
        for edit in ['settings', 'unit', 'restart']:
            with self.subTest(edit=edit):
                self.paged()
                release.atomic_link(self.active, self.old)
                host = ModelHost(self)

                def change():
                    if edit == 'settings':
                        self.env.write_text(ENABLED.replace(RELAY_VALUE, ''))
                    elif edit == 'unit':
                        host.inline = 'A=1'
                    else:
                        host.pid += 1
                host.on_quiesce = change
                with self.assertRaisesRegex(release.Refusal, 'changed while this activation was preparing'):
                    release.activate(self.new, self.active, self.releases, self.state, host)
                self.assertEqual(self.active.resolve(), self.old)
                self.assertEqual(host.log, ['preflight:new', 'preflight:old', 'snapshot', 'quiesce'])
                self.assertEqual(json.loads((self.state / 'activation.json').read_text())['phase'], 'preflight')

    def test_running_release_must_be_the_one_the_active_link_names(self):
        self.paged()
        host = ModelHost(self)
        host.running['stamp'] = 'some-other-release'
        with self.assertRaisesRegex(release.Refusal, 'not the release the active link names'):
            release.activate(self.new, self.active, self.releases, self.state, host)
        self.assertEqual((self.active.resolve(), host.restarts()), (self.old, []))

    # --- Finding 2: every place systemd can take a call variable from. ---

    def test_reviewer_reproductions_refuse_activation_instead_of_building_page_free(self):
        on = ORIGIN + '=https://call.example.test\n'
        for text in [PLAIN + on + 'export ' + ORIGIN + '=\n', PLAIN + on + 'OTHER="a\n' + ORIGIN + '=\nb"\n',
                     PLAIN + 'export ' + ORIGIN + '=https://call.example.test\n']:
            with self.subTest(text=text):
                self.env.write_text(text)
                host = ModelHost(self)
                host.running = {'stamp': 'old', 'env': {}}
                self.refused('settings file', host, kind=release.Indeterminate)
                self.assertEqual(host.log, [])

    def test_call_variable_from_any_other_source_is_refused(self):
        other = self.base / 'other.env'
        dropin = self.base / '10-call.conf'

        def inline(host): host.inline = ORIGIN + '=https://call.example.test'
        def passed(host): host.passed = ORIGIN
        def second(host):
            other.write_text(ORIGIN + '=https://call.example.test\n')
            host.other_files = [str(other) + ' (ignore_errors=yes)']
        def required_missing(host): host.other_files = [str(self.base / 'absent.env') + ' (ignore_errors=no)']
        def override(host):
            dropin.write_text('[Service]\nEnvironment=' + ORIGIN + '=https://call.example.test\n')
            host.dropins = [dropin]
        def unset(host):
            dropin.write_text('[Service]\nUnsetEnvironment=' + RELAYS + '\n')
            host.dropins = [dropin]
        def unreadable(host): host.dropins = [self.base / 'gone.conf']
        def not_loaded(host): host.load_state = 'not-found'
        def unknown(host): host.show_fails = True
        def garbled(host): host.other_files = ['nonsense']

        for change, pattern in [(inline, 'in Environment='), (passed, 'in PassEnvironment='),
                                (second, 'other.env mentions'), (required_missing, 'absent.env.* is missing'),
                                (override, '10-call.conf mentions'), (unset, '10-call.conf mentions'),
                                (unreadable, 'gone.conf.* is missing'), (not_loaded, 'not report the mjolnir unit'),
                                (unknown, 'systemd could not be asked'), (garbled, 'environment files could not')]:
            for settings in [PLAIN, ENABLED]:  # Refused whether or not the supported file enables calls.
                with self.subTest(change=change.__name__, enabled=settings == ENABLED):
                    self.paged(settings)
                    release.atomic_link(self.active, self.old)
                    host = ModelHost(self)
                    change(host)
                    self.refused(pattern, host, kind=release.Indeterminate)
                    self.assertEqual(host.log, [])

    def test_harmless_extra_sources_do_not_refuse(self):
        self.paged()
        dropin = self.base / 'limits.conf'
        dropin.write_text('[Service]\n# ' + ORIGIN + ' is set in the env file\nLimitNOFILE=1\n')
        host = ModelHost(self)
        host.dropins, host.inline = [dropin], 'LANG=C.UTF-8'
        host.other_files = [str(self.base / 'optional.env') + ' (ignore_errors=yes)']
        self.activate(host=host)
        self.assertEqual(self.active.resolve(), self.new)

    def test_unit_that_does_not_load_the_settings_file_is_refused(self):
        self.paged()
        host = ModelHost(self)
        host.loads_env_file = False
        self.refused('holds call settings but the mjolnir unit does not load it', host, kind=release.Indeterminate)
        for unit, pattern in [(unit_text('/etc/elsewhere'), 'does not load .* as a required EnvironmentFile'),
                              (unit_text('-' + str(self.env)), 'does not load .* as a required EnvironmentFile'),
                              (unit_text(self.env, extra='EnvironmentFile=-/etc/more\n'), 'other than'),
                              (unit_text(self.env, extra='Environment=' + RELAYS + '=x\n'), 'mentions a MJOLNIR_CALL_')]:
            with self.subTest(unit=unit):
                (self.new / 'systemd/mjolnir.service').write_text(unit)
                self.refused(pattern, kind=release.Indeterminate)
        (self.new / 'systemd/mjolnir.service').unlink()
        self.refused('no readable systemd/mjolnir.service', kind=release.Indeterminate)

    # --- Finding 4: a release has the page only if it really does. ---

    def test_a_manifest_is_not_proof_of_the_page(self):
        def stray(root):  # A page-free binary beside a manifest someone left.
            self.packaged(root).mkdir(parents=True)
            (self.packaged(root) / 'manifest.json').write_text('{}')
        def empty(root): (self.packaged(root) / 'manifest.json').write_text('')
        def lost(root): (self.packaged(root) / 'manifest.json').unlink()
        def changed(root): (self.packaged(root) / 'manifest.json').write_text(json.dumps({'build_id': OTHER_BUILD}))
        def linked(root):
            real = root / 'manifest.real'
            (self.packaged(root) / 'manifest.json').rename(real)
            (self.packaged(root) / 'manifest.json').symlink_to(real)
        def linked_directory(root):
            self.packaged(root).rename(root / 'call.real')
            self.packaged(root).symlink_to(root / 'call.real')
        def no_record(root): (root / '.call-page.json').unlink()
        def linked_record(root):
            (root / '.call-page.json').rename(root / 'record.real')
            (root / '.call-page.json').symlink_to(root / 'record.real')
        def bad_record(root): (root / '.call-page.json').write_text('{"schema": "mjolnir-call-page-record/1"}')
        def other_module(root):  # The record and manifest agree; the compiled-in page is another build.
            (root / 'model.json').write_text(json.dumps({'build': BUILD, 'report': {'build_id': OTHER_BUILD}}))
        def two_applications(root): (root / '_build/prod/rel/mjolnir/lib/mjolnir-0.2.0').mkdir()

        for damage, build, pattern in [
                (stray, None, 'would NOT start .*page: absent'), (empty, BUILD, 'empty or is not the recorded one'),
                (lost, BUILD, 'manifest.json cannot be read|no call page'), (changed, BUILD, 'not the recorded one'),
                (linked, BUILD, 'manifest.json is not a real file|cannot be read'),
                (linked_directory, BUILD, 'is not a real directory|cannot be read'),
                (no_record, BUILD, 'no call page record'), (linked_record, BUILD, 'no call page record'),
                (bad_record, BUILD, 'record of .* is not valid'), (other_module, BUILD, 'not the page its record names'),
                (two_applications, BUILD, 'exactly one packaged mjolnir application')]:
            for role in ['candidate', 'rollback']:
                with self.subTest(damage=damage.__name__, role=role):
                    self.paged()
                    target = self.make_release('damaged', build=build)
                    damage(target)
                    if role == 'candidate':
                        release.atomic_link(self.active, self.old)
                        self.refused(pattern, candidate=target)
                    else:
                        release.atomic_link(self.active, target)
                        host = ModelHost(self)
                        host.running = {'stamp': 'damaged', 'env': environment(ENABLED.encode())}
                        self.refused(pattern, host)

    def test_expected_build_and_provenance_bind_the_candidate_only(self):
        self.paged()
        self.old = self.make_release('earlier', build=OTHER_BUILD, provenance=OTHER_PROVENANCE)
        release.atomic_link(self.active, self.old)
        for expect, pattern in [({'build_id': OTHER_BUILD, 'provenance_sha256': PROVENANCE}, 'expected build id'),
                                ({'build_id': BUILD, 'provenance_sha256': OTHER_PROVENANCE}, 'expected provenance')]:
            self.refused(pattern, expect=expect)
        # The rollback target is whatever is running: it is not held to the candidate's page.
        self.activate(expect={'build_id': BUILD, 'provenance_sha256': PROVENANCE})
        self.assertEqual(self.active.resolve(), self.new)

    def test_expected_page_is_required_even_with_calls_off(self):
        # deploy.sh passes the expectation whenever it sent an artifact, including the first
        # rollout step where the host is still off.
        expect = {'build_id': BUILD, 'provenance_sha256': PROVENANCE}
        self.refused('no call page record', expect=expect)
        self.new = self.make_release('paged-new', build=OTHER_BUILD)
        self.refused('expected build id', expect=expect)

    def test_units_without_the_socket_directory_are_refused(self):
        older = unit_text(self.env, runtime='mjolnir')
        self.paged()
        (self.new / 'systemd/mjolnir.service').write_text(older)
        self.refused('unit for the release to activate new does not provide /run/mjolnir-call')
        self.paged()
        host = ModelHost(self)
        host.unit.write_text(older)  # The installed unit is the one a rollback keeps.
        self.refused('rollback returns to, old does not provide /run/mjolnir-call', host)
        self.paged(ENABLED.replace('/run/mjolnir-call/', '/run/mjolnir/'))
        self.refused('does not provide /run/mjolnir ')

    def test_release_that_predates_the_check_is_refused_only_while_call_settings_exist(self):
        for role in ['candidate', 'rollback']:
            with self.subTest(role=role):
                self.paged()
                target = self.new if role == 'candidate' else self.old
                (target / 'model.json').write_text(json.dumps({'build': BUILD, 'contract': 0}))
                release.atomic_link(self.active, self.old)
                host = ModelHost(self)
                self.refused('predates the packaged check', host)
                self.env.write_text(PLAIN)
                host = ModelHost(self)
                self.activate(host=host)
                self.assertEqual(self.active.resolve(), self.new)

    def test_real_preflight_command_mirrors_the_unit(self):
        host = ModelHost(self)
        command = host.preflight_command(self.new, [str(self.env), '-/etc/more'], ['LANG=C', ''])
        self.assertEqual(command[:5], ['systemd-run', '--quiet', '--wait', '--pipe', '--collect'])
        for expected in ['--property=User=root', '--property=UnsetEnvironment=RELEASE_ROOT', '--property=Environment=LANG=C',
                         '--property=EnvironmentFile=' + str(self.env), '--property=EnvironmentFile=-/etc/more']:
            self.assertIn(expected, command)
        self.assertEqual(command[-3:-1], [str(self.new / RELEASE_BIN), 'eval'])
        self.assertTrue(any(item.startswith('RELEASE_TMP=' + str(self.state)) for item in command))
        (self.new / RELEASE_BIN).chmod(0o644)
        with self.assertRaisesRegex(release.Indeterminate, 'not a built release'):
            host.preflight_command(self.new, [])

    def test_guarded_helper_copy_is_kept_and_never_downgraded(self):
        guard = self.base / 'guard'
        self.assertTrue(release.install_guard(HELPER, guard))
        self.assertEqual((guard / 'release_control.py').read_text(), HELPER.read_text())
        older = self.base / 'older.py'
        older.write_text('GUARD_VERSION = 1\n')
        self.assertFalse(release.install_guard(older, guard))
        unguarded = self.base / 'unguarded.py'
        unguarded.write_text('# the helper from before the guards\n')
        self.assertFalse(release.install_guard(unguarded, guard))
        self.assertEqual((guard / 'release_control.py').read_text(), HELPER.read_text())
        newer = self.base / 'newer.py'
        newer.write_text('GUARD_VERSION = 99\n')
        self.assertTrue(release.install_guard(newer, guard))

    # --- Unchanged host checks. ---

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

    def test_real_host_installs_settings_atomically_and_clears_a_start_limit(self):
        host = release.Host(self.state, self.active)
        host.env_file = self.env
        inode = self.env.stat().st_ino
        host.keep_previous(self.env.read_bytes())
        host.install_settings(ENABLED.encode())
        self.assertEqual(self.env.read_text(), ENABLED)
        self.assertEqual(self.env.stat().st_mode & 0o777, 0o640)  # The mode it had, not the temporary's.
        self.assertNotEqual(self.env.stat().st_ino, inode)         # Replaced by rename, never rewritten in place.
        previous = self.env.with_name('env.call-previous')
        self.assertEqual((previous.read_text(), previous.stat().st_mode & 0o777), (PLAIN, 0o600))
        self.assertEqual(sorted(path.name for path in self.base.iterdir() if path.name.startswith('env')),
                         ['env', 'env.call-previous'])
        self.env.unlink()
        self.env.symlink_to(previous)
        with self.assertRaisesRegex(release.Refusal, 'not a regular file'):
            host.install_settings(b'')
        # Every restart the tool makes: a unit that hit its start limit refuses a plain restart.
        with patch.object(release, 'run') as command:
            host.restart()
        self.assertEqual([call.args[0] for call in command.call_args_list],
                         [['systemctl', 'reset-failed', 'mjolnir'], ['systemctl', 'restart', 'mjolnir']])

    def test_real_ingress_probe_requires_sealed_custody_and_the_page(self):
        host = release.Host(self.state, self.active)
        directory = self.base / 'mjolnir-call'
        directory.mkdir(mode=0o750)
        import socket as sockets
        listener = sockets.socket(sockets.AF_UNIX)
        path = directory / 'ingress.sock'
        try:
            listener.bind(str(path))
        except OSError:
            self.skipTest('temporary path too long for a unix socket')
        self.addCleanup(listener.close)
        path.chmod(0o660)
        report = {'socket': str(path), 'owner': os.getuid(), 'group': directory.stat().st_gid, 'host': 'call.example.test', 'port': 443}
        answers = iter(['mjolnir\n', 'HTTP/1.1 200 OK\n'])
        with patch.object(release, 'run', side_effect=lambda args, **kw: next(answers)) as command:
            host.ingress(report)
        probe = command.call_args_list[1].args[0]
        self.assertEqual(probe[:4], ['setpriv', '--reuid=mjolnir', '--regid=%d' % report['group'], '--clear-groups'])
        self.assertEqual(probe[-2:], [str(path), 'call.example.test'])
        with patch.object(release, 'run', side_effect=['mjolnir\n', 'HTTP/1.1 404 Not Found\n']):
            with self.assertRaisesRegex(RuntimeError, 'did not serve the page'):
                host.ingress(report)
        for target, mode in [(path, 0o666), (directory, 0o755)]:
            previous = target.stat().st_mode & 0o777
            target.chmod(mode)
            with patch.object(release, 'run') as command, self.assertRaisesRegex(RuntimeError, 'custody is not sealed'):
                host.ingress(report)
            command.assert_not_called()
            target.chmod(previous)


class CallOriginToolTests(HostFixture):
    """Findings 1 and 5: one tool for check, enable and disable."""

    def setUp(self):
        super().setUp()
        self.old = self.make_release('paged', build=BUILD)
        release.atomic_link(self.active, self.old)
        self.previous = self.env.with_name('env.call-previous')

    def tool(self, operation, host=None, gateway=None, **options):
        host = host or ModelHost(self)
        self.gateway = gateway or FakeGateway(self.state, self.base / 'gateway')
        self.host = host
        return release.call_origin(operation, options, host, self.state, self.active, self.gateway)

    def journal(self):
        return json.loads((self.state / 'call-origin.json').read_text())

    def refused(self, pattern, operation='enable', host=None, gateway=None, kind=None, **options):
        before = self.env.read_bytes()
        with self.assertRaisesRegex(kind or release.Refusal, pattern) as caught:
            self.tool(operation, host, gateway, **options)
        self.assert_silent(str(caught.exception).replace(str(self.base), ''))
        self.assertEqual(self.env.read_bytes(), before)
        self.assertEqual(self.host.restarts(), [])
        self.assertFalse(self.previous.exists())
        self.assert_no_secret_left()

    def test_enable_installs_validated_settings_and_verifies_real_health(self):
        guard = self.tool('enable', **ENABLE)
        self.assertTrue(guard.settings.enabled)
        self.assertEqual(self.env.read_text(), ENABLED)  # Every other byte kept; call lines in one order.
        self.assertEqual(self.env.stat().st_mode & 0o777, 0o640)
        self.assertEqual(self.previous.read_text(), PLAIN)
        self.assertEqual(self.previous.stat().st_mode & 0o777, 0o600)
        self.assertEqual(self.host.log, ['preflight:paged', 'snapshot', 'restart:paged'])
        self.assertEqual(self.host.running['env'][ORIGIN], 'https://call.example.test')
        self.assertEqual(self.host.sockets, {'/run/mjolnir-call/ingress.sock'})
        self.assertEqual(self.gateway.log[0][0], 'check')
        self.assertEqual((self.journal()['phase'], self.journal()['operation']), ('verified', 'enable'))
        self.assert_no_secret_left()
        # Activation and the deploy probe accept the result.
        self.assertEqual(release.call_state(self.host, self.state, self.active), 'enabled')

    def test_check_changes_nothing(self):
        before = self.env.read_bytes()
        self.assertFalse(self.tool('check').settings.enabled)
        self.assertEqual(self.host.log, [])
        self.assertTrue(self.tool('check', **ENABLE).settings.enabled)
        self.assertEqual(self.host.log, ['preflight:paged'])
        proposed = self.base / 'proposed.env'
        proposed.write_text(ENABLED.replace(RELAY_VALUE, 'nonsense'))
        with self.assertRaisesRegex(release.Refusal, 'would NOT start .*relays: invalid'):
            self.tool('check', proposed=str(proposed))
        proposed.write_text('export ' + ORIGIN + '=https://call.example.test\n')
        with self.assertRaises(release.Indeterminate):
            self.tool('check', proposed=str(proposed))
        with self.assertRaisesRegex(release.Refusal, 'gateway says no'):
            self.tool('check', gateway=FakeGateway(self.state, self.base / 'g2', 'gateway says no'), **ENABLE)
        self.assertEqual((self.env.read_bytes(), self.host.restarts()), (before, []))
        self.assertFalse(self.previous.exists())
        self.assertFalse((self.state / 'call-origin.json').exists())

    def test_enable_refuses_before_installing_anything(self):
        for options, pattern in [
                (dict(ENABLE, relays='relay.example.test:443'), 'would NOT start .*relays: invalid'),
                (dict(ENABLE, relays=''), 'needs a value for MJOLNIR_CALL_RELAYS'),
                (dict(ENABLE, group=''), 'needs a value for MJOLNIR_CALL_TLS_INGRESS_GROUP'),
                (dict(ENABLE, group='mjolnir'), 'would NOT start .*ingress: error:invalid_owner'),
                (dict(ENABLE, relays=RELAY_VALUE + ' # primary'), 'not supported in the settings file'),
                (dict(ENABLE, relays=RELAY_VALUE + ' https://b.example.test:443'), 'separate relays with a comma'),
                (dict(ENABLE, origin='http://call.example.test'), 'would not be usable .*origin: invalid'),
                (dict(ENABLE, socket='/run/mjolnir/ingress.sock'), 'does not provide /run/mjolnir '),
                (dict(ENABLE, build_id=''), 'needs --build-id and --provenance-sha256'),
                (dict(ENABLE, build_id=OTHER_BUILD), 'expected build id'),
                (dict(ENABLE, provenance=OTHER_PROVENANCE), 'expected provenance digest')]:
            with self.subTest(pattern=pattern):
                self.refused(pattern, **options)
        self.refused('gateway says no', gateway=FakeGateway(self.state, self.base / 'g2', 'gateway says no'), **ENABLE)
        host = ModelHost(self)
        host.inline = RELAYS + '=x'
        self.refused('in Environment=', host=host, kind=release.Indeterminate, **ENABLE)

    def test_enable_refuses_a_release_or_named_rollback_target_without_the_page(self):
        unpaged = self.make_release('unpaged')
        self.refused('the release .*unpaged would NOT start .*page: absent', also_release=[str(unpaged)], **ENABLE)
        legacy = self.make_release('legacy', build=BUILD, contract=0)
        self.refused('predates the packaged check', also_release=[str(legacy)], **ENABLE)
        release.atomic_link(self.active, unpaged)
        self.refused('the running release unpaged would NOT start', **ENABLE)

    def test_enable_needs_a_healthy_controller(self):
        host = ModelHost(self)
        host.running = None
        before = self.env.read_bytes()
        with self.assertRaisesRegex(RuntimeError, 'controller is down'):
            self.tool('enable', host, **ENABLE)
        self.assertEqual((self.env.read_bytes(), host.restarts()), (before, []))
        self.assertIn('Nothing was installed', release.call_failure_message(self.state, RuntimeError('x')))

    def test_enable_that_does_not_reach_health_puts_the_previous_settings_back(self):
        for fault in ['ingress', 'no-socket', 'down-when-enabled']:
            with self.subTest(fault=fault):
                self.env.write_text(PLAIN)
                self.previous.unlink(missing_ok=True)
                host = ModelHost(self)
                host.faults = {fault}
                with self.assertRaisesRegex(RuntimeError, 'did not become healthy'):
                    self.tool('enable', host, **ENABLE)
                self.assertEqual(self.env.read_text(), PLAIN)
                self.assertEqual(self.env.stat().st_mode & 0o777, 0o640)
                self.assertEqual(host.restarts(), ['paged', 'paged'])
                self.assertEqual(host.health(), 'paged')
                self.assertEqual(self.journal()['phase'], 'restored')
                message = release.call_failure_message(self.state, RuntimeError('boom'))
                self.assertIn('previous settings file is back in place', message)
                self.assert_silent(message.replace(str(self.base), ''))

    def test_change_falls_back_to_off_when_the_previous_settings_do_not_start_either(self):
        self.env.write_text(ENABLED)
        host = ModelHost(self)
        self.assertEqual(host.health(), 'paged')
        host.faults = {'down-when-enabled'}  # From now on nothing with calls on starts.
        changed = dict(ENABLE, relays='https://second.example.test:443')
        with self.assertRaisesRegex(RuntimeError, 'did not become healthy'):
            self.tool('enable', host, **changed)
        self.assertEqual(self.env.read_text(), PLAIN)
        self.assertEqual(self.previous.read_text(), ENABLED)
        self.assertEqual(host.restarts(), ['paged'] * 3)
        self.assertEqual((host.health(), host.sockets), ('paged', set()))
        self.assertEqual(self.journal()['phase'], 'fallback_off')
        self.assertIn('call origin OFF', release.call_failure_message(self.state, RuntimeError('x')))

    def test_fallback_that_also_fails_says_so(self):
        self.env.write_text(ENABLED)
        host = ModelHost(self)
        host.faults = {'down'}
        with self.assertRaisesRegex(RuntimeError, 'did not become healthy'):
            self.tool('enable', host, **dict(ENABLE, relays='https://second.example.test:443'))
        self.assertEqual(self.env.read_text(), PLAIN)
        self.assertEqual(self.journal()['phase'], 'fallback_off_requested')
        self.assertIn('ACT NOW', release.call_failure_message(self.state, RuntimeError('x')))

    def test_disable_removes_the_settings_and_confirms_the_socket_is_gone(self):
        self.env.write_text(ENABLED)
        guard = self.tool('disable')
        self.assertFalse(guard.settings.mentioned)
        self.assertEqual(self.env.read_text(), PLAIN)
        self.assertEqual(self.previous.read_text(), ENABLED)
        self.assertEqual(self.host.log, ['snapshot', 'restart:paged'])  # Off needs no packaged check.
        self.assertEqual((self.host.health(), self.host.sockets), ('paged', set()))
        self.assertEqual(self.journal()['phase'], 'verified')
        self.assertEqual(release.call_state(self.host, self.state, self.active), 'disabled')

    def test_disable_is_not_confirmed_while_the_socket_remains(self):
        self.env.write_text(ENABLED)
        host = ModelHost(self)
        host.faults = {'stale-socket'}
        with self.assertRaisesRegex(RuntimeError, 'did not become healthy'):
            self.tool('disable', host)
        self.assertEqual(self.env.read_text(), ENABLED)  # Back to what was running.
        self.assertEqual(self.journal()['phase'], 'restored')

    def test_disable_recovers_a_controller_that_hand_edited_settings_stopped(self):
        for broken in [ENABLED.replace(RELAY_VALUE, ''),                         # the review's bad relay edit
                       PLAIN + 'export ' + ORIGIN + '=https://call.example.test\n',  # nobody can read this one
                       PLAIN + ORIGIN + '="https://call.example.test"\n' + SOCKET + '=/run/x # y\n']:
            with self.subTest(broken=broken):
                self.env.write_text(broken)
                self.previous.unlink(missing_ok=True)
                host = ModelHost(self)
                host.running = None  # Crash-looped into systemd's start limit.
                guard = self.tool('disable', host)
                self.assertFalse(guard.settings.mentioned)
                self.assertEqual(self.env.read_text(), PLAIN)
                self.assertEqual(self.previous.read_text(), broken)
                self.assertEqual(host.restarts(), ['paged'])
                self.assertEqual(host.health(), 'paged')
                self.assertEqual(self.journal()['phase'], 'verified')

    def test_disable_refuses_while_release_checks_still_watch_the_call_page(self):
        self.env.write_text(ENABLED)
        host = ModelHost(self)
        host.http = {'https://call.example.test/call': '200', 'https://app.example.test/': '200'}
        with self.assertRaisesRegex(release.Refusal, 'release-checks.json still lists'):
            self.tool('disable', host)
        self.assertEqual((self.env.read_text(), host.restarts()), (ENABLED, []))
        host.http = {'https://app.example.test/': '200'}
        self.tool('disable', host)
        self.assertEqual(self.env.read_text(), PLAIN)

    def test_disable_still_refuses_another_source_of_call_settings(self):
        self.env.write_text(ENABLED)
        host = ModelHost(self)
        host.inline = ORIGIN + '=https://call.example.test'
        with self.assertRaisesRegex(release.Indeterminate, 'in Environment='):
            self.tool('disable', host)
        self.assertEqual((self.env.read_text(), host.restarts()), (ENABLED, []))

    def test_no_change_means_no_restart_unless_the_controller_lacks_the_settings(self):
        self.tool('disable')
        self.assertEqual(self.host.restarts(), [])
        self.env.write_text(ENABLED)
        self.tool('enable', **ENABLE)
        self.assertEqual(self.host.restarts(), [])
        self.assertEqual(self.journal()['phase'], 'verified')
        # The file already holds no call settings, but the controller is down: restart it.
        self.env.write_text(PLAIN)
        host = ModelHost(self)
        host.running = None
        self.tool('disable', host)
        self.assertEqual((host.restarts(), host.health()), (['paged'], 'paged'))

    def test_settings_file_that_is_a_link_or_missing_is_refused(self):
        real = self.base / 'real.env'
        self.env.rename(real)
        with self.assertRaisesRegex(release.Indeterminate, 'missing'):
            self.tool('disable', ModelHostWithoutStart(self))
        self.env.symlink_to(real)
        with self.assertRaisesRegex(release.Indeterminate, 'not a regular file'):
            self.tool('enable', **ENABLE)
        self.assertEqual(real.read_text(), PLAIN)

    def test_command_line(self):
        root = self.base / 'state-root'
        root.mkdir()
        systemd = self.base / 'systemd'
        systemd.mkdir()
        (systemd / 'mjolnir.show').write_text(ModelHost(self).unit_show().replace('MainPID=1001', 'MainPID=0'))
        env = dict(os.environ, FAKE_SYSTEMD=str(systemd))

        def run(*arguments):
            return subprocess.run([sys.executable, str(HELPER), 'call-origin', *arguments, '--active', str(self.active),
                                   '--state-root', str(root), '--env-file', str(self.env)],
                                  env=env, capture_output=True, text=True)
        result = run('check')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertRegex(result.stdout, r'^call origin: disabled; evidence: ')
        result = run('check', '--origin', 'https://call.example.test', '--relays', RELAY_VALUE, '--group', '990',
                     '--build-id', OTHER_BUILD, '--provenance-sha256', PROVENANCE)
        self.assertEqual(result.returncode, 1)
        self.assertIn('Refused, nothing changed: the call page in paged does not have the expected build id', result.stderr)
        self.assertNotIn('Traceback', result.stderr)
        with (root / 'activation.lock').open('a') as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            result = run('disable')
        self.assertEqual(result.returncode, 1)
        self.assertIn('holds the lock. Nothing changed', result.stderr)
        self.assertEqual(self.env.read_text(), PLAIN)
        result = subprocess.run(['bash', str(REPO / 'scripts/call-origin.sh'), '--help'], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        for word in ['check', 'enable', 'disable', '--also-release', '--provenance-sha256']:
            self.assertIn(word, result.stdout)


class ModelHostWithoutStart(ModelHost):
    def start(self):
        self.running, self.sockets = None, set()


class CallStateCommandTests(HostFixture):
    """deploy.sh's probe, run the way deploy.sh runs it: the helper on stdin, one word back."""

    def setUp(self):
        super().setUp()
        self.systemd = self.base / 'systemd'
        self.systemd.mkdir()
        self.root = self.base / 'state-root'
        self.show()

    def show(self, change=None):
        host = ModelHostWithoutStart(self)
        if change:
            change(host)
        (self.systemd / 'mjolnir.show').write_text(host.unit_show())

    def probe(self):
        result = subprocess.run([sys.executable, '-', 'call-state', str(self.env), '--active', str(self.active),
                                 '--state-root', str(self.root)], input=HELPER.read_text(),
                                env=dict(os.environ, FAKE_SYSTEMD=str(self.systemd)), capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_silent(result.stderr.replace(str(self.base), ''))
        self.assertEqual(list(self.root.iterdir()), [])  # The probe leaves no evidence directory behind.
        return result.stdout, result.stderr

    def test_one_bounded_word(self):
        self.assertEqual(self.probe(), ('disabled\n', ''))
        self.assertFalse((self.systemd / 'run-calls').exists())  # Calls off: no packaged check.
        # A relay list alone does not enable calls, but it is a call setting: the release is asked.
        self.env.write_text(PLAIN + RELAYS + '=' + RELAY_VALUE + '\n')
        self.assertEqual(self.probe()[0], 'disabled\n')
        self.assertEqual(len((self.systemd / 'run-calls').read_text().splitlines()), 1)
        self.paged()
        release.atomic_link(self.active, self.old)
        self.assertEqual(self.probe(), ('enabled\n', ''))
        self.assertEqual(len((self.systemd / 'run-calls').read_text().splitlines()), 2)

    def test_reviewer_reproductions_are_refused_never_disabled(self):
        on = ORIGIN + '=https://call.example.test\n'
        for text in [on + 'export ' + ORIGIN + '=\n', on + 'OTHER="a\n' + ORIGIN + '=\nb"\n',
                     'export ' + ORIGIN + '=https://call.example.test\n', on + RELAYS + '=https://r.example.test:443 # primary\n']:
            with self.subTest(text=text):
                self.env.write_text(PLAIN + text)
                word, reason = self.probe()
                self.assertEqual(word, 'refused\n')
                self.assertRegex(reason, 'call origin state: .*settings file.*scripts/call-origin.sh')
        self.env.unlink()
        word, reason = self.probe()
        self.assertEqual(word, 'refused\n')
        self.assertIn('is missing', reason)

    def test_enabled_host_whose_running_release_would_not_start_is_refused(self):
        self.env.write_text(ENABLED)
        word, reason = self.probe()
        self.assertEqual(word, 'refused\n')
        self.assertRegex(reason, 'old would NOT start with these call settings .*page: absent')
        self.paged(ENABLED.replace(RELAY_VALUE, ''))
        release.atomic_link(self.active, self.old)
        self.assertRegex(self.probe()[1], 'would NOT start .*relays: unset')

    def test_systemd_sources_are_part_of_the_answer(self):
        def inline(host): host.inline = ORIGIN + '=https://call.example.test'
        self.show(inline)
        word, reason = self.probe()
        self.assertEqual(word, 'refused\n')
        self.assertIn('in Environment=', reason)
        (self.systemd / 'mjolnir.show').unlink()
        self.assertEqual(self.probe()[0], 'refused\n')


class GatewayTests(unittest.TestCase):
    """Finding 3: the gateway is never left with a file or binary it would reject at its next start."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name).resolve()
        self.state = self.base / 'state'
        self.state.mkdir()
        self.gateway = FakeGateway(self.state, self.base / 'gateway')
        self.gateway.binary.write_text('old binary')
        self.gateway.unit_file.write_text('old unit')
        self.gateway.config.write_text('old config')
        self.gateway.config.chmod(0o640)
        self.built = self.base / 'built'
        self.built.write_text('new binary')
        self.unit = self.base / 'unit'
        self.unit.write_text('new unit')
        self.proposed = self.base / 'proposed.toml'
        self.proposed.write_text('new config')

    def leftovers(self):
        return sorted(path.name for path in self.gateway.config.parent.iterdir())

    def test_verdict_needs_exit_zero_and_the_success_line(self):
        ok = 'MJOLNIR_GATEWAY_CONFIG_OK {"apexes": 2, "routes": 3, "unix_routes": 1}\n'
        self.assertEqual(release.gateway_verdict(0, 'noise\n' + ok, '')['routes'], 3)
        with self.assertRaisesRegex(release.Refusal, 'would refuse to start.*conflicts with a unix route'):
            release.gateway_verdict(1, '', 'config check failed: route call.x conflicts with a unix route\n')
        for code, out, err in [(2, '', "error: unrecognized subcommand 'check-config'"), (0, '', ''), (0, ok + ok, ''),
                               (0, 'MJOLNIR_GATEWAY_CONFIG_OK not-json\n', ''), (1, ok, ''), (137, '', ''),
                               (0, 'MJOLNIR_GATEWAY_CONFIG_OK [1]\n', '')]:
            with self.subTest(code=code, out=out), self.assertRaisesRegex(release.Refusal, 'could not validate'):
                release.gateway_verdict(code, out, err)
        self.assertEqual(release.reload_verdict('x\nroute table swapped\n'), 'swapped')
        self.assertEqual(release.reload_verdict('SIGHUP: config reload failed, keeping previous\n'), 'rejected')
        self.assertEqual(release.reload_verdict('route table swapped\nconfig reload failed\n'), 'rejected')
        self.assertEqual(release.reload_verdict('accepted connection\n'), 'unconfirmed')

    def test_config_is_checked_beside_the_live_file_then_installed_and_confirmed(self):
        summary = release.gateway_install_config(self.gateway, self.proposed)
        self.assertEqual(summary['unix_routes'], 1)
        self.assertEqual(self.gateway.log, [('check', 'old binary', 'new config'), ('reload', 'new config')])
        self.assertEqual(self.gateway.config.read_text(), 'new config')
        self.assertEqual(self.gateway.config.stat().st_mode & 0o777, 0o640)
        self.assertEqual((self.gateway.config.parent / 'gateway.toml.previous').read_text(), 'old config')
        self.assertEqual(self.leftovers(), ['gateway.toml', 'gateway.toml.previous', 'mjolnir-gateway', 'mjolnir-gateway.service'])

    def test_rejected_config_is_never_installed(self):
        self.gateway.verdict = 'the gateway would refuse to start with this configuration: conflict'
        with self.assertRaisesRegex(release.Refusal, 'conflict'):
            release.gateway_install_config(self.gateway, self.proposed)
        self.assertEqual(self.gateway.config.read_text(), 'old config')
        self.assertEqual([entry[0] for entry in self.gateway.log], ['check'])
        self.assertEqual(self.leftovers(), ['gateway.toml', 'mjolnir-gateway', 'mjolnir-gateway.service'])

    def test_reload_that_is_not_confirmed_restores_the_previous_file(self):
        for outcome in ['rejected', 'unconfirmed']:
            with self.subTest(outcome=outcome):
                self.gateway.config.write_text('old config')
                self.gateway.log.clear()
                self.gateway.outcomes = [outcome, 'swapped']
                with self.assertRaisesRegex(RuntimeError, 'reload %s.*previous file is back.*swapped' % outcome):
                    release.gateway_install_config(self.gateway, self.proposed)
                self.assertEqual(self.gateway.config.read_text(), 'old config')
                self.assertEqual(self.gateway.log[1:], [('reload', 'new config'), ('reload', 'old config')])

    def test_check_with_a_proposed_file_or_built_binary_installs_nothing(self):
        release.gateway_check(self.gateway, str(self.proposed), str(self.built))
        self.assertEqual(self.gateway.log, [('check', 'new binary', 'new config')])
        self.assertEqual(self.leftovers(), ['gateway.toml', 'mjolnir-gateway', 'mjolnir-gateway.service'])
        self.assertEqual((self.gateway.config.read_text(), self.gateway.binary.read_text()), ('old config', 'old binary'))

    def test_binary_that_rejects_the_config_on_disk_is_never_installed(self):
        self.gateway.verdict = 'the gateway would refuse to start with this configuration: conflict'
        with self.assertRaises(release.Refusal):
            release.gateway_deploy(self.gateway, self.built, self.unit)
        self.assertEqual(self.gateway.log, [('check', 'new binary', None)])  # The NEW binary was asked.
        self.assertEqual((self.gateway.binary.read_text(), self.gateway.unit_file.read_text()), ('old binary', 'old unit'))
        self.assertEqual(self.leftovers(), ['gateway.toml', 'mjolnir-gateway', 'mjolnir-gateway.service'])

    def test_deploy_installs_after_the_check_and_keeps_the_previous_binary(self):
        release.gateway_deploy(self.gateway, self.built, self.unit)
        self.assertEqual(self.gateway.log, [('check', 'new binary', None), ('daemon-reload',),
                                            ('restart', 'new binary', 'new unit')])
        self.assertTrue(os.access(self.gateway.binary, os.X_OK))
        self.assertEqual((self.gateway.binary.parent / 'mjolnir-gateway.previous').read_text(), 'old binary')
        self.assertEqual((self.state / 'mjolnir-gateway.service.previous').read_text(), 'old unit')

    def test_gateway_that_does_not_stay_up_gets_its_previous_binary_and_unit_back(self):
        self.gateway.stable_results = [False, True]
        with self.assertRaisesRegex(RuntimeError, 'previous binary and unit are back and running'):
            release.gateway_deploy(self.gateway, self.built, self.unit)
        self.assertEqual(self.gateway.log[-3:], [('restart', 'new binary', 'new unit'), ('daemon-reload',),
                                                 ('restart', 'old binary', 'old unit')])
        self.assertEqual((self.gateway.binary.read_text(), self.gateway.unit_file.read_text()), ('old binary', 'old unit'))
        self.assertTrue(os.access(self.gateway.binary, os.R_OK))
        self.gateway.stable_results = [False, False]
        with self.assertRaisesRegex(RuntimeError, 'neither did the previous one'):
            release.gateway_deploy(self.gateway, self.built, self.unit)

    def test_real_stability_check_requires_one_process_that_stays(self):
        gateway = release.Gateway(self.state)
        def show(*states):
            answers = iter('ActiveState=%s\nSubState=%s\nMainPID=%s\nNRestarts=%s\n' % state for state in states)
            return patch.object(release, 'run', side_effect=lambda *a, **k: next(answers))
        with patch.object(release.time, 'sleep'):
            with show(*[('active', 'running', '7', '0')] * 5):
                self.assertTrue(gateway.stable())
            with show(('active', 'running', '7', '0'), ('active', 'running', '9', '1')):
                self.assertFalse(gateway.stable())
            with show(('activating', 'auto-restart', '0', '3')):
                self.assertFalse(gateway.stable())

    @unittest.skipUnless(os.environ.get('MJOLNIR_GATEWAY_BIN'), 'MJOLNIR_GATEWAY_BIN not set')
    def test_real_gateway_binary_judges_the_merged_configuration(self):
        directory = self.base / 'etc'
        (directory / 'gateway.d').mkdir(parents=True)
        base = ('listen = "127.0.0.1:0"\n\n[[domain]]\nsuffix = "calls.example.org"\nfallthrough = "none"\n\n'
                '[[domain]]\nsuffix = "vm.example.net"\n\n[[route]]\napex = "calls.example.org"\nsubdomain = "call"\n'
                'backend = "unix:/run/mjolnir-call/ingress.sock"\nrequire_tls = true\n')
        (directory / 'gateway.toml').write_text(base)
        systemd = self.base / 'systemd'
        systemd.mkdir()
        (systemd / 'mjolnir-gateway.show').write_text('User=\nGroup=\nEnvironmentFiles=\nEnvironment=\n')
        gateway = release.Gateway(self.state, Path(os.environ['MJOLNIR_GATEWAY_BIN']), directory / 'unit', directory / 'gateway.toml')
        with patch.dict(os.environ, FAKE_SYSTEMD=str(systemd)):
            summary = gateway.check(config=gateway.config)
            self.assertEqual((summary['routes'], summary['unix_routes'], summary['source']), (1, 1, 'toml'))
            # A generated application route on the protected key: reload keeps the old table, a start exits.
            (directory / 'gateway.d/routes.toml').write_text(
                '[[route]]\napex = "calls.example.org"\nsubdomain = "call"\nbackend = "10.0.0.9:3000"\n')
            with self.assertRaisesRegex(release.Refusal, 'would refuse to start.*conflicts with a unix route'):
                gateway.check(config=gateway.config)
            proposed = self.base / 'proposed.toml'
            proposed.write_text(base.replace('require_tls = true\n', ''))
            (directory / 'gateway.d/routes.toml').unlink()
            with self.assertRaisesRegex(release.Refusal, 'require_tls'):
                release.gateway_check(gateway, str(proposed))
            self.assertEqual(sorted(path.name for path in directory.iterdir()), ['gateway.d', 'gateway.toml'])
            # A binary without the command (here: any other program) is "cannot validate", never "valid".
            with self.assertRaisesRegex(release.Refusal, 'could not validate'):
                gateway.check(binary='/usr/bin/true', config=gateway.config)


RUNTIME = REPO / 'config/runtime.exs'
TEST_BUILD = Path(os.environ.get('MJOLNIR_TEST_BUILD', REPO / '_build/test'))
PREFLIGHT_BEAM = TEST_BUILD / 'lib/mjolnir/ebin/Elixir.Mjolnir.CallPage.Preflight.beam'
# A launcher with the contract of a release's bin/mjolnir eval: evaluate config/runtime.exs
# against the environment, put the result in application config, start nothing, run the
# expression. The modules and runtime.exs are the real ones.
REAL_LAUNCHER = r'''#!/bin/sh
[ "$1" = eval ] || exit 64
export MJOLNIR_EVAL="$2"
set --
for directory in "$MJOLNIR_TEST_BUILD"/lib/*/ebin; do set -- "$@" -pa "$directory"; done
exec elixir "$@" -e '
Application.load(:mjolnir)
unless System.get_env("MJOLNIR_TEST_SKIP_RUNTIME") do
  Application.put_all_env(Config.Reader.read!(System.fetch_env!("MJOLNIR_TEST_RUNTIME"), env: :prod))
end
Code.eval_string(System.fetch_env!("MJOLNIR_EVAL"))
'
'''


@unittest.skipUnless(PREFLIGHT_BEAM.is_file() and shutil.which('elixir'),
                     'no compiled test build (MIX_ENV=test mix compile) or no elixir')
class RealPreflightTests(HostFixture):
    """The packaged check itself: Mjolnir.CallPage.Preflight after config/runtime.exs, not a model."""

    def setUp(self):
        super().setUp()
        for root in (self.old, self.new):
            (root / RELEASE_BIN).write_text(REAL_LAUNCHER)
        variables = {'MJOLNIR_TEST_BUILD': str(TEST_BUILD), 'MJOLNIR_TEST_RUNTIME': str(RUNTIME)}
        environ = patch.dict(os.environ, variables)
        environ.start()
        self.addCleanup(environ.stop)
        os.environ.pop('MJOLNIR_TEST_SKIP_RUNTIME', None)

    def guard(self, text, **options):
        self.env.write_text(text)
        host = ModelHostWithoutStart(self)
        return release.guard_call_settings(host, self.state, [(release.TARGET_CANDIDATE, self.new, 'shipped'),
                                                              (release.TARGET_ROLLBACK, self.old, 'installed')], **options)

    def test_release_reports_the_settings_it_was_really_given(self):
        guard = self.guard(PLAIN + RELAYS + '=' + RELAY_VALUE + '\n')
        report = guard.reports[self.new]
        self.assertEqual((report['contract'], report['applied'], report['enabled'], report['startable']),
                         (1, True, False, True))
        self.assertEqual((report['relays'], report['relay_count'], report['ingress'], report['origin']),
                         ('ok', 1, 'disabled', 'unset'))
        # The digest is computed by Elixir over its own process environment and has to equal ours.
        self.assertEqual(report['settings_sha256'], guard.settings.digest())
        self.assertEqual(set(guard.reports), {self.new, self.old})

    def test_release_without_the_page_says_it_would_not_start(self):
        with self.assertRaisesRegex(release.Refusal, 'new would NOT start with these call settings '
                                                     r'\(page: absent, relays: ok, ingress: ok\)') as caught:
            self.guard(ENABLED)
        self.assert_silent(caught.exception)
        self.assert_no_secret_left()

    def test_release_judges_relays_and_ingress_with_its_startup_checks(self):
        for text, verdict in [
                (ENABLED.replace(RELAY_VALUE, ''), 'relays: unset, ingress: ok'),
                (ENABLED.replace(RELAY_VALUE, 'https://999.999.999.999:443'), 'relays: invalid, ingress: ok'),
                (ENABLED.replace(RELAY_VALUE, 'https://127.1:443'), 'relays: invalid, ingress: ok'),
                (ENABLED.replace(RELAY_VALUE, 'https://relay.example.test'), 'relays: invalid, ingress: ok'),
                (ENABLED.replace(GROUP + '=990\n', ''), 'relays: ok, ingress: error:[a-z_]+'),
                (ENABLED.replace('/run/mjolnir-call/ingress.sock', 'relative.sock'), 'relays: ok, ingress: error:[a-z_]+'),
                (PLAIN + SOCKET + '=/run/mjolnir-call/ingress.sock\n', 'relays: unset, ingress: error:[a-z_]+')]:
            with self.subTest(text=text):
                with self.assertRaisesRegex(release.Refusal, r'would NOT start .*\(page: absent, ' + verdict + r'\)'):
                    self.guard(text)

    def test_environment_the_release_did_not_receive_is_indeterminate(self):
        with patch.dict(os.environ, FAKE_SYSTEMD_SET=json.dumps({RELAYS: 'https://other.example.test:443'})):
            with self.assertRaisesRegex(release.Indeterminate, 'received call settings that differ'):
                self.guard(PLAIN + RELAYS + '=' + RELAY_VALUE + '\n')
        with patch.dict(os.environ, MJOLNIR_TEST_SKIP_RUNTIME='1'):
            with self.assertRaisesRegex(release.Indeterminate, 'did not load its settings'):
                self.guard(PLAIN + RELAYS + '=' + RELAY_VALUE + '\n')

    # MJOLNIR_PAGED_TREE: a tree with priv/call staged from a real artifact by `artifact.py stage
    # --record stage.json`, and _build/test compiled from it, so the page is in the module.
    @unittest.skipUnless(os.environ.get('MJOLNIR_PAGED_TREE'), 'MJOLNIR_PAGED_TREE not set')
    def test_release_compiled_with_the_verified_page_is_startable_and_matches_its_record(self):
        tree = Path(os.environ['MJOLNIR_PAGED_TREE'])
        stage = json.loads((tree / 'stage.json').read_text())
        for root in (self.old, self.new):
            for destination in (root / 'priv/call', self.packaged(root)):
                shutil.copytree(tree / 'priv/call', destination)
            shutil.copy(tree / 'stage.json', root / '.stage.json')
            release.seal_call_page(root, '.stage.json')
        expect = {'build_id': stage['build_id'], 'provenance_sha256': stage['provenance_sha256']}
        with patch.dict(os.environ, MJOLNIR_TEST_BUILD=str(tree / '_build/test')):
            guard = self.guard(ENABLED, expect=expect, complete=True)
            report = guard.reports[self.new]
            self.assertEqual((report['enabled'], report['startable'], report['complete'], report['applied']),
                             (True, True, True, True))
            self.assertEqual((report['page'], report['build_id']), ('ok', stage['build_id']))
            self.assertEqual((report['origin'], report['host'], report['port']), ('ok', 'call.example.test', 443))
            self.assertEqual((report['socket'], report['owner'], report['group']),
                             ('/run/mjolnir-call/ingress.sock', 0, 990))
            self.assertEqual(guard.records[self.new]['build_id'], stage['build_id'])
            # The same compiled page with a record for another build: the module decides, not the files.
            other = json.dumps({'build_id': OTHER_BUILD, 'files': []}).encode()
            (self.packaged(self.new) / 'manifest.json').write_bytes(other)
            record = json.loads((self.new / '.call-page.json').read_text())
            record.update(build_id=OTHER_BUILD, manifest_sha256=hashlib.sha256(other).hexdigest())
            (self.new / '.call-page.json').write_text(json.dumps(record))
            with self.assertRaisesRegex(release.Refusal, 'compiled into .* new is not the page its record names'):
                self.guard(ENABLED, complete=True)
            # A usable relay list is still required of the paged release.
            with self.assertRaisesRegex(release.Refusal, r'would NOT start .*\(page: ok, relays: invalid, ingress: ok\)'):
                self.guard(ENABLED.replace(RELAY_VALUE, 'https://127.1:443'))
        # The page-free build beside a perfectly good record and packaged manifest is refused.
        with self.assertRaisesRegex(release.Refusal, r'would NOT start .*page: absent'):
            self.guard(ENABLED, expect=expect, complete=True)

    def test_release_without_the_module_answers_contract_zero(self):
        empty = self.base / 'empty-build'
        (empty / 'lib/none/ebin').mkdir(parents=True)
        for name in ['elixir', 'eex', 'logger', 'jason']:
            source = TEST_BUILD / 'lib' / name
            if source.exists():
                (empty / 'lib' / name).symlink_to(source)
        with patch.dict(os.environ, MJOLNIR_TEST_BUILD=str(empty), MJOLNIR_TEST_SKIP_RUNTIME='1'):
            with self.assertRaisesRegex(release.Refusal, 'predates the packaged check'):
                self.guard(ENABLED)


class DeployProcedureTests(unittest.TestCase):
    def invoke(self, flags=(), failure='', call_state='disabled', call_env=None, probe='', mutate=''):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        base = Path(temporary.name)
        calls = base / 'calls'
        calls.write_text('')
        # Execute the real deploy.sh; fake only remote transport/commands.
        stub = '''#!/usr/bin/env python3
import json,os,sys,time
with open(os.environ['CALLS'],'a') as f:f.write(json.dumps([os.path.basename(sys.argv[0]),*sys.argv[1:]])+'\\n')
command=' '.join(sys.argv[1:])
fail=os.environ.get('FAIL','')
if (fail=='layout' and 'test -L /opt/mjolnir' in command) or (fail=='build' and 'scripts/build-release.sh' in command) or (fail=='activation' and 'scripts/cutover-release.sh' in command) or (fail=='native' and 'scripts/build-native.sh' in command) or (fail=='verify' and 'artifact.py stage .call-artifact' in command) or (fail=='gateway-check' and 'gateway check' in command):sys.exit(1)
if os.path.basename(sys.argv[0])=='git':print('0123456789ab')
if 'python3 - stage' in command:sys.stdin.read()
if 'python3 - call-state' in command:
    sys.stdin.read()
    probe=os.environ.get('PROBE','')
    if probe=='hang':time.sleep(30)
    if probe=='unreachable':sys.exit(255)
    if probe=='crash':sys.exit(1)
    if probe=='banner':print('Welcome to host')
    if probe=='reason':print('call origin state: line 3 of the settings file ...',file=sys.stderr)
    print(os.environ['CALL_STATE'])
if "mkdir '" in command and '/.call-artifact' in command and os.environ.get('MUTATE'):
    for name in os.listdir(os.environ['MUTATE']):
        with open(os.path.join(os.environ['MUTATE'],name),'w') as f:f.write('swapped after verification')
if '/.call-artifact/' in command and 'cat > ' in command:
    with open(os.environ['CALLS']+'.sent','ab') as f:f.write(sys.stdin.buffer.read())
'''
        for name in ['ssh', 'rsync', 'git']:
            path = base / name
            path.write_text(stub)
            path.chmod(0o755)
        env = dict(os.environ, PATH=str(base) + os.pathsep + os.environ['PATH'], CALLS=str(calls), FAIL=failure,
                   CALL_STATE=call_state, PROBE=probe, MUTATE=mutate)
        for name in ['MJOLNIR_CALL_ARTIFACT', 'MJOLNIR_CALL_ARTIFACT_SHA256', 'MJOLNIR_CALL_PROBE_TIMEOUT']:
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
        self.assertNotIn('Deploy stopped', result.stderr)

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
                for flags in [[], ['--agent'], ['--app-only'], ['--gateway', '--full'], ['--rootfs']]:
                    with self.subTest(env=env, flags=flags):
                        self.assert_untouched(*self.invoke(flags, call_state='enabled', call_env=env), message)

    def test_refused_or_unknown_state_refuses_before_staging(self):
        result, calls = self.invoke(call_state='refused', probe='reason')
        self.assert_untouched(result, calls, 'not safe to deploy onto')
        self.assertIn('line 3 of the settings file', result.stderr)  # The host's own reason is shown.
        self.assertIn('scripts/call-origin.sh', result.stderr)
        for state in ['', 'enabled-without-page', 'DISABLED', 'disabled extra']:
            with self.subTest(state=state):
                self.assert_untouched(*self.invoke(call_state=state), 'unexpected bytes')
        result, calls = self.invoke(probe='banner')
        self.assert_untouched(result, calls, 'a login banner on stdout?')
        self.assertNotIn('Welcome', result.stderr)  # What came back is counted, never echoed.

    def test_probe_is_bounded_and_says_which_way_it_failed(self):
        import time
        started = time.monotonic()
        result, calls = self.invoke(probe='hang', call_env={'MJOLNIR_CALL_PROBE_TIMEOUT': '1'})
        self.assertLess(time.monotonic() - started, 20)
        self.assert_untouched(result, calls, 'did not arrive within 1s')
        self.assert_untouched(*self.invoke(probe='unreachable'), 'ssh could not reach it')
        self.assert_untouched(*self.invoke(probe='crash'), 'failed on the host (exit 1)')
        probe = calls[1]
        self.assertIn('ConnectTimeout=20', probe)
        self.assertIn('BatchMode=yes', probe)

    def test_call_origin_off_builds_exactly_as_before(self):
        result, calls = self.invoke()
        self.assertEqual(result.returncode, 0, result.stderr)
        build = next(call[-1] for call in calls if 'scripts/build-release.sh' in call[-1])
        self.assertRegex(build, r"--unit='mjolnir-build-\S+' /bin/bash '\S+/scripts/build-release.sh' '\S+' '\S+'$")
        cutover = next(call[-1] for call in calls if 'scripts/cutover-release.sh' in call[-1])
        self.assertRegex(cutover, r"/bin/bash '\S+/scripts/cutover-release.sh' '\S+'$")
        self.assertNotIn('MJOLNIR_CALL', str(calls))
        self.assertNotIn('.call-artifact', str(calls))
        self.assertNotIn('expect-call', str(calls))

    def test_gateway_and_relay_only_deploys_do_not_ask_about_the_call_page(self):
        for flags in [['--gateway'], ['--relay']]:
            result, calls = self.invoke(flags, call_state='enabled')
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertNotIn('call-state', str(calls))

    def artifact_env(self):
        artifact = Path(os.environ['ARTIFACT_DIR'])
        digest = hashlib.sha256((artifact / 'provenance.json').read_bytes()).hexdigest()
        return artifact, digest, {'MJOLNIR_CALL_ARTIFACT': str(artifact), 'MJOLNIR_CALL_ARTIFACT_SHA256': digest}

    # ARTIFACT_DIR as in test_build_release_call_page.py: a real artifact for this tree's sources.
    @unittest.skipUnless(os.environ.get('ARTIFACT_DIR'), 'ARTIFACT_DIR not set')
    def test_verified_page_is_sent_and_required_by_the_build(self):
        artifact, digest, env = self.artifact_env()
        tar = next(artifact.glob('call-page-*.tar'))
        build_id = json.loads((artifact / 'provenance.json').read_text())['page']['build_id']
        for state in ['enabled', 'disabled']:  # disabled: the first rollout step, page before enabling
            with self.subTest(state=state):
                result, calls = self.invoke(['--agent', '--rootfs'], call_state=state, call_env=env)
                self.assertEqual(result.returncode, 0, result.stderr)
                commands = [' '.join(call) for call in calls]
                sync = next(i for i, call in enumerate(calls) if call[0] == 'rsync')
                sends = [i for i, c in enumerate(commands) if 'cat > ' in c and '.call-artifact' in c]
                verify = next(i for i, c in enumerate(commands) if 'artifact.py stage .call-artifact' in c)
                native = next(i for i, c in enumerate(commands) if 'build-native.sh' in c)
                rootfs = next(i for i, c in enumerate(commands) if 'build-rootfs-' in c)
                self.assertEqual(len(sends), 3)
                self.assertLess(sync, sends[0])
                # Finding 8: verified ON THE HOST before any native build or base image work.
                self.assertLess(sends[-1], verify)
                self.assertLess(verify, min(native, rootfs))
                self.assertIn('--expect-provenance-sha256 ' + digest, commands[verify])
                self.assertIn('check-page.py .call-verify/call --repo . --require', commands[verify])
                self.assertEqual(self.sent.read_bytes(), b''.join(
                    path.read_bytes() for path in [artifact / 'SHA256SUMS', artifact / 'provenance.json', tar]))
                build = next(c for c in commands if 'scripts/build-release.sh' in c)
                self.assertRegex(build, r"--setenv=MJOLNIR_CALL_ARTIFACT='/opt/mjolnir-releases/\S+/.call-artifact' "
                                        r"--setenv=MJOLNIR_CALL_ARTIFACT_SHA256=" + digest +
                                        r" --setenv=MJOLNIR_REQUIRE_CALL_PAGE=1 /bin/bash ")
                cutover = next(c for c in commands if 'scripts/cutover-release.sh' in c)
                self.assertTrue(cutover.endswith("' --expect-call-build %s --expect-call-provenance %s" % (build_id, digest)), cutover)
        env['MJOLNIR_CALL_ARTIFACT_SHA256'] = 'b' * 64
        self.assert_untouched(*self.invoke(call_state='enabled', call_env=env), 'not the expected artifact')

    @unittest.skipUnless(os.environ.get('ARTIFACT_DIR'), 'ARTIFACT_DIR not set')
    def test_what_is_sent_is_the_snapshot_that_was_verified(self):
        # Finding 6: the input directory changes after verification. Nothing from it is read again.
        artifact, digest, env = self.artifact_env()
        with tempfile.TemporaryDirectory() as temporary:
            mutable = Path(temporary) / 'artifact'
            shutil.copytree(artifact, mutable)
            env['MJOLNIR_CALL_ARTIFACT'] = str(mutable)
            result, calls = self.invoke(call_state='enabled', call_env=env, mutate=str(mutable))
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual((mutable / 'provenance.json').read_text(), 'swapped after verification')
        tar = next(artifact.glob('call-page-*.tar'))
        self.assertEqual(self.sent.read_bytes(), b''.join(
            path.read_bytes() for path in [artifact / 'SHA256SUMS', artifact / 'provenance.json', tar]))
        names = [re.search(r"\.call-artifact/([^']+)'", call[-1])[1] for call in calls if 'cat > ' in call[-1]]
        self.assertEqual(names, ['SHA256SUMS', 'provenance.json', tar.name])

    def test_archive_name_never_reaches_a_remote_shell_unconstrained(self):
        with tempfile.TemporaryDirectory() as temporary:
            for name in ["x'; touch /tmp/pwned; '.tar", 'call-page-0123456789abcdef.tar; id', '../call-page-0123456789abcdef.tar',
                         'call-page-0123456789abcdeF.tar', 'call-page-short.tar', 7]:
                with self.subTest(name=name):
                    artifact = Path(temporary) / 'artifact'
                    shutil.rmtree(artifact, ignore_errors=True)
                    artifact.mkdir()
                    (artifact / 'provenance.json').write_text(json.dumps({'archive': {'name': name}}))
                    (artifact / 'SHA256SUMS').write_text('')
                    env = {'MJOLNIR_CALL_ARTIFACT': str(artifact), 'MJOLNIR_CALL_ARTIFACT_SHA256': 'a' * 64}
                    result, calls = self.invoke(call_state='disabled', call_env=env)
                    self.assert_untouched(result, calls, 'names no call-page-<hex>.tar archive')
                    self.assertNotIn('pwned', str(calls))

    @unittest.skipUnless(os.environ.get('ARTIFACT_DIR'), 'ARTIFACT_DIR not set')
    def test_host_side_artifact_refusal_comes_before_base_image_work(self):
        _, _, env = self.artifact_env()
        result, calls = self.invoke(['--agent', '--rootfs'], failure='verify', call_state='enabled', call_env=env)
        self.assertNotEqual(result.returncode, 0)
        text = str(calls)
        for never in ['build-rootfs-', 'build-native.sh', 'build-release.sh', 'cutover-release.sh']:
            self.assertNotIn(never, text)
        self.assertIn('Live state is unchanged', result.stderr)
        self.assertIn('staged tree /opt/mjolnir-releases/', result.stderr)

    def test_refusal_messages_distinguish_staged_and_live_state(self):
        result, _ = self.invoke(failure='build')
        self.assertIn('Live state is unchanged', result.stderr)
        self.assertIn('Left on root@fixture: the staged tree', result.stderr)
        result, _ = self.invoke(['--rootfs'], failure='build')
        self.assertIn('@base/arch on root@fixture may have been REPLACED', result.stderr)
        result, _ = self.invoke(failure='activation')
        self.assertIn('Activation did not complete', result.stderr)
        self.assertIn('activation.json', result.stderr)

    def test_gateway_only_never_builds_or_activates_controller_or_sidecars(self):
        result, calls = self.invoke(['--gateway'])
        self.assertEqual(result.returncode, 0, result.stderr)
        text = str(calls)
        for unexpected in ['build-release.sh', 'cutover-release.sh', 'install-blob-door.sh', 'install-redis.sh']:
            self.assertNotIn(unexpected, text)
        self.assertIn("release_control.py' gateway deploy", ' '.join(' '.join(call) for call in calls))

    def test_gateway_is_installed_only_through_the_checked_path(self):
        # Finding 3: no unconditional install and restart, and no base-TOML-only syntax check.
        result, calls = self.invoke(['--gateway', '--full'])
        self.assertEqual(result.returncode, 0, result.stderr)
        commands = [' '.join(call) for call in calls]
        for never in ['systemctl restart mjolnir-gateway', 'install -m755', 'tomllib']:
            self.assertNotIn(never, str(commands))
        check = next(i for i, c in enumerate(commands) if "gateway check --binary '/opt/mjolnir-releases/" in c)
        cutover = next(i for i, c in enumerate(commands) if 'cutover-release.sh' in c)
        deploy = next(i for i, c in enumerate(commands) if re.search(
            r"release_control.py' gateway deploy '\S+/native/target/release/mjolnir-gateway' '\S+/systemd/mjolnir-gateway.service'", c))
        self.assertLess(check, cutover)  # The new binary judges the config before the controller changes.
        self.assertLess(cutover, deploy)
        result, calls = self.invoke(['--gateway', '--full'], failure='gateway-check')
        self.assertNotEqual(result.returncode, 0)
        for never in ['cutover-release.sh', 'gateway deploy', 'build-release.sh']:
            self.assertNotIn(never, str(calls))
        self.assertIn('Live state is unchanged', result.stderr)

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
        self.assertIn('gateway deploy', str(calls))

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
            self.assertNotIn('gateway deploy', str(calls))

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

    def test_cutover_passes_the_expectations_to_activation(self):
        with tempfile.TemporaryDirectory() as temporary:
            base = Path(temporary)
            (base / 'python3').write_text('#!/bin/sh\nprintf "%s\\n" "$@" > "$CUTOVER_ARGS"\n')
            (base / 'python3').chmod(0o755)
            env = dict(os.environ, PATH=str(base) + os.pathsep + os.environ['PATH'], CUTOVER_ARGS=str(base / 'args'))
            subprocess.run(['bash', str(REPO / 'scripts/cutover-release.sh'), '/opt/mjolnir-releases/x',
                            '--expect-call-build', BUILD, '--expect-call-provenance', PROVENANCE], env=env, check=True)
            self.assertEqual((base / 'args').read_text().split('\n')[1:-1],
                             ['activate', '/opt/mjolnir-releases/x', '--expect-call-build', BUILD,
                              '--expect-call-provenance', PROVENANCE])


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

    def test_seal_binds_the_record_to_the_packaged_page(self):
        with tempfile.TemporaryDirectory() as temporary:
            fixture = HostFixture('setUp')
            fixture.releases, fixture.env = Path(temporary).resolve(), Path(temporary) / 'env'
            root = fixture.make_release('sealed', build=BUILD)
            record = json.loads((root / '.call-page.json').read_text())
            self.assertEqual((record['schema'], record['build_id'], record['provenance_sha256'], record['files']),
                             ('mjolnir-call-page-record/1', BUILD, PROVENANCE, 2))
            self.assertEqual(release.packaged_call_page(root)['build_id'], BUILD)
            stage = {'build_id': BUILD, 'provenance_sha256': PROVENANCE, 'archive_sha256': 'e' * 64,
                     'archive_name': 'call-page-%s.tar' % BUILD,
                     'manifest_sha256': hashlib.sha256((root / 'priv/call/manifest.json').read_bytes()).hexdigest()}

            def seal(change=None, **fields):
                (root / '.call-page.json').unlink(missing_ok=True)
                (root / '.stage.json').write_text(json.dumps(dict(stage, **fields)))
                packaged = fixture.packaged(root)
                shutil.rmtree(packaged)
                shutil.copytree(root / 'priv/call', packaged)
                if change:
                    change(packaged)
                return release.seal_call_page(root, '.stage.json')

            seal()
            for why, change, fields in [
                    ('a packaged file differs', lambda p: (p / 'index.html').write_text('other'), {}),
                    ('a packaged file is extra', lambda p: (p / 'extra.js').write_text('x'), {}),
                    ('a packaged file is missing', lambda p: (p / 'index.html').unlink(), {}),
                    ('a packaged file is a link', lambda p: ((p / 'index.html').unlink(), (p / 'index.html').symlink_to('/etc/hosts')), {}),
                    ('the manifest is not the verified one', None, {'manifest_sha256': 'f' * 64}),
                    ('the archive name is unsafe', None, {'archive_name': "x'; id; '.tar"}),
                    ('the build id is unsafe', None, {'build_id': '../../etc'})]:
                with self.subTest(why=why), self.assertRaises(release.Refusal):
                    seal(change, **fields)
                self.assertFalse((root / '.call-page.json').exists())


if __name__ == '__main__':
    unittest.main()
