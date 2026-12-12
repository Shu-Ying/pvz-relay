#!/usr/bin/python3 -I
"""Root-only receiver and serialized systemd worker. Never extract untrusted tar paths."""
import fcntl
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
import uuid

ROOT = Path('/opt/pvz-relay-server')
STATE = ROOT / 'state'
STAGE = ROOT / 'staging'
PENDING = STATE / 'pending_update.json'
QUEUE = STATE / 'outbox.json'
LIVE = STATE / 'version.json'
JOURNAL = STATE / 'installing.json'
SIGNAL = STATE / 'control'
UNIT = 'pvz-relay-server'
BIN = UNIT + '-linux-x64'
CONFIG = 'game_config.json'
FILES = {BIN: 96 << 20, CONFIG: 8 << 20, 'release.json': 1024, 'version.json': 65536}
SUMS = 'SHA256SUMS'
BASE = 'https://pvz.diuse.work/internal/pvz/'
HEALTH = 'http://127.0.0.1:8765/health'


def read(path, default=None):
    return json.loads(path.read_bytes()) if path.exists() else default


def write(path, value, mode=0o600):
    data = value if isinstance(value, bytes) else json.dumps(value).encode()
    tmp = path.with_suffix('.tmp')
    with tmp.open('wb') as f:
        f.write(data)
        os.fchmod(f.fileno(), mode)
        f.flush()
        os.fsync(f)
    tmp.replace(path)


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def check(folder):
    expected = ''.join(f'{sha(folder / name)}  {name}\n' for name in FILES)
    if (folder / SUMS).read_text() != expected:
        raise ValueError('digest mismatch')
    with (folder / BIN).open('rb') as f:
        header = f.read(20)
    if header[:6] != b'\x7fELF\x02\x01' or header[18:20] != b'\x3e\x00':
        raise ValueError('expected x86-64 ELF')
    if not isinstance(json.loads((folder / CONFIG).read_bytes(),
                                 parse_constant=lambda v: int(v)), dict):
        raise ValueError('invalid config')
    meta = read(folder / 'release.json')
    manifest = read(folder / 'version.json')
    tag = meta['tag']
    if (not isinstance(manifest.get('changelog'), str) or type(manifest.get('min_protocol')) is not int
            or not re.fullmatch(r'v\d+\.\d+\.\d+(?:-[a-zA-Z0-9.-]+)?', tag, re.ASCII)
            or len(tag) > 48 or tag != 'v' + manifest['latest_version']
            or not re.fullmatch('[0-9a-f]{40}', meta['source_sha'])
            or type(meta['protocol']) is not int or meta['protocol'] <= 0
            or meta['protocol'] != manifest['min_protocol']):
        raise ValueError('release metadata mismatch')
    for platform in ('windows', 'android'):
        item = manifest[platform]
        if not item['url'].startswith('https://') or not re.fullmatch('[0-9a-f]{64}', item['sha256']):
            raise ValueError('invalid platform')
    return meta


def health():
    try:
        with urllib.request.urlopen(HEALTH, timeout=2) as response:
            data = json.load(response)
            if isinstance(data, dict) and data.get('status') == 'ok':
                return data
    except (OSError, ValueError, http.client.HTTPException):
        pass
    return {}


def empty(data):
    return all(type(data.get(k)) is int and data[k] == 0 for k in ('online_clients', 'active_rooms'))


def enqueue(event, p, **extra):
    queue = read(QUEUE, [])
    if event in ('client_only_live', 'completed'):
        queue = [job for job in queue if job['api'] != 'version']
        queue.append(dict(api='version', body={}, sha256=sha(LIVE)))
    if event == 'warning_15m':
        queue = [j for j in queue if j['body'].get('event') != 'scheduled']
    else:
        queue = [j for j in queue if j['body'].get('event') not in ('scheduled', 'warning_15m')]
    data = health()
    body = dict(event=event, version=p['target_version'], execute_at=p['execute_at'], id=p['id'],
                online_clients=data.get('online_clients', 0), active_rooms=data.get('active_rooms', 0),
                reason='', log_tail='')
    body.update(extra)
    queue.append(dict(api='notify', body=body))
    write(QUEUE, queue)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def flush():
    queue = read(QUEUE, [])
    # Publish the current manifest before sending the completion message.
    deadline = time.monotonic() + 12
    client = urllib.request.build_opener(NoRedirect)
    for job in sorted(queue[:], key=lambda j: j['api'] != 'version'):
        if time.monotonic() >= deadline:
            break
        try:
            token = next((line.split('=', 1)[1] for line in Path('/etc/pvz-admin.env').read_text().splitlines()
                          if line.startswith('PVZ_SHARED_SECRET=')), '')
            if len(token) < 32:
                raise ValueError('missing shared secret')
            headers = {'Content-Type': 'application/json', 'Authorization': 'Bearer ' + token}
            payload = json.dumps(job['body'], ensure_ascii=False).encode()
            if job['api'] == 'version':
                payload = LIVE.read_bytes()
                headers['X-Pvz-Sha256'] = hashlib.sha256(payload).hexdigest()
            req = urllib.request.Request(BASE + job['api'], payload, headers)
            with client.open(req, timeout=4) as response:
                result = json.load(response)
                if not isinstance(result, dict) or result.get('ok') is not True:
                    continue
                if job['api'] == 'version' and result.get('sha256') != headers['X-Pvz-Sha256']:
                    continue
        except (OSError, ValueError, http.client.HTTPException) as e:
            print('retry', job['api'], e, file=sys.stderr)
            continue
        queue.remove(job)
        write(QUEUE, queue)


def receive():
    with tempfile.TemporaryDirectory(dir=STAGE) as tmp:
        folder = Path(tmp)
        limits = {**FILES, SUMS: 1024}
        with tarfile.open(fileobj=sys.stdin.buffer, mode='r|') as tar:
            for member in tar:
                if (not member.isfile() or member.name not in limits
                        or not 0 < member.size <= limits.pop(member.name)):
                    raise ValueError('unexpected member')
                (folder / member.name).write_bytes(tar.extractfile(member).read())
        if limits:
            raise ValueError('missing files')
        meta = check(folder)
        dest = STAGE / meta['tag']
        if dest.exists():
            if sha(dest / SUMS) != sha(folder / SUMS):
                raise ValueError('tag already staged with different hashes')
            check(dest)
        else:
            folder.rename(dest)
    data = health()
    now = int(time.time())
    p = dict(target_version=meta['tag'], scheduled_at=now, execute_at=now + 7200,
             id=uuid.uuid4().hex, initial_empty=empty(data), last_sample=now,
             empty_since=now if empty(data) else None, warned=False,
             online_clients=data.get('online_clients'), active_rooms=data.get('active_rooms'))
    if sha(dest / BIN) == sha(ROOT / UNIT) and sha(dest / CONFIG) == sha(ROOT / CONFIG):
        if not verified(dest, meta, require_version=False):
            raise RuntimeError('live server unhealthy or protocol mismatch')
        PENDING.unlink(missing_ok=True)
        write(LIVE, (dest / 'version.json').read_bytes(), 0o644)
        enqueue('client_only_live', p)
    else:
        write(PENDING, p, 0o644)
        enqueue('scheduled', p)
    print('accepted', meta['tag'])


def run(*args):
    return subprocess.check_output(args, timeout=45, text=True, errors='replace').strip()


def verified(folder, meta, require_version=True):
    try:
        run('systemctl', 'is-active', '--quiet', UNIT)
        pid = run('systemctl', 'show', '-p', 'MainPID', '--value', UNIT)
        data = health()
        return (data.get('protocol_version') == meta['protocol']
                and (not require_version or data.get('release_version') == meta['tag'][1:])
                and run('sha256sum', f'/proc/{pid}/exe').split()[0] == sha(folder / BIN)
                and sha(ROOT / CONFIG) == sha(folder / CONFIG)
                and run('systemctl', 'show', '-p', 'MainPID', '--value', UNIT) == pid)
    except (OSError, subprocess.SubprocessError):
        return False


def prepare(source, name):
    tmp = ROOT / (name + '.new')
    tmp.unlink(missing_ok=True)
    shutil.copyfile(source, tmp)
    tmp.chmod(0o755 if name == UNIT else 0o644)
    shutil.chown(tmp, 'pvz-relay', 'pvz-relay')
    return tmp


def rollback(p, reason):
    error = ''
    try:
        log = run('journalctl', '-u', UNIT, '-n', '20', '--no-pager')[-4000:]
    except Exception as exc:
        log = str(exc)
    try:
        run('systemctl', 'stop', UNIT)
        for name in (UNIT, CONFIG):
            prepare(ROOT / (name + '.bak'), name).replace(ROOT / name)
        write(STATE / 'release.env', (STATE / 'release.bak').read_bytes())
        run('systemctl', 'reset-failed', UNIT)
        run('systemctl', 'restart', UNIT)
        PENDING.unlink(missing_ok=True)
        JOURNAL.unlink()
    except Exception as exc:
        error = str(exc)
    enqueue('rollback_failed', p, reason=reason, rollback_error=error, log_tail=log)


def install(p):
    folder = STAGE / p['target_version']
    meta = check(folder)
    for name in (UNIT, CONFIG):
        shutil.copyfile(ROOT / name, ROOT / (name + '.bak'))
    write(STATE / 'release.bak', (STATE / 'release.env').read_bytes())
    binary = prepare(folder / BIN, UNIT)
    config = prepare(folder / CONFIG, CONFIG)
    write(JOURNAL, p)
    try:
        run('systemctl', 'stop', UNIT)
        binary.replace(ROOT / UNIT)
        config.replace(ROOT / CONFIG)
        write(STATE / 'release.env', f"PVZ_RELAY_RELEASE_VERSION={meta['tag'][1:]}\n".encode())
        run('systemctl', 'restart', UNIT)
        for _ in range(20):
            if verified(folder, meta):
                break
            time.sleep(1)
        else:
            raise RuntimeError('health/version/protocol/hash mismatch')
    except Exception as exc:
        rollback(p, str(exc))
        return
    write(JOURNAL, dict(p, verified=True))
    publish(p)


def publish(p):
    folder = STAGE / p['target_version']
    write(LIVE, (folder / 'version.json').read_bytes(), 0o644)
    enqueue('completed', p)
    PENDING.unlink(missing_ok=True)
    JOURNAL.unlink()


def tick(signal):
    p = read(PENDING)
    command = signal.read(128)
    if command:
        with SIGNAL.open('wb'):
            pass
    if not p:
        return
    if command == f"cancel {p['id']}".encode():
        PENDING.unlink()
        enqueue('cancelled', p)
        return
    now = int(time.time())
    if now >= p['execute_at'] or command == f"trigger_now {p['id']}".encode():
        install(p)
        return
    if now >= p['execute_at'] - 900 and not p['warned']:
        enqueue('warning_15m', p)
        p['warned'] = True
    if not empty(health()) or not 0 <= now - p['last_sample'] <= 50:
        p.update(initial_empty=False, empty_since=None)
    elif p['empty_since'] is None:
        p['empty_since'] = now
    elif now - p['empty_since'] >= (60 if p['initial_empty'] else 180):
        install(p)
        return
    p['last_sample'] = now
    write(PENDING, p, 0o644)


if __name__ == '__main__':
    os.umask(0o077)
    with (STATE / 'lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        signal = SIGNAL.open('rb')
        fcntl.flock(signal, fcntl.LOCK_EX)
        if JOURNAL.exists():
            interrupted = read(JOURNAL)
            if interrupted.get('verified'):
                publish(interrupted)
            else:
                rollback(interrupted, 'interrupted installation')
            flush()
            if JOURNAL.exists():
                sys.exit(1)
        if sys.argv[1:] == ['receive']:
            receive()
        elif sys.argv[1:] == ['tick']:
            tick(signal)
        else:
            sys.exit(2)
        signal.close()
        flush()
