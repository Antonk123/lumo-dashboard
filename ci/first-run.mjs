import assert from 'node:assert/strict';

// Enroll or sign in over the published port the way a browser on the Docker host does.
// `setup` also saves an app to the dashboard; `login` fails unless that app is still there.
const [url, action] = process.argv.slice(2);
const { LUMO_SETUP_CODE: code, LUMO_TEST_PASSWORD: password } = process.env;
assert.ok(url && ['setup', 'login'].includes(action) && password, 'usage: node ci/first-run.mjs ORIGIN setup|login');
const { origin } = new URL(url);
const app = {
  id: 'photos',
  name: 'Photos',
  url: 'https://photos.example.test/',
  category: 'Home',
  description: 'Saved by the install test',
  icon: 'image',
};
const send = (from) =>
  fetch(new URL(`/api/${action}`, url), {
    method: 'POST',
    redirect: 'error',
    signal: AbortSignal.timeout(8000),
    headers: { Origin: from, 'X-Lumo': '1', 'Content-Type': 'application/json' },
    body: JSON.stringify({ username: 'smoke', password, ...(action === 'setup' && { code }) }),
  });
assert.equal((await send('http://other.example')).status, 403, 'a foreign origin must be refused');
const res = await send(origin);
assert.equal(res.status, 200, `${action} refused: ${await res.clone().text()}`);
const cookie = res.headers.get('set-cookie').split(';')[0];
const board = (init = {}) =>
  fetch(new URL('/api/dashboard?layout=3', url), {
    ...init,
    headers: { Cookie: cookie, ...init.headers },
    signal: AbortSignal.timeout(8000),
  });
const read = await board();
assert.equal(read.status, 200, 'the session must open the dashboard');
const saved = await read.json();
if (action === 'setup') {
  const write = await board({
    method: 'PUT',
    headers: { Origin: origin, 'X-Lumo': '1', 'Content-Type': 'application/json', 'If-Match': read.headers.get('etag') },
    body: JSON.stringify({ ...saved, apps: [app], favorites: [app.id] }),
  });
  assert.equal(write.status, 200, `save refused: ${await write.clone().text()}`);
} else {
  assert.deepEqual(saved.apps, [app], 'the saved app is missing from the dashboard');
  assert.deepEqual(saved.favorites, [app.id], 'the saved favorite is missing from the dashboard');
}
console.log(`First run: ${action} over ${origin} works, dashboard ${action === 'setup' ? 'saved' : 'preserved'}`);
