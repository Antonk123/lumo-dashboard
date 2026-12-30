import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, readFile, writeFile, rm } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { randomBytes } from 'node:crypto';
import { rust, startApi } from './backend.mjs';
import { discovery } from '../discovery.mjs';

async function sample(t, extras) {
  const dir = await mkdtemp(join(tmpdir(), 'lumo-telemetry-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  await writeFile(
    join(dir, 'discovery.json'),
    JSON.stringify({ version: 1, at: Date.now(), apps: [], ...extras }),
  );
  if (!rust) return discovery(dir);
  const api = await startApi(dir);
  try {
    const setup = await api.inject({
      method: 'POST', url: '/api/setup', headers: { 'x-lumo': '1' },
      payload: {
        code: (await readFile(join(dir, 'setup-code'), 'utf8')).trim(),
        username: 'operator', password: randomBytes(24).toString('hex'),
      },
    });
    assert.equal(setup.statusCode, 200);
    const cookie = setup.headers['set-cookie'].split(';')[0];
    const feed = await api.inject({ url: '/api/discovery', headers: { cookie } });
    assert.equal(feed.statusCode, 200);
    return feed.json();
  } finally { await api.close(); }
}
test('disk catalogue is independent of the three slots, stable for legacy feeds and excludes collisions with local storage', async (t) => {
  const disk = { name: 'Archive', total: 20, free: 0 };
  const disks = [
    disk,
    ...Array.from({ length: 6 }, (_, i) => ({ ...disk, id: 'v' + i, name: 'Volume ' + i })),
    { ...disk, id: 'local' },
    { ...disk, id: 'v1', name: 'Duplicate' },
    { ...disk, id: 'bad/value' },
  ];
  const feed = await sample(t, { disks });
  assert.equal(feed.disks.length, 7);
  assert.match(feed.disks[0].id, /^[a-z0-9_-]+$/);
  assert.deepEqual(feed.disks[0], (await sample(t, { disks: [disk] })).disks[0]);
  assert.deepEqual(feed.disks.at(-1), disks[6]);
});

test('disks deduplicate by effective ID, not display name', async (t) => {
  const legacy = { name: 'Data', total: 20, free: 1 };
  const [derived] = (await sample(t, { disks: [legacy] })).disks;
  const first = { ...legacy, id: 'one', free: 2 };
  const second = { ...legacy, id: 'two', free: 3 };
  const collision = { ...derived, name: 'Other' };
  const disks = [first, second, legacy, legacy, collision];
  assert.deepEqual((await sample(t, { disks })).disks, [first, second, derived]);
  assert.deepEqual((await sample(t, { disks: [collision, legacy] })).disks, [collision]);
});

test('backupAt must be nonnegative integer milliseconds within the JavaScript Date range', async (t) => {
  const max = 8_640_000_000_000_000;
  for (const backupAt of [0, max, max + 1, -1, 0.5]) {
    const stats = { backupOk: 1, backupAt };
    const feed = await sample(t, { stats });
    assert.deepEqual(feed.stats, backupAt === 0 || backupAt === max ? stats : { backupOk: 1 });
  }
});

test('project only fresh, bounded observations; preserve known zeroes and unknown status separately', async (t) => {
  const node = {
    id: 'node-b',
    name: 'Node B',
    online: null,
    cpu: null,
    ram: null,
    vms: null,
    containers: null,
  };
  const cluster = { id: 'lab', name: 'Lab', quorum: false, nodes: [node] };
  const period = { up: 24, down: 0, bars: 'u'.repeat(24) };
  const monitor = { id: 'm1', name: 'Gallery', state: 'up', day: period, week: period };
  const sensor = { id: 't1', name: 'Outdoor', value: -7.1, unit: '°C' };
  const extras = {
    clusters: [
      { ...cluster, password: 'discard', nodes: [{ ...node, host: 'discard' }] },
      { ...cluster, id: 'other', nodes: [node, node] },
    ],
    monitors: [
      { ...monitor, day: { ...period, url: 'discard' } },
      monitor,
      { ...monitor, id: 'm2', week: { ...period, bars: 'xx' } },
    ],
    sensors: [{ ...sensor, label: 'discard' }],
    stats: { queued: 0, running: -1, temperatureC: -1, blockedPercent: 123, unknown: 'discard' },
    history: { clients: [2, 0], streams: [0, -1], secret: [1] },
  };
  const fresh = await sample(t, extras);
  assert.deepEqual(fresh.clusters, [cluster]);
  assert.deepEqual(fresh.monitors, [monitor]);
  assert.deepEqual(fresh.sensors, [sensor]);
  assert.deepEqual(fresh.stats, { queued: 0, temperatureC: -1 });
  assert.deepEqual(fresh.history, { clients: [2, 0] });
  const stale = await sample(t, { ...extras, at: Date.now() - 600000 });
  for (const key of Object.keys(extras)) assert.equal(stale[key], undefined);
});
