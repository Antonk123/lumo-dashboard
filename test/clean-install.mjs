// A new installation has no operator feed and no Hermes handoff. Neither may look broken.
import { chromium } from 'playwright';
import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';
import { startServer } from './backend.mjs';

const data = await mkdtemp(join(tmpdir(), 'lumo-clean-'));
const server = await startServer(data, 'e'.repeat(40));
let browser;
try {
  browser = await chromium.launch({ executablePath: process.env.CHROMIUM || undefined });
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  const p = await context.newPage();
  p.setDefaultTimeout(4500);
  const errors = [];
  p.on('pageerror', (e) => errors.push(e.message));
  const button = (name, parent = p) => parent.getByRole('button', { name, exact: true });
  const fill = (name, value) => p.getByLabel(name, { exact: true }).fill(value);
  const strip = p.locator('.attention-strip');
  const shot = async (name) => {
    await p.evaluate(() => document.fonts.ready);
    if (process.env.SHOTS) await p.screenshot({ path: join(process.env.SHOTS, `clean-${name}.png`) });
  };
  const load = async () => {
    const ready = Promise.all(['discovery', 'attention'].map(key =>
      p.waitForResponse(r => r.url() === `${server.url}/api/${key}` && r.ok())));
    await p.goto(server.url);
    await ready;
    await p.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
  };
  await p.goto(server.url);
  await fill('Setup code', (await readFile(join(data, 'setup-code'), 'utf8')).trim());
  await fill('Username', 'alex');
  await fill('Password', randomBytes(22).toString('hex'));
  await button('Create account').click();
  await button('Add app').click();
  await fill('App name', 'Photos');
  await fill('URL', 'https://photos.example.test/');
  await button('Save app').click();
  await button('Edit Photos').waitFor();

  await load();
  const text = await p.locator('body').innerText();
  assert.doesNotMatch(text, /Hermes|unavailable|No data|No checks|collector/i);
  assert.equal(await strip.count(), 0);
  assert.equal(await p.locator('.app-status').count(), 0);
  await shot('home');

  await button('Widgets').click();
  await button('Library').click();
  assert.deepEqual(await p.locator('.ws-choice b').allInnerTexts(),
    ['Storage', 'Apps', 'Favorites', 'Lumo', 'UTC clock']);
  assert.match(await p.getByRole('link', { name: 'Read the setup guide' }).getAttribute('href'), /docs\/DISCOVERY\.md$/);
  await shot('library');
  await p.keyboard.press('Escape');
  await button('View Lumo').click();
  assert.doesNotMatch(await p.locator('.wd-modal').innerText(), /Discovery|Unavailable/);
  await p.keyboard.press('Escape');

  // Nothing can be suggested yet, so Discover leads to the import that works by itself.
  const discover = p.getByRole('dialog', { name: 'Discover', exact: true });
  const chooser = discover.getByLabel('Homepage file');
  await button('Discover').click();
  await chooser.waitFor({ state: 'attached' });
  assert.equal(await button('Import Homepage', discover).getAttribute('aria-pressed'), 'true');
  await button('Suggested', discover).click();
  await discover.getByText(/Lumo never scans your network/).waitFor();
  assert.doesNotMatch(await discover.innerText(), /new apps|No connected feed/);
  await shot('suggested');
  await button('Import from Homepage', discover).click();
  await chooser.setInputFiles({ name: 'services.yaml', mimeType: 'text/yaml',
    buffer: Buffer.from('- Media:\n    - Films:\n        href: https://films.example.test/\n') });
  await discover.getByText('Films', { exact: true }).waitFor();
  assert.doesNotMatch(await discover.innerText(), /unavailable/i, 'links from a file have no status to report');
  await shot('discover');
  await p.keyboard.press('Escape');

  // A standard account gets the same finished start, at phone width too, and no operator hints.
  const member = { username: 'sam', password: randomBytes(22).toString('hex') };
  const post = (page, path, body) => page.request.post(server.url + path, { headers: { 'x-lumo': '1' }, data: body });
  assert.equal((await post(p, '/api/users', member)).status(), 201);
  const standard = await browser.newContext({ viewport: { width: 393, height: 852 } });
  const m = await standard.newPage();
  m.setDefaultTimeout(4500);
  m.on('pageerror', (e) => errors.push(e.message));
  const operatorCalls = [];
  m.on('request', (r) => { if (/\/api\/(attention|discovery)/.test(r.url())) operatorCalls.push(r.url()); });
  assert.equal((await post(m, '/api/login', member)).status(), 200);
  await m.goto(server.url);
  await m.getByText('Add your first app', { exact: true }).waitFor();
  await button('Discover', m).click();
  await m.getByLabel('Homepage file').waitFor({ state: 'attached' });
  assert.equal(await button('Suggested', m).count(), 0);
  await m.keyboard.press('Escape');
  await button('Widgets', m).click();
  await button('Library', m).click();
  assert.deepEqual(await m.locator('.ws-choice b').allInnerTexts(), ['Storage', 'Apps', 'Favorites', 'Lumo', 'UTC clock']);
  assert.doesNotMatch(await m.locator('body').innerText(), /Hermes|unavailable|setup guide|data source/i);
  assert.deepEqual(operatorCalls, [], 'a standard account never asks for operator data');
  await standard.close();

  // The administrator's phone view has the same content without overflowing.
  await p.setViewportSize({ width: 393, height: 852 });
  await load();
  assert.equal(await strip.count(), 0);
  assert.equal(await p.evaluate(() => document.documentElement.scrollWidth), 393);
  await shot('home-393');
  await button('Discover').click();
  await button('Suggested', discover).click();
  await shot('suggested-393');
  await p.keyboard.press('Escape');
  await p.setViewportSize({ width: 1280, height: 900 });

  await button('Settings').click();
  const sections = p.getByRole('navigation', { name: 'Settings sections' });
  await sections.getByRole('button', { name: /^Watchlist/ }).click();
  await p.getByText(/^Optional\. Connect a data source/).waitFor();
  assert.equal(await button('Edit watchlist').count(), 0);
  await shot('watchlist');
  await sections.getByRole('button', { name: /^Sources/ }).click();
  await p.getByText('Not set up', { exact: true }).waitFor();
  assert.doesNotMatch(await p.locator('.settings-box').innerText(), /Uptime Kuma|qBittorrent|Unavailable/);
  await shot('sources');

  // Connecting a source brings the watchlist back. Hermes stays out until its operator installs it.
  await writeFile(join(data, 'discovery.json'), JSON.stringify({ version: 1, at: Date.now(), apps: [],
    metrics: { streams: 1 }, disks: [{ id: 'pool', name: 'Pool', free: 50, total: 100 }] }));
  await load();
  await strip.getByText('No checks selected', { exact: true }).waitFor();
  await button('Discover').click();
  assert.equal(await button('Suggested', discover).getAttribute('aria-pressed'), 'true');
  await p.keyboard.press('Escape');
  await button('Edit watchlist', strip).click();
  await p.getByRole('checkbox', { name: /Pool/ }).check();
  await button('Save watchlist').click();
  await button('Inspect Pool').click();
  const detail = p.getByRole('dialog', { name: 'Pool', exact: true });
  await detail.getByText('Snapshot time', { exact: true }).waitFor();
  assert.doesNotMatch(await detail.innerText(), /Hermes/);
  await button('Done', detail).click();
  await button('Widgets').click();
  await button('Library').click();
  await p.getByRole('heading', { name: 'Waiting for data', exact: true }).waitFor();
  await shot('partial-library');
  await p.keyboard.press('Escape');

  await mkdir(join(data, 'attention-hermes'), { mode: 0o700 });
  await load();
  await button('Open watchlist', strip).click();
  await button('Inspect Pool').click();
  assert.ok(await button('Ask Hermes', detail).isDisabled());
  await detail.getByText(/Hermes integration is unavailable/).waitFor();
  assert.deepEqual(errors, []);
  console.log('PASS: clean installation, first connected source and an installed but stopped handoff');
} finally {
  await browser?.close();
  await server.close();
  await rm(data, { recursive: true, force: true });
}
