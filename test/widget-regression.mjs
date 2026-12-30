// Run after npm run build: node test/widget-regression.mjs
import assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { after, before, test } from 'node:test';
import { chromium } from 'playwright';
import { startServer } from './backend.mjs';

const data = await mkdtemp(join(tmpdir(), 'lumo-widget-regression-'));
const feedPath = join(data, 'discovery.json');
const desktop = { width: 1440, height: 940 };
const cold = { id: 'cold', name: 'Cold room', value: 0, unit: '°C' };
const fresh = {
  version: 1,
  apps: [],
  metrics: { lights: 4, entities: 12 },
  sensors: [cold],
  disks: [
    { id: 'pool', name: 'Pool', total: 100, free: 0 },
    { id: 'cache', name: 'Cache', total: 5_000_000, free: 1_000_000 },
    { id: 'scratch', name: 'Scratch', total: 1_000_000_000, free: 5000 },
  ],
};
const errors = [];
const external = [];
let server, browser, context, page, home;

async function feed(snapshot, age = 0) {
  if (snapshot) await writeFile(feedPath, JSON.stringify({ ...snapshot, at: Date.now() - age }));
  else await rm(feedPath, { force: true });
}

const widget = (type) => page.locator(`[data-widget="${type}"]`);
const dialog = () => page.getByRole('dialog');
const button = (name, root = page) => root.getByRole('button', { name, exact: true });
const click = (name, root) => button(name, root).click();
const studio = (name) => click(name, dialog());
const fact = (panel, name) => panel.locator('.wd-facts').getByText(name, { exact: true }).locator('..').locator('dd');
const reading = async (value) => (await value.innerText()).replace(/\s+/g, ' ').trim();

async function dashboard(replacement) {
  const url = `${home}api/dashboard?layout=3`;
  const current = await context.request.get(url);
  assert.equal(current.status(), 200);
  if (!replacement) return current.json();
  const saved = await context.request.put(url, {
    headers: { 'X-Lumo': '1', 'If-Match': current.headers().etag },
    data: replacement,
  });
  assert.equal(saved.status(), 200);
}

async function details(name, type) {
  await click(`View ${name}`, widget(type));
  await dialog().waitFor();
  return dialog();
}

async function closeDetails() {
  await click('Close', dialog());
  await dialog().waitFor({ state: 'hidden' });
}

async function reload(state) {
  // Leave the previous document before observing requests from the new one.
  await page.goto('about:blank');
  const discovery = page.waitForRequest(home + 'api/discovery').then(async (request) => {
    const response = await request.response();
    assert.ok(response?.ok(), 'the new document must receive a discovery snapshot');
    return response.json();
  });
  const [snapshot] = await Promise.all([discovery, page.goto(home)]);
  assert.equal(snapshot.state, state);
  await widget('system').getByText('Online', { exact: true }).waitFor();
}

before(async () => {
  await feed(fresh);
  server = await startServer(data, 'a'.repeat(40));
  home = `${server.url}/`;
  browser = await chromium.launch({ executablePath: process.env.CHROMIUM || undefined });
  context = await browser.newContext({ viewport: desktop, serviceWorkers: 'block' });
  await context.route('**/*', (route) => {
    const url = route.request().url();
    if (url.startsWith(home)) return route.continue();
    external.push(url);
    return route.abort();
  });
  page = await context.newPage();
  page.setDefaultTimeout(3000);
  page.on('pageerror', (error) => errors.push(error.message));
  page.on('console', (message) => {
    if (message.type() === 'error') errors.push(message.text());
  });
  await page.goto(home);
  await page.getByLabel('Setup code', { exact: true }).fill((await readFile(join(data, 'setup-code'), 'utf8')).trim());
  await page.getByLabel('Username', { exact: true }).fill('widgetqa');
  await page.getByLabel('Password', { exact: true }).fill(randomBytes(22).toString('hex'));
  await click('Create account');
  await widget('system').getByText('Online', { exact: true }).waitFor();
  await reload('fresh');
  await click('Widgets');
  await studio('Library');
  await studio('Add Home Assistant');
  await studio('Configure Home Assistant');
  await studio('Cold room');
  await studio('Apply');
  await studio('Library');
  await studio('Add Storage');
  await studio('Configure Storage');
  await studio('Remove Data volume');
  await studio('Add Scratch');
  await studio('20%');
  await studio('Apply');
  await studio('Library');
  await studio('Add Internet');
  await studio('Library');
  await studio('Add Downloads');
  await studio('Library');
  await studio('Add UTC clock');
  await studio('Save widgets');
  await dialog().waitFor({ state: 'hidden' });
});

after(async () => {
  await browser?.close();
  await server?.close();
  await rm(data, { force: true, recursive: true });
  assert.deepEqual(errors, [], 'uncaught browser or console errors');
  assert.deepEqual(external, [], 'requests outside the disposable app');
});

test('Preview every library entry without changing the saved selection', async () => {
  const saved = await dashboard();
  await click('Widgets');
  await studio('Library');
  const choices = await dialog().locator('[data-act=studio-add]').evaluateAll(nodes => nodes.map(n => n.ariaLabel.slice(4)));
  assert.equal(choices.length, 16);
  assert.equal(await dialog().locator('[data-act=studio-preview]').count(), choices.length);
  for (const name of choices) {
    await studio(`Preview ${name}`);
    await dialog().locator('.wd-content').waitFor();
    assert.ok((await dialog().locator('.wd-content').innerText()).trim());
    await studio('Back to library');
  }
  await studio('Cancel');
  await dialog().waitFor({ state: 'hidden' });
  assert.deepEqual(await dashboard(), saved);
});

test('Four metric cards form balanced rows, including at tablet width', async () => {
  const saved = await dashboard();
  const cards = ['system', 'plex', 'dns', 'unifi'].map(type => ({ id: `balanced-${type}`, type, size: 'medium' }));
  try {
    await dashboard({ ...saved, cards });
    await reload('fresh');
    for (const [width, columns] of [[858, 2], [393, 2], [320, 2], [1440, 4]]) {
      await page.setViewportSize({ width, height: 900 });
      const tiles = await page.locator('.wd-cards > .wd-metric').evaluateAll(nodes => nodes.map(n => n.getBoundingClientRect().toJSON()));
      assert.equal(tiles.length, 4);
      assert.equal(tiles.filter(t => t.y === tiles[0].y).length, columns, `first row at ${width}px`);
      assert.ok(tiles.every(t => Math.abs(t.width - tiles[0].width) < 1 && t.right <= width));
    }
  } finally {
    await page.setViewportSize(desktop);
    await dashboard(saved);
    await reload('fresh');
  }
});

test('Pi-hole keeps each card’s resolver across navigation and resets both on reload', async () => {
  const saved = await dashboard();
  const cards = [
    { id: 'test-system', type: 'system', size: 'medium' },
    { id: 'dns-a', type: 'dns', name: 'First Pi-hole', size: 'medium' },
    { id: 'dns-b', type: 'dns', name: 'Second Pi-hole', size: 'medium' },
  ];
  const values = widget('dns').locator('.wd-value');
  try {
    await dashboard({ ...saved, cards });
    await feed({ ...fresh, resolvers: [
      { id: 'east', name: 'East DNS', queries: 100, blocked: 90 },
      { id: 'west', name: 'West DNS', queries: 100, blocked: 10 },
    ] });
    await page.setViewportSize({ width: 393, height: 852 });
    await reload('fresh');
    for (const [name, resolver] of [['First Pi-hole', 'East DNS'], ['Second Pi-hole', 'West DNS']]) {
      await click(resolver, await details(name, 'dns'));
      await closeDetails();
    }
    assert.deepEqual(await values.allTextContents(), ['90', '10']);
    for (const destination of ['Apps', 'Favorites', 'Settings']) {
      await click(destination);
      await widget('dns').first().waitFor({ state: 'hidden' });
      await click('Home', page.locator('nav'));
      await values.first().waitFor();
      assert.deepEqual(await values.allTextContents(), ['90', '10'], `returning from ${destination}`);
    }
    await reload('fresh');
    await values.first().filter({ hasText: '50' }).waitFor();
    assert.deepEqual(await values.allTextContents(), ['50', '50']);
  } finally {
    await page.setViewportSize(desktop);
    await dashboard(saved);
    await feed(fresh);
    await reload('fresh');
  }
});

test('Widget insights use real samples, independent resolvers and private playback, then expire', async () => {
  const saved = await dashboard();
  const cards = ['system', 'plex', 'dns', 'unifi', 'backup', 'containers'].map(type => ({ id: `test-${type}`, type, size: 'medium' }));
  const poster = 'data:image/webp;base64,UklGRiIAAABXRUJQVlA4IBYAAAAwAQCdASoBAAEADsD+JaQAA3AAAAAA';
  const snapshot = {
    ...fresh, metrics: { clients: 9, devices: 3, streams: 1, plays: 1 },
    stats: { downloadMbps: 42, uploadMbps: 2, latencyMs: 8, blockedPercent: 90, backupOk: 3, backupFailed: 1, running: 8, stopped: 2 },
    history: { clients: [6, 8, 9], downloadMbps: [3, 10, 42] },
    resolvers: [{ id: 'one', name: 'East DNS', queries: 100, blocked: 90 }, { id: 'two', name: 'West DNS', queries: 900, blocked: 10 }],
    playback: [{ viewer: 'Sample viewer', title: 'The <Night> Train', player: 'Cinema', state: 'paused', positionMs: 90000, durationMs: 180000, poster }],
  };
  try {
    await dashboard({ ...saved, cards });
    await feed(snapshot);
    await reload('fresh');
    const net = await details('UniFi', 'unifi');
    assert.match(await net.innerText(), /Download trend/i);
    assert.equal(await net.locator('svg.wd-chart').count(), 2);
    await closeDetails();
    assert.equal(await reading(widget('plex').locator('.wd-body > strong')), '1 stream');
    const plex = await details('Plex', 'plex');
    assert.match(await plex.innerText(), /Sample viewer.*The <Night> Train.*Cinema/s);
    assert.equal(await plex.locator('progress').evaluate(el => el.position), 0.5);
    await plex.locator('img').evaluate(el => el.decode());
    await closeDetails();
    const dns = await details('Pi-hole', 'dns');
    assert.equal(await reading(dns.locator('.wd-summary > strong')), '10 %');
    await click('East DNS', dns);
    assert.equal(await reading(dns.locator('.wd-summary > strong')), '90 %');
    await closeDetails();
    assert.match(await widget('dns').innerText(), /East DNS/);
    assert.match(await (await details('Backups', 'backup')).innerText(), /75%/);
    await closeDetails();
    assert.match(await (await details('Docker', 'containers')).innerText(), /80%/);
    await closeDetails();
    await feed({ ...snapshot, resolvers: [snapshot.resolvers[0], { id: 'two', name: 'West DNS' }] });
    await reload('fresh');
    assert.equal(await reading(widget('dns').locator('.wd-value')), '—');
    await feed({ ...snapshot, metrics: { streams: 3, plays: 4 }, playback: [
      ...snapshot.playback,
      { viewer: 'Second', title: 'Daybreak', player: 'TV', state: 'playing', poster },
      { viewer: 'Third', title: 'Short film', player: 'Browser', state: 'buffering' },
    ] });
    await reload('fresh');
    await page.setViewportSize({ width: 320, height: 568 });
    await details('Plex', 'plex');
    assert.equal(await dialog().locator('.wi-session').count(), 3);
    assert.equal(await dialog().locator('img').count(), 2);
    assert.ok(await dialog().locator('.wd-content').evaluate(el => el.scrollWidth <= el.clientWidth + 1));
    await closeDetails();
    await feed({ ...snapshot, metrics: { streams: 0, plays: 4 }, playback: [] });
    await reload('fresh');
    assert.match(await (await details('Plex', 'plex')).innerText(), /Nothing playing right now/);
    await closeDetails();
    await page.setViewportSize(desktop);
    await feed(snapshot, 400_000);
    await reload('stale');
    assert.doesNotMatch(await (await details('Plex', 'plex')).innerText(), /Sample viewer|Night/);
    assert.equal(await dialog().locator('img').count(), 0);
    await closeDetails();
  } finally {
    await dashboard(saved);
    await feed(fresh);
    await reload('fresh');
  }
});

test('Home Assistant identifies a missing selected sensor without losing integration counts', async () => {
  await reload('fresh');
  await widget('ha').getByText('0 °C', { exact: true }).waitFor();
  assert.match(await widget('ha').locator('.wd-body').getAttribute('aria-description'), /Cold room/);

  await feed({ ...fresh, sensors: [{ id: 'hall', name: 'Hall', value: 20, unit: '°C' }] });
  await reload('fresh');
  const panel = await details('Home Assistant', 'ha');
  await panel.getByText('Lights on', { exact: true }).waitFor();
  assert.match(await panel.locator('.wd-facts').innerText(), /Lights on\s+4.*Entities\s+12.*Hall\s+20 °C/s);
  assert.match(await widget('ha').locator('.wd-body').getAttribute('aria-description'), /Configured sensor unavailable/);
  assert.match(await panel.locator('.wd-summary').innerText(), /—.*Configured sensor unavailable/s);
  await closeDetails();
});

test('mobile shows the next page and announces the page count after a swipe', async () => {
  const cdp = await context.newCDPSession(page);
  const status = page.locator('.wd-pager [aria-live="polite"]');
  const tiles = page.locator('.wd-cards > .wd-metric');
  const bounds = () => tiles.evaluateAll(cards => cards.map(card => {
    const { x, y, width, height } = card.getBoundingClientRect();
    return { x, y, width, height, hit: card.querySelector('.wd-body').offsetHeight };
  }));
  try {
    await feed(fresh);
    const viewports = [{ width: 495, height: 852 }, { width: 393, height: 852 }, { width: 320, height: 568 }];
    for (const viewport of viewports) {
      await page.setViewportSize(viewport);
      await reload('fresh');
      assert.equal(await status.isVisible(), true, `page counter is hidden at ${viewport.width}px`);
      assert.equal(await status.innerText(), '1 / 2');
      const first = await bounds();
      assert.equal(first.length, 6);
      assert.deepEqual(first.slice(0, 3).map(tile => tile.x), first.slice(3).map(tile => tile.x));
      assert.equal(new Set(first.slice(0, 3).map(tile => tile.y)).size, 1);
      assert.equal(new Set(first.slice(3).map(tile => tile.y)).size, 1);
      assert.ok(first[3].y > first[0].y);
      for (const tile of first) {
        assert.ok(Math.abs(tile.width - tile.height) < 1, 'each metric tile is square');
        assert.ok(Math.abs(tile.width - first[0].width) < 1 && tile.hit >= 44);
      }
      const { x, y, width, height } = await page.locator('.wd-cards').boundingBox();
      const touchY = Math.round(y + height / 4);
      const touch = (type, fraction) => cdp.send('Input.dispatchTouchEvent', {
        type,
        touchPoints: fraction == null ? [] : [{ x: Math.round(x + width * fraction), y: touchY }],
      });
      await touch('touchStart', 0.8);
      await touch('touchMove', 0.54);
      await touch('touchMove', 0.25);
      await touch('touchEnd');
      await widget('clock').waitFor();
      assert.equal(await status.innerText(), '2 / 2');
      const last = await bounds();
      assert.equal(last.length, 1);
      assert.ok(Math.abs(last[0].width - first[0].width) < 1);
      assert.ok(Math.abs(last[0].height - first[0].height) < 1);
      assert.ok(Math.abs(last[0].x + last[0].width / 2 - (x + width / 2)) < 1, 'the last tile is centered');
      assert.ok(await widget('storage').isVisible());
      const { nodes } = await cdp.send('Accessibility.getFullAXTree');
      const byId = new Map(nodes.map((node) => [node.nodeId, node]));
      assert.ok(nodes.some(({ ignored, properties, childIds }) => {
        const prop = (key) => properties?.find(({ name }) => name === key)?.value.value;
        return !ignored && prop('live') === 'polite' && prop('atomic') === true &&
          childIds?.map((id) => byId.get(id)?.name?.value).join('').replace(/\s/g, '') === '2/2';
      }), 'updated counter is exposed as an atomic polite live region');
      await click('Next widgets');
      assert.equal(await status.innerText(), '1 / 2');
      await click('Previous widgets');
      assert.equal(await status.innerText(), '2 / 2');
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), viewport.width);
      assert.equal(await page.evaluate(() => {
        const pager = document.querySelector('.wd-pager').getBoundingClientRect();
        return [...document.querySelectorAll('.clock > *')].some((el) => {
          const text = document.createRange();
          text.selectNodeContents(el);
          const { left, right, top, bottom } = text.getBoundingClientRect();
          return left < pager.right && right > pager.left && top < pager.bottom && bottom > pager.top;
        });
      }), false, `counter and arrows overlap the clock at ${viewport.width}px`);
    }
  } finally {
    await cdp.detach();
    await page.setViewportSize(desktop);
  }
});

test('a renamed metric opens from the keyboard and keeps its detail and focus across rotation', async () => {
  const title = 'Cold room sensor on the far wall';
  const text = 'Display name';
  const mobile = { width: 320, height: 640 };
  let renamed = false;
  try {
    await page.setViewportSize(mobile);
    await feed(fresh);
    await reload('fresh');
    await details('Home Assistant', 'ha');
    await click('Configure', dialog());
    await dialog().getByLabel(text, { exact: true }).fill(title);
    await studio('Save changes');
    await dialog().waitFor({ state: 'hidden' });
    renamed = true;

    const trigger = button(`View ${title}`, widget('ha'));
    assert.equal(await trigger.getAttribute('aria-haspopup'), 'dialog');
    assert.equal(await trigger.evaluate(body => getComputedStyle(body).alignContent), 'space-evenly');
    assert.match(await trigger.getAttribute('aria-description'), /0 °C/);
    assert.equal(await trigger.locator('.wd-value').innerText(), '0');
    assert.equal(await trigger.locator('em').innerText(), '°C');
    assert.equal(await trigger.getByText('Cold room', { exact: true }).isVisible(), false);
    assert.ok(await trigger.evaluate(body => {
      const area = body.getBoundingClientRect();
      return [...body.querySelectorAll('.wd-cap, strong')].every(element => {
        const content = element.getBoundingClientRect();
        return content.right <= area.right && content.bottom <= area.bottom;
      });
    }), 'the value and unit fit with a long title at 320px');
    const offsets = await page.locator('.wd-cards > .wd-metric').evaluateAll(cards => cards.map(card =>
      ['.wd-cap svg', '.wd-value'].map(selector =>
        card.querySelector(selector).getBoundingClientRect().top - card.getBoundingClientRect().top,
      ),
    ));
    for (const [icon, value] of offsets) {
      assert.ok(Math.abs(icon - offsets[0][0]) < 1, 'icons align regardless of title length');
      assert.ok(Math.abs(value - offsets[0][1]) < 1, 'values align even when a unit is absent');
    }
    await trigger.focus();
    await page.keyboard.press('Enter');
    const panel = page.getByRole('dialog', { name: title, exact: true });
    await panel.waitFor();
    await panel.getByText('Cold room', { exact: true }).first().waitFor();
    const openNode = await panel.elementHandle();
    const close = button('Close', panel);
    await close.focus();

    for (const width of [850, 495, 850]) {
      await page.setViewportSize({ width, height: 640 });
      await page.locator('.wd-pager').getByText('1 / 2', { exact: true }).waitFor();
      assert.ok(await panel.evaluate((element, before) => element === before && element.open, openNode));
      assert.ok(await close.evaluate(element => element === document.activeElement));
    }
    await page.keyboard.press('Escape');
    await panel.waitFor({ state: 'hidden' });
    assert.ok(await trigger.evaluate(element => element === document.activeElement), 'focus returns to the same widget');
  } finally {
    if (renamed) {
      await page.setViewportSize(mobile);
      await reload('fresh');
      await details(title, 'ha');
      await click('Configure', dialog());
      await dialog().getByLabel(text, { exact: true }).fill('');
      await studio('Save changes');
      await dialog().waitFor({ state: 'hidden' });
    }
    await page.setViewportSize(desktop);
  }
});

test('mobile renders the same six squares before and after hydration', async () => {
  const saved = await dashboard();
  const ready = Promise.withResolvers();
  const pending = await browser.newContext({
    viewport: { width: 320, height: 640 }, serviceWorkers: 'block', storageState: await context.storageState(),
  });
  try {
    await dashboard({ ...saved, cards: saved.cards.filter(card => card.type !== 'clock') });
    await pending.route('**/*', async route => {
      const url = route.request().url();
      if (!url.startsWith(home)) return route.abort();
      if (url.endsWith('_bg.wasm')) await ready.promise;
      return route.continue();
    });
    const view = await pending.newPage();
    await view.goto(home, { waitUntil: 'commit' });
    const tiles = view.locator('.wd-cards > .wd-metric');
    const storage = view.locator('[data-widget="storage"]');
    const deck = view.locator('.widget-deck');
    await view.locator('#root[inert] [data-widget="storage"]').waitFor();
    await view.waitForFunction(() => getComputedStyle(document.querySelector('.wd-cards')).flexWrap === 'wrap');
    await view.evaluate(() => document.fonts.ready);
    assert.equal(await tiles.count(), 6);
    assert.equal(await view.locator('.wd-pager').isVisible(), false);
    const before = (await storage.boundingBox()).y - (await deck.boundingBox()).y;
    ready.resolve();
    await tiles.nth(5).waitFor();
    await view.locator('#root[data-ready=true]').waitFor();
    assert.equal(await view.locator('.wd-pager').isVisible(), false);
    const after = (await storage.boundingBox()).y - (await deck.boundingBox()).y;
    assert.ok(Math.abs(after - before) <= 1, 'Storage stays put during hydration');
  } finally {
    ready.resolve();
    await pending.close();
    await dashboard(saved);
  }
});

test('mobile Storage centers one to three equal squares with concise readings and accessible details', async () => {
  const saved = await dashboard();
  const name = 'Archive storage';
  const label = 'West archive photo drive';
  const volumes = [{ id: 'pool', label }, { id: 'cache' }, { id: 'unavailable' }];
  const storage = widget('storage');
  try {
    await feed(fresh);
    for (const count of [1, 2, 3]) {
      const cards = saved.cards.map(card => card.type === 'storage'
        ? { ...card, name, drives: volumes.slice(0, count) }
        : card);
      await dashboard({ ...saved, cards });
      await page.setViewportSize({ width: 320, height: 768 });
      await reload('fresh');
      for (const width of [320, 495, 620]) {
        await page.setViewportSize({ width, height: 768 });
        const drives = await storage.locator('.wd-drives > button').evaluateAll(buttons => buttons.map(button => {
          const { left, right, width, height } = button.getBoundingClientRect();
          return { left, right, width, height };
        }));
        const metric = await page.locator('.wd-cards > .wd-metric').first().boundingBox();
        const group = await storage.boundingBox();
        assert.equal(drives.length, count);
        assert.ok(drives.every(drive => Math.abs(drive.width - metric.width) < 1 && Math.abs(drive.width - drive.height) < 1));
        assert.ok(Math.abs(drives[0].left + drives.at(-1).right - (2 * group.x + group.width)) < 1);
        for (let i = 1; i < drives.length; i++) assert.ok(Math.abs(drives[i].left - drives[i - 1].right - 8) < 1);
      }
      await page.setViewportSize({ width: 320, height: 768 });
      const warning = button(`View ${label} · Low space`, storage);
      assert.equal(await warning.locator('.wd-drive-summary em').innerText(), 'GB · Low space');
      if (count > 1) assert.equal(await button('View Cache', storage).locator('.wd-drive-summary em').innerText(), 'MB free');
      if (count === 3) assert.equal(await button('View Unavailable', storage).locator('.wd-drive-summary em').innerText(), 'No data');
    }
    const warning = button(`View ${label} · Low space`, storage);
    await warning.focus();
    await page.keyboard.press('Enter');
    await page.getByRole('dialog', { name: label, exact: true }).waitFor();
    assert.equal(await fact(dialog(), 'Warning below').innerText(), '20%');
    await closeDetails();
    assert.ok(await warning.evaluate(element => element === document.activeElement));
    await click(`Select drives for ${name}`, storage);
    await dialog().getByRole('button', { name: 'Save changes', exact: true }).waitFor();
    assert.equal(await dialog().locator('.ws-preview .wd-drive-summary').count(), 3);
    await studio('Cancel');
  } finally {
    await dashboard(saved);
    await page.setViewportSize(desktop);
    await reload('fresh');
  }
});

test('Storage keeps tiny positive capacities distinct from zero and preserves the threshold', async () => {
  await feed(fresh);
  await reload('fresh');
  const storage = widget('storage');
  const pool = button('View Pool · Low space', storage);
  await pool.click();
  assert.match(await dialog().locator('.wd-summary').innerText(), /Low space.*0 GB\s+free/s);
  assert.match(await dialog().locator('.wd-facts').innerText(), /Free space\s+0%.*Capacity\s+100 B.*Warning below\s+20%/s);
  await closeDetails();

  const cache = button('View Cache', storage);
  assert.match(await cache.innerText(), /1\s+MB free/);
  assert.equal(await cache.getAttribute('data-low'), null);
  const panel = await details('Cache', 'storage');
  assert.equal(await fact(panel, 'Free space').innerText(), '20%');
  assert.match(await panel.locator('.wd-facts').innerText(), /Capacity\s+5 MB/);
  await closeDetails();

  const scratch = button('View Scratch · Low space', storage);
  assert.match(await scratch.innerText(), /5\s+KB · Low space/);
  await scratch.click();
  assert.equal(await fact(dialog(), 'Free space').innerText(), '<0.01%');
  assert.match(await dialog().locator('.wd-facts').innerText(), /Capacity\s+1 GB/);
  await closeDetails();
});

test('Internet uses the same download precision in the headline and details', async () => {
  for (const [downloadMbps, expected] of [[233.456, '233.46 Mbit/s'], [0, '0 Mbit/s']]) {
    await feed({ ...fresh, stats: { downloadMbps, uploadMbps: 22.225, latencyMs: 0 } });
    await reload('fresh');
    const panel = await details('Internet', 'wan');
    const facts = panel.locator('.wd-facts');
    assert.match(await facts.innerText(), /Upload\s+22\.23 Mbit\/s.*Latency\s+0 ms/s);
    const detail = await fact(panel, 'Download').innerText();
    assert.equal(detail, expected);
    assert.equal(await reading(widget('wan').locator('.wd-body > strong')), detail);
    assert.equal(await reading(panel.locator('.wd-summary > strong')), detail);
    await closeDetails();
  }
});

test('Uptime Kuma trims insignificant zeroes and keeps just-below-full availability visible', async () => {
  const saved = await dashboard();
  try {
    await dashboard({ ...saved, cards: [
      { id: 'check-uptime', type: 'uptime', size: 'medium' },
      ...saved.cards,
    ] });
    for (const [up, down, expected] of [[100, 0, '100 %'], [1999, 1, '99.95 %'], [99999, 1, '<100 %']]) {
      const interval = { up, down, bars: 'u'.repeat(24) };
      await feed({ ...fresh, monitors: [{ id: 'check', name: 'Check', state: 'up',
        day: interval, week: interval,
      }] });
      await reload('fresh');
      const headline = widget('uptime').locator('.wd-body > strong');
      await headline.getByText(expected.split(' ')[0], { exact: true }).waitFor();
      assert.equal(await reading(headline), expected);
      const panel = await details('Uptime Kuma', 'uptime');
      assert.equal(await reading(panel.locator('.wd-summary > strong')), expected);
      await closeDetails();
    }
  } finally {
    await dashboard(saved);
  }
});

test('Downloads distinguishes an unconnected source from stale or missing telemetry', async () => {
  const downloads = widget('download');
  const cases = [
    [fresh, 0, 'fresh', 'Source not connected'],
    [{ ...fresh, stats: { downloadBps: 12_340_000, queued: 3 } }, 310_000, 'stale', 'Source status unknown'],
    [{ ...fresh, version: 99 }, 0, 'invalid', 'Source status unknown'],
    [null, 0, 'missing', 'Source status unknown'],
  ];
  await page.setViewportSize({ width: 320, height: 568 });
  try {
    for (const [snapshot, age, state, expected] of cases) {
      await feed(snapshot, age);
      await reload(state);
      if (state === 'fresh') await widget('ha').getByText('0 °C', { exact: true }).waitFor();
      const body = downloads.locator('.wd-body');
      assert.equal(await body.locator('strong').innerText(), '—');
      assert.equal(await body.getByText(expected, { exact: true }).isVisible(), false);
      assert.equal(await body.getAttribute('aria-description'), `No data · ${expected}`);
      const panel = await details('Downloads', 'download');
      assert.equal(await panel.locator('.wd-summary p').innerText(), expected);
      assert.match(await panel.locator('.wd-facts').innerText(), /Download\s+—.*Queued\s+—/s);
      await closeDetails();
    }
  } finally {
    await page.setViewportSize(desktop);
  }
});

test('Downloads preserves real zeroes, including a queue reading without a rate', async () => {
  for (const [stats, headline, rate] of [
    [{ downloadBps: 0, queued: 0 }, '0 MB/s', '0 B/s'],
    [{ queued: 0 }, '—', '—'],
    [{ downloadBps: 12_340_000, queued: 3 }, '12.34 MB/s', '12340000 B/s'],
  ]) {
    await feed({ ...fresh, stats });
    await reload('fresh');
    await widget('ha').getByText('0 °C', { exact: true }).waitFor();
    const body = widget('download').locator('.wd-body');
    assert.equal(await reading(body.locator('strong')), headline);
    const panel = await details('Downloads', 'download');
    assert.doesNotMatch(await panel.innerText(), /Source not connected|Source status unknown/);
    assert.equal(await fact(panel, 'Download').innerText(), rate);
    assert.equal(await fact(panel, 'Queued').innerText(), String(stats.queued));
    if (stats.downloadBps == null) assert.equal(await panel.locator('.wd-summary p').innerText(), '0 queued');
    await closeDetails();
  }
});

test('removing the last drive leaves an empty draft until Automatic is selected', async () => {
  await feed(fresh);
  await reload('fresh');
  assert.match(await button('View Lumo', widget('system')).getAttribute('aria-description'), /Online/);
  await click('Select drives for Storage');
  for (const name of ['Pool', 'Cache', 'Scratch']) await studio('Remove ' + name);
  const preview = dialog().locator('.ws-preview .wd-drives button');
  const save = button('Save changes', dialog());
  assert.equal(await save.isDisabled(), true);
  assert.equal(await preview.count(), 0);
  await dialog().getByRole('status').filter({ hasText: /Choose a drive/ }).waitFor();
  await studio('Automatic');
  assert.equal(await preview.count(), 3);
  assert.equal(await save.isEnabled(), true);
  await studio('Cancel');
  await dialog().waitFor({ state: 'hidden' });
  assert.equal(await widget('storage').locator('[data-disk="Scratch"]').count(), 1);
});

test('overview and drive cards adapt to the available width regardless of legacy size', async () => {
  const saved = await dashboard();
  const [apps, system, storage] = ['apps', 'system', 'storage'].map(type => saved.cards.find(card => card.type === type));
  const unifi = { id: 'adaptive-unifi', type: 'unifi', metric: 'download', size: 'medium' };
  const cards = [
    { ...apps, size: 'small' }, unifi, { ...system, size: 'large' },
    { ...storage, size: 'small' }, { ...storage, id: 'other-storage', name: 'Other storage', size: 'large' },
    { id: 'cluster-fixture', type: 'cluster', size: 'small' },
  ];
  try {
    await dashboard({ ...saved, cards });
    await feed({ ...fresh, stats: { downloadMbps: 137.52, latencyMs: 8 }, history: { downloadMbps: [132, 140, 137.52] }, clusters: [{
      id: 'lab', name: 'Lab', quorum: true,
      nodes: ['east', 'west', 'north'].map(id => ({
        id, name: id, online: true, cpu: 20, ram: 30, vms: 1, containers: 2,
      })),
    }] });
    await reload('fresh');
    const graph = widget('unifi').locator('.wd-inline-chart .wd-chart');
    await graph.waitFor({ state: 'attached' });
    const drives = page.locator('.wd-drives > button');
    const tileWidths = locator => locator.evaluateAll(nodes => nodes.map(node => {
      const { x, y, width, height } = node.getBoundingClientRect();
      return { x, y, width, height };
    }));
    for (const width of [320, 393, 495, 780, 850]) {
      await page.setViewportSize({ width, height: desktop.height });
      const tiles = await tileWidths(page.locator('.wd-cards > .wd-metric'));
      assert.equal(tiles.length, 3);
      assert.ok(tiles.every(tile => Math.abs(tile.width - tiles[0].width) < 1 && tile.y === tiles[0].y));
      assert.ok(tiles.every(tile => Math.abs(tile.height - tiles[0].height) < 1));
      assert.ok(tiles[0].x + tiles[0].width < tiles[1].x && tiles[1].x + tiles[1].width < tiles[2].x);
      const driveBoxes = await tileWidths(drives);
      assert.equal(driveBoxes.length, 6);
      assert.ok(driveBoxes.every(tile => Math.abs(tile.width - tiles[0].width) < 1));
      const [first] = tiles;
      if (width <= 620) {
        assert.ok(Math.abs(first.width - first.height) < 1);
        assert.equal(await graph.isVisible(), false);
        assert.equal(await drives.first().locator('.wd-inline-drive').isVisible(), false);
      } else {
        assert.ok(first.width > first.height * 1.5);
        const row = await page.locator('.wd-cards').boundingBox();
        assert.ok(tiles[2].x + tiles[2].width - first.x > row.width - 2);
        assert.ok(await graph.isVisible());
        const headline = widget('unifi').locator('.wd-body > strong');
        assert.equal(await widget('unifi').locator('.wd-inline-note').innerText(), '8 ms latency');
        assert.equal(await reading(headline), '137.52 Mbit/s');
        const [value, unit] = await headline.locator('.wd-value, em').evaluateAll(elements => elements.map(el => {
          const { x, y, height } = el.getBoundingClientRect();
          return { x, y, height, fits: el.scrollWidth <= el.clientWidth + 1 };
        }));
        assert.ok(unit.x > value.x && unit.y < value.y + value.height);
        assert.ok(value.fits && unit.fits, `the full UniFi reading fits beside the graph at ${width}px`);
        assert.ok(await drives.first().locator('.wd-inline-drive .wd-bar').isVisible());
        assert.match(await drives.nth(1).locator('.wd-inline-drive').innerText(), /20% free · 5 MB total/);
      }
    }
    const cluster = widget('cluster');
    await cluster.getByText('3/3 online', { exact: true }).waitFor();
    for (const width of [621, 760, desktop.width]) {
      await page.setViewportSize({ width, height: desktop.height });
      const available = (await page.locator('.wd-pinned').boundingBox()).width;
      assert.equal((await cluster.boundingBox()).width, Math.min(available, 580));
      const nodes = await cluster.locator('.wd-nodes > span').evaluateAll(items => items.map(item => {
        const { top, right } = item.getBoundingClientRect();
        return { top, right };
      }));
      assert.equal(nodes.length, 3);
      const panel = await cluster.boundingBox();
      assert.ok(nodes.every(node => node.top === nodes[0].top && node.right <= panel.x + panel.width));
    }

    await dashboard({ ...saved, cards: [unifi] });
    // The one-card layout has no System tile for reload().
    await page.goto(home);
    await widget('unifi').waitFor();
    assert.ok((await widget('unifi').boundingBox()).width <= 360, 'one card stays capped');

    await dashboard({ ...saved, cards: [{ ...storage, drives: [{ id: 'pool' }, { id: 'cache' }] }] });
    await page.goto(home);
    await drives.first().waitFor();
    assert.equal(await drives.count(), 2);
    const readingBox = await drives.first().locator('strong').boundingBox();
    const capacityBox = await drives.first().locator('.wd-inline-drive').boundingBox();
    assert.ok(capacityBox.x > readingBox.x + readingBox.width, 'wide drives show capacity beside the reading');
    assert.ok(capacityBox.y < readingBox.y + readingBox.height);
  } finally {
    await dashboard(saved);
    await page.setViewportSize(desktop);
  }
});

test('all 16 widget types have an automatic preview and fit after saving and reloading', async () => {
  const snapshot = {
    ...fresh,
    stats: { downloadMbps: 230, queued: 3, temperatureC: 21, running: 6, blockedPercent: 12, backupOk: 2 },
    monitors: Array.from({ length: 28 }, (_, i) => ({
      id: 'm' + i, name: 'Check ' + i, state: 'up',
      day: { up: 9, down: 1, bars: 'u'.repeat(24) },
      week: { up: 99, down: 1, bars: 'u'.repeat(24) },
    })),
    clusters: [{
      id: 'lab', name: 'Lab', quorum: true,
      nodes: ['east', 'west'].map(id => ({
        id, name: id, online: true, cpu: 20, ram: 30, vms: 1, containers: 2,
      })),
    }],
  };
  await feed(snapshot);
  await reload('fresh');
  await click('Widgets');
  for (const name of ['Uptime Kuma', 'Plex', 'UniFi', 'Proxmox', 'Pi-hole', 'Docker', 'Weather', 'Backups']) {
    await studio('Library');
    await studio('Add ' + name);
  }
  await studio('Configure Uptime Kuma');
  await studio('7d');
  await studio('Apply');
  const titles = await dialog().locator('.ws-row button[aria-label^="Configure "]').evaluateAll(
    nodes => nodes.map(node => node.getAttribute('aria-label')),
  );
  assert.equal(titles.length, 16);
  const overview = dialog().locator('section').filter({ has: page.getByRole('heading', { name: 'Overview', exact: true }) });
  assert.equal(await overview.locator('.ws-title').nth(3).locator('small').innerText(), 'Page 1');
  assert.equal(await overview.locator('.ws-title').nth(6).locator('small').innerText(), 'Page 2');

  const measured = new Set();
  const widths = [320, 393, 495, 620, 621, 850, desktop.width];
  async function measure(root, surface) {
    const boxes = await root.locator('.wd-tile').evaluateAll(tiles => tiles.map(tile => {
      const nodes = tile.dataset.widget === 'storage' ? [...tile.querySelectorAll('.wd-drives > button')] : [tile];
      const [first] = nodes;
      return {
        type: tile.dataset.widget, width: first.offsetWidth, height: first.offsetHeight,
        square: nodes.every(node => Math.abs(node.offsetWidth - node.offsetHeight) <= 1),
        overflow: [tile, ...nodes].some(node => node.scrollWidth > node.clientWidth + 1),
      };
    }));
    assert.ok(boxes.length);
    for (const box of boxes) {
      const key = surface + ' ' + box.type;
      assert.equal(box.overflow, false, key);
      if (box.type !== 'cluster' && surface !== 'preview') {
        if (surface <= 620) assert.ok(box.square, key + ' is square');
        else assert.ok(box.width > box.height, key + ' uses a wider card');
      }
      measured.add(key);
    }
  }

  for (const name of titles) {
    await studio(name);
    assert.equal(await dialog().getByText('Size', { exact: true }).count(), 0);
    await measure(dialog(), 'preview');
    if (name === 'Configure Uptime Kuma') assert.equal(await reading(dialog().locator('.ws-preview strong')), '99 %');
    await studio('Apply');
  }
  await studio('Save widgets');
  await dialog().waitFor({ state: 'hidden' });
  assert.ok((await dashboard()).cards.every(card => card.size === 'medium'), 'new cards store the default size');
  for (const width of widths) {
    await page.setViewportSize({ width, height: desktop.height });
    await reload('fresh');
    for (let i = 0; i < 3; i++) {
      if (i) await click('Next widgets');
      await measure(page.locator('.widget-deck'), width);
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), width);
    }
  }
  assert.equal(measured.size, 16 * (widths.length + 1));
});

test('editing a widget leaves its legacy size unchanged', async () => {
  const saved = await dashboard();
  try {
    await dashboard({ ...saved, cards: saved.cards.map(card => card.type === 'system' ? { ...card, size: 'large' } : card) });
    await reload('fresh');
    const open = await details('Lumo', 'system');
    await click('Configure', open);
    await dialog().getByLabel('Display name', { exact: true }).fill('My status');
    await studio('Save changes');
    await dialog().waitFor({ state: 'hidden' });
    const edited = (await dashboard()).cards.find(card => card.type === 'system');
    assert.equal(edited.name, 'My status');
    assert.equal(edited.size, 'large');
  } finally {
    await dashboard(saved);
    await page.setViewportSize(desktop);
    await reload('fresh');
  }
});
