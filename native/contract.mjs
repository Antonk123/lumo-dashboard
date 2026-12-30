// Shared volumes and backups. Run against disposable installations only.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { startServer, rust } from '../test/backend.mjs';
import { createBackup } from '../backup.mjs';

assert(rust, 'Set LUMO_RUST_BIN to the native binary');
const base = '/api/dashboard?layout=3';
async function temp(t) {
  const dir = await mkdtemp(join(tmpdir(), 'lumo-native-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  return dir;
}
async function instance(t, dir, binary = rust) {
  const server = await startServer(dir, 'native-test', 'My <Lumo>', binary);
  t.after(server.close);
  const api = async (path, cookie, options = {}) => {
    const { method = 'GET', body, tag, status = 200 } = options;
    const headers = { 'x-lumo': '1', 'content-type': 'application/json' };
    if (cookie) headers.cookie = cookie;
    if (tag) headers['if-match'] = tag;
    const r = await fetch(server.url + path, { method, headers, body: JSON.stringify(body) });
    assert.equal(r.status, status, method + ' ' + path + ' returned ' + r.status);
    return { data: await r.json(), tag: r.headers.get('etag'), cookie: r.headers.get('set-cookie')?.split(';')[0] };
  };
  return { ...server, api };
}
function cli(dir, args, input) {
  return execFileSync(rust, args, { env: { ...process.env, DATA_DIR: dir }, input, maxBuffer: 64 * 1024 * 1024 });
}
const owner = { username: 'operator', password: randomBytes(24).toString('hex') };
const member = { username: 'reader', password: randomBytes(24).toString('hex') };

test('import a Node volume or backup, isolate SSR and cache, preserve sessions and invalidate them on restore', async t => {
  const dir = await temp(t);
  const node = await instance(t, dir, null);
  const code = (await readFile(join(dir, 'setup-code'), 'utf8')).trim();
  const { cookie } = await node.api('/api/setup', null, { method: 'POST', body: { ...owner, code } });
  await node.api('/api/users', cookie, { method: 'POST', body: member, status: 201 });
  const original = await node.api(base, cookie);
  original.data.apps.push({ id: 'one', name: 'Owner only', category: 'Tools', url: 'https://one.example.test/', icon: 'globe', description: '<b>literal</b>' });
  original.data.cards.push({ id: 'movie', type: 'plex', metric: 'plays', size: 'small' });
  const saved = await node.api(base, cookie, { method: 'PUT', body: original.data, tag: original.tag });
  await node.close();
  const backup = createBackup(dir, 'node');
  const native = await instance(t, dir);
  const read = await native.api(base, cookie);
  assert.deepEqual(read.data, saved.data);
  assert.equal(read.tag, saved.tag);
  const login = async (server, body) => (await server.api('/api/login', null, { method: 'POST', body })).cookie;
  const reader = await login(native, member);
  for (const [session, privateContent] of [[cookie, true], [reader, false], [null, false]]) {
    const response = await fetch(native.url, { headers: session ? { cookie: session } : {} });
    assert.equal(response.headers.get('cache-control'), 'no-store');
    const page = await response.text();
    assert.equal(page.includes('Owner only'), privateContent);
    assert.ok(!page.includes('<b>literal</b>'));
    assert.ok(!page.includes(owner.password));
    assert.match(page, /_bg\.wasm/);
    assert.doesNotMatch(page, /react-dom|\/src\/main.tsx/);
  }
  assert.equal((await native.api(base, reader)).data.apps.length, 0);
  for (const [auth, expected] of [[reader, 403], [null, 401]]) {
    const res = await fetch(native.url + '/api/events', { headers: auth ? { cookie: auth } : {} });
    assert.equal(res.status, expected);
  }
  const doc = { ...read.data, theme: 'light' };
  const changed = await native.api(base, cookie, { method: 'PUT', tag: read.tag, body: doc });
  assert.notEqual(changed.tag, read.tag);
  await native.api(base, cookie, { method: 'PUT', tag: read.tag, body: saved.data, status: 412 });
  assert.equal((await native.api(base, cookie)).tag, changed.tag);
  const nativeBackup = cli(dir, ['backup','create']);
  await native.close();
  const again = await instance(t, dir);
  assert.deepEqual((await again.api(base, cookie)).data, doc);
  await again.close();
  const rollback = await instance(t, dir, null);
  const old = await rollback.api(base, cookie);
  assert.deepEqual(old.data, doc);
  const revised = { ...old.data, theme: 'dark' };
  await rollback.api(base, cookie, { method: 'PUT', body: revised, tag: old.tag });
  await rollback.close();
  const upgraded = await instance(t, dir);
  assert.deepEqual((await upgraded.api(base, cookie)).data, revised);
  await upgraded.close();
  for (const [input, expected] of [[backup, saved.data], [nativeBackup, doc]]) {
    const destination = await temp(t);
    cli(destination, ['backup','verify'], input);
    cli(destination, ['backup','restore'], input);
    const restored = await instance(t, destination);
    await restored.api(base, cookie, { status: 401 });
    assert.deepEqual((await restored.api(base, await login(restored, owner))).data, expected);
    await restored.close();
  }
});

test('operator publication invalidates an admin stream without sending feed contents', async t => {
  const dir = await temp(t);
  const app = await instance(t, dir);
  const code = (await readFile(join(dir,'setup-code'),'utf8')).trim();
  const { cookie } = await app.api('/api/setup', null, {method:'POST', body:{ ...owner,code }});
  const signal = AbortSignal.timeout(12000);
  const response = await fetch(app.url + '/api/events', { headers:{cookie}, signal });
  assert.match(response.headers.get('content-type'), /text\/event-stream/);
  const reader = response.body.getReader();
  try {
    const decoder = new TextDecoder();
    let stream = '';
    async function event() {
      while (!stream.includes('\n\n')) {
        const { value, done } = await reader.read();
        assert.equal(done, false);
        stream += decoder.decode(value, { stream: true });
      }
      const end = stream.indexOf('\n\n') + 2;
      const frame = stream.slice(0, end);
      stream = stream.slice(end);
      return frame;
    }
    assert.equal(await event(), ': connected\n\n');
    await writeFile(join(dir, 'links.json'), JSON.stringify({ links:[{ name:'Photos', url:'https://photos.example.test/' }] }));
    cli(dir, ['collect', join(dir,'links.json'), dir]);
    assert.equal(await event(), 'data: refresh\n\n');
    assert.equal((await app.api('/api/discovery', cookie)).data.apps[0].name, 'Photos');
  } finally { await reader.cancel(); }
});

test('operator roles revoke live sessions and privileged cache access, and survive backup restore', async t => {
  const dir = await temp(t);
  const app = await instance(t, dir);
  const code = (await readFile(join(dir, 'setup-code'), 'utf8')).trim();
  const { cookie: ownerCookie } = await app.api('/api/setup', null, { method: 'POST', body: { ...owner, code } });
  await app.api('/api/users', ownerCookie, { method: 'POST', body: member, status: 201 });
  const login = (server, body) => server.api('/api/login', null, { method: 'POST', body });
  const original = await login(app, member);
  assert.equal(original.data.user.role, 'user');

  cli(dir, ['admin', 'grant', member.username]);
  await app.api(base, original.cookie, { status: 401 });
  const promoted = await login(app, member);
  assert.equal(promoted.data.user.role, 'admin');
  cli(dir, ['admin', 'grant', member.username]);
  assert.equal((await app.api('/api/session', promoted.cookie)).data.user.role, 'admin');
  const dashboard = await app.api(base, promoted.cookie);
  dashboard.data.cards.push({ id: 'admin-only-fixture', type: 'plex', metric: 'plays', size: 'small' });
  const saved = await app.api(base, promoted.cookie, { method: 'PUT', body: dashboard.data, tag: dashboard.tag });
  const warmed = await app.api(base, promoted.cookie);
  assert.equal(warmed.tag, saved.tag);
  assert.ok(warmed.data.cards.some(card => card.id === 'admin-only-fixture'));
  const backup = cli(dir, ['backup', 'create']);

  const signal = AbortSignal.timeout(12000);
  const stream = await fetch(app.url + '/api/events', { headers: { cookie: promoted.cookie }, signal });
  assert.equal(stream.status, 200);
  const reader = stream.body.getReader();
  try {
    const first = await reader.read();
    assert.match(new TextDecoder().decode(first.value), /connected/);
    cli(dir, ['admin', 'revoke', member.username]);
    await writeFile(join(dir, 'links.json'), JSON.stringify({ links: [{ name: 'Photos', url: 'https://photos.example.test/' }] }));
    cli(dir, ['collect', join(dir, 'links.json'), dir]);
    assert.equal((await reader.read()).done, true, 'a stale stream closes before sending a refresh');
  } finally {
    await reader.cancel();
  }
  assert.equal((await app.api('/api/session', promoted.cookie)).data.user, null);
  await app.api(base, promoted.cookie, { status: 401 });
  await app.api(base, promoted.cookie, { method: 'PUT', body: warmed.data, tag: warmed.tag, status: 401 });
  await app.api('/api/discovery', promoted.cookie, { status: 401 });
  await app.api('/api/attention', promoted.cookie, { status: 401 });

  const demoted = await login(app, member);
  assert.equal(demoted.data.user.role, 'user');
  const filtered = await app.api(base, demoted.cookie);
  assert.ok(!filtered.data.cards.some(card => card.id === 'admin-only-fixture'));
  assert.notEqual(filtered.tag, warmed.tag);
  await app.api(base, demoted.cookie, { method: 'PUT', body: warmed.data, tag: filtered.tag, status: 403 });
  await app.api('/api/discovery', demoted.cookie, { status: 403 });
  await app.api('/api/attention', demoted.cookie, { status: 403 });
  const page = await fetch(app.url, { headers: { cookie: demoted.cookie } });
  assert.equal(page.headers.get('cache-control'), 'no-store');
  assert.doesNotMatch(await page.text(), /admin-only-fixture/);
  assert.equal((await app.api('/api/session', ownerCookie)).data.user.role, 'admin');
  await app.close();

  const destination = await temp(t);
  cli(destination, ['backup', 'verify'], backup);
  cli(destination, ['backup', 'restore'], backup);
  const restored = await instance(t, destination);
  for (const [body, oldCookie] of [[owner, ownerCookie], [member, promoted.cookie]]) {
    await restored.api(base, oldCookie, { status: 401 });
    assert.equal((await login(restored, body)).data.user.role, 'admin');
  }
  await restored.close();
});
