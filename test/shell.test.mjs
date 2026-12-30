import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { startServer } from './backend.mjs';

test('serves a real offline-ready application shell, not the delivery probe', async (t) => {
  const dir = await mkdtemp(join(tmpdir(), 'shell-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const server = await startServer(dir, 'a'.repeat(40));
  t.after(() => server.close());
  const get = (path) => fetch(`${server.url}${path}`);
  const response = await get('/');
  const html = await response.text();
  assert.match(html, /rel="manifest"/);
  assert.match(html, /type="module"/);
  assert.match(response.headers.get('content-security-policy'), /frame-ancestors 'none'/);
  assert.equal((await (await get('/manifest.webmanifest')).json()).display, 'standalone');
  assert.equal((await get('/sw.js')).status, 200);
  assert.equal((await get('/setup-code')).status, 404);
  assert.equal((await get('/api/dashboard')).status, 401);
  assert.equal((await get('/api/metrics')).status, 401);
  assert.equal((await get('/api/session')).headers.get('cache-control'), 'no-store');
});
