import { chromium } from 'playwright';
import assert from 'node:assert/strict';
import { mkdtemp, rm, readFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { once } from 'node:events';
import { randomBytes } from 'node:crypto';
import { createApp } from '../server.mjs';

// A fresh local test installation only. No human credentials or live URLs.
const data = await mkdtemp(join(tmpdir(), 'lumo-browser-'));
const server = await createApp(data, 'e'.repeat(40));
server.listen(0, '127.0.0.1');
await once(server, 'listening');
let browser;
try {
  browser = await chromium.launch({ executablePath: process.env.CHROMIUM || undefined });
  const context = await browser.newContext({ viewport: { width: 1440, height: 940 } });
  const p = await context.newPage();
  p.setDefaultTimeout(4500);
  const errors = [];
  p.on('pageerror', (e) => errors.push(e.name));
  const home = `http://127.0.0.1:${server.address().port}/`;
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
  await button('Add app');
  await fill('App name', 'Photos');
  await fill('URL', 'https://photos.example.test/');
  await fill('Category', 'Home');
  await fill('Description', 'Our albums');
  await button('Save app');
  await p.locator('a[href="https://photos.example.test/"]').first().waitFor();
  await button('Favorite Photos');
  await p.locator('.dock a').waitFor();
  await p.keyboard.press('Control+k');
  await fill('Search apps', 'albums');
  await p.locator('dialog a').waitFor();
  await p.keyboard.press('Escape');
  await button('Widgets');
  await button('Add Storage');
  await button('Add UTC clock');
  await button('Save widgets');
  await p
    .locator('[data-widget=storage]')
    .getByText(/free of/)
    .waitFor();
  await button('Next widgets');
  await p.locator('[data-widget=clock]').waitFor();
  await button('Previous widgets');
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
  await p.getByRole('button', { name: 'Edit Photos' }).click();
  await fill('App name', 'Holiday photos');
  await button('Save app');
  await button('Edit Holiday photos');
  await button('Delete app');
  await button('Confirm deletion');
  await p.getByText('Add your first app', { exact: true }).waitFor();
  await p.waitForFunction(() => navigator.serviceWorker.controller !== null);
  await context.setOffline(true);
  await p.reload();
  await p.getByText("You're offline", { exact: true }).waitFor();
  assert.deepEqual(errors, []);
  console.log(
    'Passed: enrollment, CRUD, favorites, search, widgets, persistence, themes, breakpoints, auth and offline',
  );
} catch (error) {
  const page = browser?.contexts()[0]?.pages()[0];
  console.log('Visible errors:', await page?.locator('[role=alert]').allTextContents());
  throw error;
} finally {
  await browser?.close();
  server.close();
  await rm(data, { recursive: true, force: true });
}
