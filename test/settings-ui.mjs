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
      await p.reload();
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
    const request = await holdWatchlist((route) => route.fulfill({ status: 503, json: { error: 'Watchlist data could not be read.' } }));
    try {
      await p.reload(); await request.entered;
      await btn('Settings').click(); await section('Watchlist').click();
      await btn('Edit watchlist').click();
      request.release();
      await watchlist.getByRole('alert').getByText('Watchlist data could not be read.').waitFor();
      const retryButton = btn('Retry watchlist', watchlist);
      await retryButton.waitFor();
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
    }
  }
  async function watchlistLateFailure() {
    const abandoned = await holdWatchlist((route) => route.fulfill({ status: 503, json: { error: 'Abandoned request failed.' } }));
    try {
      await p.reload(); await abandoned.entered;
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
  }
  assert.deepEqual(errors, []);
  console.log(mode === '--draft' ? 'PASS cancelling delete preserves app draft'
    : mode?.startsWith('--watch-') || mode?.startsWith('--source-') ? `PASS Settings ${mode}`
    : 'PASS Settings responsive routes, real saved apps/groups/favorite/theme, shared editors, watchlist retry/cancellation, sources and role boundaries');
} finally {
  await browser?.close();
  await server.close();
  await rm(data, { recursive: true, force: true });
}
