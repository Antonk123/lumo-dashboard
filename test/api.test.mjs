import { test } from 'node:test';
import { DatabaseSync } from 'node:sqlite';
import assert from 'node:assert/strict';
import { mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';
import Fastify from 'fastify';
import { registerApi } from '../api.mjs';

async function fixture(t) {
  const dir = await mkdtemp(join(tmpdir(), 'lumo-api-'));
  const codePath = join(dir, 'setup-code');
  const code = async () => (await readFile(codePath, 'utf8')).trim();
  let app;
  async function restart() {
    await app?.close();
    app = Fastify();
    await registerApi(app, dir);
  }
  t.after(async () => {
    await app?.close();
    await rm(dir, { recursive: true, force: true });
  });
  await restart();
  const get = (url, cookie) => app.inject({ url: '/api/' + url, headers: cookie ? { cookie } : {} });
  const send = (url, payload, headers = {}, remoteAddress = '127.0.0.1') =>
    app.inject({
      remoteAddress,
      method: url === 'dashboard' ? 'PUT' : 'POST',
      url: '/api/' + url,
      payload,
      headers: { host: 'lumo.example', 'x-lumo': '1', 'content-type': 'application/json', ...headers },
    });
  const admin = { username: 'Admin_1', password: randomBytes(24).toString('hex') };
  const setup = async () => send('setup', { ...admin, code: await code() });
  return { dir, codePath, code, restart, get, send, admin, setup };
}

test('first boot keeps the setup code private and stable across restarts', async (t) => {
  const f = await fixture(t);
  const res = await f.get('session');
  const initial = await f.code();
  assert.ok(/^[A-Za-z0-9_-]{43,}$/.test(initial));
  assert.equal((await stat(f.codePath)).mode & 0o777, 0o600);
  assert.equal((await stat(join(f.dir, 'lumo.sqlite'))).mode & 0o777, 0o600);
  assert.equal(res.headers['cache-control'], 'no-store');
  assert.ok(!res.body.includes(initial));
  assert.deepEqual(res.json(), { needsSetup: true, user: null });
  await f.restart();
  assert.ok((await f.code()) === initial);
});

function cookieOf(res) {
  assert.equal(res.statusCode, 200);
  assert.ok(res.headers['set-cookie']);
  return res.headers['set-cookie'].split(';')[0];
}

function denied(res, status) {
  assert.equal(res.statusCode, status);
  assert.deepEqual(Object.keys(res.json()), ['error']);
  assert.equal(typeof res.json().error, 'string');
  assert.ok(res.json().error.length > 0);
}

test('only the operator code enrolls one admin and issues a durable, opaque session', async (t) => {
  const f = await fixture(t);
  const code = await f.code();
  denied(await f.send('setup', { ...f.admin, code: 'x'.repeat(code.length) }), 403);
  const result = await f.setup();
  const cookie = cookieOf(result);
  const flags = result.headers['set-cookie'];
  assert.ok(flags.includes('HttpOnly') && flags.includes('SameSite=Strict') && flags.includes('Secure'));
  assert.ok(/Max-Age=\d+/.test(flags));
  const session = { needsSetup: false, user: { username: f.admin.username, role: 'admin' } };
  assert.deepEqual(result.json(), session);
  await assert.rejects(stat(f.codePath), { code: 'ENOENT' });
  await f.restart();
  await assert.rejects(stat(f.codePath), { code: 'ENOENT' });
  assert.deepEqual((await f.get('session', cookie)).json(), session);
  assert.deepEqual((await f.get('session')).json(), { needsSetup: false, user: null });
  denied(await f.send('setup', { ...f.admin, username: 'another', code }), 409);
  const data = await readFile(join(f.dir, 'lumo.sqlite'));
  for (const secret of [code, f.admin.password, cookie.split('=')[1]]) assert.ok(!data.includes(secret));
});

test('mutations require same-origin JSON and the Lumo header; errors stay generic', async (t) => {
  const f = await fixture(t);
  const body = { ...f.admin, code: await f.code() };
  for (const headers of [
    { 'x-lumo': '' },
    { origin: 'null' },
    { origin: 'https://other.example' },
    { origin: 'http://lumo.example' },
    { origin: 'https://lumo.example:8443' },
  ]) {
    const res = await f.send('setup', body, headers);
    denied(res, 403);
    assert.equal(res.headers['access-control-allow-origin'], undefined);
  }
  denied(await f.send('setup', '{}', { 'content-type': 'text/plain' }), 415);
  const bad = await f.send('setup', '{' + body.password);
  denied(bad, 400);
  assert.ok(!bad.body.includes(body.password));
  const host = 'lumo.example:8443';
  cookieOf(
    await f.send('setup', body, {
      host,
      origin: 'https://' + host,
      'content-type': 'application/json; charset=utf-8',
    }),
  );
});

test('invalid usernames and passwords leave setup open; concurrent enrollment has a single winner', async (t) => {
  const f = await fixture(t);
  const body = { ...f.admin, code: await f.code() };
  for (const username of ['ab', 'a'.repeat(33), 'bad name', 'éclair', 123]) {
    denied(await f.send('setup', { ...body, username }), 400);
  }
  for (const password of ['x'.repeat(11), 'x'.repeat(129), null]) {
    denied(await f.send('setup', { ...body, password }), 400);
  }
  const results = await Promise.all(
    ['a.b', 'Z-'.repeat(16)].map((username) => f.send('setup', { ...body, username })),
  );
  assert.deepEqual(results.map((r) => r.statusCode).sort(), [200, 409]);
});

test('only loopback peers using loopback hosts may use an HTTP origin and cookie', async (t) => {
  const f = await fixture(t);
  const body = { ...f.admin, code: await f.code() };
  const local = { host: 'localhost:8080', origin: 'http://localhost:8080' };
  denied(await f.send('setup', body, local, '192.0.2.1'), 403);
  const res = await f.send('setup', body, local);
  cookieOf(res);
  assert.ok(!res.headers['set-cookie'].includes('Secure'));
});

test('login authenticates stored credentials; logout revokes the session server-side', async (t) => {
  const f = await fixture(t);
  const cookie = cookieOf(await f.setup());
  const out = await f.send('logout', {}, { cookie });
  assert.equal(out.statusCode, 200);
  assert.ok(out.headers['set-cookie'].includes('Max-Age=0'));
  assert.equal((await f.get('session', cookie)).json().user, null);
  await f.restart();
  const wrong = await f.send('login', { ...f.admin, password: 'not-the-password' });
  const missing = await f.send('login', { ...f.admin, username: 'unknown' });
  denied(wrong, 401);
  denied(missing, 401);
  assert.deepEqual(wrong.json(), missing.json());
  const login = await f.send('login', f.admin);
  const fresh = cookieOf(login);
  assert.ok(fresh !== cookie);
  assert.deepEqual(login.json(), { needsSetup: false, user: { username: f.admin.username, role: 'admin' } });
  assert.deepEqual((await f.get('session', fresh)).json(), login.json());
  const later = Date.now() + 12 * 60 * 60 * 1000;
  t.mock.method(Date, 'now', () => later);
  assert.equal((await f.get('session', fresh)).json().user, null);
  denied(await f.get('dashboard', fresh), 401);
});

test('burst limits are per IP on login without limiting session reads', async (t) => {
  const f = await fixture(t);
  for (let i = 0; i < 8; i++) denied(await f.send('login', {}), 400);
  denied(await f.send('login', {}), 429);
  denied(await f.send('login', {}, {}, '192.0.2.2'), 400);
  assert.equal((await f.get('session')).statusCode, 200);
});

async function addMember(f, cookie) {
  const member = { username: 'some.user', password: randomBytes(16).toString('hex') };
  const result = await f.send('users', { ...member, role: 'admin' }, { cookie });
  assert.equal(result.statusCode, 201);
  assert.deepEqual(result.json(), { user: { username: member.username, role: 'user' } });
  return member;
}

test('only admins can create accounts, always as regular users', async (t) => {
  const f = await fixture(t);
  denied(await f.send('users', f.admin), 401);
  const cookie = cookieOf(await f.setup());
  denied(await f.send('users', { ...f.admin, username: '!' }, { cookie }), 400);
  const member = await addMember(f, cookie);
  denied(await f.send('users', { ...member, username: member.username.toUpperCase() }, { cookie }), 409);
  const login = await f.send('login', member);
  assert.equal(login.json().user.role, 'user');
  denied(await f.send('users', { ...member, username: 'more' }, { cookie: cookieOf(login) }), 403);
  assert.equal((await f.get('session', cookie)).json().user.role, 'admin');
});

const defaults = { apps: [], favorites: [], widgets: ['apps', 'favorites', 'system'], theme: 'dark' };
const item = {
  id: 'media-1',
  name: 'Movies',
  url: 'http://server:8080/view?q=one#two',
  category: 'Media & TV',
  description: '',
  icon: 'media-player',
};
const dashboard = {
  apps: [item],
  favorites: [item.id],
  widgets: ['clock', 'storage', 'apps'],
  theme: 'system',
};

test('private dashboard reads and writes survive restart without affecting other users', async (t) => {
  const f = await fixture(t);
  denied(await f.get('dashboard'), 401);
  denied(await f.send('dashboard', dashboard), 401);
  const admin = cookieOf(await f.setup());
  const member = await addMember(f, admin);
  const cookie = cookieOf(await f.send('login', member));
  assert.deepEqual((await f.get('dashboard', cookie)).json(), defaults);
  assert.deepEqual((await f.send('dashboard', dashboard, { cookie })).json(), dashboard);
  await f.restart();
  assert.deepEqual((await f.get('dashboard', cookie)).json(), dashboard);
  assert.deepEqual((await f.get('dashboard', admin)).json(), defaults);
  const light = { ...defaults, widgets: [], theme: 'light' };
  assert.deepEqual((await f.send('dashboard', light, { cookie: admin })).json(), light);
  assert.deepEqual((await f.get('dashboard', cookie)).json(), dashboard);
});

test('invalid dashboard shapes, duplicates and out-of-range fields never overwrite saved state', async (t) => {
  const f = await fixture(t);
  const cookie = cookieOf(await f.setup());
  const apps = Array.from({ length: 9 }, (_, i) => ({
    ...item,
    id: `app-${i}`,
    name: 'n'.repeat(48),
    url: 'https://[::1]:8000/',
    category: 'c'.repeat(36),
    icon: 'a'.repeat(40),
    description: 'd'.repeat(100),
  }));
  const full = {
    ...dashboard,
    apps,
    favorites: apps.slice(0, 8).map((a) => a.id),
    widgets: [...defaults.widgets, 'storage', 'clock'],
  };
  assert.deepEqual((await f.send('dashboard', full, { cookie })).json(), full);
  for (const fields of [
    { theme: 'blue' },
    { widgets: ['unknown'] },
    { widgets: ['clock', 'clock'] },
    { widgets: [...full.widgets, 'apps'] },
    { favorites: ['missing'] },
    { favorites: [item.id, item.id] },
    { apps, favorites: apps.map((a) => a.id) },
    { apps: [item, item] },
    { apps: [null] },
    { apps: 'none' },
    { widgets: null },
    { favorites: false },
    { userId: 1 },
  ])
    denied(await f.send('dashboard', { ...dashboard, ...fields }, { cookie }), 400);
  for (const fields of [
    { id: '' },
    { id: 'A_B' },
    { id: 1 },
    { icon: 'No!' },
    { icon: 'i'.repeat(41) },
    { name: '  ' },
    { name: 'n'.repeat(49) },
    { category: '' },
    { category: 'c'.repeat(37) },
    { description: 'd'.repeat(101) },
    { description: null },
    { extra: 'unexpected' },
  ])
    denied(await f.send('dashboard', { ...defaults, apps: [{ ...item, ...fields }] }, { cookie }), 400);
  assert.deepEqual((await f.get('dashboard', cookie)).json(), full);
});

test('app URLs must be absolute HTTP(S) links without user information', async (t) => {
  const f = await fixture(t);
  const cookie = cookieOf(await f.setup());
  for (const url of [
    'javascript:void(0)',
    'data:text/plain,test',
    'ftp://node',
    '/relative',
    '//node',
    'http:node',
    'https:///node',
    'https://node:80000',
    'http://user@node',
    'http://user:pass@node',
    'https://@node',
    'http://',
    'https://bad host',
    'http://node\n',
    null,
  ])
    denied(await f.send('dashboard', { ...dashboard, apps: [{ ...item, url }] }, { cookie }), 400);
  const saved = { ...dashboard, apps: [{ ...item, url: 'https://service.internal:9443/a@b' }] };
  assert.deepEqual((await f.send('dashboard', saved, { cookie })).json(), saved);
});

test('unknown API paths get safe JSON errors without echoing the URL', async (t) => {
  const f = await fixture(t);
  const response = await f.get('not-a-route?example=untrusted');
  denied(response, 404);
  assert.ok(!response.body.includes('untrusted'));
});

test('discovery is admin-only and read-only; never forwards provider options or stale status', async (t) => {
  const f = await fixture(t),
    cookie = cookieOf(await f.setup());
  denied(await f.get('discovery'), 401);
  const member = await addMember(f, cookie);
  denied(await f.get('discovery', cookieOf(await f.send('login', member))), 403);
  const read = async () => (await f.get('discovery', cookie)).json();
  assert.equal((await read()).state, 'missing');
  const file = join(f.dir, 'discovery.json');
  const data = {
    version: 1,
    at: Date.now(),
    apps: [
      {
        name: 'Plex',
        url: 'https://movies.example.test',
        source: 'Proxy',
        category: 'Media',
        status: 'up',
        privateField: 'ignored',
      },
      { name: 'Unsafe', url: 'https://app.example.test/?token=ignored', source: 'Homepage' },
      { name: 'Plex', url: 'https://movies.example.test/', source: 'Portainer', status: 'running' },
      { name: 'Other', url: 'javascript:void(0)', source: 'Portainer' },
    ],
    metrics: { streams: 0, plays: 3, clients: 24, lights: 2, version: '2026.1', ignored: true },
    disks: [
      { name: 'Media', free: 0, total: 200, secret: 'ignored' },
      { name: 'Bad', free: 300, total: 100 },
    ],
  };
  await writeFile(file, JSON.stringify(data));
  const value = await read();
  assert.equal(value.state, 'fresh');
  assert.equal(value.apps.length, 1);
  assert.equal(value.apps[0].status, 'up');
  assert.deepEqual(value.apps[0].sources, ['Proxy', 'Portainer']);
  assert.equal(value.metrics.streams, 0);
  assert.equal(value.disks.length, 1);
  assert.equal(value.disks[0].free, 0);
  assert.ok(!JSON.stringify(value).includes('ignored'));
  assert.deepEqual((await f.get('dashboard', cookie)).json(), defaults);
  data.at -= 600000;
  await writeFile(file, JSON.stringify(data));
  const stale = await read();
  assert.equal(stale.state, 'stale');
  assert.equal(stale.apps[0].status, 'unknown');
  assert.deepEqual(stale.metrics, {});
  assert.deepEqual(stale.disks, []);
  await writeFile(file, 'not json');
  assert.equal((await read()).state, 'invalid');
  await writeFile(file, ' '.repeat(524289));
  assert.equal((await read()).state, 'invalid');
});
test('integration widgets survive a restart and stale writes cannot replace a dashboard', async (t) => {
  const f = await fixture(t),
    cookie = cookieOf(await f.setup());
  const original = await f.get('dashboard', cookie),
    tag = original.headers.etag;
  assert.ok(tag);
  const changed = {
    ...defaults,
    widgets: ['plex', 'ha', 'unifi', 'storage', 'clock', 'apps', 'system', 'favorites'],
  };
  const saved = await f.send('dashboard', changed, { cookie, 'if-match': tag });
  assert.equal(saved.statusCode, 200);
  assert.notEqual(saved.headers.etag, tag);
  denied(await f.send('dashboard', defaults, { cookie, 'if-match': tag }), 412);
  await f.restart();
  assert.deepEqual((await f.get('dashboard?layout=2', cookie)).json(), changed);
  const db = new DatabaseSync(join(f.dir, 'lumo.sqlite'), { readOnly: true });
  const legacy = JSON.parse(db.prepare('SELECT data FROM dashboards').get().data);
  db.close();
  assert.deepEqual(legacy.widgets, ['storage', 'clock', 'apps', 'system', 'favorites']);
  assert.deepEqual((await f.get('dashboard', cookie)).json(), legacy);
  denied(await f.send('dashboard', defaults, { cookie }), 412);
});
