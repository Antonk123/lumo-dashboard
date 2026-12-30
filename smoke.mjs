import assert from 'node:assert/strict';

// Probe a real HTTP listener. The runner owns the expected release and seed value.
const [url, revision, label, mode] = process.argv.slice(2);
assert.ok(url && revision && label, 'usage: node smoke.mjs ORIGIN REVISION LABEL');
const get = (path) => fetch(new URL(path, url), { redirect: 'error', signal: AbortSignal.timeout(8000) });
const health = await get('/healthz');
assert.equal(health.status, 200);
const build = await health.json();
assert.equal(build.status, 'ok');
assert.equal(build.revision, revision);
const page = await get('/');
assert.equal(page.status, 200);
const body = await page.text();
const escaped = label
  .replaceAll('&', '&amp;')
  .replaceAll('<', '&lt;')
  .replaceAll('>', '&gt;')
  .replaceAll('"', '&quot;');
assert.ok(body.includes(`name="application-name" content="${escaped}"`), 'persistent label mismatch');
assert.ok(body.includes(build.version));
assert.ok(body.includes('rel="manifest"'));
if (mode === '--native') {
  const wasm = body.match(/href="(\/assets\/lumo-[a-f0-9-]+_bg\.wasm)"/)?.[1];
  assert.ok(wasm, 'missing WebAssembly preload');
  const module = await get(wasm);
  assert.equal(module.status, 200);
  assert.equal(module.headers.get('content-type'), 'application/wasm');
  assert.ok(WebAssembly.validate(await module.arrayBuffer()), 'invalid WebAssembly module');
}
assert.equal((await get('/api/dashboard')).status, 401);
assert.equal((await get('/api/session')).status, 200);
assert.equal((await get('/manifest.webmanifest')).status, 200);
console.log(`Lumo ${build.version} ${revision}: healthy, setting preserved`);
