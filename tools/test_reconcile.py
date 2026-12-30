from copy import deepcopy
from itertools import product
import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import reconcile as r

CFG = {'api': 'https://portainer.example.test/api', 'endpoint': 1, 'engine': 'engine-id', 'registry': 1,
       'repo': 'ghcr.io/example/lumo', 'source': 'https://github.com/example/lumo', 'stack': 7,
       'name': 'lumo', 'port': 3187, 'label': 'My dashboard', 'tag': 'latest',
       'refs': ['refs/heads/main'], 'state': '/unused', 'keyFile': '/unused', 'keyName': 'PORTAINER_API_KEY'}
A, B = 'sha256:' + 'a' * 64, 'sha256:' + 'b' * 64
RUNTIMES = {
    'node': {
        'User': 'node', 'Entrypoint': ['docker-entrypoint.sh'], 'Cmd': ['node', 'server.mjs'],
        'Healthcheck': {'Test': ['CMD', 'node', '-e', "fetch('http://127.0.0.1:8080/healthz')"
                                 ".then(r=>process.exit(r.ok?0:1)).catch(()=>process.exit(1))"]},
    },
    'rust': {
        'User': '1000:1000', 'Entrypoint': None, 'Cmd': ['/lumo', 'serve'],
        'Healthcheck': {'Test': ['CMD-SHELL', 'wget -q -O /dev/null http://127.0.0.1:8080/healthz || exit 1']},
    },
}


def info(digest, ref='refs/heads/main', run='5', revision='c' * 40, runtime='node'):
    return {'Id': digest, 'RepoDigests': [CFG['repo'] + '@' + digest], 'Architecture': 'amd64', 'Os': 'linux',
            'Config': {**deepcopy(RUNTIMES[runtime]), 'WorkingDir': '/app', 'Volumes': None,
                       'Labels': {'org.opencontainers.image.source': CFG['source'],
                                  'org.opencontainers.image.revision': revision,
                                  'io.lumo.run': run, 'io.lumo.ref': ref}}}


class DockerStatus(r.Portainer):
    """Return local Docker-inspect fixtures without creating a Portainer client."""
    def __init__(self, image_info, container_config):
        self.cfg, self.docker = CFG, '/endpoints/1/docker'
        digest, cid = image_info['Id'], 'd' * 64
        ref = CFG['repo'] + '@' + digest
        self.responses = {
            '/containers/json?all=1': [{'Id': cid, 'Labels': {'com.docker.compose.project': CFG['name']}}],
            '/containers/' + cid + '/json': {
                'Name': '/lumo-lumo-1', 'Image': digest, 'Config': {**container_config, 'Image': ref},
                'State': {'Running': True, 'Health': {'Status': 'healthy'}},
                'HostConfig': {'PortBindings': {'8080/tcp': [{'HostIp': '127.0.0.1', 'HostPort': '3187'}]},
                               'Privileged': False, 'ReadonlyRootfs': True, 'CapDrop': ['ALL'],
                               'SecurityOpt': ['no-new-privileges:true']},
                'Mounts': [{'Name': 'lumo_data', 'Destination': '/app/data'}],
            },
            '/images/' + ref + '/json': image_info,
        }

    def get(self, path):
        return self.responses[path.removeprefix(self.docker)]


class Fake:
    """Stands in for Portainer: one stack, a tag and a health switch."""
    def __init__(self, installed, tagged, runs, healthy=lambda digest: True, runtimes=None):
        self.installed, self.tagged, self.ok, self.puts = installed, tagged, healthy, []
        self.images = {digest: info(digest, run=str(run), revision=digest[7:47],
                                    runtime=(runtimes or {}).get(digest, 'node'))
                       for digest, run in runs.items()}

    def current(self):
        return self.installed

    def inspect(self, digest):
        return r.image(CFG, self.images[digest], digest)

    def healthy(self, digest, sha):
        return self.installed == digest and self.ok(digest)

    def pull(self, tag):
        return self.tagged

    def replace(self, expected, target):
        r.require(self.installed == expected, 'concurrent stack change')
        self.puts.append(target)
        self.installed = target


class Policy(unittest.TestCase):
    def test_config_must_be_complete_and_plain(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / 'c.json'
            path.write_text(json.dumps(CFG))
            self.assertEqual(r.load_config(path), CFG)
            for bad in ({**CFG, 'extra': 1}, {**CFG, 'api': 'http://portainer.example.test/api'},
                        {**CFG, 'refs': []}, {**CFG, 'refs': ['refs/pull/1']}, {**CFG, 'label': 'a\nb'},
                        {k: v for k, v in CFG.items() if k != 'stack'}):
                path.write_text(json.dumps(bad))
                with self.assertRaises(r.Stop):
                    r.load_config(path)

    def test_only_the_exact_stack_shape(self):
        good = r.compose(CFG, A)
        self.assertEqual(r.digest_of(CFG, good), A)
        for changed in (good.replace('127.0.0.1:', ''), good.replace('ghcr.io/', 'other/'),
                        good.replace('read_only: true', 'read_only: false'), good + '  unexpected: {}\n',
                        good.replace('@' + A, ':latest')):
            with self.assertRaises(r.Stop):
                r.digest_of(CFG, changed)

    def test_image_needs_delivery_metadata_from_an_allowed_branch(self):
        self.assertEqual(r.image(CFG, info(A), A), ('c' * 40, 5))
        for bad in (info(A, ref='refs/heads/dev'), info(A, ref='refs/pull/3/merge'), info(A, run='0'),
                    info(A, run='3.5'), info(A, revision='short')):
            with self.assertRaises(r.Stop):
                r.image(CFG, bad, A)
        with self.assertRaises(r.Stop):
            r.image(CFG, info(A), B)
        other = info(A)
        other['Config']['Labels']['org.opencontainers.image.source'] = 'https://github.com/other/fork'
        with self.assertRaises(r.Stop):
            r.image(CFG, other, A)
        self.assertEqual(r.image({**CFG, 'refs': ['refs/heads/dev']}, info(A, ref='refs/heads/dev'), A)[1], 5)

    def test_only_complete_runtime_signatures_are_allowed(self):
        fields = tuple(RUNTIMES['node'])
        for choices in product(RUNTIMES, repeat=len(fields)):
            with self.subTest(choices=choices):
                candidate = info(A)
                candidate['Config'].update({field: deepcopy(RUNTIMES[profile][field])
                                            for field, profile in zip(fields, choices)})
                if len(set(choices)) == 1:
                    self.assertEqual(r.image(CFG, candidate, A), ('c' * 40, 5))
                else:
                    with self.assertRaisesRegex(r.Stop, '^unexpected runtime$'):
                        r.image(CFG, candidate, A)

    def test_runtime_keeps_working_directory_volume_and_entrypoint_checks(self):
        for profile in RUNTIMES:
            for override in ({'WorkingDir': '/'}, {'Volumes': {'/app/data': {}}},
                             {'Entrypoint': ['']}, {'Cmd': ['/lumo']}, {'Healthcheck': None}):
                with self.subTest(profile=profile, override=override):
                    candidate = info(A, runtime=profile)
                    candidate['Config'].update(override)
                    with self.assertRaisesRegex(r.Stop, '^unexpected runtime$'):
                        r.image(CFG, candidate, A)
        candidate = info(A, runtime='rust')
        candidate['Config']['Entrypoint'] = []
        self.assertEqual(r.image(CFG, candidate, A), ('c' * 40, 5))
        del candidate['Config']['Entrypoint']
        self.assertEqual(r.image(CFG, candidate, A), ('c' * 40, 5))
        candidate = info(A)
        del candidate['Config']['Entrypoint']
        with self.assertRaisesRegex(r.Stop, '^unexpected runtime$'):
            r.image(CFG, candidate, A)

    def test_updater_keeps_the_existing_platform_and_repo_digest_checks(self):
        for override in ({'Architecture': 'arm64'}, {'Os': 'windows'},
                         {'RepoDigests': ['ghcr.io/other/fork@' + A]}):
            with self.subTest(override=override), self.assertRaisesRegex(r.Stop, '^image mismatch$'):
                r.image(CFG, {**info(A, runtime='rust'), **override}, A)

    def test_healthy_container_must_use_its_image_runtime(self):
        for installed, actual in product(RUNTIMES, repeat=2):
            with self.subTest(installed=installed, actual=actual):
                expected_image = info(A, runtime=installed)
                container_config = info(A, runtime=actual)['Config']
                if installed == 'rust':
                    del expected_image['Config']['Entrypoint']
                api = DockerStatus(expected_image, container_config)
                self.assertEqual(api.healthy(A, 'c' * 40), installed == actual)
                container_config['Healthcheck'] = RUNTIMES['rust' if actual == 'node' else 'node']['Healthcheck']
                self.assertFalse(DockerStatus(expected_image, container_config).healthy(A, 'c' * 40))


class Reconcile(unittest.TestCase):
    def run_once(self, api, state):
        with tempfile.TemporaryDirectory() as d:
            file = Path(d) / 'state.json'
            if state is not None:
                file.write_text(json.dumps(state))
            try:
                return r.reconcile(api, file, 'latest', seconds=0), json.loads(file.read_text())
            except r.Stop as e:
                return str(e), json.loads(file.read_text()) if file.exists() else None

    def test_same_digest_is_left_alone(self):
        api = Fake(A, A, {A: 5})
        result, state = self.run_once(api, {'active': A})
        self.assertEqual((result['result'], api.puts, state), ('current', [], {'active': A}))

    def test_newer_build_is_deployed_and_recorded(self):
        api = Fake(A, B, {A: 5, B: 6}, runtimes={A: 'node', B: 'rust'})
        result, state = self.run_once(api, {'active': A})
        self.assertEqual((result['result'], api.puts), ('deployed', [B]))
        self.assertEqual(state, {'active': B, 'previous': A})

    def test_older_or_replayed_build_is_refused(self):
        api = Fake(A, B, {A: 5, B: 5})
        result, state = self.run_once(api, {'active': A})
        self.assertEqual((result, api.puts, state), ('stale or replayed build', [], {'active': A}))

    def test_unhealthy_candidate_is_rolled_back_and_quarantined(self):
        api = Fake(A, B, {A: 5, B: 6}, healthy=lambda digest: digest == A, runtimes={A: 'node', B: 'rust'})
        result, state = self.run_once(api, {'active': A})
        self.assertIn('candidate quarantined', result)
        self.assertEqual((api.puts, api.installed, state), ([B, A], A, {'active': A, 'rejected': B}))
        again, _ = self.run_once(api, state)
        self.assertEqual((again['result'], api.puts), ('quarantined', [B, A]))

    def test_unresolved_write_stays_pending_without_a_second_write(self):
        api = Fake(A, B, {A: 5, B: 6})
        result, state = self.run_once(api, {'active': A, 'pending': B})
        self.assertIn('awaiting candidate digest', result)
        self.assertEqual((api.puts, state), ([], {'active': A, 'pending': B}))

    def test_unknown_installed_digest_and_missing_state_stop(self):
        self.assertEqual(self.run_once(Fake(B, B, {B: 6}), {'active': A})[0], 'unexpected installed digest')
        self.assertEqual(self.run_once(Fake(A, A, {A: 5}), None)[0], 'state not initialised')


if __name__ == '__main__':
    unittest.main()
