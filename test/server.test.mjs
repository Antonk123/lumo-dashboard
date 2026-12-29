import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, rm, readFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { once } from 'node:events';
import { Readable } from 'node:stream';
import { randomBytes } from 'node:crypto';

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
test('only dashboard PUT accepts up to 1 MiB for legacy upgrades and large v3 layouts', async t => {
  const dir = await volume(t);
  const { url } = await start(t, dir);
  const headers = { 'x-lumo': '1', 'content-type': 'application/json' };
  const setup = await fetch(url + '/api/setup', {
    method: 'POST',
    headers,
    body: JSON.stringify({
      username: 'admin',
      password: randomBytes(24).toString('hex'),
      code: (await readFile(join(dir, 'setup-code'), 'utf8')).trim(),
    }),
  });
  assert.equal(setup.status, 200);
  headers.cookie = setup.headers.get('set-cookie').split(';')[0];
  const dashboard = url + '/api/dashboard';
  const v3 = dashboard + '?layout=3';
  const put = (body, tag) => fetch(v3, { method: 'PUT', headers: { ...headers, 'if-match': tag }, body });

  const app = {
    id: 'a', name: 'App', category: 'Tools', icon: 'app', description: '', url: 'https://app.example/',
  };
  const legacy = { apps: [app], favorites: [], widgets: ['apps'], theme: 'dark' };
  app.url += 'x'.repeat(256 * 1024 - Buffer.byteLength(JSON.stringify(legacy)));
  const seed = await fetch(dashboard, { method: 'PUT', headers, body: JSON.stringify(legacy) });
  assert.equal(seed.status, 200);
  const lifted = await fetch(v3, { headers });
  const doc = await lifted.json();
  assert.deepEqual(doc.apps, legacy.apps);
  const body = JSON.stringify(doc);
  assert.ok(Buffer.byteLength(body) > 256 * 1024);
  const other = await fetch(url + '/api/users', { method: 'POST', headers, body });
  assert.equal(other.status, 413);
  const upgraded = await put(body, lifted.headers.get('etag'));
  assert.equal(upgraded.status, 200);

  const monitors = Array.from({ length: 128 }, (_, i) => String(i).padStart(64, 'm'));
  const cards = Array.from({ length: 32 }, (_, i) => ({
    id: `c${i}`, type: 'uptime', size: 'medium', monitors,
  }));
  const full = { ...doc, cards, widgets: [] };
  const atLimit = JSON.stringify(full).padEnd(1024 * 1024);
  const saved = await put(atLimit, upgraded.headers.get('etag'));
  assert.equal(saved.status, 200);
  // Stream the extra byte so the server reads the full payload before rejecting it.
  // With Content-Length the early 413 can reset the socket while fetch is still writing.
  const oversized = await fetch(v3, {
    method: 'PUT',
    headers: { ...headers, 'if-match': saved.headers.get('etag') },
    body: Readable.from([atLimit, ' ']),
    duplex: 'half',
  });
  assert.equal(oversized.status, 413);
  assert.deepEqual(await (await fetch(v3, { headers })).json(), full);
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

test('build outputs are compressed on request and stay cacheable', async (t) => {
  const { request } = await import('node:http');
  const { brotliDecompressSync, gunzipSync } = await import('node:zlib');
  const dir = await mkdtemp(join(tmpdir(), 'lumo-compress-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const { createApp } = await import('../server.mjs');
  const server = await createApp(dir, 'c'.repeat(40));
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => server.listening && server.close());
  const url = `http://127.0.0.1:${server.address().port}`;
  const script = (await (await fetch(url)).text()).match(/src="(\/assets\/[^"]+\.js)"/)[1];
  // node:http, because fetch decodes the body and hides the encoding in use.
  const get = (coding) =>
    new Promise((resolve, reject) => {
      request(url + script, { headers: coding ? { 'accept-encoding': coding } : {} }, (res) => {
        const parts = [];
        res.on('data', (part) => parts.push(part));
        res.on('end', () => resolve({ headers: res.headers, body: Buffer.concat(parts) }));
      })
        .on('error', reject)
        .end();
    });
  const plain = await get(null);
  assert.equal(plain.headers['content-encoding'], undefined);
  assert.equal(plain.headers.vary, 'Accept-Encoding');
  const br = await get('gzip, br');
  assert.equal(br.headers['content-encoding'], 'br');
  assert.match(br.headers['cache-control'], /immutable/);
  assert.ok(br.body.length < plain.body.length / 2);
  assert.deepEqual(brotliDecompressSync(br.body), plain.body);
  const gz = await get('gzip');
  assert.equal(gz.headers['content-encoding'], 'gzip');
  assert.deepEqual(gunzipSync(gz.body), plain.body);
});
