import assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { test } from 'node:test';
import { startApi } from './backend.mjs';

const entry = (id) => ({
  id,
  name: id,
  url: 'https://app.example/',
  category: 'Tools',
  icon: 'app',
  description: '',
});
const card = (type, options = {}) => ({ id: type, type, size: 'medium', ...options });
const legacy = {
  apps: [entry('one'), entry('two')],
  favorites: ['two', 'one'],
  widgets: ['plex', 'apps', 'storage'],
  theme: 'light',
};

async function fixture(t) {
  const dir = await mkdtemp(join(tmpdir(), 'lumo-layout-'));
  let app;
  const restart = async () => {
    await app?.close();
    app = await startApi(dir);
  };
  t.after(async () => {
    await app?.close();
    await rm(dir, { recursive: true, force: true });
  });
  await restart();
  const send = (method, path, payload, headers) =>
    app.request({ method, url: '/api/' + path, payload, headers: { 'x-lumo': '1', ...headers } });
  const client = (session) => {
    const auth = session ? { cookie: session.headers['set-cookie'].split(';')[0] } : {};
    return {
      get: (path = 'dashboard?layout=3') => send('GET', path, undefined, auth),
      put: (payload, tag, path = 'dashboard?layout=3') =>
        send('PUT', path, payload, tag ? { ...auth, 'if-match': tag } : auth),
    };
  };
  const setup = await send('POST', 'setup', {
    username: 'admin',
    password: randomBytes(24).toString('hex'),
    code: (await readFile(join(dir, 'setup-code'), 'utf8')).trim(),
  });
  assert.equal(setup.statusCode, 200);
  const member = async () => {
    const user = { username: 'member', password: randomBytes(24).toString('hex') };
    const cookie = setup.headers['set-cookie'].split(';')[0];
    assert.equal((await send('POST', 'users', user, { cookie })).statusCode, 201);
    return client(await send('POST', 'login', user));
  };
  const database = (work) => {
    const db = new DatabaseSync(join(dir, 'lumo.sqlite'));
    try {
      work(db);
    } finally {
      db.close();
    }
  };
  return { ...client(setup), guest: client(), restart, member, database };
}

test('authenticated layout 3 reads lift the effective v2 dashboard without changing older views', async (t) => {
  const f = await fixture(t);
  assert.equal((await f.guest.get()).statusCode, 401);
  assert.equal((await f.guest.put(legacy)).statusCode, 401);
  const initial = await f.get();
  assert.deepEqual(
    initial.json().cards,
    ['apps', 'favorites', 'system'].map((type) => card(type)),
  );
  const v2 = await f.get('dashboard?layout=2');
  assert.notEqual(initial.headers.etag, v2.headers.etag);
  assert.equal((await f.put(legacy, v2.headers.etag, 'dashboard')).statusCode, 200);
  const lifted = await f.get();
  assert.deepEqual(lifted.json(), { ...legacy, cards: legacy.widgets.map((type) => card(type)), groups: [] });
  assert.deepEqual((await f.get('dashboard?layout=2')).json(), legacy);
  assert.deepEqual((await f.get('dashboard')).json(), { ...legacy, widgets: ['apps', 'storage'] });
  await f.restart();
  assert.equal((await f.get()).headers.etag, lifted.headers.etag);
});

const layout = {
  ...legacy,
  cards: [
    card('plex', { name: 'Movies', metric: 'plays' }),
    card('apps', { size: 'small' }),
    card('uptime', { period: 'day', monitors: ['u1', 'u2'] }),
    card('storage', { threshold: 10, drives: [{ id: 'local' }, { id: 'd1', label: 'Media' }] }),
    card('apps', { id: 'extra', size: 'large' }),
  ],
  groups: [{ id: 'g1', name: 'Group', items: ['two', 'one'] }],
};

test('saving layout 3 returns the derived projection and persists both rollback views', async (t) => {
  const f = await fixture(t);
  const initial = await f.get();
  const saved = await f.put({ ...layout, widgets: ['ignored'] }, initial.headers.etag);
  assert.equal(saved.statusCode, 200);
  assert.deepEqual(saved.json(), layout);
  assert.ok(saved.headers.etag);
  assert.notEqual(saved.headers.etag, initial.headers.etag);
  await f.restart();
  const current = await f.get();
  assert.deepEqual(current.json(), layout);
  assert.equal(current.headers.etag, saved.headers.etag);
  assert.deepEqual((await f.get('dashboard?layout=2')).json(), legacy);
  assert.deepEqual((await f.get('dashboard')).json(), { ...legacy, widgets: ['apps', 'storage'] });
});

test('only the current layout 3 tag can save, even on a card-only edit', async (t) => {
  const f = await fixture(t);
  const initial = await f.get();
  const baseTag = (await f.get('dashboard?layout=2')).headers.etag;
  for (const tag of [undefined, '*', baseTag]) {
    assert.equal((await f.put(initial.json(), tag)).statusCode, 412);
  }
  const changed = initial.json();
  changed.cards[0].name = 'Renamed';
  const results = await Promise.all([
    f.put(changed, initial.headers.etag),
    f.put(changed, initial.headers.etag),
  ]);
  assert.deepEqual(results.map((r) => r.statusCode).sort(), [200, 412]);
  assert.equal((await f.get('dashboard?layout=2')).headers.etag, baseTag);
  assert.notEqual((await f.get()).headers.etag, initial.headers.etag);
  assert.deepEqual((await f.get()).json(), changed);
});

test('invalid cards, options, or dashboard fields never replace the saved document', async (t) => {
  const f = await fixture(t);
  const saved = await f.put(layout, (await f.get()).headers.etag);
  const badCards = [
    [null],
    [card('unknown')],
    [card('apps'), card('apps')],
    Array.from({ length: 33 }, (_, i) => card('apps', { id: `c${i}` })),
    ...[
      { id: null },
      { id: 'a/b' },
      { id: '' },
      { id: 'a'.repeat(65) },
      { name: ' ' },
      { name: 'n'.repeat(33) },
      { size: 'huge' },
      { url: 'https://other.example' },
      { metric: 'cpu' },
      { period: 'year' },
      { target: 'sensor.x' },
    ].map((opt) => [card('ha', opt)]),
    ...[[], null, ['u1', 'u1'], [''], [123], Array.from({ length: 129 }, (_, i) => `m${i}`)].map(
      (monitors) => [card('uptime', { monitors })],
    ),
    ...[
      null,
      [],
      [null],
      [{ id: 'a' }, { id: 'a' }],
      [{ id: 'a', label: '' }],
      [{ id: 'a', label: 'a'.repeat(25) }],
      [{ id: 'a', extra: 1 }],
      [{ id: 'x/y' }],
      ['a', 'b', 'c', 'd'].map((id) => ({ id })),
    ].map((drives) => [card('storage', { drives })]),
    [card('storage', { threshold: 12 })],
    [card('storage', { threshold: '5' })],
    [card('apps', { metric: 'plays' })],
    [card('plex', { metric: 'download' })],
    [card('unifi', { metric: 'streams' })],
    [card('storage', { period: 'day' })],
  ];
  for (const fields of [
    { theme: 'purple' },
    { userId: 2 },
    { favorites: ['missing'] },
    { apps: [null] },
    { cards: false },
    { cards: undefined },
    ...badCards.map((cards) => ({ cards })),
  ]) {
    const response = await f.put({ ...layout, ...fields }, saved.headers.etag);
    assert.equal(response.statusCode, 400, JSON.stringify(fields));
  }
  assert.deepEqual((await f.get()).json(), layout);
});

test('discovery keys survive restart and legacy writes without changing legacy shortcuts', async (t) => {
  const f = await fixture(t);
  const before = await f.get();
  const layout = { ...before.json(), apps: [{ ...entry('one'), discoveryKey: 'a'.repeat(64) }] };
  const saved = await f.put(layout, before.headers.etag);
  assert.equal(saved.statusCode, 200);
  await f.restart();
  assert.deepEqual((await f.get()).json(), layout);
  for (const discoveryKey of [null, true, 'https://example.test/', 'g'.repeat(64), 'a'.repeat(63)]) {
    const invalid = { ...layout, apps: [{ ...entry('one'), discoveryKey }] };
    assert.equal((await f.put(invalid, saved.headers.etag)).statusCode, 400);
  }
  const old = await f.get('dashboard?layout=2');
  assert.deepEqual(old.json().apps, [entry('one')]);
  assert.equal((await f.put(old.json(), old.headers.etag, 'dashboard?layout=2')).statusCode, 200);
  assert.deepEqual((await f.get()).json().apps, layout.apps);
  assert.equal((await f.put({ ...layout, apps: [] }, saved.headers.etag)).statusCode, 200);
  const empty = await f.get();
  assert.equal((await f.put({ ...empty.json(), apps: [entry('one')] }, empty.headers.etag)).statusCode, 200);
  assert.deepEqual((await f.get()).json().apps, [entry('one')]);
});

test('groups accept existing app IDs longer than the card and group ID limit', async (t) => {
  const f = await fixture(t);
  const id = 'a'.repeat(65);
  const apps = [...legacy.apps, { ...entry('third'), id }];
  const v2 = await f.get('dashboard?layout=2');
  assert.equal((await f.put({ ...legacy, apps }, v2.headers.etag, 'dashboard')).statusCode, 200);
  const current = await f.get();
  const groups = [{ id: 'g1', name: 'Tools', items: [id] }];
  assert.equal((await f.put({ ...current.json(), groups }, current.headers.etag)).statusCode, 200);
  assert.deepEqual((await f.get()).json().groups, groups);
});

test('groups only reference saved apps once across the whole layout', async (t) => {
  const f = await fixture(t);
  const initial = await f.get();
  const group = layout.groups[0];
  for (const groups of [
    undefined,
    null,
    [null],
    [{ ...group, items: [] }],
    [{ ...group, items: ['missing'] }],
    [{ ...group, items: ['one', 'one'] }],
    [group, { ...group, id: 'g2', items: ['two'] }],
    [
      { ...group, items: ['one'] },
      { ...group, items: ['two'] },
    ],
    [{ ...group, id: 'a/b' }],
    [{ ...group, name: '' }],
    [{ ...group, name: 'g'.repeat(37) }],
    [{ ...group, cluster: 'n1' }],
  ]) {
    assert.equal(
      (await f.put({ ...layout, groups }, initial.headers.etag)).statusCode,
      400,
      JSON.stringify(groups),
    );
  }
  const apps = Array.from({ length: 33 }, (_, i) => entry(`a${i}`));
  const groups = apps.map(({ id }) => ({ id, name: 'g'.repeat(36), items: [id] }));
  const full = { ...layout, apps, favorites: ['a0'], groups };
  assert.equal((await f.put(full, initial.headers.etag)).statusCode, 400);
  groups.pop();
  assert.deepEqual((await f.put(full, initial.headers.etag)).json(), full);
});

test('members have independent layouts with only base cards and local storage', async (t) => {
  const f = await fixture(t);
  const member = await f.member();
  const initial = await member.get();
  assert.notEqual(initial.headers.etag, (await f.get()).headers.etag);
  const types = [
    'plex',
    'ha',
    'unifi',
    'uptime',
    'cluster',
    'wan',
    'dns',
    'containers',
    'download',
    'weather',
    'backup',
  ];
  const admin = { ...layout, widgets: types.slice(0, 3), cards: types.map((type) => card(type)) };
  assert.deepEqual((await f.put(admin, (await f.get()).headers.etag)).json(), admin);
  assert.deepEqual((await member.get()).json(), initial.json());
  for (const restricted of [...admin.cards, card('storage', { drives: [{ id: 'local' }, { id: 'd1' }] })]) {
    const res = await member.put({ ...layout, cards: [restricted] }, initial.headers.etag);
    assert.equal(res.statusCode, 403, restricted.type);
  }
  const own = {
    ...layout,
    widgets: ['storage', 'clock'],
    cards: [card('storage', { drives: [{ id: 'local' }] }), card('clock')],
  };
  assert.deepEqual((await member.put(own, initial.headers.etag)).json(), own);
  assert.deepEqual((await member.get()).json(), own);
  assert.deepEqual((await f.get()).json(), admin);
});

test('an account that loses its admin role no longer reads privileged cards or disk labels', async (t) => {
  const f = await fixture(t);
  assert.equal((await f.put(layout, (await f.get()).headers.etag)).statusCode, 200);
  f.database((db) => db.exec("UPDATE users SET role = 'user'"));
  const current = (await f.get()).json();
  assert.deepEqual(current.widgets, ['apps', 'storage']);
  assert.deepEqual(
    current.cards.map(({ type }) => type),
    current.widgets,
  );
  assert.ok(!JSON.stringify(current).includes('Media'));
  assert.deepEqual((await f.get('dashboard?layout=2')).json().widgets, current.widgets);
});

test('legacy saves preserve layout options and favorites, pruning only deleted app references', async (t) => {
  const f = await fixture(t);
  const saved = await f.put(layout, (await f.get()).headers.etag);
  const v2 = await f.get('dashboard?layout=2');
  const themed = { ...v2.json(), theme: 'dark' };
  const response = await f.put(themed, v2.headers.etag, 'dashboard');
  assert.deepEqual(response.json(), themed);
  assert.deepEqual((await f.get()).json(), { ...layout, theme: 'dark' });
  assert.equal((await f.put(layout, saved.headers.etag)).statusCode, 412);
  const reduced = { ...themed, apps: [entry('one')], favorites: ['one'] };
  assert.equal((await f.put(reduced, response.headers.etag, 'dashboard?layout=2')).statusCode, 200);
  assert.deepEqual((await f.get()).json(), {
    ...layout,
    ...reduced,
    groups: [{ ...layout.groups[0], items: ['one'] }],
  });
  const v2tag = (await f.get('dashboard?layout=2')).headers.etag;
  assert.equal((await f.put(legacy, v2tag, 'dashboard')).statusCode, 200);
  assert.deepEqual((await f.get()).json().groups[0].items, ['one']);
});

test('old tabs cannot reorder a projection that would erase instance settings', async (t) => {
  const f = await fixture(t);
  assert.equal(
    (await f.put(legacy, (await f.get('dashboard?layout=2')).headers.etag, 'dashboard')).statusCode,
    200,
  );
  const stale = await f.get('dashboard?layout=2');
  assert.equal((await f.put(layout, (await f.get()).headers.etag)).statusCode, 200);
  const reordered = { ...legacy, widgets: [...legacy.widgets].reverse() };
  assert.equal((await f.put(reordered, stale.headers.etag, 'dashboard')).statusCode, 412);
  assert.deepEqual((await f.get()).json(), layout);
});

test('widget changes in a rollback image supersede the old cards, not unrelated groups', async (t) => {
  const f = await fixture(t);
  const saved = await f.put(layout, (await f.get()).headers.etag);
  assert.equal(saved.statusCode, 200);
  const updateWidgets = (widgets) =>
    f.database((db) => {
      db.prepare('UPDATE integration_layouts SET widgets = ?').run(JSON.stringify(widgets));
    });
  updateWidgets(['apps', 'ha', 'storage']);
  const fromV2 = await f.get();
  assert.deepEqual(fromV2.json().cards, [card('apps'), card('ha'), card('storage')]);
  assert.deepEqual(fromV2.json().groups, layout.groups);
  assert.equal((await f.put(layout, saved.headers.etag)).statusCode, 412);
  const v1 = { ...legacy, widgets: ['clock'], favorites: [], apps: [] };
  f.database((db) => db.prepare('UPDATE dashboards SET data = ?').run(JSON.stringify(v1)));
  assert.deepEqual((await f.get()).json(), { ...v1, cards: [card('clock')], groups: [] });
  assert.equal(
    (await f.put(legacy, (await f.get('dashboard?layout=2')).headers.etag, 'dashboard')).statusCode,
    200,
  );
  const restored = await f.get();
  assert.deepEqual(restored.json().groups, []);
  assert.deepEqual(
    restored.json().cards,
    legacy.widgets.map((type) => card(type)),
  );
});

test('a failed layout write rolls back both projections; a v1 theme save needs no layout write', async (t) => {
  const f = await fixture(t);
  const original = { ...layout, cards: [card('clock', { name: 'Time' })], widgets: ['clock'] };
  const saved = await f.put(original, (await f.get()).headers.etag);
  assert.equal(saved.statusCode, 200);
  f.database((db) =>
    db.exec(`
    CREATE TRIGGER reject_update BEFORE UPDATE ON dashboard_layouts_v3
    BEGIN SELECT RAISE(ABORT, 'reject layout'); END;
  `),
  );
  const res = await f.put({ ...layout, theme: 'dark', favorites: [] }, saved.headers.etag);
  assert.equal(res.statusCode, 500);
  assert.deepEqual((await f.get()).json(), original);
  const v1 = { ...legacy, widgets: ['clock'] };
  assert.deepEqual((await f.get('dashboard')).json(), v1);
  assert.deepEqual((await f.get('dashboard?layout=2')).json(), v1);
  assert.equal((await f.put({ ...v1, theme: 'dark' }, undefined, 'dashboard')).statusCode, 200);
  assert.deepEqual((await f.get()).json(), { ...original, theme: 'dark' });
});
