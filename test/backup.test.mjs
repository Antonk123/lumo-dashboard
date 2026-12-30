import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import fs from 'node:fs';
import { mkdtemp, readFile, readdir, rm, stat, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gunzipSync, gzipSync } from 'node:zlib';
import { applyRestore, createBackup, stageRestore, verifyBackup } from '../backup.mjs';
import { rust, startServer } from './backend.mjs';

const password = randomBytes(24).toString('hex');
const headers = { 'x-lumo': '1', 'content-type': 'application/json' };
const cli = fileURLToPath(new URL('../backup.mjs', import.meta.url));
const run = (dir, command, input) =>
  spawnSync(rust || process.execPath, rust ? ['backup', command] : [cli, command], { input, env: { ...process.env, DATA_DIR: dir } });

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
  const created = run(dir, 'create');
  assert.equal(created.status, 0, String(created.stderr));
  const bytes = created.stdout;
  const doc = JSON.parse(gunzipSync(bytes));
  assert.deepEqual(Object.keys(doc.files), ['lumo.sqlite', 'settings.json', 'attention-watchlist.json']);
  assert.equal((await app.get(cookie)).status, 200, 'a backup must not sign anyone out');
  assert.deepEqual(await leftovers(dir), []);

  const target = await volume(t);
  const first = await start(t, target, 'Empty');
  const restored = run(target, 'restore', bytes);
  assert.equal(restored.status, 0, String(restored.stderr));
  assert.match(String(restored.stdout), /Restart Lumo/);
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
  const old = createBackup(dir, 'test');
  assert.equal((await app.addApp(cookie, 'later')).status, 200);
  stageRestore(dir, old);
  assert.throws(() => stageRestore(dir, old), /already waiting/);
  await app.stop();

  const restored = await start(t, dir);
  assert.deepEqual(await restored.apps(await restored.login()), ['kept']);
  const previous = (await readdir(dir)).find((name) => name.startsWith('before-restore-'));
  assert.equal((await stat(join(dir, previous))).mode & 0o777, 0o700);
  stageRestore(dir, createBackup(join(dir, previous), 'test'));
  await restored.stop();

  const undone = await start(t, dir);
  assert.deepEqual(await undone.apps(await undone.login()), ['kept', 'later']);
});

test('an interrupted restore continues at the next start, whichever step it stopped at', async (t) => {
  const { dir, app } = await enrolled(t);
  const bytes = createBackup(dir, 'test');
  await app.stop();
  const names = ['lumo.sqlite', 'lumo.sqlite-journal', 'settings.json', 'attention-watchlist.json', 'hermes-aliases.json'];
  let finished = false;
  for (let step = 0; !finished; step++) {
    assert.ok(step < 20);
    const target = await volume(t);
    for (const name of names) await writeFile(join(target, name), 'old ' + name);
    const { files } = stageRestore(target, bytes);
    let count = 0;
    const real = fs.renameSync;
    fs.renameSync = (...args) => {
      if (count++ === step) throw new Error('power loss');
      return real(...args);
    };
    try {
      applyRestore(target);
      finished = true;
    } catch (error) {
      assert.equal(error.message, 'power loss');
    } finally {
      fs.renameSync = real;
    }
    if (!finished && rust) {
      // Interrupt the Node restore at each rename and let Rust resume it.
      const resumed = await startServer(target, 'restart');
      await resumed.close();
    } else if (!finished) applyRestore(target);
    const previous = (await readdir(target)).filter((name) => name.startsWith('before-restore-'));
    assert.equal(previous.length, 1);
    for (const name of names) {
      assert.equal(await readFile(join(target, previous[0], name), 'utf8'), 'old ' + name, `step ${step}`);
      assert.equal(fs.existsSync(join(target, name)), files.includes(name), `step ${step}: ${name}`);
    }
    assert.notEqual(String(await readFile(join(target, 'settings.json'))), 'old settings.json');
    assert.equal(applyRestore(target), null);
  }
});

test('damaged, foreign and incomplete backups are refused without touching data', async (t) => {
  const { dir, app } = await enrolled(t);
  const bytes = createBackup(dir, 'test');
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
    if (rust) {
      assert.equal(run(dir, 'verify', input).status, 1, name);
      assert.equal(run(dir, 'restore', input).status, 1, name);
    }
    assert.throws(() => verifyBackup(dir, input), Error, name);
    assert.throws(() => stageRestore(dir, input), Error, name);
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
