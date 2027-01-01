import { chromium } from 'playwright';
import assert from 'node:assert/strict';
import { mkdtemp, rm, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';
import { startServer } from './backend.mjs';

// A fresh local test installation only. No human credentials or live URLs.
const data = await mkdtemp(join(tmpdir(), 'lumo-browser-'));
const server = await startServer(data, 'e'.repeat(40));
let browser;
try {
  browser = await chromium.launch({ executablePath: process.env.CHROMIUM || undefined });
  const context = await browser.newContext({ viewport: { width: 1440, height: 940 } });
  const p = await context.newPage();
  p.setDefaultTimeout(4500);
  const errors = [];
  p.on('pageerror', (e) => errors.push(e.name));
  const home = `${server.url}/`;
  const shot = async (name) => {
    await p.evaluate(() => document.fonts.ready);
    if (process.env.SHOTS) await p.screenshot({ path: join(process.env.SHOTS, name + '.png') });
  };
  const button = (name) => p.getByRole('button', { name, exact: true }).click();
  const fill = (name, val) => p.getByLabel(name, { exact: true }).fill(val);
  const password = randomBytes(22).toString('hex');
  await p.goto(home);
  await p.getByLabel('Setup code', { exact: true }).waitFor();
  await shot('welcome');
  await fill('Setup code', (await readFile(join(data, 'setup-code'), 'utf8')).trim());
  await fill('Username', 'alex');
  await fill('Password', password);
  await button('Create account');
  await p.getByText('Add your first app', { exact: true }).waitFor();
  await shot('empty');
  const hostname = 'xn--bcher-kva.example.test';
  const photosUrl = `https://${hostname}:8443/album/%C3%A5%20b?x=%E2%9C%93&y=%2F#%C3%A9`;
  const photosLink = `a[href="${photosUrl}"]`;
  const appSaves = [];
  const recordAppSave = (request) => {
    if (request.method() === 'PUT' && new URL(request.url()).pathname === '/api/dashboard') {
      appSaves.push(request.postDataJSON());
    }
  };
  p.on('request', recordAppSave);
  await button('Add app');
  await fill('App name', 'Photos');
  await fill('Category', 'Home');
  await fill('Description', 'Our albums');
  for (const bad of ['javascript:void(0)', 'https://user:password@example.test/']) {
    await fill('URL', bad);
    await button('Save app');
    await p.getByText('Use a name, category and an HTTP or HTTPS address without credentials.').waitFor();
  }
  await fill('URL', 'HTTPS://Bücher.example.test:8443/album/å%20b?x=✓&y=%2F#é');
  await button('Save app');
  await p.locator(photosLink).first().waitFor();
  p.off('request', recordAppSave);
  assert.equal(appSaves.length, 1, 'invalid shortcuts must be rejected before the API');
  assert.equal(appSaves[0].apps[0].url, photosUrl, 'save the canonical address');
  await button('Favorite Photos');
  await p.locator('.dock a').waitFor();
  await button('New group');
  await fill('Group name', 'Library');
  await p.getByRole('button', { name: 'Include Photos' }).getByText(hostname, { exact: true }).waitFor();
  await button('Include Photos');
  await button('Save group');
  await button('Open group Library');
  await p.locator(`dialog ${photosLink}`).waitFor();
  await button('Close');
  assert.equal(await p.locator('.dock a').count(), 1);
  await p.reload();
  await p.getByRole('button', { name: 'Open group Library' }).waitFor();
  await p.keyboard.press('Control+k');
  await fill('Search apps', 'Library');
  await p.keyboard.press('Enter');
  await p.locator('.folderEntries a').waitFor();
  await button('Close');
  await p.keyboard.press('Control+k');
  await fill('Search apps', 'albums');
  await p.locator('dialog a').waitFor();
  await fill('Search apps', `${hostname.toUpperCase()} albums`);
  await p.locator(`dialog ${photosLink}`).waitFor();
  await fill('Search apps', `${hostname}:8443`);
  await p.getByText('No matching apps.', { exact: true }).waitFor();
  await p.keyboard.press('Escape');
  // A background-opened document must still perform its first refresh.
  const hidden = await context.newPage();
  await hidden.addInitScript(() => Object.defineProperty(document, 'hidden', { value: true }));
  const first = Promise.all(
    ['metrics', 'discovery'].map((key) =>
      hidden.waitForResponse((r) => r.url() === home + 'api/' + key && r.ok(), { timeout: 3800 }),
    ),
  );
  await hidden.goto(home);
  await first;
  await hidden.close();
  await button('Widgets');
  await button('Library');
  await button('Add Storage');
  await button('Library');
  await button('Add UTC clock');
  await button('Save widgets');
  await p
    .locator('[data-widget=storage]')
    .getByText(/\b(?:free|Low space)$/)
    .waitFor();
  await p.locator('[data-widget=clock]').waitFor();
  await p.reload();
  await p.locator('.dock a').waitFor();
  await p.locator('[data-widget=storage]').waitFor();
  await shot('desktop');
  await button('Account');
  await button('Light');
  await p.locator('html[data-theme=light]').waitFor();
  await p.keyboard.press('Escape');
  for (const [width, height] of [
    [320, 660],
    [393, 852],
    [768, 1024],
    [1240, 880],
  ]) {
    await p.setViewportSize({ width, height });
    assert.equal(await p.evaluate(() => document.body.scrollWidth), width);
    await shot('light-' + width);
  }
  await p.setViewportSize({ width: 393, height: 852 });
  await button('Account');
  await button('Sign out');
  await p.getByRole('button', { name: 'Sign in', exact: true }).waitFor();
  await fill('Username', 'alex');
  await fill('Password', password);
  await button('Sign in');
  await p.locator('.dock a').waitFor();
  await button('Open group Library');
  await p.getByRole('button', { name: 'Edit Photos' }).click();
  await fill('App name', 'Holiday photos');
  await button('Save app');
  await button('Open group Library');
  await button('Edit Holiday photos');
  await button('Delete app');
  await button('Confirm deletion');
  await p.getByText('Add your first app', { exact: true }).waitFor();
  await writeFile(
    join(data, 'discovery.json'),
    JSON.stringify({
      version: 1,
      at: Date.now(),
      apps: [
        { name: 'Plex', category: 'Media', source: 'Proxy', status: 'up', url: 'https://plex.example.test' },
        {
          name: 'Media player',
          category: 'Media',
          source: 'Portainer',
          status: 'running',
          url: 'https://plex.example.test/',
        },
        {
          name: 'UniFi',
          category: 'Network',
          source: 'Proxy',
          status: 'protected',
          url: 'https://router.example.test/',
        },
        {
          name: 'Home Assistant',
          category: 'Home',
          source: 'Homepage',
          status: 'unknown',
          url: 'https://home.example.test/',
        },
      ],
      metrics: { streams: 0, plays: 20, lights: 4, clients: 17, devices: 3, entities: 12, version: '2026.1' },
      disks: [
        { id: 'media', name: 'Media', total: 1e12, free: 2e11 },
        { id: 'pool', name: 'Pool', total: 100, free: 0 },
        { id: 'cold', name: 'Archive', total: 1e12, free: 1e11 },
      ],
      clusters: [
        {
          id: 'lab',
          name: 'Lab',
          quorum: true,
          nodes: ['alpha', 'beta', 'gamma', 'delta', 'epsilon'].map((name, i) => ({
            id: name,
            name,
            online: i !== 3,
            cpu: 20,
            ram: 30,
            vms: 1,
            containers: 2,
          })),
        },
      ],
      monitors: ['TV', 'Photos'].map((name, i) => ({
        id: name,
        name,
        state: i ? 'down' : 'up',
        day: { up: 9, down: 1, bars: 'u'.repeat(23) + 'd' },
        week: { up: 99, down: 1, bars: 'u'.repeat(23) + 'd' },
      })),
    }),
  );
  await p.reload();
  await button('Discover');
  await p.getByText('Plex', { exact: true }).waitFor();
  assert.equal(await p.locator('.candidate').count(), 3);
  assert.equal(await p.locator('article').count(), 0);
  await shot('discover-mobile');
  await button('Filter: Portainer');
  assert.equal(await p.locator('.candidate').count(), 1);
  await button('Select Plex');
  await button('Add 1 app');
  await p.locator('article [data-status=up]').waitFor();
  await p.locator('article [data-brand=plex]').waitFor();
  await button('Discover');
  await p.locator('dialog').getByText('UniFi', { exact: true }).waitFor();
  assert.equal(await p.locator('.candidate').count(), 2);
  await button('Import Homepage');
  await p.locator('input[type=file]').setInputFiles({
    name: 'services.yaml',
    mimeType: 'application/yaml',
    buffer: Buffer.from(`- Media:
    - Jellyfin:
        href: https://tv.example.test
        widget:
          key: private-fixture-not-a-link
    - Already added:
        href: https://plex.example.test/
    - Skip:
        href: https://app.example.test/?token=private-fixture-not-a-link
`),
  });
  await p.getByText('Jellyfin', { exact: true }).waitFor();
  assert.equal(await p.locator('.candidate').count(), 1);
  await button('Select Jellyfin');
  await button('Add 1 app');
  await p.locator('article [data-brand=jellyfin]').waitFor();
  await button('Widgets');
  await button('Library');
  await button('Add Plex');
  await button('Library');
  await button('Add Home Assistant');
  await button('Library');
  await button('Add UniFi');
  await button('Library');
  await button('Add Proxmox');
  await button('Library');
  await button('Add Uptime Kuma');
  await button('Configure Uptime Kuma');
  await button('7d');
  await button('Monitor TV');
  await button('Apply');
  await button('Save widgets');
  await p.locator('[data-disk=Media]').waitFor();
  await button('Select drives for Storage');
  await button('Remove Data volume');
  await button('Add Archive');
  await fill('Label for Archive', 'Vault');
  await button('20%');
  await button('Save changes');
  await p.locator('[data-disk=Archive][data-low=true]').waitFor();
  await button('Select drives for Storage');
  await button('Remove Pool');
  await button('Cancel');
  await p.locator('[data-disk=Pool]').waitFor();
  await button('View Lab');
  await button('Details for delta');
  await p.getByText('Live usage is unavailable.').waitFor();
  await button('Back');
  await button('Close');
  assert.match(await p.locator('[data-widget=plex]').innerText(), /0\s+streams/i);
  assert.match(await p.locator('[data-widget=ha]').innerText(), /4\s+lights/i);
  await shot('live-cards');
  await button('Next widgets');
  assert.match(await p.locator('[data-widget=unifi]').innerText(), /17\s+clients/i);
  assert.match(await p.locator('[data-widget=uptime]').innerText(), /99\s+%/);
  await p.locator('[data-widget=uptime] .wd-alert-mark').waitFor({ state: 'visible' });
  await p.locator('[data-widget=uptime] .wd-chart').waitFor({ state: 'hidden' });
  await button('View Uptime Kuma');
  await p.locator('dialog .wd-summary .wd-chart').waitFor({ state: 'visible' });
  assert.deepEqual(await p.locator('.wd-legend span').allTextContents(), ['Up', 'Failure', 'Unknown or partial', 'No samples']);
  await button('Close');
  await p.reload();
  await p.locator('article [data-brand=plex]').waitFor();
  await p.locator('article .app-status').filter({ hasText: 'Responding' }).waitFor();
  await p.locator('[data-widget=storage]').getByText('Vault', { exact: true }).filter({ visible: true }).waitFor();
  assert.equal(await p.locator('[data-disk="Data volume"]').count(), 0);
  await p.locator('[data-widget=cluster]').getByText('4/5 online').waitFor();
  const saved = await p.evaluate(() => fetch('/api/dashboard').then((r) => r.json()));
  assert.equal(saved.apps.length, 2);
  assert.ok(!JSON.stringify(saved).includes('private-fixture'));
  await p.setViewportSize({ width: 1440, height: 950 });
  await button('Discover');
  await shot('discover-wide');
  for (const [width, height] of [
    [320, 568],
    [393, 852],
    [768, 1024],
    [1440, 950],
  ]) {
    await p.setViewportSize({ width, height });
    assert.ok(await p.locator('dialog').evaluate((el) => el.scrollWidth <= el.clientWidth));
    await p.getByRole('button', { name: 'Select UniFi' }).click();
    assert.equal(await p.locator('article').count(), 2);
    await button('Clear');
  }
  await button('Close');
  await button('Add app');
  await p.getByLabel('App name').fill('Sonarr');
  await p.locator('.brand-search [data-brand=sonarr]').waitFor();
  await fill('App name', 'WUD');
  await p.locator('.brand-search [data-brand=whatsupdocker]').waitFor();
  await fill('Find logo', 'WUD');
  await button("Logo What's Up Docker");
  await fill('App name', 'Prowlarr');
  await p.locator('.brand-search [data-brand=whatsupdocker]').waitFor();
  await button('Close');

  // Load saved pre-logo shortcuts through the real API, including generic overrides.
  const logos = [
    ['Filebrowser', 'globe', 'filebrowser'], ["What's Up Docker", 'globe', 'whatsupdocker'],
    ['Prowlarr', 'globe', 'prowlarr'], ['Speedtest', 'network', 'openspeedtest'],
    ['Scrypted', 'globe', 'scrypted'], ['Seerr', 'globe', 'seerr'], ['Tautulli', 'film', 'tautulli'],
    ['Deckarr', 'globe', 'deckarr'], ['Fastic', 'graph', 'fastic'], ['Homeboard', 'globe', 'homeboard'],
  ];
  assert.equal(await p.evaluate(async (logos) => {
    const url = '/api/dashboard?layout=3';
    const current = await fetch(url);
    const dashboard = await current.json();
    dashboard.apps = logos.map(([name, icon, id]) => ({
      id, name, icon, url: `https://${id}.example.test/`, description: '', category: 'Media',
    }));
    dashboard.favorites = ['prowlarr'];
    dashboard.groups = [];
    return (await fetch(url, {
      method: 'PUT', body: JSON.stringify(dashboard),
      headers: { 'Content-Type': 'application/json', 'X-Lumo': '1', 'If-Match': current.headers.get('etag') },
    })).status;
  }, logos), 200);
  await p.reload();
  await p.locator('.dock [data-brand=prowlarr]').waitFor();
  for (const [, , id] of logos) {
    const image = p.locator(`article [data-brand="${id}"] img`);
    await image.evaluate(img => img.decode());
    assert.ok(await image.evaluate(img => img.width > 0 && img.width <= img.parentElement.clientWidth));
  }
  assert.deepEqual(await p.evaluate(async () =>
    (await (await fetch('/api/dashboard?layout=3')).json()).apps.map(app => app.icon)),
    logos.map(([, icon]) => icon));
  await shot('shortcut-logos');
  await p.setViewportSize({ width: 320, height: 720 });
  for (const toggle of ['List view', 'Grid view']) {
    await button(toggle);
    assert.ok(await p.locator('.catalog article').evaluateAll(cards =>
      cards.every(card => card.getBoundingClientRect().right <= innerWidth)));
  }
  await p.setViewportSize({ width: 1440, height: 950 });
  await button('Edit Prowlarr');
  await p.locator('.brand-search [data-brand=prowlarr]').waitFor();
  await button('Icon globe');
  await button('Save app');
  await p.locator('dialog').waitFor({ state: 'hidden' });
  await p.reload();
  await p.locator('.dock .symbol.color-0').waitFor();
  assert.equal(await p.locator('article [data-brand=prowlarr]').count(), 0);
  // Populate a long catalogue on this disposable profile to exercise real scrolling and saves.
  const longName = 'Photo archive for the whole extended family';
  assert.equal(await p.evaluate(async (name) => {
    const url = '/api/dashboard?layout=3';
    const current = await fetch(url);
    const dashboard = await current.json();
    dashboard.apps = Array.from({ length: 30 }, (_, i) => ({
      id: 'item-' + i, name: i === 0 ? name : 'Service ' + i,
      url: 'https://item-' + i + '.example.test', icon: 'photos', description: '', category: 'Media',
    }));
    dashboard.favorites = ['item-0', 'item-3'];
    return (await fetch(url, {
      method: 'PUT', body: JSON.stringify(dashboard),
      headers: { 'Content-Type': 'application/json', 'X-Lumo': '1', 'If-Match': current.headers.get('etag') },
    })).status;
  }, longName), 200);
  await p.reload();
  const results = p.locator('.sheet-results');
  for (const width of [1280, 320]) {
    await p.setViewportSize({ width, height: 620 });
    await p.locator('.dock').getByText(longName).waitFor();
    if (width === 320) {
      await button('Account');
      await button('Dark');
      await p.locator('html[data-theme=dark]').waitFor();
      await p.keyboard.press('Escape');
    }
    assert.ok(await p.locator('.dock a > span:last-child, article b').evaluateAll(nodes =>
      nodes.every(el => el.scrollWidth <= el.clientWidth && el.scrollHeight <= el.clientHeight)));
    await p.keyboard.press('Control+k');
    const search = p.getByLabel('Search apps', { exact: true });
    const top = (await search.boundingBox()).y;
    for (const query of ['Service 29', 'not found', '']) {
      await search.fill(query);
      assert.equal((await search.boundingBox()).y, top);
    }
    await p.keyboard.press('Escape');
    await button('Edit');
    const input = p.getByLabel('Search favorites and apps');
    const anchor = (await input.boundingBox()).y;
    assert.ok(await results.evaluate(el => el.scrollWidth <= el.clientWidth), 'move buttons fit without horizontal scrolling');
    assert.ok(await results.locator('.bare').evaluateAll(nodes => nodes.every(el =>
      el.offsetWidth >= 44 && el.offsetHeight >= 44)));
    await results.evaluate(el => { el.scrollTop = el.scrollHeight; });
    assert.ok(await results.evaluate(el => el.scrollTop > 0));
    assert.equal((await input.boundingBox()).y, anchor);
    assert.ok((await results.boundingBox()).y >= anchor + (await input.boundingBox()).height);
    await input.fill('Service 29');
    assert.equal(await results.locator('.result').count(), 1);
    await results.locator('.result').click();
    await p.getByText('3 of 8 pinned', { exact: false }).waitFor();
    await input.clear();
    await button('Move Service 29 up');
    await results.locator('.favorite-row:nth-child(2)').getByText('Service 29', { exact: true }).waitFor();
    const pin = results.locator('.result[aria-pressed=true]').first();
    await pin.hover();
    await pin.evaluate(el => Promise.all(el.getAnimations().map(anim => anim.finished)));
    assert.deepEqual(await pin.evaluate(el => [getComputedStyle(el).backgroundColor, getComputedStyle(el).color]),
      [width === 320 ? 'rgb(195, 227, 255)' : 'rgb(173, 216, 255)', 'rgb(21, 39, 66)']);
    await shot('favorites-' + width);
    await button('Close');
    await p.reload();
    await p.locator('.dock a:nth-child(3)').waitFor();
    assert.deepEqual(await p.locator('.dock a').allTextContents(), [longName, 'Service 29', 'Service 3']);
    await button('Unfavorite Service 29');
    await p.locator('.dock a:nth-child(3)').waitFor({ state: 'detached' });
  }
  // Reorder apps: Home, category filters and search follow it; groups keep their own order.
  const read = () => p.evaluate(async () => (await fetch('/api/dashboard?layout=3')).json());
  const write = (changes) => p.evaluate(async (changes) => {
    const url = '/api/dashboard?layout=3';
    const current = await fetch(url);
    return (await fetch(url, {
      method: 'PUT', body: JSON.stringify({ ...await current.json(), ...changes }),
      headers: { 'Content-Type': 'application/json', 'X-Lumo': '1', 'If-Match': current.headers.get('etag') },
    })).status;
  }, changes);
  assert.equal(await write({
    apps: ['Alpha', 'Bravo', 'Charlie', 'Delta'].map((name, i) => ({
      id: name.toLowerCase(), name, url: `https://${name.toLowerCase()}.example.test`,
      icon: ['photos', 'film', 'home', 'globe'][i],
      description: '', category: i % 2 ? 'Tools' : 'Media',
    })),
    favorites: ['delta', 'alpha'],
    // Saved out of app order on purpose: reordering apps must not change how the group looks.
    groups: [{ id: 'pair', name: 'Pair', items: ['charlie', 'alpha'] }],
  }), 200);
  // v0.1, v0.2 and the current client each read their own representation.
  const expectSaved = async (ids) => {
    for (const query of ['', '?layout=2', '?layout=3']) {
      assert.deepEqual(await p.evaluate(async (query) =>
        (await (await fetch('/api/dashboard' + query)).json()).apps.map((app) => app.id), query),
      ids, `app order in /api/dashboard${query}`);
    }
  };
  const order = p.locator('dialog .favorite-row b');
  const expectNames = async (locator, names) => {
    for (const [i, name] of names.entries()) await locator.nth(i).getByText(name, { exact: true }).waitFor();
    assert.deepEqual(await locator.allTextContents(), names);
  };
  const focused = (label) => p.waitForFunction((label) =>
    document.activeElement.getAttribute('aria-label') === label, label);
  const move = (name) => p.getByRole('button', { name, exact: true });
  const openOrder = async () => {
    await button('Settings');
    if (p.viewportSize().width <= 760) await p.getByRole('button', { name: /^Apps & groups/ }).click();
    await button('Reorder apps');
  };
  await p.setViewportSize({ width: 1280, height: 800 });
  await p.reload();
  const members = p.locator('.folderEntries article b');
  const expectGroup = async (mosaic) => {
    assert.equal(await p.locator('.groupMosaic').innerHTML(), mosaic, 'group mosaic is unchanged');
    await button('Open group Pair');
    await expectNames(members, ['Charlie', 'Alpha']);
    await button('Close');
  };
  const mosaic = await p.locator('.groupMosaic').innerHTML();
  await expectGroup(mosaic);
  await openOrder();
  await expectNames(order, ['Alpha', 'Bravo', 'Charlie', 'Delta']);
  assert.ok(await move('Move Alpha up').isDisabled());
  assert.ok(await move('Move Delta down').isDisabled());
  // Keyboard: focus follows the moved app, and turns around when it reaches an end.
  await move('Move Delta up').focus();
  await p.keyboard.press('Enter');
  await expectNames(order, ['Alpha', 'Bravo', 'Delta', 'Charlie']);
  await focused('Move Delta up');
  // A save in flight marks the arrows busy and ignores a second press.
  const release = Promise.withResolvers();
  const puts = [];
  const countPut = (request) => {
    if (request.method() === 'PUT' && new URL(request.url()).pathname === '/api/dashboard') puts.push(request.method());
  };
  p.on('request', countPut);
  await p.route((url) => url.pathname === '/api/dashboard', async (route) => {
    await release.promise;
    await route.continue();
  }, { times: 1 });
  await p.keyboard.press('Enter');
  await p.locator('dialog .sheet-results[aria-busy=true]').waitFor();
  assert.equal(await move('Move Delta up').getAttribute('aria-disabled'), 'true');
  await p.keyboard.press('Enter');
  release.resolve();
  await expectNames(order, ['Alpha', 'Delta', 'Bravo', 'Charlie']);
  await focused('Move Delta up');
  await p.locator('dialog .sheet-results[aria-busy=false]').waitFor();
  await p.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  p.off('request', countPut);
  assert.deepEqual(puts, ['PUT'], 'one save per accepted press');
  await p.keyboard.press('Space');
  await expectNames(order, ['Delta', 'Alpha', 'Bravo', 'Charlie']);
  await focused('Move Delta down');
  await move('Move Alpha down').click();
  await expectNames(order, ['Delta', 'Bravo', 'Alpha', 'Charlie']);
  await shot('app-order-1280');
  await button('Close');
  await p.reload();
  const reordered = await read();
  await expectSaved(['delta', 'bravo', 'alpha', 'charlie']);
  assert.deepEqual(reordered.favorites, ['delta', 'alpha']);
  assert.deepEqual(reordered.groups[0].items, ['charlie', 'alpha']);
  const titles = p.locator('.catalog article b');
  await expectNames(titles, ['Delta', 'Bravo']);
  await expectGroup(mosaic);
  await p.keyboard.press('Control+k');
  await expectNames(p.locator('dialog a.result b'), ['Delta', 'Bravo', 'Alpha', 'Charlie']);
  await p.keyboard.press('Escape');
  // A conflicting save is reported like any other edit, and nothing moves.
  await p.setViewportSize({ width: 393, height: 852 });
  await openOrder();
  assert.ok(await p.locator('dialog .sheet-results').evaluate((el) => el.scrollWidth <= el.clientWidth));
  assert.ok(await p.locator('dialog .favorite-row .bare').evaluateAll((nodes) =>
    nodes.every((el) => el.offsetWidth >= 44 && el.offsetHeight >= 44)));
  await shot('app-order-393');
  assert.equal(await write({ theme: 'light' }), 200);
  await move('Move Charlie up').click();
  await p.locator('dialog').getByRole('alert').getByText('Your dashboard changed. Reload before saving.').waitFor();
  await expectNames(order, ['Delta', 'Bravo', 'Alpha', 'Charlie']);
  assert.deepEqual((await read()).apps.map((app) => app.id), ['delta', 'bravo', 'alpha', 'charlie']);
  await button('Close');
  await p.reload();
  await openOrder();
  await move('Move Charlie up').click();
  await expectNames(order, ['Delta', 'Bravo', 'Charlie', 'Alpha']);
  await button('Close');
  await p.reload();
  await expectSaved(['delta', 'bravo', 'charlie', 'alpha']);
  await openOrder();
  await expectNames(order, ['Delta', 'Bravo', 'Charlie', 'Alpha']);
  await button('Close');
  await button('Home');
  await expectGroup(mosaic);
  // The Media apps have now swapped places, so the filtered view has to follow the saved order.
  await button('Media');
  await expectNames(titles, ['Charlie', 'Alpha']);
  await p.waitForFunction(() => navigator.serviceWorker.controller !== null);
  await context.setOffline(true);
  await p.reload();
  await p.getByText("You're offline", { exact: true }).waitFor();
  assert.deepEqual(errors, []);
  console.log(
    'Passed: enrollment, CRUD, favorites, app order, search, widgets, persistence, themes, breakpoints, auth and offline',
  );
} catch (error) {
  const page = browser?.contexts()[0]?.pages()[0];
  console.log('Visible errors:', await page?.locator('[role=alert]').allTextContents());
  throw error;
} finally {
  await browser?.close();
  await server.close();
  await rm(data, { recursive: true, force: true });
}
