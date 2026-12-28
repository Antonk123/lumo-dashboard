// Standalone component test: CHROMIUM=/usr/bin/chromium node test/attention-ui.mjs
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';
import { build } from 'vite';

const root = fileURLToPath(new URL('../', import.meta.url));
const entry = 'virtual:attention-fixture';
const bundle = await build({
  root,
  configFile: false,
  logLevel: 'error',
  build: { write: false, rollupOptions: { input: entry } },
  plugins: [{
    name: 'attention-fixture',
    resolveId: (id) => id === entry ? join(root, 'attention-fixture.tsx') : undefined,
    load: (id) => id === join(root, 'attention-fixture.tsx') ? `
      import React from 'react';
      import { createRoot } from 'react-dom/client';
      import '/src/style.css';
      import '/src/groups.css';
      const Attention = import.meta.glob('/src/Attention.tsx', { eager: true })['/src/Attention.tsx']?.Attention;
      createRoot(document.querySelector('#root')).render(
        <><div className="sky" /><main className="wrap">
          <header><img className="logo" src="/fold-dark.svg" alt="Lumo" />
            <div className="actions"><button className="widgetBtn">Widgets</button><button className="user"><span>AK</span></button></div>
          </header>
          {Attention && <Attention />}
          <div className="clock"><div>18:42</div><p>Sunday, 27 December</p></div>
        </main></>
      );
    ` : undefined,
  }],
});
const files = new Map(bundle.output.map((file) => ['/' + file.fileName, file]));
const stylesheet = bundle.output.filter((file) => file.fileName.endsWith('.css'));
const script = bundle.output.find((file) => file.isEntry);
const shell = `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Attention fixture</title>
  ${stylesheet.map((file) => `<link rel="stylesheet" href="/${file.fileName}">`).join('')}
  <div id="root"></div><script type="module" src="/${script.fileName}"></script>`;
const mime = new Map([['css', 'text/css'], ['js', 'text/javascript'], ['svg', 'image/svg+xml'], ['woff2', 'font/woff2'], ['webp', 'image/webp']]);
const date = new Date('2026-12-27T18:41:00Z').valueOf();
const checks = [
  { key: 'kuma:home', label: 'Home Assistant', source: 'Uptime Kuma', state: 'ok', summary: 'Monitor responding', at: date, url: null },
  { key: 'storage:data2', label: 'DATA2', source: 'Storage collector', state: 'warning', summary: '7% free · 1.12 TB remaining', at: date, url: null },
  { key: 'kuma:plex', label: 'Plex · Main', source: 'Uptime Kuma', state: 'down', summary: 'Monitor did not get a response', at: date, url: 'https://kuma.example.test/status' },
  { key: 'pbs:nightly', label: 'Nightly backups', source: 'Proxmox Backup Server', state: 'warning', summary: '1 recent backup job failed', at: date - 60000, url: null },
  { key: 'kuma:lab', label: 'Jellyfin · Lab', source: 'Uptime Kuma', state: 'unknown', summary: 'No data yet', at: null, url: 'javascript:alert(1)' },
];
let selected = checks.slice(0, 4).map(({ key }) => key);
let agentAvailable = true;
let job = null;
const view = () => ({
  selected,
  available: checks.map(({ key, label, source }) => ({ key, label, source })),
  checks: checks.filter(({ key }) => selected.includes(key)),
  agentAvailable,
  job,
});
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM || undefined });
try {
  const page = await browser.newPage({ viewport: { width: 393, height: 852 }, timezoneId: 'UTC' });
  page.setDefaultTimeout(2800);
  const errors = [];
  const writes = [];
  const handoffs = [];
  let reads = 0;
  let holdNextGet;
  page.on('pageerror', (error) => errors.push(error.message));
  await page.clock.install();
  await page.route('**/*', async (route) => {
    const { pathname, origin } = new URL(route.request().url());
    if (origin !== 'http://attention.test') return route.abort();
    if (pathname === '/api/attention' && route.request().method() === 'GET') {
      reads++;
      const snapshot = view();
      if (holdNextGet) {
        const hold = holdNextGet;
        holdNextGet = undefined;
        await hold;
      }
      return route.fulfill({ json: snapshot });
    }
    if (pathname === '/api/attention' && route.request().method() === 'PUT') {
      const payload = route.request().postDataJSON();
      writes.push(payload);
      selected = payload.selected;
      return route.fulfill({ json: view() });
    }
    if (pathname === '/api/attention/hermes' && route.request().method() === 'POST') {
      const payload = route.request().postDataJSON();
      handoffs.push(payload);
      job = { id: `test-${handoffs.length}`, key: payload.key, state: 'queued' };
      return route.fulfill({ status: 202, json: { job } });
    }
    if (pathname === '/') return route.fulfill({ contentType: 'text/html', body: shell });
    const contentType = mime.get(pathname.split('.').at(-1));
    const file = files.get(pathname);
    if (file) return route.fulfill({ contentType, body: file.code ?? Buffer.from(file.source) });
    if (/^\/[\w.-]+$/.test(pathname) && contentType) {
      try { return await route.fulfill({ contentType, body: await readFile(join(root, 'public', pathname)) }); }
      catch (error) { if (error.code !== 'ENOENT') throw error; }
    }
    return route.fulfill({ status: 404 });
  });
  const button = (name, within = page) => within.getByRole('button', { name, exact: true });
  const dialog = (name) => page.getByRole('dialog', { name, exact: true });
  const visible = (locator) => locator.waitFor({ state: 'visible' });
  const shot = async (name) => {
    await page.evaluate(() => document.fonts.ready);
    if (process.env.SHOTS) await page.screenshot({ path: join(process.env.SHOTS, name + '.png') });
  };

  await page.goto('http://attention.test/');
  const strip = page.getByRole('region', { name: 'Selected service status' });
  await visible(strip.getByText('Needs attention', { exact: true }));
  await visible(strip.getByText('3 issues', { exact: true }));
  assert.ok((await strip.boundingBox()).y < (await page.locator('.clock').boundingBox()).y);
  await shot('attention-strip');
  await button('Open watchlist', strip).focus();
  await page.keyboard.press('Enter');
  const watch = dialog('Watchlist');
  await visible(watch.getByText('Uptime Kuma · 18:41').first());
  assert.deepEqual(await watch.getByRole('button', { name: /^Inspect / }).evaluateAll((buttons) => buttons.map((item) => item.getAttribute('aria-label'))), [
    'Inspect Plex · Main', 'Inspect DATA2', 'Inspect Nightly backups', 'Inspect Home Assistant',
  ]);
  await visible(button('Inspect Plex · Main', watch).getByText('Down', { exact: true }).last());
  await shot('attention-watchlist');
  await button('Inspect Plex · Main', watch).click();
  const detail = dialog('Plex · Main');
  await visible(detail.getByText('Snapshot time', { exact: true }));
  assert.equal(await detail.getByRole('link', { name: 'Open Uptime Kuma' }).getAttribute('href'), checks[2].url);
  await page.keyboard.press('Escape');
  await detail.waitFor({ state: 'hidden' });
  assert.equal(await button('Open watchlist', strip).evaluate((element) => element === document.activeElement), true);
  assert.deepEqual(errors, []);
  console.log('PASS: compact strip, watchlist sorting, observed check detail, keyboard dismissal and focus return');

  await button('Edit watchlist', strip).click();
  const edit = dialog('Edit watchlist');
  const lab = edit.getByRole('checkbox', { name: /Jellyfin · Lab/ });
  await lab.check();
  await button('Cancel', edit).click();
  await visible(watch.getByText('4 selected checks', { exact: true }));
  assert.deepEqual(writes, []);
  await button('Edit watchlist', watch).click();
  assert.equal(await lab.isChecked(), false);
  await lab.check();
  await shot('attention-editor');
  const reload = () => page.waitForRequest((request) => new URL(request.url()).pathname === '/api/attention' && request.method() === 'GET');
  const poll = reload();
  const homeKey = checks[0].key;
  selected = selected.filter((key) => key !== homeKey);
  await page.clock.runFor(10000);
  await poll;
  assert.ok(await lab.isChecked());
  assert.ok(await edit.getByRole('checkbox', { name: /Home Assistant/ }).isChecked(), 'refresh must not replace the draft');
  let release;
  holdNextGet = new Promise((resolve) => { release = resolve; });
  const stalePoll = reload();
  await page.clock.runFor(10000);
  await stalePoll;
  await button('Save watchlist', edit).click();
  await visible(watch.getByText('5 selected checks', { exact: true }));
  assert.deepEqual(writes, [{ selected: [homeKey, checks[1].key, checks[2].key, checks[3].key, checks[4].key] }]);
  const staleResponse = page.waitForResponse((response) => new URL(response.url()).pathname === '/api/attention' && response.request().method() === 'GET');
  release();
  await (await staleResponse).finished();
  await page.evaluate(() => new Promise(requestAnimationFrame));
  assert.equal(await watch.getByText('5 selected checks', { exact: true }).count(), 1, 'a stale GET must not replace the PUT response');
  await button('Inspect Jellyfin · Lab', watch).click();
  const noData = dialog('Jellyfin · Lab');
  await visible(noData.getByText('No sample yet', { exact: true }));
  assert.equal(await noData.getByRole('link').count(), 0);
  assert.deepEqual(errors, []);
  console.log('PASS: editor cancel/save, preserve draft during refresh, discard stale GET, reject unsafe source link');

  await button('Back to watchlist', noData).click();
  await button('Inspect Plex · Main', watch).click();
  await button('Ask Hermes', detail).click();
  const confirm = dialog('Ask Hermes');
  await visible(confirm.getByText(/fixed Hermes agent/));
  await visible(confirm.getByText(/source, status, observed time/));
  await shot('attention-confirm');
  assert.deepEqual(handoffs, [], 'opening confirmation must not POST');
  await button('Cancel', confirm).click();
  await visible(detail.getByText('Snapshot time', { exact: true }));
  assert.deepEqual(handoffs, [], 'cancel must not POST');
  await button('Ask Hermes', detail).click();
  await button('Queue analysis', confirm).click();
  await visible(detail.getByText('Hermes request queued', { exact: true }));
  assert.deepEqual(handoffs, [{ key: checks[2].key }]);
  await visible(detail.getByText(/Not yet confirmed by Hermes/));
  assert.ok(await button('Ask Hermes', detail).isDisabled());

  const refresh = async (change) => {
    change();
    const request = reload();
    await page.clock.runFor(10000);
    await request;
  };
  // HTML in a reply must stay text, not markup or a link.
  const answer = '<strong>Check the monitor history.</strong>\nhttps://not-a-link.example.test/';
  await refresh(() => { job = { ...job, state: 'completed', answer }; });
  await visible(detail.getByText('Hermes analysis completed', { exact: true }));
  const plain = detail.getByText(answer, { exact: true });
  assert.equal(await plain.textContent(), answer);
  assert.equal(await plain.locator('a, strong').count(), 0);
  await button('Ask Hermes', detail).click();
  await button('Queue analysis', confirm).click();
  await visible(detail.getByText('Hermes request queued', { exact: true }));
  await refresh(() => { job = { ...job, state: 'failed' }; agentAvailable = false; });
  await visible(detail.getByText('Hermes analysis failed', { exact: true }));
  await visible(detail.getByText(/Hermes integration is unavailable/));
  assert.ok(await button('Ask Hermes', detail).isDisabled());
  assert.equal(handoffs.length, 2);
  assert.deepEqual(errors, []);
  console.log('PASS: explicit key-only confirmation, queued/completed/failed status, plain-text reply, unavailable integration');

  await page.addInitScript(() => {
    window.fixtureHidden = true;
    Object.defineProperty(document, 'hidden', { get: () => window.fixtureHidden });
  });
  const before = reads;
  await page.reload();
  await visible(strip.getByText('Needs attention', { exact: true }));
  assert.equal(reads, before + 1, 'a hidden document must still perform the initial GET');
  await page.clock.runFor(20000);
  assert.equal(reads, before + 1, 'a hidden document must not poll');
  const onVisible = page.waitForResponse((response) => new URL(response.url()).pathname === '/api/attention');
  await page.evaluate(() => {
    window.fixtureHidden = false;
    document.dispatchEvent(new Event('visibilitychange'));
  });
  await (await onVisible).finished();
  await page.evaluate(() => new Promise(requestAnimationFrame));
  console.log('PASS: initial GET while hidden, no hidden polling, refresh on visibility return');

  await page.setViewportSize({ width: 320, height: 515 });
  await page.evaluate(() => { document.documentElement.dataset.theme = 'light'; });
  const stale = checks[2];
  await refresh(() => {
    selected = [stale.key, checks[4].key];
    stale.state = 'stale';
    stale.label = 'An unusually long monitor label that must wrap nicely in the sheet';
    stale.summary = 'No fresh discovery snapshot';
  });
  const unconfirmed = strip.getByText('Status unconfirmed', { exact: true });
  await visible(unconfirmed);
  assert.ok(await unconfirmed.evaluate((element) => element.scrollWidth <= element.clientWidth), 'narrow strip should not clip the headline');
  await button('Open watchlist', strip).click();
  await visible(watch.getByText('Uptime Kuma · Last sample 18:41'));
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 320);
  const row = button(`Inspect ${stale.label}`, watch);
  await visible(row.getByText('Stale data', { exact: true }).last());
  const footer = await button('Done', watch).boundingBox();
  assert.ok(footer.height >= 44 && footer.y + footer.height <= 515, 'footer must remain reachable on a short phone');
  await shot('attention-short-light');
  console.log('PASS: narrow light layout, stale observation, long label and reachable footer');
} finally {
  await browser.close();
}
