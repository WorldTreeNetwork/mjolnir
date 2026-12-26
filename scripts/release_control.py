#!/usr/bin/env python3
"""Stage and activate versioned Mjolnir trees. Host-only, Python standard library."""
import argparse
import concurrent.futures
import contextlib
import fcntl
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import shutil
import socket
import stat
import subprocess
import sys
import time

# Version of the guards in this file. A verified activation keeps a copy of the newest helper it
# has seen (install_guard), so a manual rollback is never run by a helper without them.
GUARD_VERSION = 2


class UnixHTTP(http.client.HTTPConnection):
    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(self.timeout)
        self.sock.connect('/run/mjolnir/operator.sock')


def run(args, timeout=90):
    result = subprocess.run(args, capture_output=True, text=True, timeout=timeout)
    if result.returncode:
        # Environment files and RPC output can contain credentials.
        raise RuntimeError('Command failed: ' + args[0])
    return result.stdout


def atomic_link(link, target):
    tmp = link.with_name(link.name + '.next-' + str(os.getpid()))
    try:
        tmp.symlink_to(target)
        os.replace(tmp, link)
    finally:
        tmp.unlink(missing_ok=True)


@contextlib.contextmanager
def activation_lock(directory):
    with (directory / 'activation.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield


# One cargo target directory per native kind. It lives outside every release
# tree (default /var/cache/mjolnir-cargo, override MJOLNIR_CARGO_CACHE).
# Deleting it only makes the next native build cold. It is not hardlinked
# into an active or previous release, so rollback binaries stay put.
NATIVE_KINDS = ('agent', 'blob', 'aie', 'gateway', 'relay')


def cargo_cache_dir(kind, root=None):
    if kind not in NATIVE_KINDS:
        raise ValueError('Unknown native build kind')
    base = Path(root) if root is not None else Path(os.environ.get('MJOLNIR_CARGO_CACHE', '/var/cache/mjolnir-cargo'))
    path = base / kind
    path.mkdir(parents=True, exist_ok=True)
    return path.resolve()


def install_release_file(source, destination):
    """Copy one built binary into a release. Never hardlink mutable build output."""
    source = Path(source)
    destination = Path(destination)
    if not source.is_file():
        raise FileNotFoundError(str(source))
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source, destination)
    if destination.stat().st_ino == source.stat().st_ino:
        destination.unlink()
        raise RuntimeError('Refusing to hardlink build output into a release')
    return destination


def stage(releases, active, name):
    if not re.fullmatch(r'[a-zA-Z0-9][a-zA-Z0-9._-]{0,100}', name):
        raise ValueError('Invalid release name')
    releases.mkdir(parents=True, exist_ok=True)
    destination = releases / name
    destination.mkdir(mode=0o700)  # Never reuse a published or partial tree.
    if active.exists():
        active = active.resolve(strict=True)
        # Copies, never hardlinks: compilation must not mutate the active release.
        for part in ['bin', 'deps', '_build']:
            source = active / part
            if source.exists():
                shutil.copytree(source, destination / part, symlinks=True)
        # Copy installed Rust executables only. Dependency and object caches stay
        # in the external cargo cache; hardlinking them here would let a later
        # build mutate the active release.
        native = active / 'native'
        for pattern in ['target/release/*', 'target/*/release/*',
                        '*/target/release/*', '*/target/*/release/*']:
            for target in native.glob(pattern):
                if target.is_file() and os.access(target, os.X_OK):
                    dest = destination / target.relative_to(active)
                    dest.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy2(target, dest)
    return destination


ENV_FILE = Path('/etc/mjolnir/env')
UNIT_FILE = Path('/etc/systemd/system/mjolnir.service')
RELEASE_BIN = '_build/prod/rel/mjolnir/bin/mjolnir'
CALL_RUNBOOK = 'docs/runbooks/call-page-ingress.md'
CALL_TOOL = 'scripts/call-origin.sh'
CALL_PREFIX = 'MJOLNIR_CALL_'
# Every call variable config/runtime.exs reads, in the order Mjolnir.CallPage.Preflight hashes them.
CALL_VARS = ('MJOLNIR_CALL_INGRESS_PEERS', 'MJOLNIR_CALL_ORIGIN', 'MJOLNIR_CALL_RELAYS',
             'MJOLNIR_CALL_TLS_INGRESS_GROUP', 'MJOLNIR_CALL_TLS_INGRESS_OWNER',
             'MJOLNIR_CALL_TLS_INGRESS_SOCKET')
CALL_VALUE = r'[A-Za-z0-9._:/,-]*'
CALL_LINE = re.compile(r'(' + CALL_PREFIX + r'[A-Z0-9_]+)=(' + CALL_VALUE + r')')
UNTOUCHED = 'Refused before cutover: the running controller, its unit and the active link are untouched.'
USE_TOOL = 'Change call settings only with ' + CALL_TOOL + ' (check, enable, disable); see ' + CALL_RUNBOOK + '.'


class Refusal(ValueError):
    """Refused before anything was changed. The text never holds a setting's value."""


class Indeterminate(Refusal):
    """The call origin state could not be established. Never read as "disabled"."""


class CallSettings:
    """The call variables one settings file gives the controller."""

    def __init__(self, values, mentioned):
        self.values = values
        self.mentioned = mentioned

    @property
    def enabled(self):
        # The test Mjolnir.CallPage.enabled?/0 applies at startup.
        return any(self.values.get(name) for name in ('MJOLNIR_CALL_ORIGIN', 'MJOLNIR_CALL_TLS_INGRESS_SOCKET'))

    def digest(self):
        # Mjolnir.CallPage.Preflight computes the same over the environment it really received.
        return digest_call_environment(self.values)


def digest_call_environment(values):
    text = ''.join(name + '=' + values[name] + '\n' for name in CALL_VARS if values.get(name))
    return hashlib.sha256(text.encode()).hexdigest()


def line_is_closed(line):
    """Does systemd finish reading this line at its end, whatever it holds?

    systemd continues past a newline after a backslash (in a value, and before v254 in a
    comment) and inside quotes. Then the next physical line is not what it looks like. A line
    that ends in a backslash or leaves a quote open is not closed. This errs towards "no".
    """
    if line.endswith('\\'):
        return False
    if line.lstrip(' \t')[:1] in ('#', ';'):
        return True
    quote, index = None, 0
    while index < len(line):
        char = line[index]
        if quote is None:
            if char == '\\':
                index += 1
            elif char in '\'"':
                quote = char
        elif char == quote:
            quote = None
        elif char == '\\' and quote == '"':
            index += 1
        index += 1
    return quote is None


def split_lines(text):
    # systemd ends a line at \n and at \r.
    return re.split(r'\r\n|\r|\n', text)


def parse_call_settings(data):
    """The call variables in a settings file, or Indeterminate. Never a guess.

    If the bytes MJOLNIR_CALL_ are nowhere in the file, no reading of it can produce such a
    variable: off. Otherwise every line of the file must be closed (line_is_closed), so each
    physical line is one logical line, and every line that mentions a call variable must be
    exactly NAME=value: a known name, at most once, no spaces, quotes, export, comment or
    continuation. Anything else is indeterminate.
    """
    if CALL_PREFIX.encode() not in data:
        return CallSettings({}, False)
    try:
        text = data.decode('utf-8')
    except UnicodeDecodeError:
        raise Indeterminate('the settings file is not UTF-8') from None
    if '\0' in text:
        raise Indeterminate('the settings file contains a NUL byte')
    lines = split_lines(text)
    for number, line in enumerate(lines, 1):
        if not line_is_closed(line):
            raise Indeterminate('line %d of the settings file ends in a backslash or leaves a quote open, so the '
                                'lines after it cannot be read with certainty' % number)
    values = {}
    for number, line in enumerate(lines, 1):
        if CALL_PREFIX not in line:
            continue
        match = CALL_LINE.fullmatch(line)
        if not match:
            raise Indeterminate('line %d of the settings file mentions a %s variable in an unsupported form. '
                                'Supported: NAME=value alone on a line, with no spaces, quotes, export or comment'
                                % (number, CALL_PREFIX))
        name, value = match.groups()
        if name not in CALL_VARS:
            raise Indeterminate('line %d of the settings file sets an unknown %s variable' % (number, CALL_PREFIX))
        if name in values:
            raise Indeterminate('line %d of the settings file sets %s a second time' % (number, name))
        values[name] = value
    return CallSettings(values, True)


def read_settings(path, follow=True):
    """Bytes of a settings file. Missing, unreadable or not a regular file is indeterminate."""
    path = Path(path)
    try:
        status = path.stat() if follow else path.lstat()
        if not stat.S_ISREG(status.st_mode):
            raise Indeterminate('%s is not a regular file' % path)
        return path.read_bytes()
    except FileNotFoundError:
        raise Indeterminate('%s is missing. The unit requires it, so the controller could not start' % path) from None
    except OSError as error:
        raise Indeterminate('%s cannot be read (%s)' % (path, type(error).__name__)) from None


def without_call_lines(data):
    """The file without any line that mentions a call variable. Every other byte is kept."""
    try:
        text = data.decode('utf-8')
    except UnicodeDecodeError:
        raise Indeterminate('the settings file is not UTF-8') from None
    kept = []
    for number, line in enumerate(re.findall(r'[^\r\n]*(?:\r\n|\r|\n)|[^\r\n]+', text), 1):
        if not line_is_closed(line.rstrip('\r\n')):
            raise Indeterminate('line %d of the settings file ends in a backslash or leaves a quote open. Make that '
                                'line a plain NAME=value by hand (it is not a call setting), then run this again'
                                % number)
        if CALL_PREFIX not in line:
            kept.append(line)
    return ''.join(kept).encode()


def with_call_lines(data, values):
    """without_call_lines(data) followed by one supported line per non-empty call variable."""
    for name, value in values.items():
        if name not in CALL_VARS or not re.fullmatch(CALL_VALUE, value):
            raise Refusal('%s holds a character that is not supported in the settings file '
                          '(letters, digits and . _ : / , - only; separate relays with a comma)' % name)
    base = without_call_lines(data)
    if base and not base.endswith((b'\n', b'\r')):
        base += b'\n'
    return base + ''.join(name + '=' + values[name] + '\n' for name in CALL_VARS if values.get(name)).encode()


SHOW_PROPERTIES = ('LoadState', 'FragmentPath', 'DropInPaths', 'Environment', 'EnvironmentFiles',
                   'PassEnvironment', 'UnsetEnvironment', 'RuntimeDirectory', 'MainPID')


def parse_show(text):
    """`systemctl show` output as {property: [value, ...]}; a property can repeat."""
    properties = {}
    for line in text.splitlines():
        key, separator, value = line.partition('=')
        if separator:
            properties.setdefault(key, []).append(value)
    return properties


def environment_files(properties):
    """[(path, optional)] from systemd's EnvironmentFiles, in load order."""
    files = []
    for entry in properties.get('EnvironmentFiles', []):
        if not entry:
            continue
        match = re.fullmatch(r'(/.*) \(ignore_errors=(yes|no)\)', entry)
        if not match:
            raise Indeterminate("systemd's list of the mjolnir unit's environment files could not be read")
        files.append((match[1], match[2] == 'yes'))
    return files


def require_single_source(properties, env_file, settings, read):
    """Refuse unless the settings file is the only place a call variable can come from.

    `properties` is the unit's effective configuration from systemd, so drop-ins are in it.
    Environment=, PassEnvironment= and UnsetEnvironment= may not name a call variable, and no
    other EnvironmentFile, drop-in or unit file may mention one.
    """
    if properties.get('LoadState') != ['loaded']:
        raise Indeterminate('systemd does not report the mjolnir unit as loaded')
    for key in ('Environment', 'PassEnvironment', 'UnsetEnvironment'):
        if any(CALL_PREFIX in value for value in properties.get(key, [])):
            raise Indeterminate('the mjolnir unit names a %s variable in %s=. Set call variables only in %s'
                                % (CALL_PREFIX, key, env_file))
    files = environment_files(properties)
    if settings.mentioned and str(env_file) not in [path for path, _ in files]:
        raise Indeterminate('%s holds call settings but the mjolnir unit does not load it' % env_file)
    others = [(path, optional, False) for path, optional in files if path != str(env_file)]
    others += [(path, False, True) for key in ('DropInPaths', 'FragmentPath')
               for value in properties.get(key, []) for path in value.split()]
    for path, optional, unit_syntax in others:
        try:
            data = read(path)
        except FileNotFoundError:
            if optional:
                continue
            raise Indeterminate('%s, which the mjolnir unit uses, is missing' % path) from None
        except OSError as error:
            raise Indeterminate('%s, which the mjolnir unit uses, cannot be read (%s)'
                                % (path, type(error).__name__)) from None
        if unit_mentions_call(data) if unit_syntax else CALL_PREFIX.encode() in data:
            raise Indeterminate('%s mentions a %s variable. Set call variables only in %s'
                                % (path, CALL_PREFIX, env_file))


def unit_mentions_call(data):
    """A call variable outside the comments of a unit file. (A unit comment never continues.)"""
    text = data.decode(errors='replace') if isinstance(data, bytes) else data
    return any(CALL_PREFIX in line for line in text.splitlines() if line.lstrip()[:1] not in ('#', ';'))


def unit_file_directives(text, key):
    """Words of every `key=` line in a unit file, in order; an empty assignment resets the list."""
    words = []
    for line in text.splitlines():
        name, separator, value = line.strip().partition('=')
        if separator and name == key:
            words = words + value.split() if value.strip() else []
    return words


def read_tree_file(root, relative, limit=4_000_000):
    """A regular file below `root`, following no symbolic link at any component."""
    path = Path(root)
    parts = Path(relative).parts
    try:
        for index, part in enumerate(parts):
            path = path / part
            status = path.lstat()
            last = index == len(parts) - 1
            if not (stat.S_ISREG(status.st_mode) if last else stat.S_ISDIR(status.st_mode)):
                raise Refusal('%s is not a real %s' % (path, 'file' if last else 'directory'))
        descriptor = os.open(path, os.O_RDONLY | getattr(os, 'O_NOFOLLOW', 0))
        with os.fdopen(descriptor, 'rb') as handle:
            data = handle.read(limit + 1)
    except OSError as error:
        raise Refusal('%s cannot be read (%s)' % (Path(root) / relative, type(error).__name__)) from None
    if len(data) > limit:
        raise Refusal('%s is too large' % path)
    return data


def require_shipped_unit(release, env_file, settings):
    """The unit a release installs must keep the single-source contract too. Returns its text."""
    try:
        text = read_tree_file(release, 'systemd/mjolnir.service').decode()
    except (Refusal, UnicodeDecodeError):
        raise Indeterminate('%s has no readable systemd/mjolnir.service' % release.name) from None
    if unit_mentions_call(text):
        raise Indeterminate('the unit in %s mentions a %s variable' % (release.name, CALL_PREFIX))
    files = unit_file_directives(text, 'EnvironmentFile')
    if settings.mentioned and str(env_file) not in files:
        raise Indeterminate('the unit in %s does not load %s as a required EnvironmentFile' % (release.name, env_file))
    if settings.mentioned and any(item.lstrip('-') != str(env_file) for item in files):
        raise Indeterminate('the unit in %s loads an environment file other than %s' % (release.name, env_file))
    return text


CALL_RECORD = '.call-page.json'
CALL_RECORD_SCHEMA = 'mjolnir-call-page-record/1'
HEX64 = re.compile(r'[0-9a-f]{64}')
BUILD_ID = re.compile(r'[0-9a-f]{16,64}')
ARCHIVE_NAME = re.compile(r'call-page-[0-9a-f]{16,64}\.tar')
RECORD_KEYS = [('build_id', BUILD_ID), ('provenance_sha256', HEX64), ('manifest_sha256', HEX64)]


def tree_contents(root):
    """{relative path: sha256} of a directory of regular files. A link or special file refuses."""
    found = {}
    for directory, names, files in os.walk(root):
        for name in names + files:
            path = Path(directory) / name
            status = path.lstat()
            if stat.S_ISREG(status.st_mode):
                found[str(path.relative_to(root))] = hashlib.sha256(path.read_bytes()).hexdigest()
            elif not stat.S_ISDIR(status.st_mode):
                raise Refusal('%s is neither a regular file nor a directory' % path)
    return found


def packaged_page_dir(release):
    libraries = release / '_build/prod/rel/mjolnir/lib'
    try:
        found = sorted(entry.name for entry in libraries.iterdir()
                       if re.fullmatch(r'mjolnir-[0-9][A-Za-z0-9.+-]*', entry.name))
    except OSError:
        found = []
    if len(found) != 1:
        raise Refusal('%s does not hold exactly one packaged mjolnir application' % release.name)
    return Path('_build/prod/rel/mjolnir/lib') / found[0] / 'priv/call'


def seal_call_page(root, stage_record):
    """build-release.sh, after `mix release`: write the release's call page record.

    The packaged page must be, file for file, the page that was verified and staged into
    priv/call before the compile, and its manifest must be the one artifact.py verified. The
    record is what activation later compares the compiled-in page with.
    """
    root = Path(root).resolve(strict=True)
    try:
        staged = json.loads(read_tree_file(root, stage_record))
    except ValueError:
        raise Refusal('the staging record is not JSON') from None
    for key, pattern in RECORD_KEYS + [('archive_sha256', HEX64), ('archive_name', ARCHIVE_NAME)]:
        if not isinstance(staged, dict) or not isinstance(staged.get(key), str) or not pattern.fullmatch(staged[key]):
            raise Refusal('the staging record has no valid ' + key)
    packaged = packaged_page_dir(root)
    read_tree_file(root, packaged / 'manifest.json')  # Every component on the way is a real directory.
    read_tree_file(root, 'priv/call/manifest.json')
    source, copy = tree_contents(root / 'priv/call'), tree_contents(root / packaged)
    if not source or source != copy:
        raise Refusal('the packaged call page is not the verified page that was staged before the compile')
    if copy.get('manifest.json') != staged['manifest_sha256']:
        raise Refusal("the packaged manifest is not the verified artifact's manifest")
    record = {'schema': CALL_RECORD_SCHEMA, 'files': len(copy),
              **{key: staged[key] for key in ('build_id', 'provenance_sha256', 'manifest_sha256', 'archive_sha256')}}
    temporary = root / (CALL_RECORD + '.tmp')
    temporary.write_text(json.dumps(record, indent=2, sort_keys=True) + '\n')
    os.replace(temporary, root / CALL_RECORD)
    return record


def packaged_call_page(release):
    """The page a release was packaged with: its record, checked against the packaged manifest.

    A manifest alone proves nothing (an empty or stray file would pass), so this needs the
    record seal_call_page wrote from verified inputs, a non-empty packaged manifest with that
    sha256 and build id, and no symbolic link anywhere on the way. What the release actually
    serves is the compiled-in copy; require_release compares that build id with this record.
    """
    try:
        record = json.loads(read_tree_file(release, CALL_RECORD))
    except Refusal:
        raise Refusal('%s has no call page record (%s): it was not built with a verified call page'
                      % (release.name, CALL_RECORD)) from None
    except ValueError:
        raise Refusal('the call page record of %s is not JSON' % release.name) from None
    if not isinstance(record, dict) or record.get('schema') != CALL_RECORD_SCHEMA or \
            not all(isinstance(record.get(key), str) and pattern.fullmatch(record[key]) for key, pattern in RECORD_KEYS):
        raise Refusal('the call page record of %s is not valid' % release.name)
    manifest = read_tree_file(release, packaged_page_dir(release) / 'manifest.json')
    if not manifest or hashlib.sha256(manifest).hexdigest() != record['manifest_sha256']:
        raise Refusal('the packaged call page manifest of %s is empty or is not the recorded one' % release.name)
    try:
        build = json.loads(manifest).get('build_id')
    except (ValueError, AttributeError):
        build = None
    if build != record['build_id']:
        raise Refusal('the packaged call page manifest of %s names another build than its record' % release.name)
    return record


def require_expected_page(release, record, expect):
    for key, label in [('build_id', 'build id'), ('provenance_sha256', 'provenance digest')]:
        if expect and expect.get(key) and record[key] != expect[key]:
            raise Refusal('the call page in %s does not have the expected %s' % (release.name, label))


PREFLIGHT_MARKER = 'MJOLNIR_CALL_PREFLIGHT '
# Evaluated by a release's own `bin/mjolnir eval`, which starts nothing. A release from before
# Mjolnir.CallPage.Preflight answers contract 0: it cannot say, and is refused with calls on.
PREFLIGHT_EXPRESSION = """Application.load(:mjolnir)

if Code.ensure_loaded?(Mjolnir.CallPage.Preflight) and
     function_exported?(Mjolnir.CallPage.Preflight, :print, 0) do
  Mjolnir.CallPage.Preflight.print()
else
  IO.puts("MJOLNIR_CALL_PREFLIGHT " <> ~s({"contract":0}))
end
"""


def parse_preflight(output):
    lines = [line[len(PREFLIGHT_MARKER):] for line in output.splitlines() if line.startswith(PREFLIGHT_MARKER)]
    if len(lines) != 1:
        raise Indeterminate('the release did not answer the call settings check')
    try:
        report = json.loads(lines[0])
    except ValueError:
        report = None
    if not isinstance(report, dict) or not isinstance(report.get('contract'), int):
        raise Indeterminate('the release gave an unreadable answer to the call settings check')
    return report


def status_word(value):
    return value if isinstance(value, str) and re.fullmatch(r'[a-z_:-]{1,48}', value) else 'unknown'


TARGET_CANDIDATE = 'the release to activate'
TARGET_ROLLBACK = 'the running release, which an automatic rollback returns to,'
TARGET_ACTIVE = 'the running release'


def require_release(role, release, report, settings, runtime_directories, expect=None, complete=False):
    """Would `release` start, and serve what it should, with `settings`? Raise Refusal if not.

    `report` is that release's own answer (Mjolnir.CallPage.Preflight), produced with the
    environment the unit would give it.
    """
    name = '%s %s' % (role, release.name)
    if report['contract'] < 1:
        raise Refusal('%s cannot say whether it would start with these call settings: it predates the packaged '
                      'check. With call settings present, every activation target needs a release that has it' % name)
    if report.get('applied') is not True:
        raise Indeterminate('%s did not load its settings when asked' % name)
    if report.get('settings_sha256') != settings.digest() or report.get('enabled') is not settings.enabled:
        raise Indeterminate('%s received call settings that differ from what the settings file states: systemd read '
                            'the file differently, or another source sets a call variable' % name)
    if report.get('startable') is not True:
        raise Refusal('%s would NOT start with these call settings (page: %s, relays: %s, ingress: %s)'
                      % (name, status_word(report.get('page')), status_word(report.get('relays')),
                         status_word(report.get('ingress'))))
    if not settings.enabled:
        return None
    if complete and report.get('complete') is not True:
        raise Refusal('%s would start, but the call origin would not be usable (origin: %s, page: %s, relays: %s, '
                      'ingress: %s, trusted-proxy peers: %s)'
                      % (name, status_word(report.get('origin')), status_word(report.get('page')),
                         status_word(report.get('relays')), status_word(report.get('ingress')),
                         status_word(report.get('peers'))))
    record = packaged_call_page(release)
    if report.get('page') != 'ok' or report.get('build_id') != record['build_id']:
        raise Refusal('the call page compiled into %s is not the page its record names' % name)
    require_expected_page(release, record, expect)
    if report.get('socket'):
        directory = Path(str(report['socket'])).parent
        if directory.parent != Path('/run') or directory.name == 'mjolnir' or directory.name not in runtime_directories:
            raise Refusal('the unit for %s does not provide %s (RuntimeDirectory=), which the call ingress socket '
                          'needs' % (name, directory))
    return record


class CallGuard:
    """What the guard established: the settings, the exact inputs checked, and each release's answer."""

    def __init__(self, settings, data, show, reports, records):
        self.settings, self.data, self.show, self.reports, self.records = settings, data, show, reports, records


def guard_call_settings(host, state, targets, data=None, expect=None, complete=False):
    """Establish the call origin state and prove every target release starts with it.

    `targets` is [(role, release, unit)]: unit is 'shipped' when activating the release installs
    its own unit file, 'installed' when the unit on the host stays. `data` is a proposed settings
    file; without it the live file is read and must agree with the running controller. Raises
    Refusal or Indeterminate before anything is changed. With no mention of a call variable
    anywhere, nothing is executed: off is what every release starts with.
    """
    proposed = data is not None
    if data is None:
        data = host.settings_bytes()
    settings = parse_call_settings(data)
    try:
        show = host.unit_show()
    except (RuntimeError, OSError, subprocess.TimeoutExpired):
        raise Indeterminate('systemd could not be asked for the configuration of the mjolnir unit') from None
    properties = parse_show(show)
    require_single_source(properties, host.env_file, settings, host.read_source)
    shipped = {release: require_shipped_unit(release, host.env_file, settings)
               for _, release, unit in targets if unit == 'shipped'}
    running = host.process_call_environment(properties)
    if running is not None and not proposed and digest_call_environment(running) != settings.digest():
        raise Indeterminate('the running controller was started with call settings that differ from %s: the file was '
                            'edited by hand since. %s' % (host.env_file, USE_TOOL))
    reports, records = {}, {}
    if settings.mentioned:
        # The exact bytes that were parsed, so nothing can change between the reading and the
        # release's own check. A copy of every secret in the file: removed as soon as it is used.
        checked = state / 'env.checked'
        descriptor = os.open(checked, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        try:
            with os.fdopen(descriptor, 'wb') as handle:
                handle.write(data)
            files = [str(checked) if path == str(host.env_file) else ('-' if optional else '') + path
                     for path, optional in environment_files(properties)]
            for role, release, unit in targets:
                reports[release] = host.preflight(release, files, properties.get('Environment', []))
                directories = (unit_file_directives(shipped[release], 'RuntimeDirectory') if unit == 'shipped'
                               else ' '.join(properties.get('RuntimeDirectory', [])).split())
                records[release] = require_release(role, release, reports[release], settings, directories,
                                                   None if role == TARGET_ROLLBACK else expect, complete)
        finally:
            checked.unlink(missing_ok=True)
    return CallGuard(settings, data, show, reports, records)


def require_unchanged(host, guard):
    """Immediately before the switch: the inputs that were checked are still the inputs."""
    if host.settings_bytes() != guard.data or host.unit_show() != guard.show:
        raise Refusal('%s or the mjolnir unit changed while this activation was preparing. %s' % (host.env_file, UNTOUCHED))


class Host:
    env_file = ENV_FILE

    def __init__(self, state, active):
        self.state = state
        self.active = active

    # --- Call settings: what is configured, from every place systemd can take it. ---

    def settings_bytes(self):
        return read_settings(self.env_file)

    def unit_show(self):
        return run(['systemctl', 'show', 'mjolnir', *['--property=' + name for name in SHOW_PROPERTIES]], timeout=20)

    def read_source(self, path):
        return Path(path).read_bytes()

    def process_call_environment(self, properties):
        """Call variables of the running controller process, or None when none is running."""
        pid = (properties.get('MainPID') or ['0'])[0]
        if not pid.isdigit() or pid == '0':
            return None
        try:
            raw = Path('/proc/' + pid + '/environ').read_bytes()
        except FileNotFoundError:
            return None  # Exited between the two reads.
        except OSError as error:
            raise Indeterminate('the environment of the running controller cannot be read (%s)'
                                % type(error).__name__) from None
        pairs = (item.split('=', 1) for item in raw.decode(errors='replace').split('\0') if '=' in item)
        return {name: value for name, value in pairs if name in CALL_VARS}

    def preflight_command(self, release, environment_files, environment=()):
        """The transient unit that asks `release` whether it would start.

        systemd reads the environment files itself, exactly as it does for the service, and the
        unit's own Environment= lines are passed on. `bin/mjolnir eval` loads configuration
        (config/runtime.exs) and starts no application. The launcher's scratch copy of the
        evaluated configuration goes to a private directory that is deleted afterwards.
        """
        binary = release / RELEASE_BIN
        if not binary.is_file() or not os.access(binary, os.X_OK):
            raise Indeterminate('%s is not a built release' % release.name)
        check = self.state / 'call-preflight.exs'
        check.write_text(PREFLIGHT_EXPRESSION)
        unit = 'mjolnir-call-preflight-%d-%d' % (os.getpid(), time.monotonic_ns())
        return ['systemd-run', '--quiet', '--wait', '--pipe', '--collect', '--unit=' + unit,
                '--property=User=root', '--property=UnsetEnvironment=RELEASE_ROOT', '--property=RuntimeMaxSec=90',
                *['--property=Environment=' + value for value in environment if value],
                *['--property=EnvironmentFile=' + path for path in environment_files],
                '/usr/bin/env', 'RELEASE_TMP=' + str(self.state / 'preflight-tmp'),
                str(binary), 'eval', 'Code.eval_file(' + json.dumps(str(check)) + ')']

    def preflight(self, release, environment_files, environment=()):
        """Ask `release` itself whether it would start with these environment files."""
        command = self.preflight_command(release, environment_files, environment)
        try:
            result = subprocess.run(command, capture_output=True, text=True, timeout=120)
        except (OSError, subprocess.TimeoutExpired) as error:
            raise Indeterminate('%s could not be asked about the call settings (%s)'
                                % (release.name, type(error).__name__)) from None
        finally:
            shutil.rmtree(self.state / 'preflight-tmp', ignore_errors=True)  # Evaluated configuration.
        if result.returncode:
            raise Indeterminate('%s failed while loading its settings (exit %d): it may not start with them'
                                % (release.name, result.returncode))
        return parse_preflight(result.stdout)

    def install_settings(self, data):
        """Replace the settings file atomically, keeping its mode and owner."""
        current = self.env_file.lstat()
        if not stat.S_ISREG(current.st_mode):
            raise Refusal('%s is not a regular file' % self.env_file)
        temporary = self.env_file.with_name(self.env_file.name + '.next-' + str(os.getpid()))
        descriptor = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        try:
            with os.fdopen(descriptor, 'wb') as handle:
                handle.write(data)
                handle.flush()
                os.fsync(handle.fileno())
            os.chmod(temporary, stat.S_IMODE(current.st_mode))
            os.chown(temporary, current.st_uid, current.st_gid)
            os.replace(temporary, self.env_file)
        finally:
            temporary.unlink(missing_ok=True)

    def ingress(self, report):
        """The ingress socket answers the gateway's identity with the page."""
        path, group = str(report['socket']), int(report['group'])
        for target, kind, mode in [(os.path.dirname(path), stat.S_ISDIR, 0o750), (path, stat.S_ISSOCK, 0o660)]:
            status = os.lstat(target)
            if not kind(status.st_mode) or stat.S_IMODE(status.st_mode) != mode or \
                    (status.st_uid, status.st_gid) != (int(report['owner']), group):
                raise RuntimeError('Call ingress custody is not sealed: ' + target)
        authority = report['host'] if report['port'] == 443 else '%s:%d' % (report['host'], report['port'])
        probe = ('import socket,sys\ns=socket.socket(socket.AF_UNIX);s.settimeout(8);s.connect(sys.argv[1])\n'
                 's.sendall(("GET /call HTTP/1.1\\r\\nHost: "+sys.argv[2]+"\\r\\nConnection: close\\r\\n\\r\\n").encode())\n'
                 'print(s.recv(64).decode("latin-1").split("\\r\\n")[0])')
        user = run(['systemctl', 'show', 'mjolnir-gateway', '--property=User', '--value'], timeout=10).strip() or 'mjolnir'
        answer = run(['setpriv', '--reuid=' + user, '--regid=' + str(group), '--clear-groups',
                      'python3', '-I', '-c', probe, path, authority], timeout=20)
        if not answer.startswith('HTTP/1.1 200'):
            raise RuntimeError('Call ingress did not serve the page to the gateway identity')

    def call_ready(self, stamp, before, guard, former_socket):
        """Real health after a settings change: controller, database, guests, and the call surface."""
        if before is not None:
            self.ready(stamp, before, self.active.resolve(strict=True))
        else:
            if self.health() != stamp:
                raise RuntimeError('Release health mismatch')
            self.database()
        running = self.process_call_environment(parse_show(self.unit_show()))
        if running is None or digest_call_environment(running) != guard.settings.digest():
            raise RuntimeError('The running controller does not have the installed call settings')
        report = guard.reports.get(self.active.resolve(strict=True)) or {}
        if guard.settings.enabled and report.get('socket'):
            self.ingress(report)
        serving = report.get('socket') if guard.settings.enabled else None
        for path in {former_socket, '/run/mjolnir-call/ingress.sock'} - {serving, None}:
            if self.socket_present(path):
                raise RuntimeError('A call ingress socket is still present: ' + path)

    def database(self):
        run(['pg_isready', '-h', '10.200.0.1', '-p', '5432'], timeout=10)

    def socket_present(self, path):
        return os.path.lexists(path)

    def wait_call_ready(self, stamp, before, guard, former_socket):
        deadline = time.monotonic() + 300
        error = None
        for _ in range(24):
            try:
                self.call_ready(stamp, before, guard, former_socket)
                return
            except Exception as exc:
                error = exc
                if time.monotonic() >= deadline:
                    break
                time.sleep(3)
        raise RuntimeError('Controller did not become healthy (%s: %s)'
                           % (type(error).__name__, str(error)[:200])) from error

    def keep_previous(self, data):
        """The settings file as it was, beside the live one, for a person to return to."""
        path = self.env_file.with_name(self.env_file.name + '.call-previous')
        descriptor = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        with os.fdopen(descriptor, 'wb') as handle:
            handle.write(data)

    # --- Controller health and activation. ---

    def api(self, method, path, payload=None):
        connection = UnixHTTP('operator', timeout=35)
        try:
            connection.request(method, path, json.dumps(payload) if payload else None,
                               {'Content-Type': 'application/json'})
            response = connection.getresponse()
            body = response.read(2_000_000)
            if response.status != 200:
                raise RuntimeError('Operator API failed: ' + path)
            return json.loads(body)
        finally:
            connection.close()

    def health(self):
        return self.api('GET', '/api/health')['release']

    def processes(self):
        result = {}
        for proc in Path('/proc').iterdir():
            if not proc.name.isdigit():
                continue
            try:
                if (proc / 'comm').read_text().strip() != 'cloud-hyperviso':
                    continue
                args = (proc / 'cmdline').read_bytes().decode().split('\0')
                vm = Path(args[args.index('--api-socket') + 1]).stem
                result[vm] = int(proc.name)
            except (FileNotFoundError, ProcessLookupError):
                continue
        return result

    def guests(self, ids):
        command = ("printf 'BOOT='; cat /proc/sys/kernel/random/boot_id; "
                   "printf 'AGENT='; systemctl is-active mjolnir-agent 2>/dev/null || true; "
                   "printf 'SECRETS='; if mountpoint -q /secrets; then echo yes; else echo no; fi")
        def check(vm):
            info = self.api('GET', '/api/vms/' + vm)
            if info.get('kind') == 'bun-microkernel':
                # No shell or full agent to exec into. The unchanged VMM pid (compared
                # by the caller) is the boot identity; the app must still answer.
                if info.get('state') != 'running':
                    raise RuntimeError('Guest not ready: ' + vm)
                try:
                    socket.create_connection((info['guest_ip'], int(info['port'])), timeout=5).close()
                except (OSError, KeyError, TypeError, ValueError):
                    raise RuntimeError('Guest app not answering: ' + vm)
                return vm, {'KIND': 'bun-microkernel', 'APP': 'up'}
            body = self.api('POST', '/api/vms/' + vm + '/exec', {'command': command})
            fields = dict(line.split('=', 1) for line in body.get('output', '').splitlines() if '=' in line)
            if not fields.get('BOOT') or fields.get('AGENT') != 'active':
                raise RuntimeError('Guest not ready: ' + vm)
            return vm, fields
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            return dict(pool.map(check, sorted(ids)))

    def public_status(self):
        config = Path('/etc/mjolnir/release-checks.json')
        urls = json.loads(config.read_text()).get('urls', []) if config.exists() else []
        def probe(url):
            if not url.startswith('https://') or any(c.isspace() for c in url):
                raise ValueError('Release checks require HTTPS URLs')
            result = subprocess.run(['curl', '--silent', '--output', '/dev/null', '--max-time', '8',
                                     '--write-out', '%{http_code}', url], capture_output=True, text=True, timeout=12)
            return url, result.stdout.strip() if result.returncode == 0 else '000'
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            return dict(pool.map(probe, urls))

    def snapshot(self):
        unit = run(['systemctl', 'show', 'mjolnir', '-p', 'ExecStart', '--value'])
        if 'path=/opt/mjolnir/_build/prod/rel/mjolnir/bin/mjolnir ;' not in unit:
            raise RuntimeError('Systemd must select the stable /opt/mjolnir release path')
        processes = self.processes()
        return {'host_boot': Path('/proc/sys/kernel/random/boot_id').read_text().strip(),
                'processes': processes, 'guests': self.guests(processes), 'release': self.health(),
                'http': self.public_status()}

    def ready(self, expected, before, candidate):
        if self.health() != expected:
            raise RuntimeError('Release health mismatch')
        if Path('/proc/sys/kernel/random/boot_id').read_text().strip() != before['host_boot']:
            raise RuntimeError('Host boot changed')
        current = self.processes()
        if any(current.get(vm) != pid for vm, pid in before['processes'].items()):
            raise RuntimeError('VM process set changed')
        if self.guests(before['processes']) != before['guests']:
            raise RuntimeError('Guest boot, agent or secret mount changed')
        http = self.public_status()
        for url, status in before.get('http', {}).items():
            if status != '000' and int(status) < 500 and http.get(url) != status:
                raise RuntimeError('Public endpoint regression: ' + url)
        run(['pg_isready', '-h', '10.200.0.1', '-p', '5432'], timeout=10)
        self.verify_runtime(candidate)

    def verify_runtime(self, candidate):
        # Check every packaged application version and code root, not just a health stamp.
        script = 'expected_root = ' + json.dumps(str(candidate / '_build/prod/rel/mjolnir')) + '\n' + '''true = Path.expand(System.get_env("RELEASE_ROOT")) == expected_root
root = Path.join(expected_root, "lib")
checks = Enum.map(Path.wildcard(Path.join(root, "*")), fn dir ->
  [app, version] = Regex.run(~r/^(.*)-([0-9].*)$/, Path.basename(dir), capture: :all_but_first)
  actual = Application.spec(String.to_atom(app), :vsn)
  {app, (is_list(actual) and to_string(actual) == version) or (app == "iex" and actual == nil)}
end)
true = Enum.all?(checks, &elem(&1, 1))
true = File.dir?(Path.join(expected_root, "erts-" <> to_string(:erlang.system_info(:version))))
true = String.starts_with?(to_string(:code.which(Mjolnir.Release)), Path.expand(root) <> "/")
IO.puts("RELEASE_VERIFIED=" <> System.version())
'''
        check = self.state / 'verify-runtime.exs'
        check.write_text(script)
        import shlex
        expression = 'Code.eval_file(' + json.dumps(str(check)) + ')'
        shell = 'set -a; . /etc/mjolnir/env; set +a; unset RELEASE_ROOT; exec ' + shlex.join([
            str(candidate / '_build/prod/rel/mjolnir/bin/mjolnir'), 'rpc', expression])
        output = run(['bash', '-c', shell])
        if 'RELEASE_VERIFIED=' not in output:
            raise RuntimeError('Live dependency verification failed')

    def quiesce(self):
        query = ("SELECT count(*) FROM pg_stat_activity WHERE backend_type='client backend' "
                 "AND pid<>pg_backend_pid() AND xact_start IS NOT NULL")
        for _ in range(60):
            if run(['psql', '-X', '-h', '/run/mjolnir', '-U', 'mjolnir_admin', '-d', 'postgres',
                    '-At', '-c', query], timeout=10).strip() == '0':
                return
            time.sleep(1)
        raise RuntimeError('Database transactions did not quiesce')

    def install_unit(self, candidate):
        destination = Path('/etc/systemd/system/mjolnir.service')
        shutil.copy2(destination, self.state / 'mjolnir.service.previous')
        temporary = destination.with_suffix('.service.next')
        shutil.copyfile(candidate / 'systemd/mjolnir.service', temporary)
        temporary.chmod(0o644)
        os.replace(temporary, destination)
        run(['systemctl', 'daemon-reload'])

    def restore_unit(self):
        backup = self.state / 'mjolnir.service.previous'
        if backup.exists():
            shutil.copyfile(backup, '/etc/systemd/system/mjolnir.service')
            run(['systemctl', 'daemon-reload'])

    def restart(self):
        # reset-failed first: a unit that hit its start limit refuses a plain restart.
        run(['systemctl', 'reset-failed', 'mjolnir'])
        run(['systemctl', 'restart', 'mjolnir'])

    def wait_ready(self, expected, before, candidate):
        deadline = time.monotonic() + 300
        error = None
        for _ in range(24):
            try:
                self.ready(expected, before, candidate)
                return
            except Exception as exc:
                error = exc
                if time.monotonic() >= deadline:
                    break
                time.sleep(3)
        raise RuntimeError('Release verification failed') from error


def release_stamp(release):
    stamp = release / 'priv/release_id'
    return stamp.read_text().strip() if stamp.is_file() else ''


def activate(candidate, active, releases, state, host, expect=None):
    candidate = candidate.resolve(strict=True)
    if candidate.parent != releases.resolve(strict=True):
        raise ValueError('Candidate must be a direct versioned release directory')
    if not active.is_symlink():
        raise ValueError('Active path must already be a symlink; migrate legacy installs first')
    previous = active.resolve(strict=True)
    binary = candidate / RELEASE_BIN
    stamp = candidate / 'priv/release_id'
    if not binary.is_file() or not os.access(binary, os.X_OK) or not stamp.is_file():
        raise ValueError('Candidate is not a built release')
    expected = stamp.read_text().strip()
    if not expected:
        raise ValueError('Empty release stamp')
    # Before any cutover step: the call origin state, from every source, and each release's own
    # answer to "would you start with it?" for the candidate and for the automatic rollback
    # target. Both read the same settings file, so a failure here would otherwise be an outage
    # that rolling back cannot repair.
    try:
        if expect and (expect.get('build_id') or expect.get('provenance_sha256')):
            require_expected_page(candidate, packaged_call_page(candidate), expect)
        guard = guard_call_settings(host, state, [(TARGET_CANDIDATE, candidate, 'shipped'),
                                                  (TARGET_ROLLBACK, previous, 'installed')], expect=expect)
    except Refusal as refusal:
        raise type(refusal)('%s Reason: %s. The staged release %s is still on disk. %s'
                            % (UNTOUCHED, refusal, candidate.name, USE_TOOL)) from None
    before = host.snapshot()  # Includes working guest exec before stopping anything.
    if guard.settings.mentioned and before['release'] != release_stamp(previous):
        raise Refusal('%s Reason: the running controller is not the release the active link names, so the rollback '
                      'target was not the release that was checked' % UNTOUCHED)
    journal = {'candidate': str(candidate), 'previous': str(previous), 'before': before,
               'call_origin': 'enabled' if guard.settings.enabled else 'disabled'}
    def record(phase):
        journal['phase'] = phase
        temporary = state / 'activation.json.tmp'
        temporary.write_text(json.dumps(journal, indent=2) + '\n')
        os.replace(temporary, state / 'activation.json')
    record('preflight')
    host.quiesce()
    require_unchanged(host, guard)  # The snapshot and quiesce can take minutes.
    atomic_link(active, candidate)
    try:
        record('switched')
        host.install_unit(candidate)
        host.restart()
        host.wait_ready(expected, before, candidate)
        record('verified')
    except BaseException as exc:
        journal['failure'] = type(exc).__name__
        atomic_link(active, previous)
        record('rollback_requested')
        host.restore_unit()
        host.restart()
        host.wait_ready(before['release'], before, previous)
        record('rolled_back')
        raise


GUARD_DIR = Path('/var/lib/mjolnir/releases/guard')


def install_guard(source, directory):
    """Keep the newest guarded helper outside every release tree.

    A manual rollback is run with this copy, so activating an old release never hands the next
    activation to a helper without the call origin guards. Never replaced by an older version.
    """
    text = Path(source).read_text()
    version = re.search(r'^GUARD_VERSION = (\d+)$', text, re.M)
    destination = Path(directory) / 'release_control.py'
    held = re.search(r'^GUARD_VERSION = (\d+)$', destination.read_text(), re.M) if destination.is_file() else None
    if not version or (held and int(held[1]) > int(version[1])):
        return False
    Path(directory).mkdir(parents=True, exist_ok=True, mode=0o700)
    temporary = destination.with_name('release_control.py.next')
    temporary.write_text(text)
    os.replace(temporary, destination)
    return True


# --- call-origin: the one supported way to change call settings. ---

def proposed_settings(operation, current, options):
    """The settings file `operation` would install: only call lines differ from `current`."""
    if operation == 'disable':
        return without_call_lines(current)
    values = {'MJOLNIR_CALL_ORIGIN': options['origin'], 'MJOLNIR_CALL_RELAYS': options['relays'],
              'MJOLNIR_CALL_TLS_INGRESS_SOCKET': options['socket'],
              'MJOLNIR_CALL_TLS_INGRESS_OWNER': options['owner'], 'MJOLNIR_CALL_TLS_INGRESS_GROUP': options['group']}
    missing = sorted(name for name, value in values.items() if not value)
    if missing:
        raise Refusal('enable needs a value for ' + ', '.join(missing))
    return with_call_lines(current, values)


def call_origin(operation, options, host, state, active, gateway=None):
    """check, enable or disable the call origin. The caller holds the activation lock.

    Works on a proposed copy of the settings file. The copy is validated by the running
    release's own packaged check (and by any release named with --also-release, for a manual
    rollback target), installed atomically with the previous file kept, and applied by a
    restart that is verified against real health. If health is not reached the previous file is
    put back and the controller restarted again; if that fails too, the call lines are removed,
    which is the state every release starts in. Every restart resets a start-limit failure first.
    """
    release = active.resolve(strict=True)
    stamp = release_stamp(release)
    expect = {'build_id': options.get('build_id'), 'provenance_sha256': options.get('provenance')}
    targets = [(TARGET_ACTIVE, release, 'installed')] + \
              [('the release ' + str(extra), Path(extra).resolve(strict=True), 'installed')
               for extra in options.get('also_release') or []]
    journal = {'operation': operation, 'release': str(release)}

    def record(phase):
        journal['phase'] = phase
        temporary = state / 'call-origin.json.tmp'
        temporary.write_text(json.dumps(journal, indent=2) + '\n')
        os.replace(temporary, state / 'call-origin.json')

    if operation == 'check':
        if options.get('proposed'):
            guard = guard_call_settings(host, state, targets, data=read_settings(options['proposed']),
                                        expect=expect, complete=True)
        elif options.get('origin'):
            data = proposed_settings('enable', host.settings_bytes(), options)
            guard = guard_call_settings(host, state, targets, data=data, expect=expect, complete=True)
        else:
            guard = guard_call_settings(host, state, targets, expect=expect, complete=True)
        if gateway is not None and guard.settings.enabled:
            gateway.check()
        return guard

    current = read_settings(host.env_file, follow=False)
    proposal = proposed_settings(operation, current, options)
    try:
        former = parse_call_settings(current).values
    except Indeterminate:
        former = {}  # A hand edit nobody can read. disable still removes its call lines.
    former_socket = former.get('MJOLNIR_CALL_TLS_INGRESS_SOCKET') or None
    if operation == 'enable':
        if not expect['build_id'] or not expect['provenance_sha256']:
            raise Refusal('enable needs --build-id and --provenance-sha256: the page you reviewed and expect to serve')
        guard = guard_call_settings(host, state, targets, data=proposal, expect=expect, complete=True)
        if gateway is not None:
            gateway.check()  # A rejected gateway config on disk is an outage waiting for a restart.
        before = host.snapshot()  # A healthy controller, or no enable.
        if before['release'] != stamp:
            raise Refusal('the running controller is not the release the active link names')
    else:
        # disable is also the recovery path: it has to work with a controller that is down, and
        # with a live file nobody can vouch for. Its proposal mentions no call variable at all.
        guard = guard_call_settings(host, state, targets, data=proposal)
        if guard.settings.mentioned:
            raise Refusal('could not remove every call setting from ' + str(host.env_file))
        try:
            before = host.snapshot()
        except Exception:
            before = None
        host_name = re.fullmatch(r'https://([^/:]+)(?::\d+)?/?', former.get('MJOLNIR_CALL_ORIGIN', ''))
        watched = [url for url in (before or {}).get('http', {}) if host_name and '//' + host_name[1] + '/' in url + '/']
        if watched:
            raise Refusal('/etc/mjolnir/release-checks.json still lists %s. Remove it first: with the page off it '
                          'would count as a regression and the old settings would be put back' % watched[0])
    host.keep_previous(current)
    journal['before'] = before
    record('validated')
    if proposal == current:
        try:
            host.call_ready(stamp, before, guard, former_socket)
            record('verified')
            return guard
        except Exception:
            pass  # The file is right but the controller is not running with it: restart.
    host.install_settings(proposal)
    try:
        record('installed')
        host.restart()
        host.wait_call_ready(stamp, before, guard, former_socket)
        record('verified')
        return guard
    except BaseException as exc:
        journal['failure'] = type(exc).__name__
        host.install_settings(current)
        record('restore_requested')
        try:
            host.restart()
            host.wait_call_ready(stamp, before, _restored_guard(host, release, current), None)
            record('restored')
        except BaseException:
            # The previous file does not start the controller either. Off does.
            off = without_call_lines(current)
            host.install_settings(off)
            record('fallback_off_requested')
            host.restart()
            host.wait_call_ready(stamp, before, CallGuard(parse_call_settings(off), off, '', {}, {}), None)
            record('fallback_off')
        raise


def _restored_guard(host, release, data):
    """Health expectations for the previous settings file, which is the live file again.

    It may be a hand edit nobody validated: if it cannot be read with certainty this raises, and
    the caller falls back to off.
    """
    settings = parse_call_settings(data)
    reports = {}
    if settings.enabled:
        properties = parse_show(host.unit_show())
        files = [('-' if optional else '') + path for path, optional in environment_files(properties)]
        reports[release] = host.preflight(release, files, properties.get('Environment', []))
    return CallGuard(settings, data, '', reports, {})


FAILURE_PHASES = {
    None: 'Nothing was installed: the settings file is as it was.',
    'validated': 'Nothing was installed: the settings file is as it was.',
    'installed': 'The new settings file is installed, did not reach health, and could NOT be put back. ACT NOW: '
                 'run `' + CALL_TOOL + ' disable`.',
    'restored': 'The previous settings file is back in place and the controller is healthy with it.',
    'fallback_off': 'The previous settings did not start the controller either, so every call setting was removed '
                    'and the controller is healthy with the call origin OFF. The file as it was is kept beside '
                    'the live one (env.call-previous).',
    'restore_requested': 'The previous settings file was put back but the controller did NOT become healthy, and '
                         'the fallback to off could not be installed. ACT NOW: run `' + CALL_TOOL + ' disable`.',
    'fallback_off_requested': 'Every call setting was removed but the controller still did NOT become healthy: the '
                              'fault is not in the call settings. ACT NOW: journalctl -u mjolnir -n 100.',
}


def call_failure_message(state, error):
    """After a change that did not reach health: what is on the host now. Never a setting's value."""
    try:
        phase = json.loads((state / 'call-origin.json').read_text()).get('phase')
    except (OSError, ValueError):
        phase = None
    known = FAILURE_PHASES.get(phase, 'The state is unknown (journal phase %s).' % status_word(phase))
    return 'FAILED (%s): %s\n%s Evidence: %s' % (type(error).__name__, re.sub(r'[^\x20-\x7e]', '?', str(error))[:300],
                                                 known, state)


def call_state(host, state, active):
    """deploy.sh's question, answered before it builds: one bounded word, never the environment."""
    release = active.resolve(strict=True)
    guard = guard_call_settings(host, state, [(TARGET_ROLLBACK, release, 'installed')])
    return 'enabled' if guard.settings.enabled else 'disabled'


# --- Gateway: never leave it with a configuration or binary it would reject at its next start. ---

GATEWAY_OK = 'MJOLNIR_GATEWAY_CONFIG_OK'


class Gateway:
    """The installed gateway. System calls are methods so tests can stand in for systemd."""

    def __init__(self, state, binary=Path('/usr/local/bin/mjolnir-gateway'),
                 unit_file=Path('/etc/systemd/system/mjolnir-gateway.service'),
                 config=Path('/etc/mjolnir/gateway.toml')):
        self.state, self.binary, self.unit_file, self.config = state, binary, unit_file, config

    def service_properties(self):
        # The identity and environment the service runs with decide which files it can read
        # and which config path it loads.
        show = parse_show(run(['systemctl', 'show', 'mjolnir-gateway', '--property=User', '--property=Group',
                               '--property=EnvironmentFiles', '--property=Environment'], timeout=20))
        properties = ['--property=User=' + ((show.get('User') or [''])[0] or 'mjolnir'),
                      '--property=Group=' + ((show.get('Group') or [''])[0] or 'mjolnir')]
        files = environment_files(show) or [('/etc/mjolnir/gateway.env', True)]
        properties += ['--property=EnvironmentFile=' + ('-' if optional else '') + path for path, optional in files]
        properties += ['--property=Environment=' + value for value in show.get('Environment', []) if value]
        return properties

    def check(self, binary=None, config=None):
        """`check-config` with the service's identity and environment. Returns its summary.

        Requires exit 0 AND the success line: a gateway binary from before the command exits 2.
        """
        binary = Path(binary or self.binary)
        unit = 'mjolnir-gateway-check-%d-%d' % (os.getpid(), time.monotonic_ns())
        command = ['systemd-run', '--quiet', '--wait', '--pipe', '--collect', '--unit=' + unit,
                   '--property=RuntimeMaxSec=60', *self.service_properties(), str(binary), 'check-config']
        if config is not None:
            command += ['--config', str(config)]
        try:
            result = subprocess.run(command, capture_output=True, text=True, timeout=90)
        except (OSError, subprocess.TimeoutExpired) as error:
            raise Refusal('the gateway configuration could not be checked (%s)' % type(error).__name__) from None
        return gateway_verdict(result.returncode, result.stdout, result.stderr)

    def journal_cursor(self):
        output = run(['journalctl', '--unit=mjolnir-gateway', '--lines=0', '--show-cursor', '--quiet'], timeout=20)
        match = re.search(r'-- cursor: (\S+)', output)
        if not match:
            raise RuntimeError('No journal cursor for mjolnir-gateway')
        return match[1]

    def reload(self):
        run(['systemctl', 'reload', 'mjolnir-gateway'], timeout=30)

    def reload_outcome(self, cursor):
        """'swapped', 'rejected' or 'unconfirmed'. `systemctl reload` only says the signal was sent."""
        for _ in range(30):
            log = run(['journalctl', '--unit=mjolnir-gateway', '--after-cursor=' + cursor, '--output=cat',
                       '--no-pager'], timeout=20)
            verdict = reload_verdict(log)
            if verdict != 'unconfirmed':
                return verdict
            time.sleep(0.5)
        return 'unconfirmed'

    def daemon_reload(self):
        run(['systemctl', 'daemon-reload'])

    def restart(self):
        run(['systemctl', 'reset-failed', 'mjolnir-gateway'])
        run(['systemctl', 'restart', 'mjolnir-gateway'])

    def stable(self):
        """Running, and still the same process after longer than its restart delay (5 s)."""
        seen = None
        for _ in range(5):
            show = parse_show(run(['systemctl', 'show', 'mjolnir-gateway', '--property=ActiveState',
                                   '--property=SubState', '--property=MainPID', '--property=NRestarts'], timeout=20))
            now = tuple((show.get(key) or [''])[0] for key in ('ActiveState', 'SubState', 'MainPID', 'NRestarts'))
            if now[:2] != ('active', 'running') or now[2] in ('', '0') or (seen is not None and now != seen):
                return False
            seen = now
            time.sleep(2)
        return True


def gateway_verdict(returncode, stdout, stderr):
    lines = [line for line in stdout.splitlines() if line.startswith(GATEWAY_OK + ' ')]
    if returncode == 0 and len(lines) == 1:
        try:
            summary = json.loads(lines[0][len(GATEWAY_OK) + 1:])
            if isinstance(summary, dict):
                return summary
        except ValueError:
            pass
    reason = next((line for line in stderr.splitlines() if line.startswith('config check failed: ')), None)
    if returncode == 1 and reason:
        # Route and file names, no secrets: the gateway's own description of its config error.
        raise Refusal('the gateway would refuse to start with this configuration: '
                      + re.sub(r'[^\x20-\x7e]', '?', reason[len('config check failed: '):])[:400])
    raise Refusal('the gateway binary could not validate the configuration (exit %d): it predates '
                  '`mjolnir-gateway check-config`, or the check could not run. Deploy the gateway first' % returncode)


def reload_verdict(log):
    """Read the gateway's own log lines written after a reload was requested."""
    if 'config reload failed' in log:
        return 'rejected'
    if 'route table swapped' in log:
        return 'swapped'
    return 'unconfirmed'


def copy_like(source, destination, reference=None):
    """Copy bytes to `destination` atomically, with the mode and owner of `reference`."""
    destination = Path(destination)
    temporary = destination.with_name(destination.name + '.tmp-' + str(os.getpid()))
    shutil.copyfile(source, temporary)
    if reference is not None and Path(reference).exists():
        status = Path(reference).stat()
        os.chmod(temporary, stat.S_IMODE(status.st_mode))
        try:
            os.chown(temporary, status.st_uid, status.st_gid)
        except PermissionError:
            pass
    os.replace(temporary, destination)


def gateway_check(gateway, proposed=None, binary=None):
    """Validate without installing anything: optionally a proposed base config, a built binary.

    Both are copied beside the live ones first. The proposed file is then merged with the live
    drop-ins exactly as a start would merge it, and the binary is somewhere the service user can
    execute it (a release tree is root-only).
    """
    copies = []
    try:
        config = None
        if proposed:
            config = gateway.config.with_name(gateway.config.name + '.proposed-' + str(os.getpid()))
            copies.append(config)
            copy_like(proposed, config, gateway.config)
        if binary:
            copies.append(gateway.binary.with_name(gateway.binary.name + '.check-' + str(os.getpid())))
            copy_like(binary, copies[-1])
            os.chmod(copies[-1], 0o755)
            binary = copies[-1]
        return gateway.check(binary=binary, config=config)
    finally:
        for path in copies:
            path.unlink(missing_ok=True)


def gateway_install_config(gateway, proposed):
    """Install a gateway base config, or leave the old one in place and say why.

    The proposed file is checked beside the live one, so the gateway merges it with the live
    drop-ins exactly as a start would. After the install the reload must be CONFIRMED by the
    gateway's own log; a rejected or unconfirmed reload puts the previous file back.
    """
    live = gateway.config
    if not live.is_file() or live.is_symlink():
        raise Refusal('%s is not a regular file' % live)
    candidate = live.with_name(live.name + '.proposed-' + str(os.getpid()))
    previous = live.with_name(live.name + '.previous')
    copy_like(proposed, candidate, live)
    try:
        summary = gateway.check(config=candidate)
        copy_like(live, previous, live)
        cursor = gateway.journal_cursor()
        os.replace(candidate, live)
    finally:
        candidate.unlink(missing_ok=True)
    gateway.reload()
    outcome = gateway.reload_outcome(cursor)
    if outcome == 'swapped':
        return summary
    cursor = gateway.journal_cursor()
    copy_like(previous, live, previous)
    gateway.reload()
    restored = gateway.reload_outcome(cursor)
    raise RuntimeError('The gateway did not take the new configuration (reload %s). The previous file is back in '
                       'place and its reload was %s.' % (outcome, restored))


def gateway_deploy(gateway, built, unit_source):
    """Install a gateway binary and unit only if that binary accepts the configuration on disk.

    A restart with a configuration the binary rejects stops every site, so the check comes
    first and uses the new binary. The previous binary and unit are kept; a restart that does
    not stay up puts them back and restarts again.
    """
    binary, unit = gateway.binary, gateway.unit_file
    staged = binary.with_name(binary.name + '.next')
    copy_like(built, staged)
    os.chmod(staged, 0o755)
    try:
        gateway.check(binary=staged)
    except Refusal:
        staged.unlink(missing_ok=True)
        raise
    had = binary.is_file(), unit.is_file()
    if had[0]:
        copy_like(binary, binary.with_name(binary.name + '.previous'), binary)
    if had[1]:
        copy_like(unit, gateway.state / 'mjolnir-gateway.service.previous', unit)
    os.replace(staged, binary)
    copy_like(unit_source, unit)
    os.chmod(unit, 0o644)
    gateway.daemon_reload()
    try:
        gateway.restart()
        if not gateway.stable():
            raise RuntimeError('The new gateway did not stay up')
    except BaseException:
        if not all(had):
            raise
        copy_like(binary.with_name(binary.name + '.previous'), binary, binary.with_name(binary.name + '.previous'))
        copy_like(gateway.state / 'mjolnir-gateway.service.previous', unit, unit)
        gateway.daemon_reload()
        gateway.restart()
        if not gateway.stable():
            raise RuntimeError('The new gateway did not stay up, and neither did the previous one after it was put back')
        raise RuntimeError('The new gateway did not stay up. The previous binary and unit are back and running.')


STATE_ROOT = Path('/var/lib/mjolnir/releases')


def new_state(suffix='', root=None):
    state = (root or STATE_ROOT) / (str(time.time_ns()) + '-' + str(os.getpid()) + suffix)
    state.mkdir(parents=True, mode=0o700)
    return state


def call_origin_main(arguments):
    parser = argparse.ArgumentParser(prog=CALL_TOOL, description=call_origin.__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('operation', choices=['check', 'enable', 'disable'])
    parser.add_argument('--origin', default='', help='https://<call-host>')
    parser.add_argument('--relays', default='', help='one to four https://host:port, separated by commas')
    parser.add_argument('--socket', default='/run/mjolnir-call/ingress.sock')
    parser.add_argument('--owner', default='0', help='numeric uid that owns the socket (the controller, 0)')
    parser.add_argument('--group', default='', help='numeric gid of the gateway user (getent group mjolnir)')
    parser.add_argument('--build-id', default='', help='the call page build you expect the release to serve')
    parser.add_argument('--provenance-sha256', dest='provenance', default='', help='its provenance digest')
    parser.add_argument('--also-release', action='append', help='another release that must start with these '
                        'settings (a manual rollback target). Repeatable')
    parser.add_argument('--proposed', help='check only: a complete settings file to validate instead of the live one')
    parser.add_argument('--active', type=Path, default=Path('/opt/mjolnir'))
    parser.add_argument('--state-root', type=Path, default=STATE_ROOT, help=argparse.SUPPRESS)
    parser.add_argument('--env-file', type=Path, default=ENV_FILE, help=argparse.SUPPRESS)
    options = vars(parser.parse_args(arguments))
    operation, active = options.pop('operation'), options.pop('active')
    if options['proposed'] and operation != 'check':
        parser.error('--proposed is for check. enable and disable build the new file themselves')
    state = new_state('-call', options.pop('state_root'))
    host = Host(state, active)
    host.env_file = options.pop('env_file')
    try:
        with activation_lock(state.parent):
            guard = call_origin(operation, options, host, state, active, Gateway(state))
    except BlockingIOError:
        raise SystemExit('Refused: an activation or another call-origin run holds the lock. Nothing changed.')
    except Refusal as refusal:
        raise SystemExit('Refused, nothing changed: %s.' % refusal)
    except Exception as error:
        raise SystemExit(call_failure_message(state, error))
    report = guard.reports.get(active.resolve(strict=True)) or {}
    print('call origin: %s%s%s; evidence: %s' % (
        'enabled' if guard.settings.enabled else 'disabled',
        ', build ' + str(report['build_id']) if report.get('build_id') else '',
        '' if operation == 'check' else ' (controller restarted and verified)', state))


def gateway_main(arguments):
    parser = argparse.ArgumentParser(prog='release_control.py gateway')
    parser.add_argument('operation', choices=['check', 'install-config', 'deploy'])
    parser.add_argument('paths', nargs='*', help='install-config: proposed file. deploy: built binary, unit file')
    parser.add_argument('--proposed', help='check: a base config to validate instead of the live one')
    parser.add_argument('--binary', help='check: a built gateway binary to validate with instead of the installed one')
    parser.add_argument('--state-root', type=Path, default=STATE_ROOT, help=argparse.SUPPRESS)
    args = parser.parse_args(arguments)
    state = new_state('-gateway', args.state_root)
    gateway = Gateway(state)
    try:
        if args.operation == 'check':
            summary = gateway_check(gateway, args.proposed, args.binary)
        elif args.operation == 'install-config' and len(args.paths) == 1:
            with activation_lock(state.parent):
                summary = gateway_install_config(gateway, args.paths[0])
        elif args.operation == 'deploy' and len(args.paths) == 2:
            gateway_deploy(gateway, args.paths[0], args.paths[1])
            summary = gateway.check()
        else:
            parser.error('wrong number of paths for ' + args.operation)
    except Refusal as refusal:
        raise SystemExit('Refused, nothing changed: %s.' % refusal)
    print('gateway configuration valid: %d apexes, %d routes (%d unix)'
          % (summary.get('apexes', 0), summary.get('routes', 0), summary.get('unix_routes', 0)))


def main():
    os.umask(0o077)
    if sys.argv[1:2] == ['gateway']:
        return gateway_main(sys.argv[2:])
    if sys.argv[1:2] == ['call-origin']:
        return call_origin_main(sys.argv[2:])
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('operation', choices=['stage', 'activate', 'cargo-cache', 'publish', 'call-state',
                                              'seal-call-page'])
    parser.add_argument('value', help='Release name, candidate directory, native kind, source file, or environment file')
    parser.add_argument('destination', nargs='?', help='Destination for publish; staging record for seal-call-page')
    parser.add_argument('--active', type=Path, default=Path('/opt/mjolnir'))
    parser.add_argument('--releases', type=Path, default=Path('/opt/mjolnir-releases'))
    parser.add_argument('--expect-call-build', default='', help='activate: the call page build the release must hold')
    parser.add_argument('--expect-call-provenance', default='', help='activate: its provenance digest')
    parser.add_argument('--state-root', type=Path, default=STATE_ROOT, help=argparse.SUPPRESS)
    args = parser.parse_args()
    # Builds use unique trees; activation alone is serialized across deployments.
    if args.operation == 'stage':
        print(stage(args.releases, args.active, args.value))
    elif args.operation == 'cargo-cache':
        print(cargo_cache_dir(args.value))
    elif args.operation == 'call-state':
        # deploy.sh asks before it builds; activate() checks again before it changes anything.
        # One word on stdout. A refusal says why on stderr, without any setting's value.
        state = new_state('-probe', args.state_root)
        try:
            host = Host(state, args.active)
            host.env_file = Path(args.value)
            print(call_state(host, state, args.active))
        except Refusal as refusal:
            print('refused')
            print('call origin state: %s. %s' % (refusal, USE_TOOL), file=sys.stderr)
        finally:
            shutil.rmtree(state, ignore_errors=True)
    elif args.operation == 'seal-call-page':
        if args.destination is None:
            raise SystemExit('seal-call-page requires the staging record')
        try:
            record = seal_call_page(args.value, args.destination)
        except Refusal as refusal:
            raise SystemExit('Release refused: %s.' % refusal)
        print('call page record: build %s, %d files' % (record['build_id'], record['files']))
    elif args.operation == 'publish':
        if args.destination is None:
            raise SystemExit('publish requires a destination')
        install_release_file(args.value, args.destination)
    else:
        state = new_state(root=args.state_root)
        expect = {'build_id': args.expect_call_build, 'provenance_sha256': args.expect_call_provenance}
        try:
            with activation_lock(state.parent):
                activate(Path(args.value), args.active, args.releases, state, Host(state, args.active), expect)
        except Refusal as refusal:
            raise SystemExit(str(refusal))
        try:
            install_guard(__file__, GUARD_DIR)
        except (OSError, NameError):
            pass  # The activation is verified either way.
        print('Release verified; evidence: ' + str(state))


if __name__ == '__main__':
    main()
