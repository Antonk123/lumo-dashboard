#!/usr/bin/env python3
"""One poll of the operator-owned Lumo → Hermes question handoff (POSIX)."""

import argparse
import errno
import fcntl
import hashlib
import json
import os
from pathlib import Path
import pwd
import re
import selectors
import signal
import sqlite3
import stat
import subprocess
import sys
import tempfile
import time
import unicodedata
from contextlib import closing, contextmanager

VERSION = 1
MESSAGE_VERSION = 2
MAX_MESSAGE_BYTES = 600
MAX_HEARTBEAT_AGE_MS = 150_000
MAX_CLOCK_SKEW_MS = 30_000
MAX_REQUEST_AGE_MS = 600_000
MAX_JSON_BYTES = 4096
# ASCII-escaped supplementary code points need 12 bytes each, plus receipt fields.
MAX_RESULT_JSON_BYTES = 8192
MAX_ANSWER_CHARS = 500
MAX_RUN_BYTES = 65_536
MAX_RUN_SECONDS = 45

UUID = re.compile(r'[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}')
KEY = re.compile(r'(?:monitor|disk):[A-Za-z0-9_-]{1,64}|backup')
SOURCE_BY_KEY = {'monitor': 'Uptime Kuma', 'disk': 'Storage collector', 'backup': 'Proxmox Backup Server'}
OBSERVATION_STATES = ('down', 'warning', 'stale', 'unknown', 'ok')
MESSAGE_FIELDS = {'version', 'id', 'generation', 'key', 'message', 'queuedAt'}
LEGACY_FIELDS = {'version', 'id', 'generation', 'key', 'label', 'source', 'state', 'summary', 'at', 'queuedAt'}
HERMES_DIRECTIVE = re.compile(r'@(?:(?:file|folder|git|url):|(?:diff|staged)\b)', re.ASCII)
JOINERS = '\u200c\u200d'
DISK_SUMMARY = re.compile(r'([0-9]{1,3}(?:\.[0-9])?)% free · warns below ([0-9]{1,3}(?:\.[0-9])?)%')
BACKUP_FAILED = re.compile(r'([0-9]{1,16}) backup jobs? failed in the last 24h')
BACKUP_SUCCESS = re.compile(r'([0-9]{1,16}) successful backup jobs? in the last 24h · no failures reported')
UNSAFE_ANSWER = re.compile(
    r'[<>/\\@=\[\]`{}*_#|~&]|\b[\w-]+(?:\.[\w-]+)*\.[a-z][a-z0-9-]*\b|\b[\w.-]+:\d+\b'
    r'|\b(?:\d{1,3}\.){3}\d{1,3}\b|\b[0-9a-f]{0,4}::[0-9a-f:]*'
    r'|\b(?:localhost|bearer|basic auth|credentials?|tokens?|passwords?|api[- ]?keys?|secrets?'
    r'|traceback|stack trace|mailto)\b|\b(?:sk-|xox[baprs]-|ghp_|github_pat_|AKIA)[A-Za-z0-9-]'
    r'|\b[A-Za-z0-9-]{36,}\b',
    re.IGNORECASE,
)
# Rewrite valid prose clock times, never permit colon-shaped endpoints in output.
CLOCK_TIME = re.compile(
    r'(?<![\w.:+-])(?P<prefix>(?i:kl\.|klockan|runt|at|around) +)'
    r'(?P<h>[01]?[0-9]|2[0-3]):(?P<m>[0-5][0-9])(?::(?P<s>[0-5][0-9]))?'
    r'(?![\w:+-]|\.[\w.])'
)
PROMPT = (
    'Interpret one Lumo status observation. Use only the typed facts below. In at most two short '
    'plain-text sentences, explain what the observation indicates and what is not known. Do not '
    'guess a cause, claim to have investigated, suggest or perform actions, or output links, '
    'identifiers, credentials, endpoints, logs, commands, HTML or Markdown.\nObservation: '
)


class InvalidSpool(ValueError):
    """An invalid fixed document; never include contents in diagnostics."""


class RunnerError(RuntimeError):
    """Local invocation failed; never include subprocess diagnostics."""


def _unique_object(items):
    result = {}
    for key, value in items:
        if key in result:
            raise InvalidSpool
        result[key] = value
    return result


def _read_json(path, limit=MAX_JSON_BYTES, *, version=VERSION):
    try:
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    except FileNotFoundError:
        return None
    except OSError as exc:
        if exc.errno == errno.ELOOP:
            raise InvalidSpool from None
        raise
    try:
        with os.fdopen(fd, 'rb') as file:
            st = os.fstat(file.fileno())
            if (not stat.S_ISREG(st.st_mode) or st.st_nlink != 1 or st.st_uid != os.geteuid()
                    or st.st_mode & 0o077 or st.st_size > limit):
                raise InvalidSpool
            raw = file.read(limit + 1)
        if len(raw) != st.st_size:
            raise InvalidSpool
        value = json.loads(raw.decode('utf-8'), object_pairs_hook=_unique_object)
    except (ValueError, RecursionError):
        raise InvalidSpool from None
    if not isinstance(value, dict) or type(value.get('version')) is not int or value['version'] != version:
        raise InvalidSpool
    return value


def _epoch(value):
    return type(value) is int and 0 < value < 8_640_000_000_000_000


def _text(value, limit):
    return (isinstance(value, str) and len(value) <= limit
            and all(unicodedata.category(char)[0] != 'C' for char in value)
            and all(char not in '\u2028\u2029' for char in value))


def _valid_message(value):
    if (not isinstance(value, str) or not value.replace(JOINERS[0], '').replace(JOINERS[1], '').strip()
            or value.lstrip().startswith('/') or HERMES_DIRECTIVE.search(value)):
        return False
    # The pinned safe-mode route still expands built-in context references before
    # inference. Reject the syntax rather than escape it or add a hidden wrapper.
    if any((unicodedata.category(char) in ('Cc', 'Cf', 'Cs') and char not in '\t\n' + JOINERS)
           or char in '\u2028\u2029' for char in value):
        return False
    return len(value.encode('utf-8')) <= MAX_MESSAGE_BYTES


def _request(value, *, version):
    if (set(value) != (MESSAGE_FIELDS if version == MESSAGE_VERSION else LEGACY_FIELDS)
            or not isinstance(value['id'], str) or not UUID.fullmatch(value['id'])
            or not isinstance(value['generation'], str) or not UUID.fullmatch(value['generation'])
            or not isinstance(value['key'], str) or not KEY.fullmatch(value['key'])
            or not _epoch(value['queuedAt'])):
        raise InvalidSpool
    if version == MESSAGE_VERSION:
        if not _valid_message(value['message']):
            raise InvalidSpool
    elif (value['source'] != SOURCE_BY_KEY[value['key'].partition(':')[0]]
            or value['state'] not in OBSERVATION_STATES
            or not _text(value['label'], 64) or not value['label'].strip() or not _text(value['summary'], 180)
            or (value['at'] is not None and not _epoch(value['at']))):
        raise InvalidSpool
    return value


def _prompt(request):
    if request['version'] == MESSAGE_VERSION:
        return request['message']
    # Legacy rollback only: no key, UUID, label or free text enters this prompt.
    observation = {field: request[field] for field in ('source', 'state', 'at')}
    if request['key'].startswith('disk:'):
        match = DISK_SUMMARY.fullmatch(request['summary'])
        if match and max(float(match[1]), float(match[2])) <= 100:
            observation.update(freePercent=float(match[1]), warningPercent=float(match[2]))
    elif request['key'] == 'backup':
        failures = BACKUP_FAILED.fullmatch(request['summary'])
        successes = BACKUP_SUCCESS.fullmatch(request['summary'])
        if failures:
            observation['failedBackupJobsLast24h'] = int(failures[1])
        elif successes:
            observation.update(successfulBackupJobsLast24h=int(successes[1]), failedBackupJobsLast24h=0)
    return PROMPT + json.dumps(observation, ensure_ascii=True)


def _result(request_id, answer=None):
    result = dict(version=VERSION, id=request_id, state='failed' if answer is None else 'completed')
    if answer is not None:
        result['answer'] = answer
    return result


def _answer(value):
    if not isinstance(value, str) or len(value) > MAX_ANSWER_CHARS:
        return None
    # Keep the existing single-line receipt contract. Permit ordinary paragraphs,
    # but do not turn other control characters into displayable text.
    value = re.sub(r'[ ]*\n(?:[ ]*\n)*[ ]*', ' ', value)
    def clock(m):
        seconds = f' {m["s"]} s' if m['s'] is not None else ''
        return f'{m["prefix"]}{m["h"]} h {m["m"]} min{seconds}'
    value = CLOCK_TIME.sub(clock, value)
    if not _text(value, MAX_ANSWER_CHARS):
        return None
    value = value.strip()
    if not value or UNSAFE_ANSWER.search(unicodedata.normalize('NFKC', value)):
        return None
    return value


def _validated_result(value):
    if (set(value) not in ({'version', 'id', 'state'}, {'version', 'id', 'state', 'answer'})
            or not isinstance(value['id'], str) or not UUID.fullmatch(value['id'])
            or value['state'] not in ('completed', 'failed')
            or ('answer' in value and (not isinstance(value['answer'], str) or _answer(value['answer']) != value['answer']))):
        raise InvalidSpool
    return value


def _json(value):
    return json.dumps(value, ensure_ascii=True, separators=(',', ':'), sort_keys=True)


def _sync_dir(path):
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def _publish(path, value):
    fd, temporary = tempfile.mkstemp(prefix='.result-', dir=path.parent)
    try:
        with os.fdopen(fd, 'w', encoding='utf-8') as file:
            file.write(_json(value) + '\n')
            file.flush()
            os.fsync(file.fileno())
        os.replace(temporary, path)
        _sync_dir(path.parent)
    finally:
        Path(temporary).unlink(missing_ok=True)


CLAIMS_SCHEMA = 'CREATE TABLE claims (id TEXT PRIMARY KEY NOT NULL, snapshot BLOB NOT NULL, result TEXT)'


def _private_dir(path):
    path_mode = path.stat(follow_symlinks=False)
    if not stat.S_ISDIR(path_mode.st_mode) or path_mode.st_uid != os.geteuid() or stat.S_IMODE(path_mode.st_mode) != 0o700:
        raise OSError('claim directory must be private and owned by the operator')


def _private_regular(st):
    return (stat.S_ISREG(st.st_mode) and st.st_uid == os.geteuid() and st.st_nlink == 1
            and stat.S_IMODE(st.st_mode) == 0o600)


def init_journal(path):
    """Explicit first-time provisioning. Never call this from polling or re-enable."""
    path = Path(path)
    _private_dir(path)
    target = path / 'claims.sqlite3'
    fd = os.open(target, os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_WRONLY, 0o600)
    os.close(fd)
    with closing(sqlite3.connect(target.as_uri() + '?mode=rw', uri=True)) as db, db:
        db.execute(CLAIMS_SCHEMA)
        db.execute('PRAGMA user_version=1')
    _sync_dir(path)


@contextmanager
def _journal(path):
    path = Path(path)
    _private_dir(path)
    fd = os.open(path / 'poll.lock', os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW | os.O_NONBLOCK, 0o600)
    try:
        if not _private_regular(os.fstat(fd)):
            raise OSError('invalid poll lock')
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            yield None
            return
        target = path / 'claims.sqlite3'
        if not _private_regular(target.lstat()):
            raise OSError('invalid claims database')
        with closing(sqlite3.connect(target.as_uri() + '?mode=rw', uri=True)) as db:
            db.execute('PRAGMA synchronous=FULL')
            if (db.execute('PRAGMA user_version').fetchone() != (1,)
                    or db.execute("SELECT sql FROM sqlite_master WHERE name='claims'").fetchone() != (CLAIMS_SCHEMA,)):
                raise OSError('invalid claims schema')
            yield db
    finally:
        os.close(fd)


def consume(spool_dir, journal_dir, runner, *, now_ms=None, request_version=MESSAGE_VERSION):
    """Poll one request. runner(prompt) returns answer text or raises.

    The bridge can select v1 only for the reviewed rollback producer.
    Return a fixed outcome code; publish only via result.json, never stdout.
    """
    if type(request_version) is not int or request_version not in (VERSION, MESSAGE_VERSION):
        return 'invalid-spool'
    spool, journal = Path(spool_dir), Path(journal_dir)
    try:
        st = spool.stat(follow_symlinks=False)
        if not stat.S_ISDIR(st.st_mode) or st.st_uid != os.geteuid() or stat.S_IMODE(st.st_mode) != 0o700:
            return 'disabled'
        spool = spool.resolve()
        heartbeat = _read_json(spool / 'heartbeat.json', 256)
        now_ms = time.time_ns() // 1_000_000 if now_ms is None else now_ms
        if (heartbeat is None or set(heartbeat) != {'version', 'at', 'generation'} or not _epoch(heartbeat['at'])
                or not isinstance(heartbeat['generation'], str) or not UUID.fullmatch(heartbeat['generation'])
                or not -MAX_CLOCK_SKEW_MS <= now_ms - heartbeat['at'] < MAX_HEARTBEAT_AGE_MS):
            return 'disabled'
    except (OSError, InvalidSpool):
        return 'disabled'
    try:
        local_journal = journal.resolve()
        if local_journal.is_relative_to(spool) or spool.is_relative_to(local_journal):
            return 'io-error'
        with _journal(journal) as db:
            if db is None:
                return 'busy'
            request = _read_json(spool / 'request.json', version=request_version)
            if request is None:
                return 'idle'
            request = _request(request, version=request_version)
            if request['generation'] != heartbeat['generation']:
                return 'disabled'
            if request['queuedAt'] > now_ms + MAX_CLOCK_SKEW_MS:
                return 'invalid-spool'
            return _consume(db, spool, request, runner, expired=now_ms - request['queuedAt'] >= MAX_REQUEST_AGE_MS)
    except InvalidSpool:
        return 'invalid-spool'
    except (OSError, sqlite3.Error):
        return 'io-error'


def _consume(db, spool, request, runner, *, expired):
    request_id = request['id']
    result_path = spool / 'result.json'
    previous = _read_json(result_path, MAX_RESULT_JSON_BYTES)
    fingerprint = hashlib.sha256(_json(request).encode('ascii')).digest()
    row = db.execute('SELECT snapshot, result FROM claims WHERE id = ?', (request_id,)).fetchone()
    if row is not None and row[0] != fingerprint:
        raise InvalidSpool
    if previous is not None and _validated_result(previous)['id'] == request_id:
        if row is None:
            with db:
                db.execute('INSERT INTO claims (id, snapshot, result) VALUES (?, ?, ?)',
                           (request_id, fingerprint, _json(previous)))
            return 'already-result'
        if row[1] is not None and json.loads(row[1]) == previous:
            return 'already-result'
    if row is None:
        with db:
            db.execute('INSERT INTO claims (id, snapshot) VALUES (?, ?)', (request_id, fingerprint))
        result = _result(request_id)
        if not expired:
            try:
                result = _result(request_id, _answer(runner(_prompt(request))))
            except Exception:
                pass  # Model errors must not reach logs or the payload.
    elif row[1] is None:  # Prior run died after claiming; never run it again.
        result = _result(request_id)
    else:
        result = json.loads(row[1])
    with db:
        db.execute('UPDATE claims SET result = ? WHERE id = ?', (_json(result), request_id))
    if _read_json(spool / 'request.json', version=request['version']) != request:
        return 'superseded'
    _publish(result_path, result)
    return result['state']


def _read_cli(process, deadline):
    raw = bytearray()
    with selectors.DefaultSelector() as selector:
        selector.register(process.stdout, selectors.EVENT_READ)
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not selector.select(remaining):
                raise RunnerError('Hermes deadline exceeded')
            chunk = os.read(process.stdout.fileno(), min(8192, MAX_RUN_BYTES + 1 - len(raw)))
            if not chunk:
                return raw
            raw.extend(chunk)
            if len(raw) > MAX_RUN_BYTES:
                raise RunnerError('Hermes output exceeded limit')


def _terminal_answer(raw):
    started = False
    result = None
    for line in raw.decode('utf-8').split('\n'):
        if not line:
            continue
        event = json.loads(line, object_pairs_hook=_unique_object)
        if not isinstance(event, dict) or result is not None:
            raise RunnerError('invalid Hermes output')
        kind = event.get('type')
        if not started and kind == 'system' and event.get('subtype') == 'init':
            started = True
        elif started and kind == 'result':
            result = event
        elif not (started and kind == 'text' and isinstance(event.get('text'), str)):
            raise RunnerError('unexpected Hermes event')
    if (result is None or type(result.get('exit_code')) is not int or result['exit_code'] != 0
            or 'error' in result or result.get('replay_gap') or not isinstance(result.get('text'), str)):
        raise RunnerError('no successful Hermes result')
    return result['text']


class HermesRunner:
    """Use only a locally reviewed Hermes CLI and dedicated, already authorized Hermes home."""

    def __init__(self, reviewed_hermes, hermes_home, provider, model, *, timeout=MAX_RUN_SECONDS):
        executable, home = Path(reviewed_hermes), Path(hermes_home)
        if (not executable.is_absolute() or not executable.is_file() or not os.access(executable, os.X_OK)
                or not home.is_absolute()
                or provider not in ('openai-codex', 'nous')
                or not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9_./-]{0,127}', model)
                or not 0 < timeout <= MAX_RUN_SECONDS):
            raise RunnerError('invalid operator Hermes configuration')
        try:
            owner_home = Path(pwd.getpwuid(os.geteuid()).pw_dir).resolve()
            st = home.stat(follow_symlinks=False)
            resolved_home = home.resolve()
            if (not stat.S_ISDIR(st.st_mode) or st.st_uid != os.geteuid() or st.st_mode & 0o077
                    or resolved_home == owner_home or resolved_home.is_relative_to((owner_home / '.hermes').resolve())):
                raise RunnerError('not a dedicated private Hermes home')
        except (OSError, KeyError):
            raise RunnerError('invalid operator Hermes configuration') from None
        self.executable, self.home = executable, resolved_home
        self.provider, self.model, self.timeout = provider, model, timeout

    def __call__(self, prompt):
        argv = [str(self.executable), 'chat', '--safe-mode', '--toolsets=', '--max-turns', '1',
                '--format', 'stream-json', '--provider', self.provider, '--model', self.model, '--query=' + prompt]
        # No shell, external session routing, injected env credentials, terminal controls or gateway mode flags.
        env = {'PATH': os.defpath, 'HOME': str(self.home), 'HERMES_HOME': str(self.home),
               'LANG': 'C.UTF-8', 'TERM': 'dumb', 'NO_COLOR': '1', 'HERMES_REDACT_SECRETS': '1',
               'PYTHONDONTWRITEBYTECODE': '1'}
        deadline = time.monotonic() + self.timeout
        try:
            with subprocess.Popen(argv, cwd=self.home, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                  stderr=subprocess.DEVNULL, start_new_session=True, shell=False) as process:
                try:
                    raw = _read_cli(process, deadline)
                    remaining = deadline - time.monotonic()
                    if remaining <= 0 or process.wait(timeout=remaining) != 0:
                        raise RunnerError('Hermes did not exit successfully')
                finally:
                    if process.returncode is None:
                        try:
                            os.killpg(process.pid, signal.SIGKILL)
                        except ProcessLookupError:
                            pass
            return _terminal_answer(raw)
        except (OSError, ValueError, RecursionError, subprocess.TimeoutExpired):
            raise RunnerError('Hermes invocation failed') from None


def main(argv=None):
    if argv is None:
        argv = sys.argv[1:]
    if len(argv) == 2 and argv[0] == '--init-journal':
        try:
            init_journal(Path(argv[1]))
        except (OSError, sqlite3.Error, ValueError):
            print('Journal provisioning refused.', file=sys.stderr)
            return 2
        return 0
    parser = argparse.ArgumentParser(description='Poll one manual Lumo question. Never publishes a heartbeat.')
    parser.add_argument('--spool-dir', required=True, type=Path)
    parser.add_argument('--journal-dir', required=True, type=Path)
    parser.add_argument('--reviewed-hermes', required=True, type=Path,
                        help='absolute path to the exact locally verified Hermes launcher')
    parser.add_argument('--hermes-home', required=True, type=Path,
                        help='dedicated, authorized Hermes home; never point this at the live gateway')
    parser.add_argument('--provider', required=True, choices=('openai-codex', 'nous'))
    parser.add_argument('--model', required=True)
    options = parser.parse_args(argv)
    try:
        runner = HermesRunner(options.reviewed_hermes, options.hermes_home, options.provider, options.model)
    except RunnerError:
        parser.exit(2, 'Invalid operator Hermes configuration.\n')
    outcome = consume(options.spool_dir, options.journal_dir, runner)
    print(outcome)
    return 2 if outcome in ('invalid-spool', 'io-error') else 0


if __name__ == '__main__':
    raise SystemExit(main())
