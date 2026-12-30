// Complement the unchanged API benchmark with a local, authenticated page load.
// Requires the three bench images and Playwright. No existing containers or data.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { setTimeout as sleep } from 'node:timers/promises';
import { chromium } from 'playwright';

const docker = (...args) => execFileSync('docker', args, { encoding: 'utf8' }).trim();
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM || undefined });
const servers = [];
try {
  for (const backend of ['node', 'rust', 'native']) {
    const id = docker('run', '-d', '--read-only', '--no-healthcheck', '-v', '/app/data',
      '-p', '127.0.0.1::8080', 'lumo:bench-' + backend);
    const server = { backend, id };
    servers.push(server);
    const origin = 'http://' + docker('port', id, '8080/tcp');
    server.origin = origin;
    const context = await browser.newContext({ baseURL: origin, extraHTTPHeaders: { 'x-lumo': '1' } });
    for (let i = 0; i < 80; i++) {
      if ((await fetch(origin + '/healthz').catch(() => null))?.ok) break;
      await sleep(100);
    }
    const password = () => randomBytes(24).toString('hex');
    const code = docker('exec', id, 'cat', '/app/data/setup-code');
    const member = { username: 'member', password: password() };
    const api = context.request;
    assert.equal((await api.post('/api/setup', { data: { code, username: 'owner', password: password() } })).status(), 200);
    assert.equal((await api.post('/api/users', { data: member })).status(), 201);
    await api.post('/api/logout', { data: {} });
    assert.equal((await api.post('/api/login', { data: member })).status(), 200);
    const path = '/api/dashboard?layout=3';
    const current = await api.get(path);
    const apps = Array.from({ length: 64 }, (_, n) => ({
      id: 'app-' + n, name: 'App ' + n, url: 'https://app-' + n + '.example.test/',
      category: 'Tools', description: 'Sample app ' + n, icon: 'globe',
    }));
    const data = { ...await current.json(), apps, favorites: apps.slice(0, 8).map(a => a.id),
      groups: Array.from({ length: 8 }, (_, n) => ({
        id: 'group-' + n, name: 'Group ' + n, items: apps.slice(n * 4, n * 4 + 4).map(a => a.id),
      })) };
    assert.equal((await api.put(path, { data, headers: { 'if-match': current.headers().etag } })).status(), 200);
    server.storageState = await context.storageState();
    await context.close();
  }
  for (let round = 0; round <= 5; round++) {
    for (let i = 0; i < servers.length; i++) {
      const { backend, storageState, origin } = servers[(round + i) % servers.length];
      const page = await browser.newPage({ storageState, viewport: { width: 1440, height: 930 } });
      for (const cache of ['empty', 'reload']) {
        if (cache === 'empty') await page.goto(origin, { waitUntil: 'commit' });
        else await page.reload({ waitUntil: 'commit' });
        // Wait for a populated favorites dock outside an inert SSR subtree.
        const ready = await page.waitForFunction(() => {
          const links = document.querySelectorAll('.dock a');
          return links.length === 8 && !links[0].closest('[inert]') && links[0].offsetWidth > 0 && performance.now();
        });
        const readyMs = Math.round(await ready.jsonValue());
        await page.waitForLoadState('load');
        const bytes = await page.evaluate(() => performance.getEntriesByType('resource')
          .filter(e => /\.(wasm|js|css)$/.test(e.name)).reduce((sum, e) => sum + e.encodedBodySize, 0));
        console.log(JSON.stringify({ round, backend, cache, readyMs, bytes }));
      }
      await page.close();
    }
  }
} finally {
  for (const { id } of servers) docker('rm', '-fv', id);
  await browser.close();
}
