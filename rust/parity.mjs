// Exercise both implementations on the same disposable installation. Does not
// import a real volume, contact providers or start a Hermes consumer.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { createBackup, verifyBackup, stageRestore } from '../backup.mjs';
import { startServer, rust } from '../test/backend.mjs';

assert(rust, 'Set LUMO_RUST_BIN to the compiled server');
const credentials = { username: 'owner', password: randomBytes(24).toString('hex') };
const board = '/api/dashboard?layout=3';

async function temp(t) {
  const dir = await mkdtemp(join(tmpdir(), 'lumo-compare-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  return dir;
}

function backup(dir, command, input) {
  return execFileSync(rust, ['backup', command], {
    input, env: { ...process.env, DATA_DIR: dir }, maxBuffer: 64 * 1024 * 1024,
  });
}

async function open(t, dir, binary) {
  const server = await startServer(dir, 'comparison', 'Dashboard <test>', binary);
  t.after(server.close);
  const api = async (path, cookie, body, tag) => {
    const headers = { 'x-lumo': '1', 'content-type': 'application/json' };
    if (cookie) headers.cookie = cookie;
    if (tag) headers['if-match'] = tag;
    const method = body === undefined ? 'GET' : tag ? 'PUT' : 'POST';
    const response = await fetch(server.url + path, { method, headers, body: JSON.stringify(body) });
    assert.equal(response.status, 200, method + ' ' + path + ' returned ' + response.status);
    return {
      data: await response.json(),
      tag: response.headers.get('etag'),
      cookie: response.headers.get('set-cookie')?.split(';')[0],
    };
  };
  return { ...server, api };
}

for (const [name, first, second] of [['Node → Rust', null, rust], ['Rust → Node', rust, null]]) {
  test(name + ' → original preserves users, sessions, all layouts, telemetry and backup format', async t => {
    const dir = await temp(t);
    const a = await open(t, dir, first);
    const code = (await readFile(join(dir, 'setup-code'), 'utf8')).trim();
    const { cookie } = await a.api('/api/setup', null, { ...credentials, code });
    const initial = await a.api(board, cookie);
    const doc = initial.data;
    doc.apps.push({ id: 'media', category: 'Home', name: 'Media', url: 'https://media.example.test/', description: '', icon: 'globe' });
    doc.groups.push({ id: 'g', name: 'Group', items: ['media'] });
    doc.cards.push({ id: 'one', type: 'plex', metric: 'plays', size: 'small' },
      { id: 'two', type: 'storage', size: 'large', drives: [{ id: 'disk' }], threshold: 15 },
      { id: 'three', type: 'uptime', monitors: ['home'], size: 'medium' });
    const saved = await a.api(board, cookie, doc, initial.tag);
    const at = Date.now();
    const history = { up: 23, down: 1, bars: "u".repeat(23) + "d" };
    const snapshot = {
      version: 1, at, apps: [{ name: 'Media', source: 'Proxy', status: 'up', url: doc.apps[0].url }],
      monitors: [{ id: 'home', name: 'Home Assistant', state: 'down', day: history, week: history, observedAt: at, group: false,
        diagnostic: { kind: 'http_status', status: 503 } }],
      disks: [{ id: 'disk', name: 'Archive', free: 14, total: 100 }],
      stats: { backupOk: 2, backupFailed: 1, backupAt: at },
    };
    await writeFile(join(dir, 'discovery.json'), JSON.stringify(snapshot));
    await writeFile(join(dir, 'hermes-aliases.json'), JSON.stringify({
      version: 1, volumes: ['Archive'], monitors: [],
    }), { mode: 0o600 });
    const watch = '/api/attention';
    const { tag } = await a.api(watch, cookie);
    await a.api(watch, cookie, { selected: ['monitor:home', 'disk:disk', 'backup'] }, tag);
    async function readAll(server, session) {
      const results = [];
      for (const path of ['/api/session', '/api/dashboard', '/api/dashboard?layout=2', board, '/api/discovery', watch]) {
        const { data, tag } = await server.api(path, session);
        // Preview signatures are deliberately private to one process.
        for (const check of data.checks ?? []) {
          assert.equal(typeof check.contextTag, 'string');
          delete check.contextTag;
        }
        results.push({ data, tag });
      }
      return results;
    }
    const before = await readAll(a, cookie);
    assert.equal(before[3].tag, saved.tag);
    assert.equal(before[5].data.checks.length, 3);
    const file = first ? backup(dir, 'create') : createBackup(dir, 'test');
    const page = await (await fetch(a.url)).text();
    await a.close();

    const b = await open(t, dir, second);
    const otherPage = await (await fetch(b.url)).text();
    if (process.env.LUMO_NATIVE_UI === '1') {
      // The native executable renders a different shell, with the same persisted metadata.
      const metadata = html => ['application-name', 'version'].map(name =>
        html.match(new RegExp('name="' + name + '" content="([^"]*)"'))?.[1]);
      assert.deepEqual(metadata(otherPage), metadata(page));
      assert.equal(metadata(page)[0], 'Dashboard &lt;test&gt;');
      assert.ok(metadata(page)[1]);
      assert.match(first ? page : otherPage, /_bg\.wasm/);
    } else assert.equal(otherPage, page);
    assert.deepEqual(await readAll(b, cookie), before);
    const { cookie: fresh } = await b.api('/api/login', null, credentials);
    const updated = await b.api(board, fresh, { ...saved.data, theme: 'light' }, saved.tag);
    await b.close();
    const rollback = await open(t, dir, first);
    const after = await rollback.api(board, fresh);
    assert.equal(after.tag, updated.tag);
    assert.deepEqual(after.data, updated.data);

    const other = await temp(t);
    if (second) {
      backup(other, 'verify', file);
      backup(other, 'restore', file);
    } else {
      verifyBackup(other, file);
      stageRestore(other, file);
    }
    const restored = await open(t, other, second);
    assert.equal((await restored.api('/api/session', cookie)).data.user, null);
    const login = await restored.api('/api/login', null, credentials);
    assert.deepEqual((await restored.api(board, login.cookie)).data, saved.data);
    assert.deepEqual((await restored.api(watch, login.cookie)).data.selected, before[5].data.selected);
    assert.equal((await restored.api('/api/discovery', login.cookie)).data.state, 'missing');
  });
}
