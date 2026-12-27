import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, rm, readFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { once } from 'node:events';

const pkg = JSON.parse(await readFile(new URL('../package.json', import.meta.url)));
async function start(t, directory) {
  const { createApp } = await import('../server.mjs');
  const server = await createApp(directory, 'f'.repeat(40));
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => server.listening && server.close());
  return { server, url: `http://127.0.0.1:${server.address().port}` };
}
async function volume(t) {
  const dir = await mkdtemp(join(tmpdir(), 'lumo-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  return dir;
}

test('health identifies this exact release, without caching or disclosing data', async t => {
  const { url } = await start(t, await volume(t));
  const response = await fetch(url + '/healthz');
  assert.equal(response.status, 200);
  assert.equal(response.headers.get('cache-control'), 'no-store');
  assert.deepEqual(await response.json(), { status: 'ok', version: pkg.version, revision: 'f'.repeat(40) });
});
test('first-run display setting survives replacing the server; no raw HTML', async t => {
  const dir = await volume(t);
  const { createApp } = await import('../server.mjs');
  const seed = await createApp(dir, 'a'.repeat(40), 'My <lab> $&');
  seed.close();
  const { url } = await start(t, dir);
  const res = await fetch(url);
  assert.equal(res.status, 200);
  const html = await res.text();
  assert.match(html, /My &lt;lab&gt; \$&amp;/);
  assert.ok(html.includes(pkg.version));
  assert.ok(html.includes('Lumo'));
  assert.equal((await fetch(url + '/settings.json')).status, 404);
  assert.equal((await fetch(url, { method: 'POST' })).status, 405);
});
test('corrupt settings must not be overwritten on startup', async t => {
  const { writeFile } = await import('node:fs/promises');
  const dir = await volume(t);
  const file = join(dir, 'settings.json');
  await writeFile(file, '{}');
  const { createApp } = await import('../server.mjs');
  await assert.rejects(createApp(dir, 'local'), /Invalid display label/);
  assert.equal(await readFile(file, 'utf8'), '{}');
});
