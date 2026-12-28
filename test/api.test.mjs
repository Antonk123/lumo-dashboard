import { test } from 'node:test';
import { DatabaseSync } from 'node:sqlite';
import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, rm, stat, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes, randomUUID } from 'node:crypto';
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
      method: ['dashboard', 'attention'].includes(url) ? 'PUT' : 'POST',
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

const watchMonitor = { id: 'm1', name: 'Media main', state: 'down', day: { up: 0, down: 1, bars: 'd'.repeat(24) } };
watchMonitor.week = watchMonitor.day;
const watchDisk = { id: 'v1', name: 'Media volume', free: 9, total: 100 };
async function watchFeed(f, data = {}) {
  return writeFile(join(f.dir, 'discovery.json'), JSON.stringify({
    version: 1, at: Date.now(), apps: [], monitors: [watchMonitor], disks: [watchDisk],
    stats: { backupOk: 7, backupFailed: 1, backupAt: Date.now() - 1000 }, ...data,
  }));
}
const watchSave = async (f, cookie, selected) => {
  const { headers } = await f.get('attention', cookie);
  return f.send('attention', { selected }, { cookie, 'if-match': headers.etag ?? '"missing-watchlist-tag"' });
};

test('attention requires the editor version and guards selection changes, not live metadata', async t => {
  const f = await fixture(t), cookie = cookieOf(await f.setup());
  const other = cookieOf(await f.send('login', f.admin));
  await watchFeed(f);
  const read = () => f.get('attention', cookie);
  const initial = await read();
  const tag = initial.headers.etag;
  assert.match(tag, /^"[^"\s]+"$/);
  assert.equal((await f.get('attention', other)).headers.etag, tag);
  denied(await f.send('attention', { selected: ['backup'] }, { cookie }), 428);
  denied(await f.send('attention', { selected: ['backup'] }, { cookie, 'if-match': '*' }), 412);
  assert.deepEqual((await read()).json().selected, []);

  const worker = join(f.dir, 'attention-hermes'), generation = randomUUID();
  await mkdir(worker, { mode: 0o700 });
  await writeFile(join(worker, 'heartbeat.json'), JSON.stringify({ version: 1, generation, at: Date.now() }), { mode: 0o600 });
  await writeFile(join(worker, 'request.json'), JSON.stringify({ version: 1, generation, id: randomUUID(), key: 'backup', queuedAt: Date.now() }), { mode: 0o600 });
  await watchFeed(f, { monitors: [{ ...watchMonitor, name: 'Renamed check', state: 'up' }] });
  const refreshed = await read();
  assert.equal(refreshed.json().agentAvailable, true);
  assert.equal(refreshed.json().job.state, 'queued');
  assert.equal(refreshed.headers.etag, tag);

  const results = await Promise.all([
    f.send('attention', { selected: ['monitor:m1'] }, { cookie, 'if-match': tag }),
    f.send('attention', { selected: ['backup'] }, { cookie: other, 'if-match': tag }),
  ]);
  assert.deepEqual(results.map(r => r.statusCode).sort(), [200, 412]);
  const winner = results.find(r => r.statusCode === 200);
  assert.notEqual(winner.headers.etag, tag);
  assert.deepEqual((await read()).json().selected, winner.json().selected);

  const storedPath = join(f.dir, 'attention-watchlist.json');
  const stored = JSON.parse(await readFile(storedPath, 'utf8'));
  assert.deepEqual(Object.keys(stored), ['version', 'items']);
  assert.equal(stored.version, 1);
  assert.deepEqual(stored.items.map(({ key }) => key), winner.json().selected);
  assert.equal((await stat(storedPath)).mode & 0o777, 0o600);
  await watchFeed(f, { monitors: [{ ...watchMonitor, state: 'up' }], stats: { backupOk: 7, backupFailed: 0 } });
  const healthy = await read();
  assert.equal(healthy.json().checks[0].state, 'ok');
  assert.equal(healthy.headers.etag, winner.headers.etag);
  await f.restart();
  assert.equal((await read()).headers.etag, winner.headers.etag);
});

test('attention accepts zero through 24 checks and gives a helpful error at 25', async t => {
  const f = await fixture(t), cookie = cookieOf(await f.setup());
  const monitors = Array.from({ length: 25 }, (_, i) => ({ ...watchMonitor, id: `m${i}`, name: `Check ${i}` }));
  await watchFeed(f, { monitors });
  assert.equal((await f.get('attention', cookie)).json().maxChecks, 24);
  const ids = monitors.map(({ id }) => `monitor:${id}`);
  assert.equal((await watchSave(f, cookie, ids.slice(0, 24))).statusCode, 200);
  const over = await watchSave(f, cookie, ids);
  denied(over, 400);
  assert.match(over.json().error, /up to 24 checks/);
  assert.deepEqual((await f.get('attention', cookie)).json().selected, ids.slice(0, 24));
  assert.equal((await watchSave(f, cookie, [])).statusCode, 200);
});

test('attention offers real Kuma checks, retaining previously selected groups only until removed', async t => {
  const f = await fixture(t), cookie = cookieOf(await f.setup());
  const group = { ...watchMonitor, id: 'u7', name: '2 - Portainer', group: true };
  const child = { ...watchMonitor, id: 'u8', name: 'Portainer', group: false };
  const legacy = { ...watchMonitor, id: 'u9', name: 'Group 9' };
  const unsafe = { ...watchMonitor, id: 'u10', name: 'Another check', group: 'true' };
  const invalid = [unsafe, { ...unsafe, id: 'u11', group: null }, { ...unsafe, id: 'u12', group: 0 }];
  await watchFeed(f, { monitors: [group, child, legacy, ...invalid], disks: [], stats: {} });
  const read = () => f.get('attention', cookie);
  const save = selected => watchSave(f, cookie, selected);
  const catalogue = (await read()).json().available;
  assert.deepEqual(catalogue.map(x => x.key), ['monitor:u8', 'monitor:u9']);
  const { monitors } = (await f.get('discovery', cookie)).json();
  assert.deepEqual(monitors, [group, child, legacy]);
  denied(await save(['monitor:u7']), 400);
  denied(await save(['monitor:u10']), 400);

  await writeFile(join(f.dir, 'attention-watchlist.json'), JSON.stringify({
    version: 1, items: [{ key: 'monitor:u7', label: group.name }],
  }), { mode: 0o600 });
  const existing = (await read()).json();
  assert.deepEqual(existing.selected, ['monitor:u7']);
  assert.equal(existing.available.find(x => x.key === 'monitor:u7').retainOnly, true);
  assert.equal(existing.checks[0].key, 'monitor:u7');
  assert.equal(existing.checks[0].state, 'unknown', 'a retained group must not report an individual outage');
  assert.equal((await save(['monitor:u7', 'monitor:u8'])).statusCode, 200);
  assert.equal((await save(['monitor:u8'])).statusCode, 200);
  denied(await save(['monitor:u7', 'monitor:u8']), 400);
});

test('attention reports unknown for a saved Kuma check whose group flag becomes malformed', async t => {
  const f = await fixture(t), cookie = cookieOf(await f.setup());
  await watchFeed(f, { monitors: [{ ...watchMonitor, group: false }] });
  const saved = await watchSave(f, cookie, ['monitor:m1']);
  assert.equal(saved.statusCode, 200);
  assert.equal(saved.json().checks[0].state, 'down');
  await watchFeed(f, { monitors: [{ ...watchMonitor, group: 'true', name: 'Malformed replacement' }] });
  const missing = (await f.get('attention', cookie)).json();
  assert.deepEqual(missing.selected, ['monitor:m1']);
  assert.deepEqual(missing.checks.map(({ label, state, at }) => [label, state, at]), [['Media main', 'unknown', null]]);
});

test('attention is private and opt-in; its watchlist survives restart independently of the dashboard', async (t) => {
  const f = await fixture(t), owner = cookieOf(await f.setup());
  const member = cookieOf(await f.send('login', await addMember(f, owner)));
  await watchFeed(f);
  denied(await f.get('attention'), 401);
  denied(await f.get('attention', member), 403);
  denied(await f.send('attention', { selected: [] }, { cookie: member }), 403);
  const initial = await f.get('attention', owner);
  assert.equal(initial.statusCode, 200);
  assert.deepEqual(initial.json().selected, []);
  assert.deepEqual(initial.json().checks, []);
  assert.equal(initial.json().available.length, 3);
  assert.equal(initial.json().agentAvailable, false);
  const dashboard = (await f.get('dashboard?layout=3', owner)).body;
  const selected = ['backup', 'disk:v1', 'monitor:m1'];
  const save = await watchSave(f, owner, selected);
  assert.equal(save.statusCode, 200);
  assert.deepEqual(save.json().checks.map(c => [c.key, c.state]), [['monitor:m1', 'down'], ['backup', 'warning'], ['disk:v1', 'warning']]);
  denied(await f.send('attention', { selected: [...selected, 'monitor:m1'] }, { cookie: owner }), 400);
  denied(await watchSave(f, owner, ['monitor:unlisted']), 400);
  await f.restart();
  assert.deepEqual((await f.get('attention', owner)).json().selected, selected);
  assert.equal((await f.get('dashboard?layout=3', owner)).body, dashboard);
});

test('attention separates stale and missing observations from failures and does not lose watchlist IDs', async t => {
  const f = await fixture(t), cookie = cookieOf(await f.setup());
  await watchFeed(f);
  const selected = ['monitor:m1', 'disk:v1', 'backup'];
  assert.equal((await watchSave(f, cookie, selected)).statusCode, 200);
  await watchFeed(f, { at: Date.now() - 600000 });
  const stale = (await f.get('attention', cookie)).json();
  assert.deepEqual(stale.selected, selected);
  assert.deepEqual(stale.checks.map(c=>c.state), ['stale','stale','stale']);
  assert.equal(stale.checks[0].label, 'Media main');
  await watchFeed(f, { monitors: [], disks: [], stats: {} });
  const missing = (await f.get('attention', cookie)).json();
  assert.deepEqual(missing.checks.map(c=>c.state), ['unknown','unknown','unknown']);
  assert.equal(missing.checks[0].at, null);
  await watchFeed(f, { stats: { backupOk: 0, backupFailed: 0 }, disks: [{ ...watchDisk, free: 0 }] });
  const next = (await f.get('attention', cookie)).json();
  assert.equal(next.checks.find(c=>c.key==='backup').state,'unknown');
  assert.equal(next.checks.find(c=>c.key==='disk:v1').state,'warning');
});

test('attention Hermes requires active local worker, owner and a watched check; duplicate submissions produce one request', async t => {
  const f = await fixture(t), owner = cookieOf(await f.setup());
  const member = cookieOf(await f.send('login', await addMember(f, owner)));
  await watchFeed(f, { apps: [{ name: 'Uptime Kuma', url: 'https://kuma.example.test/', source: 'Manual' }] });
  const selection = await watchSave(f, owner, ['monitor:m1']);
  assert.equal(selection.statusCode, 200);
  assert.equal(selection.json().checks[0].url, 'https://kuma.example.test/');
  const request = { key: 'monitor:m1', message: '  What can I check next?\n\tKeep it brief. 🔧  ' }, dir = join(f.dir, 'attention-hermes');
  const submit = (body, headers = { cookie: owner }) => f.send('attention/hermes', body, headers);
  denied(await submit(request, {}), 401);
  denied(await submit(request, { cookie: member }), 403);
  denied(await submit(request), 503);
  await mkdir(dir, { mode: 0o700 });
  const generation = randomUUID();
  await writeFile(join(dir, 'heartbeat.json'), JSON.stringify({ version: 1, generation, at: Date.now() - 300000 }), { mode: 0o600 });
  denied(await submit(request), 503);
  await writeFile(join(dir, 'heartbeat.json'), JSON.stringify({ version: 1, at: Date.now() }), { mode: 0o600 });
  denied(await submit(request), 503);
  await writeFile(join(dir, 'heartbeat.json'), JSON.stringify({ version: 1, generation, at: Date.now() }), { mode: 0o600 });
  denied(await submit({ ...request, key: 'disk:v1' }), 404);
  denied(await submit({ key: request.key }), 400);
  denied(await submit({ ...request, prompt: 'arbitrary text' }), 400);
  denied(await submit(request, { cookie: owner, origin: 'https://another.example.test' }), 403);
  const replies = await Promise.all([submit(request), submit(request)]);
  assert.deepEqual(replies.map(r=>r.statusCode).sort(), [202,409]);
  const job = replies.find(r=>r.statusCode===202).json().job;
  assert.equal(job.state, 'queued');
  const event = JSON.parse(await readFile(join(dir,'request.json'), 'utf8'));
  assert.deepEqual(Object.keys(event).sort(), ['generation','id','key','message','queuedAt','version']);
  assert.equal(event.version, 2);
  assert.equal(event.generation, generation);
  assert.equal(event.id, job.id);
  assert.equal(event.message, request.message);
  assert.ok(!JSON.stringify(event).includes('example.test'));
  assert.equal((await stat(join(dir, 'request.json'))).mode & 0o777, 0o600);
  await f.restart();
  assert.deepEqual((await f.get('attention', owner)).json().job, job);
  await writeFile(join(dir, 'result.json'), JSON.stringify({version:1,id:randomBytes(16).toString('hex'),state:'completed',answer:'Mismatched'}), { mode: 0o600 });
  assert.equal((await f.get('attention', owner)).json().job.state, 'queued');
  await writeFile(join(dir, 'result.json'), JSON.stringify({version:1,id:event.id,state:'completed',answer:'Verify the monitor.'}), { mode: 0o600 });
  assert.deepEqual((await f.get('attention', owner)).json().job, {...job,state:'completed',answer:'Verify the monitor.'});
  const unicodeAnswer = '🔧'.repeat(499) + 'a';
  for (const [answer, expected] of [[unicodeAnswer, { ...job, state: 'completed', answer: unicodeAnswer }], [unicodeAnswer + 'b', job]]) {
    await writeFile(join(dir, 'result.json'), JSON.stringify({ version: 1, id: event.id, state: 'completed', answer }), { mode: 0o600 });
    assert.deepEqual((await f.get('attention', owner)).json().job, expected);
  }
  await writeFile(join(dir, 'result.json'), JSON.stringify({ version: 1, id: event.id, state: 'completed', answer: unicodeAnswer }), { mode: 0o600 });
  denied(await submit(request), 429);
});

test('attention Hermes requires 1–600 UTF-8 bytes of safe visible text, not an escaped-body length', async t => {
  const f = await fixture(t), owner = cookieOf(await f.setup());
  await watchFeed(f);
  await watchSave(f, owner, ['monitor:m1']);
  const dir = join(f.dir, 'attention-hermes');
  await mkdir(dir, { mode: 0o700 });
  await writeFile(join(dir, 'heartbeat.json'), JSON.stringify({ version: 1, generation: randomUUID(), at: Date.now() }), { mode: 0o600 });
  const send = message => f.send('attention/hermes', { key: 'monitor:m1', message }, { cookie: owner });
  for (const message of [null, 1, [], {}, '', ' \t\n\u00a0', '🔧'.repeat(150) + 'x',
    'check\x00', 'check\x1b', 'check\r', 'check\u0085', 'check\u202e', 'check\ud800', '\u200d',
    '  /status', 'Check @file:example', 'Check\n@folder:example', '@url:https://example.invalid/',
    '@git:HEAD', '@diff', '@staged']) {
    denied(await send(message), 400);
  }
  await assert.rejects(stat(join(dir, 'request.json')), { code: 'ENOENT' });
  const message = '🔧'.repeat(150);
  assert.equal((await send(message)).statusCode, 202);
  assert.equal(JSON.parse(await readFile(join(dir, 'request.json'), 'utf8')).message, message);
});

test('attention Hermes keeps the previous protocol result visible without exposing its request metadata', async t => {
  const f = await fixture(t), owner = cookieOf(await f.setup());
  const dir = join(f.dir, 'attention-hermes'), generation = randomUUID(), id = randomUUID(), queuedAt = Date.now();
  await mkdir(dir, { mode: 0o700 });
  const write = (name, value) => writeFile(join(dir, name), JSON.stringify(value), { mode: 0o600 });
  await write('heartbeat.json', { version: 1, generation, at: queuedAt });
  await write('request.json', { version: 1, id, key: 'backup', generation, queuedAt, label: 'Backup jobs',
    source: 'Proxmox Backup Server', state: 'warning', summary: '2 backup jobs failed in the last 24h', at: queuedAt });
  await write('result.json', { version: 1, id, state: 'completed', answer: 'Stored result.' });
  const view = (await f.get('attention', owner)).json();
  assert.deepEqual(view.job, { id, key: 'backup', state: 'completed', answer: 'Stored result.' });
});

test('attention Hermes ignores a linked spool directory and does not create it on behalf of the worker', async t => {
  const f=await fixture(t), cookie=cookieOf(await f.setup());
  await watchFeed(f);
  assert.equal((await watchSave(f, cookie, ['monitor:m1'])).statusCode, 200);
  const target=join(f.dir,'other');
  await mkdir(target,{mode:0o700});
  await writeFile(join(target,'heartbeat.json'),JSON.stringify({version:1,generation:randomUUID(),at:Date.now()}),{mode:0o600});
  await symlink(target,join(f.dir,'attention-hermes'));
  const info=(await f.get('attention',cookie)).json();
  assert.equal(info.agentAvailable,false);
  denied(await f.send('attention/hermes',{key:'monitor:m1',message:'What can I check?'},{cookie}),503);
  await assert.rejects(stat(join(target,'request.json')), {code:'ENOENT'});
});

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
