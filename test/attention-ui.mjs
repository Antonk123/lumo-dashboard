// Standalone component test: CHROMIUM=/usr/bin/chromium node test/attention-ui.mjs
import assert from 'node:assert/strict';
import { mkdtemp, rm, readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';
import { build } from 'vite';
import { tmpdir } from 'node:os';
import { randomBytes } from 'node:crypto';
import { startServer, rust } from './backend.mjs';

const native = process.env.LUMO_NATIVE_UI === '1';
if (native) assert(rust, 'Set LUMO_RUST_BIN for the native UI');

const root = fileURLToPath(new URL('../', import.meta.url));
const entry = 'virtual:attention-fixture';
const bundle = native ? { output: [] } : await build({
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
      function Fixture() {
        const [active, setActive] = React.useState(true);
        const [settingsRequest, setRequest] = React.useState(0);
        const sequence = React.useRef(0);
        window.activateAttention = setActive;
        window.leaveSettings = () => setRequest(0);
        return <><div className="sky" /><main className="wrap">
          <header><img className="logo" src="/fold-dark.svg" alt="Lumo" />
            <div className="actions"><button onClick={() => setRequest(++sequence.current)}>Edit from Settings</button><button className="user"><span>AK</span></button></div>
          </header>
          {Attention && <Attention active={active} settingsRequest={settingsRequest} />}
          <div className="clock"><div>18:42</div><p>Sunday, 27 December</p></div>
        </main></>;
      }
      createRoot(document.querySelector('#root')).render(<Fixture />);
    ` : undefined,
  }],
});
const files = new Map(bundle.output.map((file) => ['/' + file.fileName, file]));
const stylesheet = bundle.output.filter((file) => file.fileName.endsWith('.css'));
const script = bundle.output.find((file) => file.isEntry);
const shell = `<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Attention fixture</title>
  ${stylesheet.map((file) => `<link rel="stylesheet" href="/${file.fileName}">`).join('')}
  <div id="root"></div><script type="module" src="/${script?.fileName}"></script>`;
const mime = new Map([['css', 'text/css'], ['js', 'text/javascript'], ['svg', 'image/svg+xml'], ['woff2', 'font/woff2'], ['webp', 'image/webp']]);
const date = new Date('2026-12-27T18:41:00Z').valueOf();
const checks = [
  { key: 'monitor:home', label: 'Home Assistant', source: 'Uptime Kuma', state: 'ok', summary: 'Monitor responding', at: date, url: null },
  { key: 'disk:media2', label: 'MEDIA2', source: 'Storage collector', state: 'warning', summary: '7% free · 1.12 TB remaining', at: date, url: null },
  { key: 'monitor:plex', label: 'Plex · Main', source: 'Uptime Kuma', state: 'down', summary: 'Monitor did not get a response', at: date, url: 'https://kuma.example.test/status' },
  { key: 'backup', label: 'Nightly backups', source: 'Proxmox Backup Server', state: 'warning', summary: '1 recent backup job failed', at: date - 60000, url: null },
  { key: 'monitor:lab', label: 'Jellyfin · Lab', source: 'Uptime Kuma', state: 'unknown', missing: true, summary: 'No reading in the current snapshot', at: null, url: 'javascript:alert(1)' },
];
const alertContext = {
  'monitor:plex': 'Alert: Plex · Main\nSource: Uptime Kuma\nStatus: Down\nError: HTTP 503',
  'disk:media2': 'Alert: MEDIA2\nSource: Storage collector\nStatus: Warning\nFree space: 7%',
};
checks[2].observedAt = date - 60000;
checks[2].diagnostic = { kind: 'http_status', status: 503 };
let selected = checks.slice(0, 4).map(({ key }) => key);
let agentAvailable = true;
let job = null;
const tag = () => `"${selected.join(',')}"`;
const previewTag = (key, context) => JSON.stringify([key, context]); // Opaque to the component.
const contextFor = check => alertContext[check.key] ?? `Alert: ${check.label}\nStatus: ${check.state}`;
const view = () => ({
  selected,
  snapshotAt: date,
  maxChecks: 24,
  available: checks.filter(item => !item.retainOnly || selected.includes(item.key))
    .map(({ key, label, source, retainOnly, missing }) => ({ key, label, source, retainOnly, missing })),
  checks: checks.filter(({ key }) => selected.includes(key)).map(check => ({
    ...check, shareContext: contextFor(check), contextTag: previewTag(check.key, contextFor(check)),
  })),
  agentAvailable,
  job,
});
let server, directory;
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM || undefined });
try {
  const page = await browser.newPage({ viewport: { width: 393, height: 852 }, timezoneId: 'UTC' });
  page.setDefaultTimeout(native ? 6000 : 2800);
  let base = 'http://attention.test';
  if (native) {
    directory = await mkdtemp(join(tmpdir(), 'lumo-attention-'));
    server = await startServer(directory, 'test');
    base = server.url;
    const setup = await page.request.post(base + '/api/setup', {
      headers: { 'x-lumo': '1' },
      data: { username: 'owner', password: randomBytes(24).toString('hex'),
        code: (await readFile(join(directory, 'setup-code'), 'utf8')).trim() },
    });
    assert.equal(setup.status(), 200);
  }
  const errors = [];
  const writes = [];
  const handoffs = [];
  let reads = 0;
  let holdNextGet;
  page.on('pageerror', (error) => errors.push(error.message));
  await page.clock.install({ time: new Date(date + 120000) });
  await page.route('**/*', async (route) => {
    const { pathname, origin } = new URL(route.request().url());
    if (origin !== base) return route.abort();
    if (pathname === '/api/attention' && route.request().method() === 'GET') {
      reads++;
      const snapshot = view();
      const etag = tag();
      if (holdNextGet) {
        const hold = holdNextGet;
        holdNextGet = undefined;
        await hold;
      }
      return route.fulfill({ json: snapshot, headers: { etag } });
    }
    if (pathname === '/api/attention' && route.request().method() === 'PUT') {
      const payload = route.request().postDataJSON();
      const supplied = route.request().headers()['if-match'];
      writes.push({ ...payload, tag: supplied });
      if (supplied !== tag()) return route.fulfill({ status: 412, json: { error: 'The saved watchlist changed. Reload the saved selection before saving again.' } });
      selected = payload.selected;
      return route.fulfill({ json: view(), headers: { etag: tag() } });
    }
    if (pathname === '/api/attention/hermes' && route.request().method() === 'POST') {
      const payload = route.request().postDataJSON();
      handoffs.push(payload);
      const current = view().checks.find(c => c.key === payload.key);
      if (payload.context !== current?.shareContext || payload.contextTag !== current?.contextTag)
        return route.fulfill({ status: 412, json: { error: 'The alert changed. Review the current details before sending.' } });
      job = { id: `test-${handoffs.length}`, key: payload.key, state: 'queued' };
      return route.fulfill({ status: 202, json: { job } });
    }
    if (native) return route.continue();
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

  await page.goto(base + '/');
  const strip = page.getByRole('region', { name: 'Selected service status' });
  await visible(strip.getByText('Needs attention', { exact: true }));
  await visible(strip.getByText('3 issues', { exact: true }));
  assert.ok((await strip.boundingBox()).y < (await page.locator('.clock').boundingBox()).y);
  await shot('attention-strip');
  await button('Open watchlist', strip).focus();
  await page.keyboard.press('Enter');
  const watch = dialog('Watchlist');
  await visible(watch.getByText('Uptime Kuma · Snapshot 2 min ago').first());
  assert.deepEqual(await watch.getByRole('button', { name: /^Inspect / }).evaluateAll((buttons) => buttons.map((item) => item.getAttribute('aria-label'))), [
    'Inspect Plex · Main', 'Inspect MEDIA2', 'Inspect Nightly backups', 'Inspect Home Assistant',
  ]);
  await visible(button('Inspect Plex · Main', watch).getByText('Down', { exact: true }).last());
  await shot('attention-watchlist');
  await button('Inspect Plex · Main', watch).click();
  const detail = dialog('Plex · Main');
  await visible(detail.getByText('Snapshot time', { exact: true }));
  assert.deepEqual(await detail.locator('time').evaluateAll(nodes => nodes.map(el => el.dateTime)),
    [new Date(date - 60000).toISOString(), new Date(date).toISOString()]);
  await visible(detail.getByText(/3 min ago · 27 Dec/));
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
  const editorTag = tag();
  const homeKey = checks[0].key;
  let release;
  holdNextGet = new Promise((resolve) => { release = resolve; });
  const stalePoll = reload();
  await page.clock.runFor(10000);
  await stalePoll;
  await button('Save watchlist', edit).click();
  await visible(watch.getByText('5 selected checks', { exact: true }));
  assert.deepEqual(writes, [{ selected: [homeKey, checks[1].key, checks[2].key, checks[3].key, checks[4].key], tag: editorTag }]);
  const staleResponse = page.waitForResponse((response) => new URL(response.url()).pathname === '/api/attention' && response.request().method() === 'GET');
  release();
  await (await staleResponse).finished();
  await page.evaluate(() => new Promise(requestAnimationFrame));
  assert.equal(await watch.getByText('5 selected checks', { exact: true }).count(), 1, 'a stale GET must not replace the PUT response');
  await button('Inspect Jellyfin · Lab', watch).click();
  const noData = dialog('Jellyfin · Lab');
  await visible(noData.getByText('No current reading', { exact: true }));
  await visible(noData.getByText(/If the monitor was removed/));
  await visible(noData.getByText(/2 min ago · 27 Dec/));
  assert.equal(await noData.getByText('Down', { exact: true }).count(), 0);
  assert.equal(await noData.getByRole('link').count(), 0);
  assert.deepEqual(errors, []);
  console.log('PASS: editor cancel/save, preserve draft during refresh, discard stale GET, reject unsafe source link');

  await button('Edit watchlist', noData).click();
  await visible(edit.getByText('Uptime Kuma · missing from snapshot'));
  assert.ok(await lab.isChecked());
  const startingTag = tag();
  const home = edit.getByRole('checkbox', { name: /Home Assistant/ });
  await lab.uncheck();
  selected = selected.filter(key => key !== homeKey);
  const poll = page.waitForResponse(response => response.url().endsWith('/api/attention') && response.request().method() === 'GET');
  await page.clock.runFor(10000);
  await (await poll).finished();
  await page.evaluate(() => new Promise(requestAnimationFrame));
  assert.ok(await home.isChecked(), 'polling must not replace the editor draft');
  assert.equal(await lab.isChecked(), false);
  await button('Save watchlist', edit).click();
  await visible(edit.getByRole('alert').getByText(/saved watchlist changed/i));
  assert.equal(writes.at(-1).tag, startingTag, 'a poll must not update the editor precondition');
  assert.ok(await home.isChecked());
  assert.equal(await lab.isChecked(), false);
  assert.ok(await button('Save watchlist', edit).isDisabled());
  await button('Reload saved selection', edit).click();
  await visible(edit.getByRole('checkbox', { name: /Jellyfin · Lab/, checked: true }));
  assert.equal(await home.isChecked(), false);
  assert.ok(await lab.isChecked());
  await home.check();
  await button('Save watchlist', edit).click();
  await visible(watch.getByText('5 selected checks', { exact: true }));
  console.log('PASS: stale editor cannot overwrite another save; draft survives until explicit reload');

  await button('Inspect Plex · Main', watch).click();
  await button('Ask Hermes', detail).click();
  const confirm = dialog('Ask Hermes');
  const question = confirm.getByRole('textbox', { name: 'Your question' });
  const send = button('Send to Hermes', confirm);
  await visible(question);
  assert.equal(await question.inputValue(), '');
  assert.ok(await send.isDisabled());
  await visible(confirm.getByText('Plex · Main', { exact: true }));
  await visible(confirm.getByText('Down', { exact: true }));
  const included = confirm.getByRole('region', { name: 'Included with your question' });
  await visible(included.getByText(/Error: HTTP 503/));
  await button('What does HTTP 503 mean?', confirm).click();
  assert.equal(await question.inputValue(), 'What does HTTP 503 mean for this check?');
  assert.doesNotMatch(await question.inputValue(), /https?:\/\//);
  assert.deepEqual(handoffs, [], 'selecting a suggestion does not send');
  await shot('attention-confirm');
  await button('Cancel', confirm).click();
  await visible(detail.getByText('Snapshot time', { exact: true }));
  assert.deepEqual(handoffs, [], 'cancel must not POST');
  await button('Back to watchlist', detail).click();
  await button('Inspect MEDIA2', watch).click();
  const diskDetail = dialog('MEDIA2');
  await button('Ask Hermes', diskDetail).click();
  await button('When should I free up space?', confirm).click();
  assert.match(await question.inputValue(), /free up space/i);
  await visible(included.getByText(/Alert: MEDIA2.*Free space: 7%/s));
  assert.doesNotMatch(await question.inputValue(), /7%|1\.12/);
  await button('Cancel', confirm).click();
  await button('Back to watchlist', diskDetail).click();
  await button('Inspect Plex · Main', watch).click();
  await button('Ask Hermes', detail).click();
  assert.equal(await question.inputValue(), '');
  await question.fill('  \n  ');
  assert.ok(await send.isDisabled());
  await question.fill('å'.repeat(301));
  assert.ok(await send.isDisabled(), 'Unicode byte limit must match the transport');
  const bytesLeft = 600 - Buffer.byteLength(alertContext['monitor:plex'] + '\n\nQuestion:\n');
  const atLimit = '🔧'.repeat(Math.floor(bytesLeft / 4)) + 'a'.repeat(bytesLeft % 4);
  await question.fill(atLimit);
  assert.ok(await send.isEnabled(), 'exactly 600 bytes with the attached alert can be sent');
  await question.fill(atLimit + 'a');
  assert.ok(await send.isDisabled(), 'attached context counts toward the limit');
  for (const invalid of [
    '\u00a0/help', '@file:example.txt', '@folder:example', '@git:HEAD', '@url:https://example.test/',
    '@diff!', '@stagedé', '\u200c\u200d', 'hello\u0085world', 'hello\u2028world',
    'hello\u202eworld', 'hello\u{e0001}world',
  ]) {
    await question.fill(invalid);
    assert.ok(await send.isDisabled(), `Rejected question ${JSON.stringify(invalid)}`);
  }
  if (native) {
    await question.evaluate((field) => {
      field.value = 'hello\ud800world';
      field.dispatchEvent(new Event('input', { bubbles: true }));
    });
    assert.ok(await send.isDisabled(), 'an unpaired surrogate must not become a valid question');
  }
  await question.fill('Try\t\n@different, @diff2 and @staged_ with joiners\u200c\u200d and �.');
  assert.ok(await send.isEnabled(), 'ordinary text, joiners and ASCII directive continuations are allowed');
  const providerNotice = confirm.getByText(/model provider/);
  await question.fill('Is my backup okay?');
  await visible(providerNotice);
  await button('What should I check after HTTP 503?', confirm).click();
  assert.match(await question.inputValue(), /HTTP 503/);
  const edited = 'What would you check first for this monitor?';
  await question.fill(edited);
  await send.click();
  await visible(detail.getByText('Hermes request queued', { exact: true }));
  assert.deepEqual(handoffs, [{ key: checks[2].key, message: edited, context: alertContext['monitor:plex'],
    contextTag: previewTag(checks[2].key, alertContext['monitor:plex']) }]);
  await visible(detail.getByText(/Not yet confirmed by Hermes/));
  await visible(detail.getByText(/The analysis will appear here.*Watchlist → View Hermes request/));
  assert.ok(await button('Ask Hermes', detail).isDisabled());
  await button('Back to watchlist', detail).click();
  await button('View Hermes request', watch).click();
  await visible(detail.getByText('Hermes request queued', { exact: true }));

  const refresh = async (change) => {
    change();
    const request = reload();
    await page.clock.runFor(10000);
    await request;
  };
  // HTML in a reply must stay text, not markup or a link.
  const answer = '<strong>Check the monitor history.</strong>\nhttps://not-a-link.example.test/';
  await refresh(() => { job = { ...job, state: 'completed', queuedAt: date - 3600000, answer }; });
  await visible(detail.getByText('Previous Hermes analysis', { exact: true }));
  await visible(detail.getByText(/Requested 1 hr ago/));
  await visible(detail.getByText(/does not confirm current status/));
  const plain = detail.getByText(answer, { exact: true });
  assert.equal(await plain.textContent(), answer);
  assert.equal(await plain.locator('a, strong').count(), 0);
  await button('Ask Hermes', detail).click();
  const followup = 'How can I verify that the monitor recovered?\nKeep it short.';
  await question.fill(followup);
  const oldContext = alertContext['monitor:plex'];
  alertContext['monitor:plex'] = 'Alert: Plex · Main\nSource: Uptime Kuma\nStatus: Down\nError: Timeout';
  checks[2].diagnostic = { kind: 'timeout' };
  await send.click();
  await visible(confirm.getByRole('alert').getByText(/alert changed/));
  assert.equal(handoffs[1].context, oldContext);
  assert.equal(handoffs[1].contextTag, previewTag(checks[2].key, oldContext));
  assert.ok(await send.isDisabled(), 'a rejected context cannot be retried without review');
  await button('Refresh alert', confirm).click();
  await visible(included.getByText(/Error: Timeout/));
  await visible(button('What should I check when it times out?', confirm));
  assert.equal(await question.inputValue(), followup);
  assert.equal(handoffs.length, 2, 'refresh must never submit');
  await send.click();
  await visible(detail.getByText('Hermes request queued', { exact: true }));
  await refresh(() => { job = { ...job, state: 'failed' }; agentAvailable = false; });
  await visible(detail.getByText('Hermes analysis failed', { exact: true }));
  await visible(detail.getByText(/Hermes integration is unavailable/));
  assert.ok(await button('Ask Hermes', detail).isDisabled());
  assert.equal(handoffs.length, 3);
  assert.deepEqual(errors, []);
  assert.deepEqual(handoffs[2], { key: checks[2].key, message: followup, context: alertContext['monitor:plex'],
    contextTag: previewTag(checks[2].key, alertContext['monitor:plex']) });
  console.log('PASS: code-specific suggestions, visible automatic context, conflict recovery without autosend, exact text and matched reply');

  await refresh(() => {
    selected = selected.filter(key => key !== checks[2].key);
    job = { ...job, state: 'completed', queuedAt: date - 3600000, answer };
  });
  await button('View Hermes request', watch).click();
  const result = dialog('Hermes request');
  await visible(result.getByText(answer, { exact: true }));
  await button('Back to watchlist', result).click();
  await visible(watch.getByText('4 selected checks', { exact: true }));
  selected = [...selected, checks[2].key];
  console.log('PASS: Watchlist reopens an analysis even if the monitored check is deselected');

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
    agentAvailable = true;
    selected = [stale.key, checks[4].key];
    stale.state = 'stale';
    stale.label = 'An unusually long monitor label that must wrap nicely in the sheet';
    stale.summary = 'No fresh discovery snapshot';
    delete stale.diagnostic;
    delete stale.observedAt;
    alertContext[stale.key] = 'Alert: Plex · Main\nSource: Uptime Kuma\nStatus: Reading is not fresh';
  });
  const unconfirmed = strip.getByText('Status unconfirmed', { exact: true });
  await visible(unconfirmed);
  assert.ok(await unconfirmed.evaluate((element) => element.scrollWidth <= element.clientWidth), 'narrow strip should not clip the headline');
  await button('Open watchlist', strip).click();
  await visible(button(`Inspect ${stale.label}`, watch).getByText(/Uptime Kuma · Snapshot/));
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 320);
  const row = button(`Inspect ${stale.label}`, watch);
  await visible(row.getByText('Stale data', { exact: true }).last());
  const footer = await button('Done', watch).boundingBox();
  assert.ok(footer.height >= 44 && footer.y + footer.height <= 515, 'footer must remain reachable on a short phone');
  await shot('attention-short-light');
  await row.click();
  await button('Ask Hermes', dialog(stale.label)).click();
  await visible(confirm.getByText('Stale data', { exact: true }));
  await button('How can I check if it’s still a problem?', confirm).click();
  await visible(included.getByText(/Reading is not fresh/));
  assert.match(await question.inputValue(), /still a problem/i);
  assert.doesNotMatch(await question.inputValue(), /is down|is unreachable/i);
  const sendBox = await send.boundingBox();
  assert.ok(sendBox.height >= 44 && sendBox.y + sendBox.height <= 515);
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 320);
  await shot('attention-composer-short-light');
  await button('Cancel', confirm).click();
  await button('Back to watchlist', dialog(stale.label)).click();
  console.log('PASS: narrow light layout, stale observation, long label and reachable footer');

  await refresh(() => {
    checks.push(...Array.from({ length: 22 }, (_, i) => ({
      ...checks[0], key: `monitor:extra${i + 1}`, label: `Extra check ${i + 1}`,
    })));
    selected = checks.slice(0, 23).map(({ key }) => key);
  });
  await visible(watch.getByText('23 selected checks', { exact: true }));
  await button('Edit watchlist', watch).click();
  const counter = edit.getByRole('status').filter({ hasText: '23 / 24 selected' });
  await visible(counter);
  const extra = (number) => edit.getByRole('checkbox', { name: new RegExp(`^Extra check ${number} Uptime Kuma$`) });
  await extra(19).check();
  const limit = edit.getByText('Limit reached. Deselect a check to add another.', { exact: true });
  await visible(limit);
  const limitBox = await limit.boundingBox();
  const saveButton = button('Save watchlist', edit);
  const saveBox = await saveButton.boundingBox();
  assert.ok(limitBox.y >= 0 && limitBox.y + limitBox.height <= saveBox.y, 'limit notice stays visible next to Save after scrolling');
  assert.ok(saveBox.y + saveBox.height <= 515);
  assert.ok(await extra(20).isDisabled());
  assert.ok(await extra(19).isEnabled());
  assert.ok(await saveButton.isEnabled());
  await extra(19).uncheck();
  await extra(20).check();
  await saveButton.click();
  await visible(watch.getByText('24 selected checks', { exact: true }));
  assert.equal(writes.at(-1).selected.length, 24);
  assert.ok(writes.at(-1).selected.includes('monitor:extra20'));
  console.log('PASS: maximum 24 checks, visible counter and limit, selected rows remain removable');

  await refresh(() => {
    checks.push({ ...checks[0], key: 'monitor:u8', label: 'Portainer' }, {
      ...checks[0], key: 'monitor:u7', label: '2 - Portainer', retainOnly: true,
      state: 'unknown', summary: 'Kuma group is not an individual check', at: null,
    });
    selected = ['monitor:u7'];
  });
  await visible(button('Inspect 2 - Portainer', watch));
  await button('Edit watchlist', watch).click();
  const group = edit.getByRole('checkbox', { name: /2 - Portainer/ });
  const child = edit.getByRole('checkbox', { name: /^Portainer Uptime Kuma$/ });
  await visible(edit.getByText('Kuma group · keep or remove', { exact: true }));
  assert.ok(await group.isChecked());
  await child.check();
  await group.uncheck();
  await saveButton.click();
  await visible(button('Inspect Portainer', watch));
  assert.deepEqual(writes.at(-1).selected, ['monitor:u8']);
  await button('Edit watchlist', watch).click();
  await visible(child);
  assert.equal(await group.count(), 0);
  console.log('PASS: stored Kuma group is removable without affecting its real child check');

  // The React fixture exposes activation and routing hooks. The native client
  // exercises real Settings navigation and cancellation in settings-ui.mjs.
  assert.deepEqual(errors, []);
  if (!native) {
    holdNextGet = new Promise(resolve => { release = resolve; });
    const firstGet = reload();
    await page.reload();
    await firstGet;
    const settings = button('Edit from Settings');
    await settings.click();
    assert.equal(await edit.count(), 0, 'Settings waits for the watchlist to load');
    release();
    await visible(edit);
    assert.ok(await child.isChecked());
    await page.keyboard.press('Escape');
    await edit.waitFor({ state: 'hidden' });
    assert.ok(await settings.evaluate(element => element === document.activeElement));

    await page.evaluate(() => window.activateAttention(false));
    await strip.waitFor({ state: 'hidden' });
    const reactivated = page.waitForResponse(response => response.url().endsWith('/api/attention'));
    await page.evaluate(() => window.activateAttention(true));
    await (await reactivated).finished();
    await page.evaluate(() => new Promise(requestAnimationFrame));
    assert.equal(await edit.count(), 0, 'a consumed Settings request must not reopen on reactivation');
    await settings.click();
    await visible(edit);
    await page.evaluate(() => window.leaveSettings());
    await edit.waitFor({ state: 'hidden' });

    await page.evaluate(() => window.activateAttention(false));
    await strip.waitFor({ state: 'hidden' });
    holdNextGet = new Promise(resolve => { release = resolve; });
    await settings.click();
    const pending = reload();
    await page.evaluate(() => window.activateAttention(true));
    await pending;
    await page.evaluate(() => window.leaveSettings());
    release();
    await visible(strip.getByText('All selected checks OK', { exact: true }));
    assert.equal(await edit.count(), 0, 'a canceled Settings request must not open when the pending load finishes');
    assert.deepEqual(errors, []);
    console.log('PASS: Settings resumes after load, restores focus, and consumes or cancels requests once');
  }
} finally {
  await browser.close();
  await server?.close();
  if (directory) await rm(directory, { recursive: true, force: true });
}
