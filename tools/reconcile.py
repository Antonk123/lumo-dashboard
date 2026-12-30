#!/usr/bin/env python3
"""Pull-based updater for one Lumo installation managed as a Portainer stack.

Run it from a timer on a host you trust. It follows one image tag, accepts only
builds published by this repository's Delivery workflow from the configured
branches, replaces the stack with the exact digest, verifies health and goes
back to the previous digest if the new one does not become healthy.

Usage: reconcile.py /private/path/config.json

The configuration and the state directory are private to the installation and
never belong in version control. See docs/DELIVERY.md for the format.
"""
import base64
import datetime as dt
import fcntl
import json
import os
from pathlib import Path
import re
import shlex
import sys
import time

NODE_RUNTIME = (
    'node', ['docker-entrypoint.sh'], ['node', 'server.mjs'],
    ['CMD', 'node', '-e', "fetch('http://127.0.0.1:8080/healthz')"
     ".then(r=>process.exit(r.ok?0:1)).catch(()=>process.exit(1))"],
)
RUST_RUNTIME = (
    '1000:1000', None, ['/lumo', 'serve'],
    ['CMD-SHELL', 'wget -q -O /dev/null http://127.0.0.1:8080/healthz || exit 1'],
)
TEMPLATE = """services:
  lumo:
    image: {repo}@{digest}
    restart: unless-stopped
    ports:
      - "127.0.0.1:{port}:8080"
    environment:
      LUMO_LABEL: {label}
    volumes:
      - data:/app/data
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    mem_limit: 192m
    pids_limit: 80
volumes:
  data:
"""
DIGEST = r'sha256:[a-f0-9]{64}'
FIELDS = {'api': str, 'endpoint': int, 'engine': str, 'registry': int, 'repo': str, 'source': str,
          'stack': int, 'name': str, 'port': int, 'label': str, 'tag': str, 'refs': list,
          'state': str, 'keyFile': str, 'keyName': str}


class Stop(Exception):
    """Only fixed safe diagnostics may be passed here."""


def require(condition, reason):
    if not condition:
        raise Stop(reason)


def load_config(path):
    cfg = json.loads(Path(path).read_text())
    require(isinstance(cfg, dict) and set(cfg) == set(FIELDS) and
            all(type(cfg[k]) is t for k, t in FIELDS.items()), 'invalid configuration')
    require(re.fullmatch(r'https://[A-Za-z0-9.-]+(:\d+)?/api', cfg['api']) and
            re.fullmatch(r'[a-z0-9./-]+', cfg['repo']) and re.fullmatch(r'[a-z0-9-]{1,32}', cfg['name']) and
            re.fullmatch(r'[A-Za-z0-9 _-]{1,40}', cfg['label']) and re.fullmatch(r'[a-z0-9-]{1,32}', cfg['tag']) and
            0 < cfg['port'] < 65536 and cfg['refs'] and
            all(isinstance(r, str) and re.fullmatch(r'refs/heads/[A-Za-z0-9._/-]+', r) for r in cfg['refs']) and
            re.fullmatch(r'[A-Z][A-Z0-9_]*', cfg['keyName']), 'invalid configuration')
    return cfg


def compose(cfg, digest):
    require(re.fullmatch(DIGEST, digest), 'invalid digest')
    return TEMPLATE.format(repo=cfg['repo'], digest=digest, port=cfg['port'], label=cfg['label'])


def digest_of(cfg, text):
    m = re.search(r'@(sha256:[a-f0-9]{64})', text)
    require(m and text.rstrip() == compose(cfg, m[1]).rstrip(), 'stack drift')
    return m[1]


def runtime(config):
    """Return one complete allowed runtime for an image or a container."""
    health = config.get('Healthcheck')
    if config.get('WorkingDir') != '/app' or not isinstance(health, dict):
        return None
    entrypoint = config.get('Entrypoint')
    # Docker can omit an unset entrypoint or represent it as null or an empty list.
    signature = (config.get('User'), None if entrypoint == [] else entrypoint,
                 config.get('Cmd'), health.get('Test'))
    return signature if signature in (NODE_RUNTIME, RUST_RUNTIME) else None


def image(cfg, info, digest):
    """Return (revision, run number) for an image this installation may run."""
    require(info['Id'] == digest and cfg['repo'] + '@' + digest in info['RepoDigests'] and
            info['Architecture'] == 'amd64' and info['Os'] == 'linux', 'image mismatch')
    c = info['Config']
    require(not c.get('Volumes') and runtime(c) is not None, 'unexpected runtime')
    labels = c['Labels']
    revision, run = labels.get('org.opencontainers.image.revision', ''), labels.get('io.lumo.run', '')
    require(labels.get('org.opencontainers.image.source') == cfg['source'] and
            re.fullmatch('[a-f0-9]{40}', revision), 'wrong image origin')
    require(labels.get('io.lumo.ref') in cfg['refs'] and re.fullmatch('[1-9][0-9]{0,12}', run),
            'missing delivery metadata')
    return revision, int(run)


class Portainer:
    def __init__(self, cfg):
        import requests  # only the live client needs it; policy and tests do not
        self.cfg = cfg
        self.docker = '/endpoints/%d/docker' % cfg['endpoint']
        # Read one named entry; never load a whole environment file into this process.
        with Path(cfg['keyFile']).expanduser().open() as source:
            entries = [shlex.split(line.partition('=')[2], comments=True)
                       for line in source if line.startswith(cfg['keyName'] + '=')]
        require(len(entries) == 1 and len(entries[0]) == 1, 'Portainer key missing')
        self.session = requests.Session()
        self.session.trust_env = False
        self.session.headers['X-API-Key'] = entries[0][0]

    def call(self, path, method='GET', **kw):
        response = self.session.request(method, self.cfg['api'] + path, allow_redirects=False,
                                        timeout=(5, 65 if method != 'GET' else 10), **kw)
        require(response.status_code == 200, 'Portainer HTTP ' + str(response.status_code))
        return response

    def get(self, path):
        return self.call(path).json()

    def current(self):
        cfg = self.cfg
        s = self.get('/stacks/%d' % cfg['stack'])
        require((s['Id'], s['Name'], s['EndpointId'], s['Type'], s['Status']) ==
                (cfg['stack'], cfg['name'], cfg['endpoint'], 2, 1) and
                not any(s.get(k) for k in ('GitConfig', 'AutoUpdate', 'Env', 'AdditionalFiles')),
                'unexpected stack metadata')
        require(self.get(self.docker + '/info')['ID'] == cfg['engine'], 'wrong Docker engine')
        return digest_of(cfg, self.get('/stacks/%d/file' % cfg['stack'])['StackFileContent'])

    def image_info(self, digest):
        compose(self.cfg, digest)
        return self.get(self.docker + '/images/' + self.cfg['repo'] + '@' + digest + '/json')

    def inspect(self, digest):
        return image(self.cfg, self.image_info(digest), digest)

    def pull(self, tag):
        cfg = self.cfg
        require(tag == cfg['tag'] or re.fullmatch('sha-[a-f0-9]{40}', tag), 'invalid tag')
        registries = self.get('/endpoints/%d/registries' % cfg['endpoint'])
        require(any(x['Id'] == cfg['registry'] for x in registries), 'registry not configured')
        header = base64.b64encode(json.dumps({'registryId': cfg['registry']}).encode()).decode()
        r = self.call(self.docker + '/images/create', 'POST', headers={'X-Registry-Auth': header},
                      params={'fromImage': cfg['repo'], 'tag': tag, 'platform': 'linux/amd64'})
        items = [json.loads(line) for line in r.iter_lines() if line.strip()]
        require(not any('error' in i or 'errorDetail' in i for i in items), 'registry pull failed')
        hashes = [i['status'][8:] for i in items if i.get('status', '').startswith('Digest: ')]
        require(len(hashes) == 1, 'missing digest')
        image(cfg, self.get(self.docker + '/images/' + cfg['repo'] + ':' + tag + '/json'), hashes[0])
        return hashes[0]

    def healthy(self, digest, sha):
        cfg, name = self.cfg, self.cfg['name']
        targets = [x for x in self.get(self.docker + '/containers/json?all=1')
                   if x.get('Labels', {}).get('com.docker.compose.project') == name]
        if len(targets) != 1:
            return False
        cid = targets[0]['Id']
        require(re.fullmatch('[a-f0-9]{64}', cid), 'invalid container id')
        c = self.get(self.docker + '/containers/' + cid + '/json')
        conf, host = c['Config'], c['HostConfig']
        signature = runtime(conf)
        if not (signature is not None and
                c['Name'] == '/%s-lumo-1' % name and c['Image'] == digest and
                conf['Image'] == cfg['repo'] + '@' + digest and
                conf['Labels']['org.opencontainers.image.revision'] == sha and
                c['State']['Running'] and c['State']['Health']['Status'] == 'healthy' and
                host['PortBindings'] == {'8080/tcp': [{'HostIp': '127.0.0.1', 'HostPort': str(cfg['port'])}]} and
                not host['Privileged'] and host['ReadonlyRootfs'] and host['CapDrop'] == ['ALL'] and
                host['SecurityOpt'] == ['no-new-privileges:true'] and len(c['Mounts']) == 1 and
                c['Mounts'][0]['Name'] == name + '_data' and c['Mounts'][0]['Destination'] == '/app/data'):
            return False
        # A stack override must not switch even to the other supported runtime.
        info = self.image_info(digest)
        revision, _ = image(cfg, info, digest)
        return revision == sha and runtime(info['Config']) == signature

    def replace(self, expected, target):
        require(self.current() == expected, 'concurrent stack change')
        self.call('/stacks/%d?endpointId=%d' % (self.cfg['stack'], self.cfg['endpoint']), 'PUT',
                  json={'stackFileContent': compose(self.cfg, target), 'pullImage': False, 'prune': False, 'env': []})


def save(file, value):
    tmp = file.with_suffix('.tmp')
    with tmp.open('w') as f:
        json.dump(value, f, sort_keys=True)
        f.flush()
        os.fsync(f.fileno())
    tmp.replace(file)
    directory = os.open(file.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)


def verify(api, digest, sha, seconds):
    end = time.monotonic() + seconds
    while True:
        if api.healthy(digest, sha) and api.current() == digest:
            return
        if time.monotonic() >= end:
            raise Stop('health deadline exceeded')
        time.sleep(min(3, seconds))


def restore(api, file, state, seconds):
    good, bad = state['active'], state['pending']
    rollback = state.get('rollback_pending', False)
    phase = 'rollback' if rollback else 'deployment'
    try:
        current = api.current()
        require(current in (good, bad), 'operator change during rollback')
        if rollback:
            require(current == good, 'awaiting prior digest')
        else:
            # The original PUT may still land, even after many healthy baseline reads.
            require(current == bad, 'awaiting candidate digest')
        prior, _ = api.inspect(good)
        if not rollback:
            # Record intent before sending so an interruption cannot cause a retry.
            save(file, {**state, 'rollback_pending': True})
            phase = 'rollback'
            api.replace(bad, good)
        verify(api, good, prior, seconds)
    except Exception as e:
        reason = str(e) if isinstance(e, Stop) else type(e).__name__
        raise Stop(f'{phase} PUT unresolved: {reason}; pending until verified or manually resolved') from None
    save(file, {'active': good, 'rejected': bad})
    raise Stop('deployment aborted, prior digest verified, candidate quarantined')


def reconcile(api, file, tag, seconds=55):
    # The state file is created once by the operator with the digest the stack was installed with.
    require(file.exists(), 'state not initialised')
    state = json.loads(file.read_text())
    if 'pending' in state:
        restore(api, file, state, seconds)
    old = api.current()
    require(state['active'] == old, 'unexpected installed digest')
    prior, previous_run = api.inspect(old)
    require(api.healthy(old, prior), 'current service not ready')
    new = api.pull(tag)
    if old == new:
        return {'result': 'current', 'revision': prior, 'digest': old, 'run': previous_run}
    if state.get('rejected') == new:
        return {'result': 'quarantined', 'revision': prior, 'digest': old, 'rejected': new}
    sha, run = api.inspect(new)
    require(run > previous_run, 'stale or replayed build')
    require(api.pull('sha-' + sha) == new and api.pull(tag) == new, 'promotion changed')
    require(api.current() == old and api.healthy(old, prior), 'baseline changed')
    transaction = {'active': old, 'pending': new}
    save(file, transaction)
    try:
        api.replace(old, new)
        verify(api, new, sha, seconds)
        save(file, {'active': new, 'previous': old})
    except Exception:
        restore(api, file, transaction, seconds)
    return {'result': 'deployed', 'revision': sha, 'digest': new, 'previous': old, 'run': run}


def tick(api, root, tag, seconds=55):
    try:
        result = reconcile(api, root / 'state.json', tag, seconds)
    except Exception as e:
        result = {'result': 'failed', 'reason': str(e) if isinstance(e, Stop) else type(e).__name__}
    result['at'] = dt.datetime.now(dt.timezone.utc).isoformat()
    save(root / 'last.json', result)
    if result['result'] == 'deployed':
        save(root / 'last-deployment.json', result)
    print(json.dumps(result, sort_keys=True), flush=True)
    return int(result['result'] in ('failed', 'quarantined'))


def main(argv):
    require(len(argv) == 2, 'usage: reconcile.py CONFIG')
    os.umask(0o077)
    cfg = load_config(argv[1])
    root = Path(cfg['state']).expanduser()
    if (root / 'paused').exists():
        return 0
    with (root / 'deploy.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        return tick(Portainer(cfg), root, cfg['tag'])


if __name__ == '__main__':
    try:
        sys.exit(main(sys.argv))
    except Exception as e:
        print('Reconciler unavailable: ' + (str(e) if isinstance(e, Stop) else type(e).__name__), file=sys.stderr)
        sys.exit(1)
