import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';

// The API side of ci/rollback.sh. Each phase runs against the image that is up at that moment and
// hands what it expects the next image to find to the following phase through the state file.
//
// Comparison rule: a document from one image is never required to equal a document from the other.
// Across images only the keys that the published image returned on the fresh volume are compared, at
// every depth, so a field the candidate adds is ignored while a missing or changed value for anything
// the published image knows fails. What only the candidate returns on an app, card or group is compared
// between the candidate's own reads before and after the rollback.
//
// Strict: nothing the published image knows changes across the round trip, including the order of apps,
// cards and groups; layout 3 cards and groups survive the saves of the published image; changed
// passwords, ended sessions and the deleted account stay that way. Reads from the same image before and
// after a save (refused saves and older saves) must match exactly.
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
// A copy holding only the keys that `keep` accepts. Array elements share the path of their array.
function pick(value, path, keep) {
  if (Array.isArray(value)) return value.map((item) => pick(item, `${path}[]`, keep));
  if (!value || typeof value !== 'object') return value;
  const kept = Object.entries(value).filter(([key]) => keep(`${path}.${key}`));
  return Object.fromEntries(kept.map(([key, item]) => [key, pick(item, `${path}.${key}`, keep)]));
}
// Across images: compare only what the published image knows.
function sameKnown(found, expected, known, when) {
  for (const layout in LAYOUTS) {
    const trim = (doc) => pick(doc, layout, (path) => known.has(path));
    assert.deepEqual(trim(found[layout]), trim(expected[layout]), `${when}: ${LAYOUTS[layout]} changed`);
  }
}
// Candidate against candidate: what only it returns on an app, card or group is still there.
function sameAdded(found, before, known, when) {
  for (const layout in LAYOUTS) {
    for (const list of ['apps', 'cards', 'groups']) {
      const added = (item = {}) => Object.fromEntries(Object.entries(item).filter(([key]) => !known.has(`${layout}.${list}[].${key}`)));
      for (const item of before[layout][list] ?? []) {
        const now = found[layout][list].find(({ id }) => id === item.id);
        assert.deepEqual(added(now), added(item), `${when}: ${LAYOUTS[layout]} changed ${list} ${item.id}`);
      }
    }
  }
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
  const known = new Set();
  for (const who in seeded) {
    for (const layout in LAYOUTS) pick(seeded[who][layout], layout, (path) => known.add(path));
  }
  // A key the published image did not return here is not compared later, so require those that matter.
  const required = ['apps[].discoveryKey', 'hiddenDiscovery', 'groups[].items', 'cards[].name', 'cards[].drives[].label',
    'cards[].threshold', 'cards[].monitors', 'cards[].period', 'cards[].metric'];
  for (const path of required) assert.ok(known.has(`v3.${path}`), `the published image did not save ${path}`);
  await writeState({ accounts, stale: admin, known: [...known], views: seeded });
} else {
  const state = JSON.parse(await readFile(stateFile, 'utf8'));
  const { accounts } = state;
  const known = new Set(state.known);
  const admin = await login(accounts.admin);
  const member = await login(accounts.member);
  const cookies = { admin, member };

  if (phase === 'upgraded') {
    for (const who in cookies) sameKnown(await views(cookies[who]), state.views[who], known, `after the upgrade, ${who}`);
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
    const older = {};
    for (const who in cookies) {
      older[who] = await views(cookies[who]);
      sameKnown(older[who], state.views[who], known, `after the rollback, ${who}`);
    }

    // Saves that would have to drop cards are refused and leave everything in place.
    await save(admin, 'legacy', (doc) => (doc.theme = 'system'), { status: 412 });
    await save(admin, 'v2', (doc) => doc.widgets.reverse(), { status: 412 });
    await save(member, 'legacy', (doc) => doc.widgets.reverse(), { status: 412 });
    for (const who in cookies) assert.deepEqual(await views(cookies[who]), older[who], `a refused save changed data of ${who}`);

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
    await writeState({ ...state, candidate: state.views, views: { admin: await views(admin), member: await views(member) } });
  } else {
    assert.equal(phase, 'forward', 'unknown phase');
    await refusedLogin(accounts.leaver, 'a deleted account is back after the second upgrade');
    for (const who in cookies) {
      const found = await views(cookies[who]);
      sameKnown(found, state.views[who], known, `after upgrading again, ${who}`);
      sameAdded(found, state.candidate[who], known, `after upgrading again, ${who}`);
    }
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
