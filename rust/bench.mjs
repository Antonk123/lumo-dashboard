// Disposable fixtures only. No host ports, real accounts or production volumes.
import assert from 'node:assert/strict';
import { randomBytes } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';

const backend = process.argv[2];
const [password, code] = readFileSync(0, 'utf8').trim().split('\n');
const root = 'http://127.0.0.1:8080';
const path = '/api/dashboard?layout=3';
const member = { username: 'member', password };
const headers = { 'content-type': 'application/json', 'x-lumo': '1', origin: root };
const rss = () => Number(readFileSync('/proc/1/status', 'utf8').match(/VmRSS:\s+(\d+)/)[1]) / 1024;
function cpu() {
  const stat = readFileSync('/proc/1/stat', 'utf8').split(' ');
  // Linux reports process user + system CPU in USER_HZ (100 Hz on arm64/x86_64).
  return (Number(stat[13]) + Number(stat[14])) * 10;
}
let cookie = '';
async function request(url, expected = 200, method = 'GET', body, extra = {}) {
  const response = await fetch(root + url, {
    method, headers: { ...(body ? headers : {}), cookie, ...extra },
    body: JSON.stringify(body), signal: AbortSignal.timeout(10000),
  });
  assert.equal(response.status, expected, method + ' ' + url + ' returned ' + response.status);
  const bytes = await response.text();
  return { data: bytes && JSON.parse(bytes), tag: response.headers.get('etag'),
    cookie: response.headers.get('set-cookie')?.split(';')[0] };
}
const post = (name, data, status) => request('/api/' + name, status, 'POST', data);
const save = (data, tag, status) => request(path, status, 'PUT', data, { 'if-match': tag });

for (let i = 0; ; i++) {
  try {
    assert.equal((await request('/healthz')).data.status, 'ok');
    break;
  } catch (error) {
    if (i >= 50 || error.cause?.code !== 'ECONNREFUSED') throw error;
    await sleep(100);
  }
}
if (process.argv[3] === 'seed') {
  assert.equal((await request('/api/session')).data.needsSetup, true);
  await request(path, 401);
  cookie = (await post('setup', { code, username: 'operator', password: randomBytes(24).toString('hex') })).cookie;
  await post('users', member, 201);
  await request('/api/discovery');
  await request('/api/attention');
  assert.equal((await post('logout', {})).data.user, null);
  await request(path, 401);
  process.exit(0);
}
const startupMiB = rss();
assert.equal((await request('/api/session')).data.needsSetup, false);
const start = performance.now();
const login = await post('login', member);
const loginMs = performance.now() - start;
cookie = login.cookie;
assert.deepEqual(login.data.user, { username: member.username, role: 'user' });
await request('/api/discovery', 403);
await request('/api/attention', 403);
const initial = await request(path);
const apps = Array.from({ length: 64 }, (_, n) => ({
  id: 'app-' + n, name: 'App ' + n, url: 'https://app-' + n + '.example.test/',
  category: 'Tools', description: 'Sample app ' + n, icon: 'globe',
}));
const dashboard = {
  ...initial.data, apps, favorites: apps.slice(0, 8).map(a => a.id),
  groups: Array.from({ length: 8 }, (_, n) => ({
    id: 'group-' + n, name: 'Group ' + n, items: apps.slice(n * 4, n * 4 + 4).map(a => a.id),
  })),
};
assert(initial.tag);
const saved = await save(dashboard, initial.tag);
assert.deepEqual(saved.data, dashboard);
await save(dashboard, initial.tag, 412);
await save({ ...dashboard, favorites: ['missing'] }, saved.tag, 400);
const read = await request(path);
assert.deepEqual(read.data, dashboard);
assert.equal(read.tag, saved.tag);
assert((await request('/api/metrics')).data.total > 0);
const url = root + path;
const options = { headers: { cookie } };
async function get() {
  const result = await fetch(url, options);
  assert.equal(result.status, 200);
  assert.equal(result.headers.get('etag'), saved.tag);
  await result.arrayBuffer();
}
for (let i = 0; i < 500; i++) await get();
await sleep(300);
const warmMiB = rss();
const timings = [];
for (let i = 0; i < 1000; i++) {
  const t = performance.now();
  await get();
  timings.push(performance.now() - t);
}
timings.sort((a,b) => a-b);
const before = cpu();
const t = performance.now();
await Promise.all(Array.from({ length: 8 }, async () => {
  for (let i = 0; i < 1250; i++) await get();
}));
const elapsed = performance.now() - t;
const cpuMs = cpu() - before;
const endMiB = rss();
const writes = [];
let tag = saved.tag;
for (let i = 0; i < 100; i++) {
  const started = performance.now();
  const response = await save({ ...dashboard, theme: i % 2 ? 'dark' : 'light' }, tag);
  writes.push(performance.now() - started);
  assert.notEqual(response.tag, tag);
  tag = response.tag;
}
writes.sort((a,b) => a-b);
const peakMiB = Number(readFileSync('/proc/1/status', 'utf8').match(/VmHWM:\s+(\d+)/)[1]) / 1024;
console.log(JSON.stringify({ backend, startupMiB, loginMs, warmMiB, p50ms: timings[499],
  p95ms: timings[949], requestsPerSecond: 10000000 / elapsed, cpuMsPer1000: cpuMs / 10, endMiB, peakMiB, saveP50ms: writes[49] },
  (_, v) => typeof v === 'number' ? +v.toFixed(3) : v));
