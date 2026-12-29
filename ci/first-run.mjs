import assert from 'node:assert/strict';

// Enroll or sign in over the published port the way a browser on the Docker host does.
const [url, action] = process.argv.slice(2);
const { LUMO_SETUP_CODE: code, LUMO_TEST_PASSWORD: password } = process.env;
assert.ok(url && ['setup', 'login'].includes(action) && password, 'usage: node ci/first-run.mjs ORIGIN setup|login');
const { origin } = new URL(url);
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
const board = await fetch(new URL('/api/dashboard?layout=3', url), {
  headers: { Cookie: cookie },
  signal: AbortSignal.timeout(8000),
});
assert.equal(board.status, 200, 'the session must open the dashboard');
console.log(`First run: ${action} over ${origin} works`);
