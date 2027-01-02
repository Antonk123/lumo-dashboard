// Regenerates the README screenshots from a disposable installation with an example dashboard.
// A tool, not a test. Without a local Rust build, run it in the test runner from the repository root:
//   docker build -t lumo:shots . && docker build -f test/Dockerfile -t lumo:shots-runner .
//   id=$(docker create lumo:shots) && docker cp "$id:/lumo" /tmp/lumo && docker rm -v "$id"
//   docker run --rm --network none --shm-size=512m --user "$(id -u):$(id -g)" -e HOME=/tmp -e SHOTS=/shots \
//     -v /tmp/lumo:/lumo:ro -v "$PWD/docs/img:/shots" lumo:shots-runner npm run shots
import { chromium } from 'playwright';
import assert from 'node:assert/strict';
import { mkdtemp, rm, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { randomBytes } from 'node:crypto';
import { startServer } from './backend.mjs';

const out = process.env.SHOTS;
assert.ok(out, 'set SHOTS to the directory that receives the screenshots');

// Names Lumo draws a brand icon for. Every address is fictional.
const APPS = [
  ['jellyfin', 'Jellyfin', 'Media', 'Films and series'],
  ['immich', 'Immich', 'Media', 'Photo library'],
  ['audiobookshelf', 'Audiobookshelf', 'Media', 'Audiobooks and podcasts'],
  ['seerr', 'Seerr', 'Media', 'Media requests'],
  ['sonarr', 'Sonarr', 'Downloads', 'Series'],
  ['radarr', 'Radarr', 'Downloads', 'Films'],
  ['prowlarr', 'Prowlarr', 'Downloads', 'Indexers'],
  ['qbittorrent', 'qBittorrent', 'Downloads', 'Download client'],
  ['homeassistant', 'Home Assistant', 'Home', 'Lights and sensors'],
  ['frigate', 'Frigate', 'Home', 'Cameras'],
  ['zigbee2mqtt', 'Zigbee2MQTT', 'Home', 'Zigbee devices'],
  ['nextcloud', 'Nextcloud', 'Documents', 'Files and calendars'],
  ['paperlessngx', 'Paperless-ngx', 'Documents', 'Scanned paperwork'],
  ['vaultwarden', 'Vaultwarden', 'Documents', 'Passwords'],
  ['proxmox', 'Proxmox', 'System', 'Virtual machines'],
  ['portainer', 'Portainer', 'System', 'Containers'],
  ['uptimekuma', 'Uptime Kuma', 'System', 'Service monitoring'],
  ['pihole', 'Pi-hole', 'System', 'DNS filtering'],
].map(([id, name, category, description]) => ({
  id,
  name,
  category,
  description,
  url: `https://${id}.example.test/`,
  icon: `brand-${id}`,
}));
const FAVORITES = ['jellyfin', 'immich', 'homeassistant', 'nextcloud', 'vaultwarden', 'paperlessngx', 'proxmox', 'uptimekuma'];
const GROUPS = [
  ['downloads', 'Downloads', ['sonarr', 'radarr', 'prowlarr', 'qbittorrent']],
  ['infrastructure', 'Infrastructure', ['proxmox', 'portainer', 'uptimekuma', 'pihole']],
  ['smart-home', 'Smart home', ['frigate', 'zigbee2mqtt']],
].map(([id, name, items]) => ({ id, name, items }));
const CARDS = ['apps', 'favorites', 'storage', 'clock'].map((type) => ({ id: type, type, size: 'medium' }));
// A file to import: services the example dashboard does not have yet.
const HOMEPAGE = [
  ['Monitoring', [['Grafana', 'grafana', 'Charts']]],
  ['Network', [['AdGuard', 'adguard', 'DNS filtering'], ['Nginx Proxy Manager', 'proxy', 'Reverse proxy']]],
  ['Files', [['Syncthing', 'syncthing', 'Folder sync'], ['File Browser', 'filebrowser', 'Web file manager']]],
  ['Automation', [['Node-RED', 'nodered', 'Flows']]],
]
  .map(([group, services]) =>
    `- ${group}:\n` +
    services.map(([name, host, text]) =>
      `    - ${name}:\n        href: https://${host}.example.test/\n        description: ${text}\n`).join(''))
  .join('');

const data = await mkdtemp(join(tmpdir(), 'lumo-shots-'));
let server, browser;
try {
  server = await startServer(data, 'e'.repeat(40));
  const home = `${server.url}/`;
  browser = await chromium.launch({ executablePath: process.env.CHROMIUM || undefined });
  const errors = [];
  const open = async (options) => {
    // A zone away from UTC, so the header clock and the UTC widget differ.
    const context = await browser.newContext({ colorScheme: 'dark', timezoneId: 'America/New_York', ...options });
    await context.route('**/*', (r) => (r.request().url().startsWith(home) ? r.continue() : r.abort()));
    // A fixed time of day keeps the clocks and date the same on every run.
    await context.clock.setFixedTime(new Date('2027-03-12T23:24:00Z'));
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    page.on('pageerror', (e) => errors.push(e.message));
    return { context, page };
  };

  // The height ends the Home shot above the footer.
  const desktop = await open({ viewport: { width: 1440, height: 1228 } });
  const api = desktop.context.request;
  const headers = { origin: server.url, 'x-lumo': '1' };
  const enrolled = await api.post(home + 'api/setup', {
    headers,
    data: {
      username: 'alex',
      password: randomBytes(22).toString('hex'),
      code: (await readFile(join(data, 'setup-code'), 'utf8')).trim(),
    },
  });
  assert.equal(enrolled.status(), 200, await enrolled.text());
  const path = home + 'api/dashboard?layout=3';
  const save = async (changes) => {
    const read = await api.get(path);
    assert.equal(read.status(), 200);
    const written = await api.put(path, {
      headers: { ...headers, 'if-match': read.headers().etag },
      data: { ...(await read.json()), ...changes },
    });
    assert.equal(written.status(), 200, await written.text());
  };
  await save({ apps: APPS, favorites: FAVORITES, groups: GROUPS, cards: CARDS, theme: 'system' });

  const load = async (page) => {
    await page.goto(home);
    await page.locator('.dock a').first().waitFor();
    await page.locator('[data-widget=storage]').getByText('GB free').waitFor();
  };
  // Chromium encodes WebP itself, so no image tool is needed.
  const shot = async ({ context, page }, name) => {
    await page.mouse.move(0, 0);
    await page.evaluate(async () => {
      document.activeElement?.blur();
      await document.fonts.ready;
      await Promise.all([...document.images].map((image) => image.decode()));
    });
    await page.waitForTimeout(1200);
    const session = await context.newCDPSession(page);
    const { width, height } = page.viewportSize();
    const scale = await page.evaluate(() => devicePixelRatio);
    const { data: encoded } = await session.send('Page.captureScreenshot', {
      format: 'webp', quality: 82, clip: { x: 0, y: 0, width, height, scale },
    });
    await session.detach();
    const bytes = Buffer.from(encoded, 'base64');
    assert.ok(bytes.length < 250_000, `${name} is ${bytes.length} bytes`);
    await writeFile(join(out, `${name}.webp`), bytes);
    console.log(`${name}.webp ${bytes.length} bytes`);
  };

  const d = desktop.page;
  await load(d);
  // Every app must draw its own icon, not a generic symbol.
  assert.equal(await d.locator('.dock a .symbol:not([data-brand]), .catalog .symbol:not([data-brand])').count(), 0);
  await shot(desktop, 'home-desktop');

  await d.getByRole('button', { name: 'Settings', exact: true }).click();
  await d.getByRole('heading', { name: 'Apps & groups', exact: true }).waitFor();
  await d.setViewportSize({ width: 1440, height: 1100 });
  await shot(desktop, 'settings-desktop');

  await d.getByRole('button', { name: 'Lumo', exact: true }).click();
  await d.locator('.dock a').first().waitFor();
  await d.setViewportSize({ width: 1440, height: 1080 });
  await d.getByRole('button', { name: 'Discover', exact: true }).click();
  const dialog = d.getByRole('dialog', { name: 'Discover', exact: true });
  await dialog.getByLabel('Homepage file').setInputFiles({
    name: 'services.yaml', mimeType: 'text/yaml', buffer: Buffer.from(HOMEPAGE),
  });
  for (const name of ['Grafana', 'AdGuard', 'Syncthing']) {
    await dialog.getByRole('button', { name: `Select ${name}`, exact: true }).click();
  }
  await shot(desktop, 'discover-desktop');

  const phone = await open({
    viewport: { width: 393, height: 852 },
    deviceScaleFactor: 2,
    isMobile: true,
    hasTouch: true,
    colorScheme: 'light',
    storageState: await desktop.context.storageState(),
  });
  // A phone screen is short: without the count cards the favorites fit on it.
  await save({ cards: CARDS.filter((card) => card.type === 'storage') });
  await load(phone.page);
  assert.equal(await phone.page.evaluate(() => document.documentElement.scrollWidth), 393);
  await shot(phone, 'home-phone');

  // Optional: numbered PNG frames of a short walkthrough, for a demo animation. Assemble them with any
  // tool, for example: ffmpeg -framerate 2/3 -i clip-%02d.png -vf "split[a][b];[a]palettegen[p];[b][p]paletteuse" demo.gif
  if (process.env.CLIP) {
    await save({ cards: CARDS });
    const clip = await open({ viewport: { width: 1200, height: 750 }, storageState: await desktop.context.storageState() });
    const c = clip.page;
    let frames = 0;
    const frame = async () => {
      await c.mouse.move(0, 0);
      await c.waitForTimeout(900);
      const name = `clip-${String(++frames).padStart(2, '0')}.png`;
      await c.screenshot({ path: join(process.env.CLIP, name) });
      console.log(name);
    };
    const press = (name) => c.getByRole('button', { name, exact: true }).click();
    await load(c);
    await frame();
    await press('Media');
    await c.getByRole('button', { name: 'Media', exact: true }).scrollIntoViewIfNeeded();
    await frame();
    await press('All');
    await c.getByRole('button', { name: /^Search apps/ }).click();
    await c.getByLabel('Search apps').pressSequentially('pro', { delay: 60 });
    await frame();
    await c.keyboard.press('Escape');
    await press('Widgets');
    await press('Library');
    await frame();
    await press('Cancel');
    await press('Discover');
    const sheet = c.getByRole('dialog', { name: 'Discover', exact: true });
    await sheet.getByLabel('Homepage file').setInputFiles({
      name: 'services.yaml', mimeType: 'text/yaml', buffer: Buffer.from(HOMEPAGE),
    });
    for (const name of ['Grafana', 'AdGuard', 'Syncthing']) {
      await sheet.getByRole('button', { name: `Select ${name}`, exact: true }).click();
    }
    await sheet.getByRole('button', { name: 'Select Grafana', exact: true }).scrollIntoViewIfNeeded();
    await frame();
    await sheet.getByRole('button', { name: 'Add 3 apps', exact: true }).click();
    await sheet.waitFor({ state: 'hidden' });
    await c.getByRole('link', { name: /Grafana/ }).first().scrollIntoViewIfNeeded();
    await frame();
    await clip.context.close();
  }

  assert.deepEqual(errors, []);
} finally {
  await browser?.close();
  await server?.close();
  await rm(data, { recursive: true, force: true });
}
