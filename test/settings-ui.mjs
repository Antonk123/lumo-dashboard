import { chromium } from 'playwright';
import assert from 'node:assert/strict';
import { mkdtemp, rm, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';
import { startServer } from './backend.mjs';

const data = await mkdtemp(join(tmpdir(), 'lumo-settings-'));
const server = await startServer(data, 'e'.repeat(40));
let browser;
try {
  const mode = process.argv[2];
  const home = `${server.url}/`;
  const pw = randomBytes(22).toString('hex');
  const feedPath = join(data, 'discovery.json');
  const writeFeed = (stats = {}, at = Date.now()) =>
    writeFile(feedPath, JSON.stringify({ version: 1, at, apps: [], stats, monitors: [] }));
  await writeFeed();
  browser = await chromium.launch({ executablePath: process.env.CHROMIUM || undefined });
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
  await context.route('**/*', (r) => r.request().url().startsWith(home) ? r.continue() : r.abort());
  const p = await context.newPage();
  p.setDefaultTimeout(4500);
  const errors = [];
  p.on('pageerror', (e) => errors.push(e.name));
  const btn = (n, parent = p) => parent.getByRole('button', { name: n, exact: true });
  const fill = (n, val) => p.getByLabel(n, { exact: true }).fill(val);
  const dlg = (name) => p.getByRole('dialog', { name, exact: true });
  const heading = (name) => p.getByRole('heading', { name, exact: true });
  await p.goto(home);
  await fill('Setup code', (await readFile(join(data, 'setup-code'), 'utf8')).trim());
  await fill('Username', 'alex'); await fill('Password', pw); await btn('Create account').click();
  await heading('Add your first app').waitFor();
  const sections = p.getByRole('navigation', { name: 'Settings sections' });
  const section = (name) => sections.getByRole('button', { name: new RegExp(`^${name}`) });
  const watchlist = p.getByRole('region', { name: 'Watchlist', exact: true });
  const attentionApi = new URL('api/attention', home).href;
  async function watchLoaded() {
    await p.waitForFunction(() => document.querySelector('.attention-strip strong')?.textContent === 'No checks selected');
    // Let the effect that can open the editor run after the snapshot commits.
    await p.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  }
  async function holdWatchlist(respond = (route) => route.continue()) {
    // Leave the old document first: its ten-second poll could otherwise take the single hold.
    await p.goto('about:blank');
    const release = Promise.withResolvers();
    await p.route(attentionApi, async (route) => {
      await release.promise;
      await respond(route);
    }, { times: 1 });
    return { entered: p.waitForRequest(attentionApi), release: release.resolve };
  }
  async function leavingWatchlist(mobile) {
    const request = await holdWatchlist();
    try {
      await p.setViewportSize({ width: mobile ? 393 : 1440, height: 900 });
      await p.goto(home);
      await request.entered;
      await btn('Settings').click(); await section('Watchlist').click();
      await btn('Edit watchlist').click();
      assert.equal(await dlg('Edit watchlist').count(), 0, 'editor waits for the initial load');
      if (mobile) {
        await btn('All settings').click();
        await section('Watchlist').waitFor();
        await section('Watchlist').click();
      } else {
        await section('Sources').click(); await heading('Sources').waitFor();
      }
      request.release();
      await watchLoaded();
      assert.equal(await dlg('Edit watchlist').count(), 0, 'leaving Watchlist discards the deferred edit');
      if (!mobile) await section('Watchlist').click();
      await btn('Edit watchlist').click(); await dlg('Edit watchlist').waitFor();
      await p.keyboard.press('Escape');
    } finally {
      request.release();
      await p.setViewportSize({ width: 1440, height: 900 });
    }
  }
  async function watchlistLoadFailure(retry) {
    const fail = (route) => route.fulfill({ status: 503, json: { error: 'Watchlist data could not be read.' } });
    // A background poll must not recover the watchlist before the test asks for it.
    await p.route(attentionApi, fail);
    const request = await holdWatchlist(fail);
    try {
      await p.goto(home); await request.entered;
      await btn('Settings').click(); await section('Watchlist').click();
      await btn('Edit watchlist').click();
      request.release();
      await watchlist.getByRole('alert').getByText('Watchlist data could not be read.').waitFor();
      const retryButton = btn('Retry watchlist', watchlist);
      await retryButton.waitFor();
      await p.unroute(attentionApi, fail);
      if (retry) {
        await retryButton.click();
      } else {
        await p.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
        await watchLoaded();
        assert.equal(await dlg('Edit watchlist').count(), 0, 'background recovery must not reopen a failed edit request');
        await btn('Edit watchlist', watchlist).click();
      }
      await dlg('Edit watchlist').waitFor();
      await p.keyboard.press('Escape');
      assert.equal(await watchlist.getByRole('alert').count(), 0);
      assert.ok(await btn('Edit watchlist', watchlist).evaluate(element => element === document.activeElement));
    } finally {
      request.release();
      await p.unroute(attentionApi, fail);
    }
  }
  async function watchlistLateFailure() {
    const abandoned = await holdWatchlist((route) => route.fulfill({ status: 503, json: { error: 'Abandoned request failed.' } }));
    try {
      await p.goto(home); await abandoned.entered;
      await btn('Settings').click(); await section('Watchlist').click();
      await btn('Edit watchlist', watchlist).click();
      await p.keyboard.press('Control+k');
      await dlg('Search').waitFor();
      const late = p.waitForResponse(response => response.url() === attentionApi && response.status() === 503);
      abandoned.release();
      await (await late).finished();
      assert.equal(await dlg('Search').count(), 1, 'a late watchlist failure must not disturb another dialog');
      await p.keyboard.press('Escape');
      await watchLoaded();
      assert.equal(await dlg('Edit watchlist').count(), 0, 'closing Search must not resume a canceled edit');
      assert.equal(await watchlist.getByRole('alert').count(), 0);
      await btn('Edit watchlist', watchlist).click(); await dlg('Edit watchlist').waitFor();
      await p.keyboard.press('Escape');
    } finally {
      abandoned.release();
    }
  }
  async function visitSources() {
    // Close the old document's event stream before waiting for a new discovery request.
    await p.goto('about:blank');
    const snapshot = p.waitForRequest(new URL('api/discovery', home).href).then(async (request) => {
      const response = await request.response();
      assert.equal(response?.status(), 200, 'the new document must receive a discovery snapshot');
      return response.json();
    });
    const [feed] = await Promise.all([snapshot, p.goto(home)]);
    await btn('Settings').click(); await section('Sources').click();
    return feed;
  }
  const sourceRow = (title) => p.locator('.settings-row').filter({ has: p.getByText(title, { exact: true }) });
  async function collectorStatus() {
    const collector = sourceRow('Collector');
    await rm(feedPath);
    assert.equal((await visitSources()).state, 'missing');
    await collector.getByText('Not set up', { exact: true }).waitFor();
    assert.equal(await sourceRow('Uptime Kuma').count(), 0);
    assert.equal(await sourceRow('qBittorrent').count(), 0);
    await writeFeed({}, Date.now() - 600_000);
    assert.equal((await visitSources()).state, 'stale');
    await collector.getByText('Stale', { exact: true }).waitFor();
    await collector.getByText(/^Last received /).waitFor();
    await writeFile(feedPath, JSON.stringify({ version: 1, apps: [] }));
    assert.equal((await visitSources()).state, 'invalid');
    await collector.getByText('Unavailable', { exact: true }).waitFor();
    await collector.getByText('Could not read the collector feed.').waitFor();
    await writeFeed();
    assert.equal((await visitSources()).state, 'fresh');
    await collector.getByText('Fresh', { exact: true }).waitFor();
  }
  async function downloadStatus() {
    const qbit = sourceRow('qBittorrent');
    for (const [stats, status, description] of [
      [{ queued: 0, downloadBps: '200' }, 'Partial data', 'Queued downloads only'],
      [{ queued: 1.5, downloadBps: 0 }, 'Partial data', 'Download speed only'],
      [{ queued: 0, downloadBps: 0 }, 'Connected', 'Aggregate download speed and queued downloads.'],
      [{ queued: '0', downloadBps: -1 }, 'Not connected', 'The shortcut and the Downloads data source are separate.'],
    ]) {
      await writeFeed(stats);
      assert.equal((await visitSources()).state, 'fresh');
      await qbit.getByText(status, { exact: true }).waitFor();
      await qbit.getByText(description).waitFor();
    }
    await writeFeed();
  }
  // One account's dashboard as a file. Runs as the administrator, then as a standard account.
  async function dashboardFile() {
    const heldBack = 'Reload before saving.';
    const dialog = dlg('Import dashboard');
    const read = (page, query = '?layout=3') => page.evaluate(async (query) =>
      (await fetch('/api/dashboard' + query)).json(), query);
    const write = (page, changes) => page.evaluate(async (changes) => {
      const url = '/api/dashboard?layout=3';
      const current = await fetch(url);
      return (await fetch(url, {
        method: 'PUT', body: JSON.stringify({ ...await current.json(), ...changes }),
        headers: { 'Content-Type': 'application/json', 'X-Lumo': '1', 'If-Match': current.headers.get('etag') },
      })).status;
    }, changes);
    const app = (name) => ({ id: name.toLowerCase(), name, icon: 'photos',
      url: `https://${name.toLowerCase()}.example.test/`, description: '', category: 'Home' });
    const hidden = 'b'.repeat(64);
    const openDashboardSettings = async (page) => {
      await page.reload();
      await btn('Settings', page).click();
      await page.getByRole('navigation', { name: 'Settings sections' })
        .getByRole('button', { name: /^Dashboard/ }).click();
    };
    const focusInDialog = async () => assert.ok(
      await p.evaluate(() => !!document.activeElement.closest('dialog')), 'focus stays in the dialog');
    const markup = '<b id="injected">Charlie</b>';
    const jsonFile = (contents, name = 'lumo-dashboard.json') => ({
      name, mimeType: 'application/json',
      buffer: Buffer.from(typeof contents === 'string' ? contents : JSON.stringify(contents)),
    });
    const choose = (contents, parent = dialog, name) =>
      parent.getByLabel('Dashboard file', { exact: true }).setInputFiles(jsonFile(contents, name));
    const alert = (message) => dialog.getByRole('alert').getByText(message, { exact: true }).waitFor();

    await p.setViewportSize({ width: 1280, height: 900 });
    assert.equal(await write(p, {
      apps: [{ ...app('Alpha'), discoveryKey: 'a'.repeat(64) }, app('Bravo'), { ...app('Charlie'), name: markup }],
      favorites: ['bravo'],
      groups: [{ id: 'pair', name: 'Pair', items: ['charlie'] }],
      cards: [
        { id: 'clock', type: 'clock', size: 'medium' },
        { id: 'plex', type: 'plex', size: 'medium' },
        { id: 'drives', type: 'storage', size: 'large', name: 'Shelves', drives: [{ id: 'local' }, { id: 'pool' }] },
        { id: 'checks', type: 'uptime', size: 'medium' },
      ],
      theme: 'dark',
      hiddenDiscovery: [hidden],
    }), 200);
    await openDashboardSettings(p);
    // Saved elsewhere after this page loaded: the export must still include it.
    assert.equal(await write(p, { theme: 'light' }), 200);
    await p.evaluate(() => {
      window.violations = [];
      addEventListener('securitypolicyviolation', (event) => window.violations.push(event.violatedDirective));
    });
    const [download] = await Promise.all([p.waitForEvent('download'), btn('Export dashboard').click()]);
    assert.match(download.suggestedFilename(), /^lumo-dashboard-\d{4}-\d{2}-\d{2}\.json$/);
    const text = await readFile(await download.path(), 'utf8');
    assert.deepEqual(await p.evaluate(() => window.violations), []);
    const file = JSON.parse(text);
    assert.deepEqual(Object.keys(file), ['format', 'version', 'exportedAt', 'dashboard']);
    assert.equal(file.format, 'lumo-dashboard');
    assert.equal(file.version, 1);
    assert.ok(Math.abs(Date.now() - Date.parse(file.exportedAt)) < 60_000, file.exportedAt);
    const exported = await read(p);
    assert.deepEqual(file.dashboard, Object.fromEntries(
      ['apps', 'favorites', 'theme', 'cards', 'groups'].map((key) => [key, exported[key]])));
    assert.deepEqual(exported.hiddenDiscovery, [hidden]);
    // No account, and nothing derived from the feed or the Watchlist.
    for (const absent of [hidden, 'alex', 'password', 'username', 'hiddenDiscovery']) {
      assert.ok(!text.includes(absent), `the file must not contain ${absent}`);
    }

    assert.equal(await write(p, { apps: [app('Delta')], favorites: [], groups: [], theme: 'dark',
      cards: [{ id: 'clock', type: 'clock', size: 'medium' }] }), 200);
    // The client's size limit is the server's: a save of exactly 1 MiB is still accepted.
    const kept = await read(p);
    const sized = (pad) => ({ ...file, dashboard: { ...file.dashboard, favorites: [], groups: [],
      apps: [{ ...app('Big'), url: `https://big.example.test/${'x'.repeat(pad)}` }] } });
    const saveBytes = await p.evaluate(async (dashboard) => new TextEncoder().encode(JSON.stringify(
      { ...await (await fetch('/api/dashboard?layout=3')).json(), ...dashboard })).length, sized(0).dashboard);
    const pad = 1024 * 1024 - saveBytes;
    assert.equal(await write(p, sized(pad).dashboard), 200);
    assert.equal(await write(p, kept), 200);

    await openDashboardSettings(p);
    const before = await read(p);
    assert.deepEqual(before, kept);
    const puts = [];
    const countPut = (request) => {
      if (request.method() === 'PUT' && new URL(request.url()).pathname === '/api/dashboard') puts.push(1);
    };
    p.on('request', countPut);
    const counts = (parent = dialog) => parent.locator('.transfer-counts li').allTextContents();
    await btn('Import dashboard').click();
    await choose(text);
    await btn('Replace dashboard', dialog).waitFor();
    await focusInDialog();
    await dialog.getByRole('status').getByText('Importing replaces your current dashboard:').waitFor();
    assert.deepEqual(await counts(), ['3 apps, replacing 1 app', '1 group, replacing 0 groups',
      '1 favorite, replacing 0 favorites', '4 cards, replacing 1 card', 'Theme: light']);
    assert.equal(await dialog.getByText('Left out', { exact: false }).count(), 0);
    for (const [width, height] of [[320, 660], [393, 852], [1280, 900]]) {
      await p.setViewportSize({ width, height });
      assert.ok(await dialog.locator('.sheet').evaluate((el) => el.scrollWidth <= el.clientWidth));
      assert.equal(await p.evaluate(() => document.documentElement.scrollWidth), width);
      if (process.env.SHOTS && width > 320) {
        await p.screenshot({ path: join(process.env.SHOTS, `import-preview-${width}.png`) });
      }
    }
    await btn('Cancel', dialog).click();
    await dialog.waitFor({ state: 'hidden' });
    assert.deepEqual(puts, [], 'nothing is saved before the confirmation');
    assert.deepEqual(await read(p), before);

    const [first, second] = file.dashboard.apps;
    const [group] = file.dashboard.groups;
    const changed = (changes) => ({ ...file, dashboard: { ...file.dashboard, ...changes } });
    const badAddress = 'An app in this file needs an HTTP or HTTPS address without credentials.';
    const unknownCard = 'This file has a card of a type that Lumo does not know.';
    const tooLarge = 'This dashboard is too large to import. Lumo can save at most 1 MiB.';
    for (const [contents, message] of [
      ['{', 'This file is not valid JSON.'],
      [changed({ apps: [{ ...first, url: 'javascript:void(0)' }, ...file.dashboard.apps.slice(1)] }), badAddress],
      [changed({ apps: [...file.dashboard.apps, first] }), 'This file uses the same app ID twice.'],
      [changed({ cards: [...file.dashboard.cards, file.dashboard.cards[0]] }), 'This file uses the same card ID twice.'],
      [changed({ groups: [group, { ...group, items: [second.id] }] }), 'This file uses the same group ID twice.'],
      [changed({ favorites: ['nowhere'] }), 'A favorite in this file points to an app that is not in it.'],
      [changed({ favorites: [first.id, first.id] }), 'This file lists the same favorite twice.'],
      [changed({ groups: [{ ...group, items: ['nowhere'] }] }), 'A group in this file points to an app that is not in it.'],
      [changed({ groups: [group, { ...group, id: 'more' }] }), 'An app in this file is grouped more than once.'],
      [changed({ cards: [{ id: 'x', type: 'mystery', size: 'medium' }] }), unknownCard],
      [changed({ cards: [{ id: 'x', size: 'medium' }] }), unknownCard],
      [sized(pad + 1), tooLarge],
      [{ ...file, format: 'other' }, 'This is not a Lumo dashboard file.'],
      [{ ...file, version: 2 }, 'This version of Lumo cannot read that dashboard file format.'],
      [{ ...file, dashboard: { ...file.dashboard, apps: 'none' } }, 'This dashboard file is incomplete or damaged.'],
      [' '.repeat(2 * 1024 * 1024 + 1), 'Could not read this file. Use a dashboard file under 2 MB.'],
    ]) {
      if (!await dialog.count()) await btn('Import dashboard').click();
      // A file that was readable before must not stay confirmable.
      await choose(text);
      await btn('Replace dashboard', dialog).waitFor();
      await choose(contents);
      await alert(message);
      assert.equal(await btn('Replace dashboard', dialog).count(), 0);
      await focusInDialog();
    }
    await choose(sized(pad));
    await btn('Replace dashboard', dialog).waitFor();

    // A slow read of an earlier pick must not replace the preview of a later one.
    await p.evaluate(() => {
      const text = Blob.prototype.text;
      window.reads = [];
      Blob.prototype.text = function () {
        return new Promise((resolve) => window.reads.push(async () => {
          resolve(await text.call(this));
          await new Promise((done) => setTimeout(done, 50));
        }));
      };
      window.restoreText = () => { Blob.prototype.text = text; };
    });
    const release = (index) => p.evaluate((index) => window.reads[index](), index);
    const shown = (name) => dialog.getByRole('status').getByText(name, { exact: true });
    await choose(text, dialog, 'first.json');
    await dialog.getByRole('status').getByText('Reading file…').waitFor();
    await focusInDialog();
    await choose(text, dialog, 'second.json');
    await release(1);
    await shown('second.json').waitFor();
    await release(0);
    assert.equal(await shown('second.json').count(), 1);
    assert.equal(await shown('first.json').count(), 0);
    // The same across closing the dialog and opening it again.
    await choose(text, dialog, 'old.json');
    await p.keyboard.press('Escape');
    await dialog.waitFor({ state: 'hidden' });
    await btn('Import dashboard').click();
    await choose(text, dialog, 'new.json');
    await release(2);
    assert.equal(await shown('old.json').count(), 0);
    assert.equal(await btn('Replace dashboard', dialog).count(), 0);
    await release(3);
    await shown('new.json').waitFor();
    await p.evaluate(() => window.restoreText());
    assert.deepEqual(puts, []);

    // The server decides what is valid; its refusal stays in the dialog.
    await choose(changed({ theme: 'purple' }));
    await btn('Replace dashboard', dialog).click();
    await alert('Invalid dashboard.');
    await focusInDialog();
    assert.deepEqual(await read(p), before);

    await choose(text);
    await btn('Replace dashboard', dialog).waitFor();
    assert.equal(await dialog.getByRole('alert').count(), 0);
    assert.equal(await write(p, { theme: 'system' }), 200);
    await btn('Replace dashboard', dialog).click();
    await alert(`Your dashboard changed. ${heldBack}`);
    await focusInDialog();
    assert.deepEqual(await read(p), { ...before, theme: 'system' });
    await p.keyboard.press('Escape');
    await dialog.waitFor({ state: 'hidden' });

    // The whole import with the keyboard.
    await openDashboardSettings(p);
    await btn('Import dashboard').focus();
    await p.keyboard.press('Enter');
    await dialog.waitFor();
    await p.waitForFunction(() => document.activeElement.getAttribute('aria-label') === 'Dashboard file');
    const choosing = p.waitForEvent('filechooser');
    // Let file chooser interception take effect before the key opens the picker.
    await p.evaluate(() => {});
    await p.keyboard.press('Enter');
    const chooser = await choosing;
    // Closing the file picker without a file leaves the dialog open.
    await dialog.getByLabel('Dashboard file', { exact: true }).dispatchEvent('cancel');
    await p.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    assert.equal(await dialog.count(), 1);
    await chooser.setFiles(jsonFile(text));
    await btn('Replace dashboard', dialog).waitFor();
    await p.keyboard.press('Tab');
    await p.keyboard.press('Tab');
    assert.ok(await btn('Replace dashboard', dialog).evaluate((el) => el === document.activeElement));
    await p.keyboard.press('Enter');
    await dialog.waitFor({ state: 'hidden' });
    await p.waitForFunction(() => document.activeElement.textContent === 'Import dashboard');
    await p.waitForFunction(() => document.documentElement.dataset.theme === 'light');
    p.off('request', countPut);

    await p.reload();
    const withoutKey = ({ discoveryKey, ...rest }) => rest;
    const [legacy, integrations, current] = await Promise.all(
      ['', '?layout=2', '?layout=3'].map((query) => read(p, query)));
    assert.deepEqual(current.apps, file.dashboard.apps);
    assert.deepEqual(legacy.apps, file.dashboard.apps.map(withoutKey));
    assert.deepEqual(integrations.apps, legacy.apps);
    // The projections follow the imported cards: each widget type once, extra card types never,
    // and integration types only outside the v0.1 view.
    assert.deepEqual(current.widgets, ['clock', 'plex', 'storage']);
    assert.deepEqual(integrations.widgets, ['clock', 'plex', 'storage']);
    assert.deepEqual(legacy.widgets, ['clock', 'storage']);
    for (const key of ['favorites', 'theme', 'cards', 'groups']) {
      assert.deepEqual(current[key], file.dashboard[key], key);
    }
    assert.deepEqual(current.hiddenDiscovery, [hidden], 'hidden suggestions stay with the account');
    await btn('Settings').click(); await section('Apps & groups').click();
    await p.getByText(markup, { exact: true }).first().waitFor();
    assert.equal(await p.locator('#injected').count(), 0, 'an imported name is shown as text');
    await section('Dashboard').click();

    // A standard account takes what the server lets it save.
    const password = randomBytes(16).toString('hex');
    assert.equal(await p.evaluate(async (password) => (await fetch('/api/users', {
      method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Lumo': '1' },
      body: JSON.stringify({ username: 'guest', password }),
    })).status, password), 201);
    const other = await browser.newContext({ viewport: { width: 393, height: 852 } });
    const m = await other.newPage();
    m.setDefaultTimeout(4500);
    m.on('pageerror', (e) => errors.push(e.name));
    await m.goto(home);
    await m.getByLabel('Username', { exact: true }).fill('guest');
    await m.getByLabel('Password', { exact: true }).fill(password);
    await btn('Sign in', m).click();
    await btn('Settings', m).waitFor();
    assert.equal(await write(m, file.dashboard), 403, 'the server refuses administrator cards');
    await openDashboardSettings(m);
    await btn('Import dashboard', m).click();
    const memberDialog = m.getByRole('dialog', { name: 'Import dashboard', exact: true });
    await choose(changed({ cards: [{ id: 'x', type: 'mystery', size: 'medium' }] }), memberDialog);
    await memberDialog.getByRole('alert').getByText(unknownCard, { exact: true }).waitFor();
    assert.equal(await memberDialog.getByText('only administrators can use', { exact: false }).count(), 0);
    assert.equal(await btn('Replace dashboard', memberDialog).count(), 0);
    await choose(text, memberDialog);
    await memberDialog.getByText('Left out, because only administrators can use these cards: Plex, Uptime Kuma.',
      { exact: true }).waitFor();
    await memberDialog.getByText('Volumes that only administrators can see are removed from 1 storage card.',
      { exact: true }).waitFor();
    assert.deepEqual(await counts(memberDialog), ['3 apps, replacing 0 apps', '1 group, replacing 0 groups',
      '1 favorite, replacing 0 favorites', '2 cards, replacing 3 cards', 'Theme: light']);
    assert.ok(await memberDialog.locator('.sheet').evaluate((el) => el.scrollWidth <= el.clientWidth));
    if (process.env.SHOTS) await m.screenshot({ path: join(process.env.SHOTS, 'import-preview-member-393.png') });
    await btn('Replace dashboard', memberDialog).click();
    await memberDialog.waitFor({ state: 'hidden' });
    await m.reload();
    const [memberLegacy, memberIntegrations, member] = await Promise.all(
      ['', '?layout=2', '?layout=3'].map((query) => read(m, query)));
    assert.deepEqual(member.cards, [
      { id: 'clock', type: 'clock', size: 'medium' },
      { id: 'drives', type: 'storage', size: 'large', name: 'Shelves', drives: [{ id: 'local' }] },
    ]);
    assert.deepEqual(member.apps, file.dashboard.apps);
    assert.deepEqual(memberLegacy.apps, file.dashboard.apps.map(withoutKey));
    assert.deepEqual(memberIntegrations.apps, memberLegacy.apps);
    for (const view of [member, memberIntegrations, memberLegacy]) {
      assert.deepEqual(view.widgets, ['clock', 'storage']);
    }
    assert.equal(member.hiddenDiscovery, undefined);
    await openDashboardSettings(m);
    if (process.env.SHOTS) await m.screenshot({ path: join(process.env.SHOTS, 'settings-dashboard-393.png') });
    assert.equal(await m.evaluate(() => document.documentElement.scrollWidth), 393);
    await other.close();
    // The other account's import left the administrator's dashboard alone.
    assert.deepEqual(await read(p), current);
  }
  if (mode === '--source-snapshot') {
    await collectorStatus();
  } else if (mode === '--source-downloads') {
    await downloadStatus();
  } else if (mode === '--watch-retry') {
    await watchlistLoadFailure(true);
    await watchlistLoadFailure(false);
    await watchlistLateFailure();
  } else if (mode === '--watch-nav-desktop' || mode === '--watch-nav-mobile') {
    await leavingWatchlist(mode === '--watch-nav-mobile');
  } else if (mode === '--draft') {
    await btn('Add app').click(); await fill('App name', 'Photos'); await fill('URL', 'https://photos.example.test/');
    await btn('Save app').click(); await btn('Edit Photos').click();
    await fill('App name', 'Draft name'); await fill('Description', 'Draft description'); await fill('Category', 'Tools');
    await btn('Delete app').click(); await btn('Cancel').click();
    assert.equal(await dlg('Edit app').getByLabel('App name').inputValue(), 'Draft name');
    assert.equal(await dlg('Edit app').getByLabel('Description').inputValue(), 'Draft description');
    assert.equal(await dlg('Edit app').getByLabel('Category').inputValue(), 'Tools');
    await btn('Close', dlg('Edit app')).click(); await btn('Edit Photos').waitFor();
  } else {
    await btn('Settings').click(); await heading('Settings').waitFor(); await heading('Apps & groups').waitFor();
    for (const width of [320, 393, 760, 761, 960, 1100, 1101, 1280, 1440]) {
      await p.setViewportSize({ width, height: 900 });
      const bounds = await p.evaluate(async () => {
        await document.fonts.ready;
        return [...document.querySelectorAll('.wrap header > .brand,.wrap header > .search,.wrap header > .actions')]
          .filter((element) => element.getClientRects().length)
          .map((element) => {const {left, right} = element.getBoundingClientRect(); return {left, right};});
      });
      assert.ok(bounds.every(({left, right}, i) => left >= 0 && right <= width && (!i || left >= bounds[i - 1].right)),
        `Header items overlap at ${width}: ${JSON.stringify(bounds)}`);
    }
    const area = p.getByRole('region', { name: 'Apps & groups', exact: true });
    await btn('Add app', area).click(); await fill('App name', 'Photos'); await fill('URL', 'https://photos.example.test/');
    await btn('Save app').click(); await btn('Edit Photos', area).waitFor();
    await btn('Favorite Photos', area).click(); await btn('Unfavorite Photos', area).waitFor();
    await btn('Edit Photos', area).click(); await fill('Description', 'Shared editor'); await btn('Save app').click();
    await btn('New group', area).click(); await fill('Group name', 'Library'); await btn('Include Photos').click();
    await btn('Save group').click(); await btn('Edit group Library', area).waitFor();
    await area.getByRole('textbox', { name: 'Find an app' }).fill('No match'); await area.getByText('No apps match your search.').waitFor();
    await area.getByRole('textbox', { name: 'Find an app' }).clear();
    if (process.env.SHOTS) await p.screenshot({path:join(process.env.SHOTS,'settings-desktop.png')});
    await sections.getByRole('button', { name: /^Dashboard/ }).click();
    const dark = btn('Dark');
    await dark.hover();
    await dark.evaluate(el => Promise.all(el.getAnimations().map(anim => anim.finished)));
    assert.equal(await dark.evaluate(el => getComputedStyle(el).backgroundColor), 'rgb(195, 227, 255)');
    await btn('Light').click(); await p.waitForFunction(() => document.documentElement.dataset.theme === 'light');
    await btn('Open Widget Studio').click(); await dlg('Widgets').waitFor(); await p.keyboard.press('Escape');
    await heading('Dashboard').waitFor();
    await sections.getByRole('button', { name: /^Sources/ }).click();
    await p.getByText('Not connected', { exact: true }).waitFor();
    await btn('Review Discovery').click(); await dlg('Discover').waitFor(); await btn('Close', dlg('Discover')).click();
    await collectorStatus();
    await downloadStatus();
    if (mode !== '--without-watchlist') {
      await sections.getByRole('button', { name: /^Watchlist/ }).click();
      await btn('Edit watchlist').click(); await dlg('Edit watchlist').waitFor(); await p.keyboard.press('Escape');
      await heading('Watchlist').waitFor();
      await leavingWatchlist(false);
      await leavingWatchlist(true);
      await watchlistLoadFailure(true);
      await watchlistLoadFailure(false);
      await watchlistLateFailure();
    }
    await sections.getByRole('button', { name: /^Account/ }).click();
    await btn('Create user').click(); await dlg('New user').waitFor();
    await fill('Username', 'member'); await fill('Password', pw); await btn('Create user', dlg('New user')).click();
    await p.getByText('Account created. They can now sign in.').waitFor();
    // A separate cookie jar stands in for another browser.
    const second = await browser.newContext();
    const signIn = () => second.request.post(new URL('api/login', home).href, { headers: { 'x-lumo': '1' }, data: { username: 'alex', password: pw } });
    assert.equal((await signIn()).status(), 200);
    await sections.getByRole('button', { name: /^Account/ }).click();
    await p.getByText('You are signed in to 1 other browser.').waitFor();
    if (process.env.SHOTS) await p.screenshot({path:join(process.env.SHOTS,'account-desktop.png')});
    await btn('Sign out other browsers').click();
    await p.getByText('You are not signed in anywhere else.').waitFor();
    assert.ok(await btn('Sign out other browsers').isDisabled());

    const newPw = randomBytes(16).toString('hex');
    await btn('Change password').click(); await dlg('Change password').waitFor();
    await fill('Current password', 'not-the-password'); await fill('New password', newPw); await fill('Repeat new password', pw);
    await btn('Save password').click(); await dlg('Change password').getByText('The new passwords do not match.').waitFor();
    await fill('Repeat new password', newPw); await btn('Save password').click();
    await dlg('Change password').getByText('The current password is incorrect.').waitFor();
    assert.equal(await p.getByLabel('New password', { exact: true }).inputValue(), newPw, 'an error keeps the form');
    if (process.env.SHOTS) await p.screenshot({path:join(process.env.SHOTS,'account-change.png')});
    await fill('Current password', pw); await btn('Save password').click();
    await p.getByText('Password changed. Other browsers have been signed out.').waitFor();
    assert.equal((await signIn()).status(), 401);
    await second.close();

    const temporary = randomBytes(8).toString('hex');
    await btn('Reset password for member').click(); await fill('Temporary password', temporary);
    await btn('Reset password', dlg('Reset password')).click();
    await p.getByText('Password reset. Share the new password with them privately.').waitFor();
    await p.setViewportSize({ width: 393, height: 852 });
    await btn('Settings').click(); await sections.getByRole('button', { name: /^Apps & groups/ }).waitFor();
    if (process.env.SHOTS) await p.screenshot({path:join(process.env.SHOTS,'settings-iphone.png')});
    await sections.getByRole('button', { name: /^Apps & groups/ }).click();
    assert.equal(await p.evaluate(() => document.documentElement.scrollWidth), 393);
    await btn('All settings').click(); await sections.getByRole('button', { name: /^Account/ }).click();
    await btn('Sign out').click(); await heading('Sign in to Lumo.').waitFor();
    await fill('Username','member'); await fill('Password',temporary); await btn('Sign in').click();
    await btn('Settings').click(); await sections.getByRole('button', { name: /^Apps & groups/ }).waitFor();
    assert.equal(await sections.getByRole('button', { name: /^Watchlist/ }).count(),0);
    // A standard account reorders its own apps.
    assert.equal(await p.evaluate(async () => {
      const url = '/api/dashboard?layout=3';
      const current = await fetch(url);
      const apps = ['First', 'Second'].map((name) => ({ id: name.toLowerCase(), name, icon: 'photos',
        url: `https://${name.toLowerCase()}.example.test/`, description: '', category: 'Home' }));
      return (await fetch(url, { method: 'PUT', body: JSON.stringify({ ...await current.json(), apps }),
        headers: { 'Content-Type': 'application/json', 'X-Lumo': '1', 'If-Match': current.headers.get('etag') } })).status;
    }), 200);
    await p.reload(); await btn('Settings').click();
    await sections.getByRole('button', { name: /^Apps & groups/ }).click();
    await btn('Reorder apps').click(); await btn('Move Second up', dlg('App order')).click();
    await dlg('App order').locator('.favorite-row:first-child').getByText('Second', { exact: true }).waitFor();
    assert.deepEqual(await p.evaluate(async () =>
      (await (await fetch('/api/dashboard?layout=3')).json()).apps.map((app) => app.id)), ['second', 'first']);
    await btn('Close', dlg('App order')).click(); await btn('All settings').click();
    await sections.getByRole('button', { name: /^Account/ }).click();
    assert.equal(await btn('Create user').count(),0);
    assert.equal(await btn('Delete member').count(),0);
    await btn('Sign out').click();
    await fill('Username','alex'); await fill('Password',newPw); await btn('Sign in').click();
    await btn('Settings').click(); await sections.getByRole('button', { name: /^Account/ }).click();
    await btn('Delete member').waitFor();
    if (process.env.SHOTS) await p.screenshot({path:join(process.env.SHOTS,'delete-row-phone.png')});
    assert.equal(await p.evaluate(() => document.documentElement.scrollWidth), 393);
    await btn('Delete member').click(); await btn('Cancel', dlg('Delete user')).click();
    await btn('Delete member').click();
    if (process.env.SHOTS) await p.screenshot({path:join(process.env.SHOTS,'delete-phone.png')});
    await btn('Delete user', dlg('Delete user')).click();
    await p.getByText('Account deleted.').waitFor();
    assert.equal(await btn('Delete member').count(), 0);
    await dashboardFile();
  }
  assert.deepEqual(errors, []);
  console.log(mode === '--draft' ? 'PASS cancelling delete preserves app draft'
    : mode?.startsWith('--watch-') || mode?.startsWith('--source-') ? `PASS Settings ${mode}`
    : 'PASS Settings responsive routes, real saved apps/groups/favorite/theme, shared editors, watchlist retry/cancellation, sources, dashboard export and import, and role boundaries');
} finally {
  await browser?.close();
  await server.close();
  await rm(data, { recursive: true, force: true });
}
