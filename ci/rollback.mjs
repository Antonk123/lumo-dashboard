import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';

// The API side of ci/rollback.sh. Each phase runs against the image that is up at that moment and
// hands what it expects the next image to find to the following phase through the state file.
const [url, phase, stateFile] = process.argv.slice(2);
assert.ok(url && phase && stateFile, 'usage: node ci/rollback.mjs ORIGIN PHASE STATE_FILE');
const { origin } = new URL(url);

const call = (path, { cookie, method = 'GET', body, etag } = {}) =>
  fetch(new URL(`/api/${path}`, url), {
    method,
    redirect: 'error',
    signal: AbortSignal.timeout(15000),
    headers: {
      ...(cookie && { Cookie: cookie }),
      ...(method !== 'GET' && { Origin: origin, 'X-Lumo': '1', 'Content-Type': 'application/json' }),
      ...(etag && { 'If-Match': etag }),
    },
    body: body && JSON.stringify(body),
  });
async function ok(path, options, status = 200) {
  const res = await call(path, options);
  assert.equal(res.status, status, `${options?.method ?? 'GET'} /api/${path}: ${await res.clone().text()}`);
  return res;
}
const cookieOf = (res) => res.headers.get('set-cookie').split(';')[0];
const post = (path, body, cookie, status) => ok(path, { method: 'POST', body, cookie }, status);
const login = async (account) => cookieOf(await post('login', account));
const refusedLogin = (account, why) => post('login', account, undefined, 401).catch((error) => assert.fail(`${why}: ${error.message}`));

// The same dashboard as each generation of client reads it.
const LAYOUTS = { legacy: 'dashboard', v2: 'dashboard?layout=2', v3: 'dashboard?layout=3' };
async function read(cookie, layout) {
  const res = await ok(LAYOUTS[layout], { cookie });
  return { doc: await res.json(), etag: res.headers.get('etag') };
}
async function views(cookie) {
  const all = {};
  for (const layout in LAYOUTS) all[layout] = (await read(cookie, layout)).doc;
  return all;
}
async function same(cookie, expected, when) {
  const found = await views(cookie);
  for (const layout in LAYOUTS) assert.deepEqual(found[layout], expected[layout], `${when}: ${LAYOUTS[layout]} changed`);
}
// Read, edit and save through one representation, as a client of that generation does.
// A v0.1 client sends no If-Match.
async function save(cookie, layout, edit, { tagged = layout !== 'legacy', status = 200 } = {}) {
  const { doc, etag } = await read(cookie, layout);
  edit(doc);
  await ok(LAYOUTS[layout], { cookie, method: 'PUT', body: doc, etag: tagged ? etag : undefined }, status);
}

const app = (id) => ({
  id,
  name: `App ${id}`,
  url: `https://${id}.example.test/`,
  category: 'Home',
  description: 'Saved by the rollback test',
  icon: 'globe',
});
const ids = (doc) => doc.apps.map((item) => item.id);

if (phase === 'seed') {
  // Only API calls that every published release has.
  const account = (username) => ({ username, password: randomUUID() });
  const accounts = { admin: account('rollback-admin'), member: account('rollback-member'), leaver: account('rollback-leaver') };
  const admin = cookieOf(await post('setup', { ...accounts.admin, code: process.env.LUMO_SETUP_CODE }));
  await post('users', accounts.member, admin, 201);
  await post('users', accounts.leaver, admin, 201);
  const member = await login(accounts.member);
  await save(admin, 'v3', (doc) => {
    doc.apps = ['photos', 'media', 'notes', 'router'].map(app);
    doc.apps[0].discoveryKey = 'a'.repeat(64);
    doc.favorites = ['media', 'photos'];
    doc.theme = 'light';
    doc.cards = [
      { id: 'apps', type: 'apps', size: 'large' },
      { id: 'favorites', type: 'favorites', size: 'medium' },
      { id: 'drives', type: 'storage', size: 'medium', name: 'Volumes', threshold: 10, drives: [{ id: 'local', label: 'App data' }, { id: 'archive' }] },
      { id: 'stream', type: 'plex', size: 'small', metric: 'plays' },
      { id: 'checks', type: 'uptime', size: 'large', period: 'week', monitors: ['m1', 'm2'] },
      { id: 'clock-2', type: 'clock', size: 'small', name: 'Second clock' },
    ];
    doc.groups = [{ id: 'home', name: 'At home', items: ['media', 'photos'] }];
    doc.hiddenDiscovery = ['b'.repeat(64)];
  });
  await save(member, 'v3', (doc) => {
    doc.apps = ['wiki', 'mail', 'recipes'].map(app);
    doc.favorites = ['recipes'];
    doc.cards = [
      { id: 'apps', type: 'apps', size: 'large' },
      { id: 'disk', type: 'storage', size: 'small', name: 'Space', threshold: 15, drives: [{ id: 'local' }] },
      { id: 'clock', type: 'clock', size: 'medium' },
    ];
    doc.groups = [{ id: 'kitchen', name: 'Kitchen', items: ['recipes', 'wiki'] }];
  });
  const seeded = { admin: await views(admin), member: await views(member) };
  const { apps, groups, hiddenDiscovery } = seeded.admin.v3;
  assert.ok(apps[0].discoveryKey && groups.length && hiddenDiscovery, 'the older image did not save the layout 3 data');
  await writeState({ accounts, stale: admin, views: seeded });
} else {
  const state = JSON.parse(await readFile(stateFile, 'utf8'));
  const { accounts } = state;
  const admin = await login(accounts.admin);
  const member = await login(accounts.member);
  const cookies = { admin, member };

  if (phase === 'upgraded') {
    for (const who in cookies) await same(cookies[who], state.views[who], `after the upgrade, ${who}`);
    await login(accounts.leaver);

    // New order, then the save that importing a dashboard file makes: the five exported fields only.
    for (const who in cookies) await save(cookies[who], 'v3', (doc) => doc.apps.reverse());
    const imported = async (cookie, edit) => {
      const { doc, etag } = await read(cookie, 'v3');
      const { apps, favorites, theme, cards, groups } = doc;
      const body = { apps, favorites, theme, cards, groups };
      edit(body);
      await ok(LAYOUTS.v3, { cookie, method: 'PUT', body, etag });
    };
    await imported(admin, (doc) => {
      doc.groups.push({ id: 'desk', name: 'Desk', items: ['notes'] });
      doc.cards.unshift({ id: 'line', type: 'wan', size: 'medium', name: 'Line' });
    });
    await imported(member, (doc) => {
      doc.groups.push({ id: 'post', name: 'Post', items: ['mail'] });
      doc.cards.push({ id: 'pins', type: 'favorites', size: 'small' });
    });
    assert.deepEqual((await read(admin, 'v3')).doc.hiddenDiscovery, ['b'.repeat(64)], 'an import dropped hidden suggestions');
    for (const who in cookies) {
      assert.deepEqual(ids((await read(cookies[who], 'v3')).doc), ids(state.views[who].v3).reverse(), `the new app order of ${who} was not saved`);
    }

    // The admin changes their own password. The member's is reset and then changed by the member.
    const change = async (who, cookie) => {
      const password = randomUUID();
      const res = await post('account/password', { currentPassword: accounts[who].password, password }, cookie);
      accounts[who] = { ...accounts[who], previous: accounts[who].previous ?? accounts[who].password, password };
      return cookieOf(res);
    };
    const fresh = await change('admin', admin);
    const reset = { username: accounts.member.username, password: randomUUID() };
    await post('users/password', reset, fresh);
    accounts.member = { ...reset, previous: accounts.member.password };
    const again = await change('member', await login(reset));
    await post('users/delete', { username: accounts.leaver.username }, fresh);
    await refusedLogin(accounts.leaver, 'a deleted account can still sign in');
    await writeState({ ...state, views: { admin: await views(fresh), member: await views(again) } });
  } else if (phase === 'rolled-back') {
    await refusedLogin({ ...accounts.admin, password: accounts.admin.previous }, 'the old admin password works after rollback');
    await refusedLogin({ ...accounts.member, password: accounts.member.previous }, 'the old member password works after rollback');
    await refusedLogin(accounts.leaver, 'a deleted account is back after rollback');
    await ok('dashboard', { cookie: state.stale }, 401);
    for (const who in cookies) await same(cookies[who], state.views[who], `after the rollback, ${who}`);

    // Saves that would have to drop cards are refused and leave everything in place.
    await save(admin, 'legacy', (doc) => (doc.theme = 'system'), { status: 412 });
    await save(admin, 'v2', (doc) => doc.widgets.reverse(), { status: 412 });
    await save(member, 'legacy', (doc) => doc.widgets.reverse(), { status: 412 });
    for (const who in cookies) await same(cookies[who], state.views[who], `after refused saves, ${who}`);

    // The older image saves through its older paths. Everything only layout 3 holds must survive.
    for (const [who, layout, added] of [['member', 'legacy', 'garden'], ['admin', 'v2', 'printer']]) {
      const expected = (await read(cookies[who], 'v3')).doc;
      await save(cookies[who], layout, (doc) => {
        doc.apps.push(app(added));
        doc.theme = 'system';
      });
      expected.apps.push(app(added));
      expected.theme = 'system';
      assert.deepEqual((await read(cookies[who], 'v3')).doc, expected, `the ${layout} save of the older image lost data for ${who}`);
    }
    // And through the layout 3 path that its own interface uses.
    await save(admin, 'v3', (doc) => {
      doc.cards[0].name = 'Renamed after rollback';
      doc.favorites.push('printer');
    });
    await writeState({ ...state, views: { admin: await views(admin), member: await views(member) } });
  } else {
    assert.equal(phase, 'forward', 'unknown phase');
    await refusedLogin(accounts.leaver, 'a deleted account is back after the second upgrade');
    for (const who in cookies) await same(cookies[who], state.views[who], `after upgrading again, ${who}`);
    for (const who in cookies) await save(cookies[who], 'v3', (doc) => doc.apps.reverse());
    for (const who in cookies) {
      assert.deepEqual(ids((await read(cookies[who], 'v3')).doc), ids(state.views[who].v3).reverse(), `${who} cannot reorder apps`);
    }
  }
}
console.log(`Rollback: ${phase} passed`);

async function writeState(state) {
  await writeFile(stateFile, JSON.stringify(state), { mode: 0o600 });
}
