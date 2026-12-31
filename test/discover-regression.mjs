import assert from 'node:assert/strict';
import { mkdtemp, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, before, test } from 'node:test';
import { chromium } from 'playwright';
import { startServer } from './backend.mjs';

const service = (name, host, source, category = 'Tools') => ({
  name,
  url: `https://${host}.example.test/`,
  source,
  category,
  status: 'up',
});
const plex = service('Plex', 'plex', 'Proxy');
const queue = service('Build Queue', 'queue', 'Portainer');
const portal = service('Fresh Portal', 'portal', 'Manual');
const endpoint = '/api/dashboard?layout=3';
let browser;
before(async () => {
  browser = await chromium.launch({
    executablePath: process.env.CHROMIUM || undefined,
    args: ['--disable-background-networking', '--proxy-server=http://127.0.0.1:9'],
  });
});
after(async () => browser?.close());

async function fixture(t, apps = [plex, queue], { clock = false, sse = false } = {}) {
  const data = await mkdtemp(join(tmpdir(), 'lumo-discover-regression-'));
  let server, context;
  t.after(async () => {
    try {
      await context?.close();
      await server?.close();
    } finally {
      await rm(data, { recursive: true, force: true });
    }
  });
  const feed = async (apps) => {
    const next = join(data, 'discovery.next.json');
    await writeFile(next, JSON.stringify({ version: 1, at: Date.now(), apps }));
    await rename(next, join(data, 'discovery.json'));
  };
  await feed(apps);
  server = await startServer(data, 'd'.repeat(40));
  const origin = server.url;
  context = await browser.newContext({ viewport: { width: 1440, height: 900 }, serviceWorkers: 'block' });
  await context.route('**/*', (route) => {
    const url = new URL(route.request().url());
    if (url.origin !== origin) return route.abort();
    // Let each manual or poll test control when discovery requests start.
    if (!sse && url.pathname === '/api/events') return route.fulfill({ status: 204 });
    return route.continue();
  });
  const page = await context.newPage();
  if (clock) await page.clock.install();
  page.setDefaultTimeout(4500);
  const writes = [];
  const errors = [];
  page.on('pageerror', (err) => errors.push(err.message));
  page.on('request', (req) => {
    if (req.method() === 'PUT' && req.url() === origin + endpoint) writes.push(req.postDataJSON());
  });
  const modal = page.locator('dialog[open]');
  const button = (name) => modal.getByRole('button', { name, exact: true });
  const row = (name) => button(`Select ${name}`);
  const add = (n) => button(`Add ${n} ${n === 1 ? 'app' : 'apps'}`);
  const readApps = async () => {
    const response = await context.request.get(origin + endpoint);
    assert.equal(response.status(), 200);
    return (await response.json()).apps.map(({ name, category, url }) => ({ name, category, url }));
  };
  const apply = async (count) => {
    const [saved] = await Promise.all([
      page.waitForResponse((res) => res.url() === origin + endpoint && res.request().method() === 'PUT'),
      add(count).click(),
    ]);
    assert.equal(saved.status(), 200);
    await modal.waitFor({ state: 'hidden' });
  };
  await page.goto(origin);
  await page.getByLabel('Setup code').fill((await readFile(join(data, 'setup-code'), 'utf8')).trim());
  await page.getByLabel('Username').fill('discovery-admin');
  await page.getByLabel('Password').fill('disposable-discovery-fixture');
  const [stream] = await Promise.all([
    sse ? page.waitForResponse(origin + '/api/events') : null,
    page.getByRole('button', { name: 'Create account', exact: true }).click(),
  ]);
  if (stream) {
    assert.equal(stream.status(), 200);
    assert.match(stream.headers()['content-type'], /^text\/event-stream(?:;|$)/);
  }
  await page.getByRole('button', { name: 'Discover', exact: true }).click();
  await row(apps[0].name).first().waitFor();
  t.after(() => assert.deepEqual(errors, [], 'uncaught browser errors'));
  return { page, modal, button, row, add, feed, readApps, apply, writes };
}

const shortcut = ({ name, category, url }) => ({ name, category, url });
test('review before adding keeps the source distinct from a custom launch URL', async t => {
  const first = { ...queue, url: 'http://192.0.2.10:8080/', status: 'unknown' };
  const f = await fixture(t, [first, plex]);
  await f.page.setViewportSize({ width: 393, height: 852 });
  await f.button('Edit Build Queue').click();
  await f.modal.getByText('No check configured', { exact: true }).waitFor();
  await f.modal.getByLabel('App name').fill('My queue');
  await f.modal.getByLabel('URL', { exact: true }).fill('https://new.example.test/');
  await f.button('Save & add').click();
  await f.modal.waitFor({ state: 'hidden' });
  assert.deepEqual(await f.readApps(), [{ ...shortcut(queue), name: 'My queue', url: 'https://new.example.test/' }]);
  await f.page.reload();
  await f.page.getByRole('button', { name: 'Discover', exact: true }).click();
  await f.row(plex.name).waitFor();
  assert.equal(await f.row(first.name).count(), 0);
  await f.button('Edit Plex').click();
  await f.button('Link to an existing app').click();
  await f.button('Link My queue').click();
  await f.modal.waitFor({ state: 'hidden' });
  assert.equal((await f.readApps())[0].url, 'https://new.example.test/');
  await f.page.locator('article').getByText('Source: Responding').waitFor();
  await f.page.getByRole('button', { name: 'Edit My queue' }).click();
  await f.modal.getByLabel('Status source', { exact: true }).selectOption({ index: 0 });
  await f.button('Save app').click();
  await f.modal.waitFor({ state: 'hidden' });
  await f.page.getByRole('button', { name: 'Discover', exact: true }).click();
  await f.row(plex.name).waitFor();
});

test('a saved link with no check can use a checked source from the phone editor', async t => {
  const first = { ...queue, status: 'unknown' };
  const f = await fixture(t, [first, plex]);
  await f.page.setViewportSize({ width: 320, height: 720 });
  await f.row(first.name).click();
  await f.apply(1);
  const status = f.page.locator('article .app-status');
  await status.filter({ hasText: 'No check configured' }).waitFor();
  await f.page.getByRole('button', { name: 'Edit Build Queue', exact: true }).click();
  const select = f.modal.getByLabel('Status source', { exact: true });
  const value = await select.locator('option').filter({ hasText: plex.url }).getAttribute('value');
  await select.selectOption(value);
  assert.ok(await f.modal.evaluate(el => el.scrollWidth <= el.clientWidth));
  await f.button('Save app').click();
  await f.modal.waitFor({ state: 'hidden' });
  await f.page.reload();
  await status.filter({ hasText: 'Source: Responding' }).waitFor();
  assert.deepEqual(await f.readApps(), [shortcut(first)]);
});

test('Homepage supports reviewing a custom URL before import without hiding feed rows', async t => {
  const f = await fixture(t);
  await f.button('Import Homepage').click();
  await f.page.getByLabel('Homepage file').setInputFiles({
    name: 'services.yaml', mimeType: 'application/yaml',
    buffer: Buffer.from('- Tools:\n    - Reader:\n        href: http://192.0.2.15:8080/\n'),
  });
  await f.button('Edit Reader').click();
  assert.equal(await f.button('Hide suggestion').count(), 0);
  await f.modal.getByLabel('URL', { exact: true }).fill('https://reader.example.test/');
  await f.button('Save & add').click();
  await f.modal.waitFor({ state: 'hidden' });
  assert.deepEqual(await f.readApps(), [shortcut(service('Reader', 'reader', 'Homepage'))]);
});

test('hidden suggestions survive reload and can be restored without adding a shortcut', async t => {
  const f = await fixture(t);
  await f.button('Edit Plex').click();
  await f.button('Hide suggestion').click();
  await f.modal.waitFor({ state: 'hidden' });
  await f.page.reload();
  await f.page.locator('.inbox').getByText('1 new app', { exact: true }).waitFor();
  await f.page.getByRole('button', { name: 'Discover', exact: true }).click();
  await f.row(queue.name).waitFor();
  assert.equal(await f.row(plex.name).count(), 0);
  await f.button('Hidden').click();
  await f.button('Restore Plex').click();
  await f.button('Suggested').click();
  await f.row(plex.name).waitFor();
  assert.deepEqual(await f.readApps(), []);
});

for (const action of ['Save & add', 'Hide suggestion', 'Link Build Queue']) {
  test(`pending review PUT shows saving without a stale warning: ${action}`, async (t) => {
    const f = await fixture(t);
    const linking = action === 'Link Build Queue';
    if (linking) {
      await f.row(queue.name).click();
      await f.apply(1);
      await f.page.getByRole('button', { name: 'Discover', exact: true }).click();
    }
    await f.button('Edit Plex').click();
    if (linking) await f.button('Link to an existing app').click();
    const release = Promise.withResolvers();
    await f.page.route((url) => url.pathname + url.search === endpoint, async (route) => {
      if (route.request().method() === 'PUT') await release.promise;
      await route.continue();
    });
    try {
      await Promise.all([
        f.page.waitForRequest(req => req.method() === 'PUT' && req.url().endsWith(endpoint)),
        f.button(action).click(),
      ]);
      assert.equal(await f.button(linking ? 'Back to review' : 'Back to Discover').isDisabled(), true);
      assert.doesNotMatch(await f.modal.innerText(), /Suggestion changed|Refresh and review/);
      assert.equal(await f.modal.getByRole('alert').count(), 0);
      await f.modal.getByRole('status').filter({ hasText: 'Saving' }).waitFor();
      assert.equal(await f.button(action).and(f.modal.locator(':enabled')).count(), 0);
    } finally {
      release.resolve();
    }
    await f.modal.waitFor({ state: 'hidden' });
    assert.equal(f.writes.length, linking ? 2 : 1);
  });
}

test('an upstream change blocks an open draft and never silently adds a different app', async t => {
  const f = await fixture(t, [queue, plex], { sse: true });
  await f.button('Edit Build Queue').click();
  await Promise.all([f.page.waitForResponse(r => r.url().endsWith('/api/discovery')), f.feed([plex])]);
  await f.button('Save & add').waitFor();
  await f.modal.getByText('Suggestion changed. Go back and review it again.').waitFor();
  assert.equal(await f.button('Save & add').isDisabled(), true);
  assert.equal(f.writes.length, 0);
  await f.button('Back to Discover').click();
  await f.row(plex.name).waitFor();
});
const pressed = (locator) => locator.getAttribute('aria-pressed');

async function attemptHiddenAdd(f, count) {
  const add = f.add(count);
  if (await add.count() && await add.isEnabled()) await f.apply(count);
}

async function holdDiscovery(page) {
  const request = Promise.withResolvers();
  const release = Promise.withResolvers();
  let captured = false;
  await page.route('**/api/discovery', async (route) => {
    // Keep interception active until both delayed requests have been answered.
    if (captured) return route.fallback();
    captured = true;
    request.resolve(route);
    await release.promise;
  });
  return {
    request: request.promise,
    async respond(handle) {
      try {
        await handle(await request.promise);
      } finally {
        release.resolve();
      }
    },
  };
}

test('a renamed DNS shortcut remembers its discovered endpoint until deletion', async (t) => {
  const first = { ...queue, url: 'http://192.0.2.10:8080/' };
  const second = { ...first, url: 'http://192.0.2.10:8081/' };
  const f = await fixture(t, [first, second]);
  const button = (name) => f.page.getByRole('button', { name, exact: true });
  await f.row(first.name).first().click();
  await f.apply(1);
  await button(`Edit ${first.name}`).click();
  await f.modal.getByLabel('App name').fill('My queue');
  await f.modal.getByLabel('URL', { exact: true }).fill('https://new.example.test/');
  await f.button('Save app').click();
  await f.modal.waitFor({ state: 'hidden' });
  await f.feed([{ ...first, name: 'Renamed upstream', source: 'Manual' }, second]);
  await f.page.reload();
  const shortcut = f.page.locator('article a[href="https://new.example.test/"]');
  await shortcut.waitFor();
  assert.match(await shortcut.innerText(), /Source: Responding/);
  await f.page.locator('.inbox').getByText('1 new app', { exact: true }).waitFor();
  await button('Discover').click();
  await f.row(second.name).waitFor();
  assert.equal(await f.row('Renamed upstream').count(), 0);
  await Promise.all([
    f.page.waitForResponse((res) => res.url().endsWith('/api/discovery')),
    f.button('Refresh suggestions').click(),
  ]);
  await f.modal.getByText('1 new app', { exact: true }).waitFor();
  assert.equal(await f.row('Renamed upstream').count(), 0);
  await f.page.keyboard.press('Escape');
  await f.feed([{ ...first, name: 'Renamed upstream' }, second, { ...service('Proxy', 'new', 'Proxy'), status: 'down' }]);
  await f.page.reload();
  assert.equal((await shortcut.locator('.app-status').innerText()).trim(), 'Not responding');
  await f.feed([{ ...first, name: 'Renamed upstream' }, second, { ...service('Proxy', 'new', 'Proxy'), status: 'down', failure: 'tls' }]);
  await f.page.reload();
  await shortcut.getByText('TLS check failed', { exact: true }).waitFor({ timeout: 5000 });
  await button('Edit My queue').click();
  await f.button('Delete app').click();
  await f.button('Confirm deletion').click();
  await f.modal.waitFor({ state: 'hidden' });
  await button('Discover').click();
  await f.row('Renamed upstream').waitFor();
  assert.equal(await f.row(second.name).count(), 1);
});

async function seedLegacyQueue(page) {
  const api = new URL(endpoint, page.url()).href;
  const current = await page.request.get(api);
  const seeded = await page.request.put(api, {
    headers: { 'x-lumo': '1', 'if-match': current.headers().etag, origin: new URL(api).origin },
    data: {
      ...await current.json(),
      apps: [{ ...shortcut(queue), id: 'legacy', icon: 'globe', description: '' }],
    },
  });
  assert.equal(seeded.status(), 200);
  return api;
}

for (const clear of [false, true]) {
  test(`legacy URL edit shows the inferred source and saves ${clear ? 'launch only when cleared' : 'that source by default'}`, async (t) => {
    const f = await fixture(t);
    const api = await seedLegacyQueue(f.page);
    await f.page.reload();
    await f.page.getByRole('button', { name: `Edit ${queue.name}`, exact: true }).click();
    const url = f.modal.getByLabel('URL', { exact: true });
    const source = f.modal.getByLabel('Status source', { exact: true });
    const key = await source.locator('option').filter({ hasText: queue.url }).getAttribute('value');
    assert.ok(key);
    assert.equal(await source.inputValue(), '');
    await url.fill(portal.url);
    assert.equal(await source.inputValue(), key);
    await url.fill(`${queue.url}\u00a0`);
    assert.equal(await source.inputValue(), '', 'trimming restores the original endpoint');
    await url.fill(portal.url);
    assert.equal(await source.inputValue(), key);
    if (clear) {
      await source.selectOption({ label: 'Launch URL only' });
      await url.fill(`${portal.url}app`);
      assert.equal(await source.inputValue(), '');
    }
    await f.button('Save app').click();
    await f.modal.waitFor({ state: 'hidden' });
    const [saved] = (await (await f.page.request.get(api)).json()).apps;
    assert.equal(saved.url, clear ? `${portal.url}app` : portal.url);
    assert.equal(saved.discoveryKey, clear ? undefined : key);
  });
}

test('a legacy edit before the first discovery response after login keeps the original match', async (t) => {
  const f = await fixture(t);
  const { page } = f;
  const button = (name) => page.getByRole('button', { name, exact: true });
  await seedLegacyQueue(page);
  await f.button('Close').click();
  await button('Account').click();
  await f.button('Sign out').click();
  await page.getByLabel('Username').fill('discovery-admin');
  await page.getByLabel('Password').fill('disposable-discovery-fixture');
  const held = await holdDiscovery(page);
  await Promise.all([page.waitForRequest('**/api/discovery'), button('Sign in').click()]);
  try {
    await button(`Edit ${queue.name}`).click();
    await f.modal.getByLabel('URL', { exact: true }).fill('https://new.example.test/');
    await f.button('Save app').click();
    await f.modal.waitFor({ state: 'hidden' });
  } finally {
    await held.respond((route) => route.continue());
  }
  await button('Discover').click();
  await f.row(plex.name).waitFor();
  assert.equal(await f.row(queue.name).count(), 0);
  await page.reload();
  await button('Discover').click();
  await f.row(plex.name).waitFor();
  assert.equal(await f.row(queue.name).count(), 0);
});

test('editing a pre-upgrade shortcut retains its group, favorite and source match', async (t) => {
  const first = { ...portal, url: 'http://192.0.2.20:9000/app/' };
  const other = { ...queue, url: 'http://192.0.2.20:9000/other/' };
  const f = await fixture(t, [first, other]);
  const api = new URL(endpoint, f.page.url()).href;
  const current = await f.page.request.get(api);
  const favorites = ['existing'];
  const groups = [{ id: 'group', name: 'Services', items: favorites }];
  const seeded = await f.page.request.put(api, {
    headers: { 'x-lumo': '1', 'if-match': current.headers().etag, origin: new URL(api).origin },
    data: {
      ...await current.json(), favorites, groups,
      apps: [{ ...shortcut(first), id: 'existing', icon: 'globe', description: '' }],
    },
  });
  assert.equal(seeded.status(), 200);
  await f.page.setViewportSize({ width: 393, height: 852 });
  await f.page.reload();
  await f.page.getByRole('button', { name: 'Open group Services' }).click();
  await f.button(`Edit ${first.name}`).click();
  await f.modal.getByLabel('URL', { exact: true }).fill('https://proxy.example.test/');
  await f.button('Save app').click();
  await f.modal.waitFor({ state: 'hidden' });
  const saved = await (await f.page.request.get(api)).json();
  assert.deepEqual(saved.groups, groups);
  assert.deepEqual(saved.favorites, favorites);
  assert.equal(saved.apps[0].id, 'existing');
  assert.equal(saved.apps[0].url, 'https://proxy.example.test/');
  await f.page.reload();
  await f.page.getByRole('button', { name: 'Discover', exact: true }).click();
  await f.row(other.name).waitFor();
  assert.equal(await f.row(first.name).count(), 0);
});

test('import explains identical names and distinguishes an already imported file', async (t) => {
  const f = await fixture(t);
  await f.button('Filter: NPM').click();
  assert.equal(await f.row(queue.name).count(), 0);
  const upload = async (hosts) => {
    await f.button('Import Homepage').click();
    await f.page.getByLabel('Homepage file').setInputFiles({
      name: 'services.yaml',
      mimeType: 'application/yaml',
      buffer: Buffer.from('- Tools:\n' + hosts.map((host) =>
        `    - Service:\n        href: https://${host}.example.test/\n`
      ).join('')),
    });
  };
  await upload(['east', 'west']);
  const rows = f.row('Service');
  await rows.nth(1).waitFor();
  assert.match(await f.modal.getByRole('status').innerText(), /2 new links/);
  for (const [i, host] of ['east', 'west'].entries()) {
    assert.ok((await rows.nth(i).getAttribute('aria-description')).includes(`https://${host}.example.test/`));
  }
  await rows.nth(1).click();
  await f.apply(1);
  assert.equal((await f.readApps())[0].url, 'https://west.example.test/');
  await f.page.getByRole('button', { name: 'Discover', exact: true }).click();
  await upload(['west']);
  await f.modal.getByText('All importable links are already on your dashboard.').waitFor();
  assert.equal(await rows.count(), 0);
});

test('switching from Suggested to an empty import tab cannot write a hidden shortcut', async (t) => {
  const f = await fixture(t);
  await f.row(plex.name).click();
  assert.equal(await f.add(1).isEnabled(), true);
  await f.button('Import Homepage').click();
  await f.page.getByLabel('Homepage file').waitFor();
  assert.equal(await f.modal.locator('.candidate').count(), 0);
  await attemptHiddenAdd(f, 1);
  assert.deepEqual(await f.readApps(), [], 'the empty import review must not persist a Suggested app');
  assert.equal(f.writes.length, 0);

  await f.page.getByLabel('Homepage file').setInputFiles({
    name: 'services.yaml',
    mimeType: 'application/yaml',
    buffer: Buffer.from(`- Local:\n    - Imported Plex:\n        href: ${plex.url}\n`),
  });
  await f.row('Imported Plex').click();
  assert.equal(await f.add(1).isEnabled(), true);
  await f.button('Suggested').click();
  assert.equal(await pressed(f.row(plex.name)), 'false', 'shared URLs do not transfer review between tabs');
  assert.equal(await f.add(0).isDisabled(), true);
  await f.row(queue.name).click();
  await f.apply(1);
  assert.deepEqual(await f.readApps(), [shortcut(queue)]);
});

test('refresh retires a removed choice but keeps an unchanged selection', async (t) => {
  const f = await fixture(t);
  await f.row(plex.name).click();
  await f.row(queue.name).click();
  assert.equal(await f.add(2).isEnabled(), true);

  const release = Promise.withResolvers();
  await f.page.route('**/api/discovery', async (route) => {
    await release.promise;
    await route.continue();
  }, { times: 1 });
  await f.feed([plex, portal]);
  try {
    await Promise.all([
      f.page.waitForRequest((req) => new URL(req.url()).pathname === '/api/discovery'),
      f.button('Refresh suggestions').click(),
    ]);
    assert.equal(await f.add(2).isDisabled(), true, 'Add must be disabled until refresh finishes');
    assert.equal(await f.row(queue.name).isDisabled(), true);
    assert.deepEqual(await f.readApps(), []);
  } finally {
    release.resolve();
  }
  await f.row(portal.name).waitFor();
  await f.row(queue.name).waitFor({ state: 'hidden' });
  await attemptHiddenAdd(f, 2);
  assert.deepEqual(await f.readApps(), [], 'the refreshed review must not write the removed app');
  assert.equal(f.writes.length, 0);
  assert.equal(await pressed(f.row(plex.name)), 'true');
  assert.equal(await f.add(1).isEnabled(), true);

  await f.feed([plex, portal, queue]);
  await f.button('Refresh suggestions').click();
  await f.row(queue.name).waitFor();
  assert.equal(await pressed(f.row(queue.name)), 'false', 'a reappearing candidate needs a new review');
  await f.row(portal.name).click();
  await f.apply(2);
  assert.deepEqual(await f.readApps(), [shortcut(plex), shortcut(portal)]);
});

test('refresh falls back to All if the active source no longer exists', async (t) => {
  const f = await fixture(t);
  await f.button('Filter: Portainer').click();
  assert.equal(await f.row(plex.name).count(), 0);
  await f.feed([plex, portal]);
  await f.button('Refresh suggestions').click();
  await f.button('Filter: Portainer').waitFor({ state: 'hidden' });
  assert.equal(await pressed(f.button('Filter: All')), 'true');
  await f.row(portal.name).click();
  await f.apply(1);
  assert.deepEqual(await f.readApps(), [shortcut(portal)]);
});

test('a live discovery update retires a removed choice and keeps an unchanged selection', {
  timeout: 20_000,
}, async (t) => {
  const f = await fixture(t, undefined, { sse: true });
  await f.row(plex.name).click();
  await f.row(queue.name).click();
  assert.equal(await f.add(2).isEnabled(), true);

  await f.feed([plex, portal]);
  await f.row(portal.name).waitFor({ timeout: 8_000 });
  await f.row(queue.name).waitFor({ state: 'hidden' });
  assert.equal(await pressed(f.row(plex.name)), 'true');
  assert.equal(await pressed(f.row(portal.name)), 'false');
  assert.equal(await f.add(1).isEnabled(), true);
  assert.deepEqual(f.writes, [], 'a live update must not save any suggestions');
  assert.deepEqual(await f.readApps(), []);
});

test('a discarded manual response cannot unlock Add while a newer background poll is pending', { timeout: 20_000 }, async (t) => {
  const f = await fixture(t, undefined, { clock: true });
  await f.row(plex.name).click();
  await f.row(queue.name).click();
  assert.equal(await f.add(2).isEnabled(), true);

  // Move close to the poll before starting the manual request's 15-second deadline.
  await f.page.clock.fastForward(50_000);
  const manual = await holdDiscovery(f.page);
  await f.button('Refresh suggestions').click();
  const older = await manual.request;
  const previous = await older.fetch();
  assert.equal(previous.status(), 200);
  await f.feed([plex, portal]);
  const background = await holdDiscovery(f.page);
  await f.page.clock.fastForward(10_000);
  await background.request;
  try {
    const received = f.page.waitForResponse('**/api/discovery');
    await manual.respond((route) => route.fulfill({ response: previous }));
    await (await received).finished();
    // Let the browser process the discarded response and render before trying Add.
    await f.page.evaluate(() => new Promise((resolve) =>
      requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
    ));
    assert.equal(await pressed(f.row(queue.name)), 'true', 'the old review is still visible');
    await attemptHiddenAdd(f, 2);
    assert.deepEqual(
      f.writes.map((write) => write.apps.map(shortcut)), [],
      'no dashboard PUT may start while the newer poll is pending',
    );
    assert.equal(await f.add(2).isDisabled(), true);
  } finally {
    await background.respond((route) => route.continue());
  }

  await f.row(portal.name).waitFor();
  await f.row(queue.name).waitFor({ state: 'hidden' });
  assert.equal(await pressed(f.row(plex.name)), 'true');
  assert.equal(await pressed(f.row(portal.name)), 'false');
  await f.apply(1);
  assert.deepEqual(f.writes.map((write) => write.apps.map(shortcut)), [[shortcut(plex)]]);
  assert.deepEqual(await f.readApps(), [shortcut(plex)]);
});

async function assertUnconfirmedRefresh(t, response) {
  const f = await fixture(t);
  await f.button('Filter: Portainer').click();
  await f.row(queue.name).click();
  assert.equal(await f.add(1).isEnabled(), true);

  const failure = await holdDiscovery(f.page);
  await f.button('Refresh suggestions').click();
  await failure.respond((route) => route.fulfill(response));
  await f.modal.locator('.feed-info button:enabled').waitFor();
  assert.equal(await f.row(queue.name).isVisible(), true, 'a request failure must not remove last-reviewed rows');
  assert.equal(await pressed(f.row(queue.name)), 'true');
  assert.equal(await pressed(f.button('Filter: Portainer')), 'true');
  await attemptHiddenAdd(f, 1);
  assert.deepEqual(f.writes, [], 'an unconfirmed snapshot must not be written');
  assert.equal(await f.add(1).isDisabled(), true);
  await f.modal.getByRole('alert').getByText(/Could not refresh suggestions/).waitFor();

  const retry = await holdDiscovery(f.page);
  await f.button('Retry suggestions').click();
  await retry.request;
  try {
    assert.equal(await pressed(f.row(queue.name)), 'true');
    assert.equal(await f.add(1).isDisabled(), true);
    assert.deepEqual(await f.readApps(), []);
  } finally {
    await retry.respond((route) => route.continue());
  }
  await f.modal.locator('.selection .primary:enabled').waitFor();
  assert.equal(await f.modal.getByRole('alert').count(), 0);
  assert.equal(await pressed(f.row(queue.name)), 'true', 'the identical feed restores the reviewed choice');
  await f.apply(1);
  assert.deepEqual(f.writes.map((write) => write.apps.map(shortcut)), [[shortcut(queue)]]);
  assert.deepEqual(await f.readApps(), [shortcut(queue)]);
}

test('a failed refresh preserves selection but only a successful retry unlocks Add', { timeout: 20_000 }, (t) =>
  assertUnconfirmedRefresh(t, { status: 503, json: { error: 'Test discovery unavailable.' } }));

test('an invalid HTTP 200 refresh preserves selection and prevents Add until recovery', { timeout: 20_000 }, (t) =>
  assertUnconfirmedRefresh(t, { status: 200, json: { state: 'invalid', at: null, apps: [], metrics: {}, disks: [], sources: [] } }));

test('multi-select keeps every chosen app reviewable under source and text filters', async (t) => {
  const f = await fixture(t, [plex, queue, portal]);
  await f.row(plex.name).click();
  await f.button('Filter: Portainer').click();
  await f.row(queue.name).waitFor();
  assert.equal(await f.row(portal.name).count(), 0, 'unselected apps still respect the source filter');
  assert.equal(await f.row(plex.name).isVisible(), true, 'Add still includes Plex, so its row must remain reviewable');
  assert.equal(await pressed(f.row(plex.name)), 'true');
  await f.row(queue.name).click();

  await f.page.getByRole('textbox', { name: 'Filter suggestions' }).fill('fresh');
  await f.modal.getByText('No results. Try a different filter.').waitFor();
  await f.modal.getByText('Selected apps outside the filter are still included.').waitFor();
  assert.equal(await pressed(f.row(plex.name)), 'true');
  assert.equal(await pressed(f.row(queue.name)), 'true');
  assert.equal(await f.add(2).isEnabled(), true);

  await f.row(plex.name).click();
  await f.row(plex.name).waitFor({ state: 'hidden' });
  assert.equal(await f.add(1).isEnabled(), true);
  await f.button('Filter: All').click();
  await f.row(portal.name).click();
  assert.deepEqual(await f.readApps(), []);
  await f.apply(2);
  assert.deepEqual(await f.readApps(), [shortcut(queue), shortcut(portal)]);
});

test('retry after a failed Add never includes an updated app until it is reviewed again', async (t) => {
  const f = await fixture(t);
  const renamed = { ...queue, name: 'CI Console', category: 'Builds' };
  await f.row(plex.name).click();
  await f.row(queue.name).click();

  const release = Promise.withResolvers();
  await f.page.route((url) => url.pathname + url.search === endpoint, async (route) => {
    await release.promise;
    await route.fulfill({ status: 503, json: { error: 'Test dashboard write failed.' } });
  }, { times: 1 });
  const requested = f.page.waitForRequest((req) => req.url().endsWith(endpoint) && req.method() === 'PUT');
  try {
    await f.add(2).click();
    const write = await requested;
    assert.deepEqual(write.postDataJSON().apps.map(shortcut), [shortcut(plex), shortcut(queue)]);
    assert.equal(await f.add(2).isDisabled(), true);
    await f.feed([plex, renamed]);
    // Use the ordinary background reload while a write is in flight.
    await f.page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await f.row(renamed.name).waitFor();
  } finally {
    release.resolve();
  }
  await f.modal.getByRole('alert').getByText('Test dashboard write failed.').waitFor();
  assert.deepEqual(await f.readApps(), []);
  assert.equal(await pressed(f.row(plex.name)), 'true', 'the failed request must not clear an unchanged choice');
  assert.equal(await pressed(f.row(renamed.name)), 'false', 'a renamed shortcut at the same URL is not preselected');
  assert.equal(await f.add(1).isEnabled(), true);

  await f.row(renamed.name).click();
  await f.apply(2);
  assert.deepEqual(await f.readApps(), [shortcut(plex), shortcut(renamed)]);
  assert.equal(f.writes.length, 2);
});
