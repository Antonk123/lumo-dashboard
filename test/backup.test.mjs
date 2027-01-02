import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { mkdtemp, readFile, readdir, rename, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { gunzipSync, gzipSync } from 'node:zlib';
import { rust, startServer } from './backend.mjs';

const password = randomBytes(24).toString('hex');
const headers = { 'x-lumo': '1', 'content-type': 'application/json' };
function run(dir, command, input) {
  const result = spawnSync(rust, ['backup', command], { input, env: { ...process.env, DATA_DIR: dir } });
  // A command that refuses before it has read its input closes the pipe. The
  // callers still check the exit status and the output.
  if (result.error?.code !== 'EPIPE') assert.ifError(result.error);
  return result;
}

function checked(dir, command, input) {
  const result = run(dir, command, input);
  assert.equal(result.status, 0, String(result.stderr));
  return result.stdout;
}

async function volume(t) {
  const dir = await mkdtemp(join(tmpdir(), 'lumo-backup-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  return dir;
}
async function start(t, dir, label) {
  const { url, close: stop } = await startServer(dir, 'local', label);
  t.after(stop);
  const post = (path, body) =>
    fetch(`${url}/api/${path}`, { method: 'POST', headers, body: JSON.stringify({ username: 'owner', password, ...body }) });
  const cookieOf = (res) => {
    assert.equal(res.status, 200);
    return res.headers.get('set-cookie').split(';')[0];
  };
  return {
    url,
    stop,
    setup: async () => cookieOf(await post('setup', { code: (await readFile(join(dir, 'setup-code'), 'utf8')).trim() })),
    login: async () => cookieOf(await post('login')),
    get: (cookie) => fetch(`${url}/api/dashboard?layout=3`, { headers: { cookie } }),
    async addApp(cookie, id) {
      const current = await this.get(cookie);
      const doc = await current.json();
      doc.apps.push({ id, name: id, category: 'Test', description: '', icon: 'globe', url: 'https://app.example.test' });
      return fetch(`${url}/api/dashboard?layout=3`, {
        method: 'PUT',
        headers: { ...headers, cookie, 'if-match': current.headers.get('etag') },
        body: JSON.stringify(doc),
      });
    },
    apps: async function (cookie) {
      return (await (await this.get(cookie)).json()).apps.map((app) => app.id);
    },
  };
}
const watchlist = JSON.stringify({ version: 1, items: [] });

async function enrolled(t) {
  const dir = await volume(t);
  const app = await start(t, dir, 'Original');
  const cookie = await app.setup();
  assert.equal((await app.addApp(cookie, 'kept')).status, 200);
  await writeFile(join(dir, 'attention-watchlist.json'), watchlist, { mode: 0o600 });
  return { dir, app, cookie };
}
const leftovers = async (dir) => (await readdir(dir)).filter((name) => /^\.backup|^restore-pending/.test(name));

test('a backup of a running instance restores accounts, dashboards and settings on an empty volume', async (t) => {
  const { dir, app, cookie } = await enrolled(t);
  await writeFile(join(dir, 'discovery.json'), '{}');
  const bytes = checked(dir, 'create');
  const doc = JSON.parse(gunzipSync(bytes));
  assert.deepEqual(Object.keys(doc.files), ['lumo.sqlite', 'settings.json', 'attention-watchlist.json']);
  assert.equal((await app.get(cookie)).status, 200, 'a backup must not sign anyone out');
  assert.deepEqual(await leftovers(dir), []);

  const target = await volume(t);
  const first = await start(t, target, 'Empty');
  const restored = checked(target, 'restore', bytes);
  assert.match(String(restored), /Restart Lumo/);
  assert.match(await (await fetch(first.url)).text(), /content="Empty"/, 'nothing changes before the restart');
  await first.stop();

  const second = await start(t, target, 'Ignored');
  assert.match(await (await fetch(second.url)).text(), /content="Original"/);
  assert.equal((await second.get(cookie)).status, 401, 'old sessions must not return');
  assert.deepEqual(await second.apps(await second.login()), ['kept']);
  assert.equal(await readFile(join(target, 'attention-watchlist.json'), 'utf8'), watchlist);
  assert.equal((await stat(join(target, 'lumo.sqlite'))).mode & 0o777, 0o600);
  assert.ok(!(await readdir(target)).includes('setup-code'));
  assert.deepEqual(await leftovers(target), []);
});

test('replaced data is kept and can be brought back with the same commands', async (t) => {
  const { dir, app, cookie } = await enrolled(t);
  const old = checked(dir, 'create');
  assert.equal((await app.addApp(cookie, 'later')).status, 200);
  checked(dir, 'restore', old);
  const pending = run(dir, 'restore', old);
  assert.equal(pending.status, 1);
  assert.match(String(pending.stderr), /already waiting/);
  await app.stop();

  const restored = await start(t, dir);
  assert.deepEqual(await restored.apps(await restored.login()), ['kept']);
  const previous = (await readdir(dir)).find((name) => name.startsWith('before-restore-'));
  assert.equal((await stat(join(dir, previous))).mode & 0o777, 0o700);
  checked(dir, 'restore', checked(join(dir, previous), 'create'));
  await restored.stop();

  const undone = await start(t, dir);
  assert.deepEqual(await undone.apps(await undone.login()), ['kept', 'later']);
});

test('startup resumes an interrupted restore and preserves the replaced files exactly once', async (t) => {
  const { dir, app } = await enrolled(t);
  const bytes = checked(dir, 'create');
  await app.stop();
  const names = ['lumo.sqlite', 'lumo.sqlite-journal', 'settings.json', 'attention-watchlist.json', 'hermes-aliases.json'];
  const target = await volume(t);
  for (const name of names) await writeFile(join(target, name), 'old ' + name);
  checked(target, 'restore', bytes);

  // Model a stop just after installing the new database. The Rust unit test
  // checks every rename boundary; here startup must open the resumed volume.
  const pending = join(target, 'restore-pending');
  for (const name of ['lumo.sqlite-journal', 'lumo.sqlite']) {
    await rename(join(target, name), join(pending, name));
  }
  await rename(join(pending, 'new', 'lumo.sqlite'), join(target, 'lumo.sqlite'));

  const resumed = await start(t, target);
  assert.deepEqual(await resumed.apps(await resumed.login()), ['kept']);
  await resumed.stop();
  const restarted = await start(t, target);
  assert.deepEqual(await restarted.apps(await restarted.login()), ['kept']);
  await restarted.stop();
  const previous = (await readdir(target)).filter(name => name.startsWith('before-restore-'));
  assert.equal(previous.length, 1);
  for (const name of names) {
    assert.equal(await readFile(join(target, previous[0], name), 'utf8'), 'old ' + name);
  }
  assert.deepEqual(await leftovers(target), []);
  await assert.rejects(stat(join(target, 'hermes-aliases.json')), { code: 'ENOENT' });
  assert.equal(await readFile(join(target, 'attention-watchlist.json'), 'utf8'), watchlist);
});

test('damaged, foreign and incomplete backups are refused without touching data', async (t) => {
  const { dir, app } = await enrolled(t);
  const bytes = checked(dir, 'create');
  const change = (edit) => {
    const doc = JSON.parse(gunzipSync(bytes));
    edit(doc);
    return gzipSync(JSON.stringify(doc));
  };
  const settings = (doc) => doc.files['settings.json'];
  const bad = {
    empty: Buffer.alloc(0),
    truncated: bytes.subarray(0, bytes.length - 20),
    text: Buffer.from('hello'),
    foreign: gzipSync('{}'),
    newer: change((doc) => (doc.formatVersion = 2)),
    altered: change((doc) => (settings(doc).data = Buffer.from('{"label":"Other"}').toString('base64'))),
    path: change((doc) => (doc.files['../escape'] = settings(doc))),
    missing: change((doc) => delete doc.files['lumo.sqlite']),
    database: change((doc) => (doc.files['lumo.sqlite'] = settings(doc))),
  };
  const before = await readdir(dir);
  for (const [name, input] of Object.entries(bad)) {
    assert.equal(run(dir, 'verify', input).status, 1, name);
    assert.equal(run(dir, 'restore', input).status, 1, name);
  }
  assert.deepEqual(await readdir(dir), before);
  const refused = run(dir, 'restore', bad.truncated);
  assert.equal(refused.status, 1);
  assert.match(String(refused.stderr), /incomplete/);
  assert.equal(run(dir, 'verify', bytes).status, 0);
  assert.deepEqual(await readdir(dir), before);
  await app.stop();
});

test('a directory without an enrolled administrator gives an error and no output', async (t) => {
  const dir = await volume(t);
  const missing = run(dir, 'create');
  assert.equal(missing.status, 1);
  assert.deepEqual(await readdir(dir), [], 'create must not make a database');
  await start(t, dir);
  const fresh = run(dir, 'create');
  assert.equal(fresh.status, 1);
  assert.equal(fresh.stdout.length, 0);
  assert.match(String(fresh.stderr), /no administrator/);
  assert.deepEqual(await leftovers(dir), []);
});

test('a save waits for a short database lock held by another process', async (t) => {
  const { dir, app, cookie } = await enrolled(t);
  const holder = spawn(process.execPath, ['--no-warnings', '-e', `
    const { DatabaseSync } = require('node:sqlite');
    const db = new DatabaseSync(process.argv[1]);
    db.exec('BEGIN IMMEDIATE');
    console.log('locked');
    setTimeout(() => { db.exec('COMMIT'); db.close(); }, 400);`, join(dir, 'lumo.sqlite')]);
  t.after(() => holder.kill());
  await once(holder.stdout, 'data');
  assert.equal((await app.addApp(cookie, 'during')).status, 200);
});
