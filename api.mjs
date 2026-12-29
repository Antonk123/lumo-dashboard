import { createHash, randomBytes, scrypt, timingSafeEqual } from 'node:crypto';
import { chmodSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { discovery } from './discovery.mjs';
import { registerAttention } from './attention.mjs';
import {
  isBase,
  memberCard,
  project,
  reconcile,
  validCards,
  validGroups,
  validText,
  widgetIds,
} from './layout.mjs';
import { DatabaseSync } from 'node:sqlite';
import { promisify } from 'node:util';
import cookie from '@fastify/cookie';
import rateLimit from '@fastify/rate-limit';

const derive = promisify(scrypt);
const hashPassword = (password, salt) =>
  derive(password, salt, 64, {
    N: 32768,
    r: 8,
    p: 3,
    maxmem: 64 * 1024 * 1024,
  });
const cookieName = 'lumo_session';
const lifetime = 60 * 60 * 12;
const digest = (value) => createHash('sha256').update(value).digest();
const publicUser = ({ username, role }) => ({ username, role });

// Plain HTTP is accepted only for a loopback address in the browser. A published container port hides
// the loopback peer behind the bridge gateway, so other peers must prove it with a matching Origin.
function localHttp(request) {
  const { host, origin } = request.headers;
  const localPeer = ['127.0.0.1', '::1', '::ffff:127.0.0.1'].includes(request.socket.remoteAddress);
  return (
    !request.socket.encrypted &&
    /^(localhost|127\.0\.0\.1|\[::1\])(:\d+)?$/i.test(host) &&
    (origin === `http://${host}` || (localPeer && origin === undefined))
  );
}

function cookieOptions(request) {
  return { path: '/', httpOnly: true, secure: !localHttp(request), sameSite: 'strict' };
}

function validCredentials(body) {
  return (
    typeof body?.username === 'string' &&
    /^[A-Za-z0-9._-]{3,32}$/.test(body.username) &&
    typeof body.password === 'string' &&
    /^.{12,128}$/su.test(body.password) &&
    body.password.isWellFormed()
  );
}

function validUrl(value) {
  if (typeof value !== 'string' || /[\s\\\x00-\x1f]/.test(value)) return false;
  // Require an explicit authority, including rejecting empty userinfo (https://@host).
  if (!/^https?:\/\/[^/?#@]+(?:[/?#]|$)/i.test(value)) return false;
  const url = URL.parse(value);
  return url !== null && !url.username && !url.password;
}

function validApp(app) {
  return (
    app &&
    Object.keys(app).length === 6 &&
    typeof app.id === 'string' &&
    /^[a-z0-9-]+$/.test(app.id) &&
    typeof app.icon === 'string' &&
    /^[a-z0-9-]{1,40}$/.test(app.icon) &&
    validText(app.name, 48) &&
    validText(app.category, 36) &&
    validText(app.description, 100, true) &&
    validUrl(app.url)
  );
}

function validSelection(items, allowed, limit) {
  return (
    Array.isArray(items) &&
    items.length <= limit &&
    new Set(items).size === items.length &&
    items.every((id) => allowed.has(id))
  );
}

function validDashboard(body) {
  if (!body || Object.keys(body).length !== 4) return false;
  const { apps, favorites, widgets, theme } = body;
  if (!Array.isArray(apps) || !apps.every(validApp)) return false;
  const ids = new Set(apps.map((app) => app.id));
  return (
    ids.size === apps.length &&
    ['dark', 'light', 'system'].includes(theme) &&
    validSelection(favorites, ids, 8) &&
    validSelection(widgets, widgetIds, widgetIds.size)
  );
}

function parseDashboard(body, v3) {
  if (!v3) return validDashboard(body) ? { doc: body } : null;
  const { cards, groups, ...base } = body ?? {};
  if (!validCards(cards)) return null;
  const doc = { ...base, widgets: project(cards) };
  if (!validDashboard(doc) || !validGroups(groups, doc.apps)) return null;
  return { doc, layout: { cards, groups } };
}

function initialize(db, codePath) {
  db.exec(`
    CREATE TABLE IF NOT EXISTS users (
      id INTEGER PRIMARY KEY,
      username TEXT NOT NULL COLLATE NOCASE UNIQUE,
      role TEXT NOT NULL CHECK (role IN ('admin', 'user')),
      salt BLOB NOT NULL,
      password_hash BLOB NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS dashboards (
      user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
      data TEXT NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS integration_layouts (
      user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
      widgets TEXT NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS dashboard_layouts_v3 (
      user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
      data TEXT NOT NULL
    ) STRICT;
    CREATE TABLE IF NOT EXISTS sessions (
      token_hash BLOB PRIMARY KEY,
      user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
      expires_at INTEGER NOT NULL
    ) STRICT;
    CREATE UNIQUE INDEX IF NOT EXISTS single_admin ON users(role) WHERE role = 'admin';
  `);
  const firstUser = db.prepare('SELECT 1 FROM users LIMIT 1');
  const needsSetup = () => !firstUser.get();
  if (needsSetup()) {
    try {
      writeFileSync(codePath, randomBytes(32).toString('base64url') + '\n', { flag: 'wx', mode: 0o600 });
    } catch (error) {
      if (error.code !== 'EEXIST') throw error;
      chmodSync(codePath, 0o600);
    }
  } else {
    rmSync(codePath, { force: true });
  }
  return needsSetup;
}

export async function registerApi(app, directory, metrics) {
  const path = join(directory, 'lumo.sqlite');
  writeFileSync(path, '', { flag: 'a', mode: 0o600 });
  chmodSync(path, 0o600);
  // Wait briefly instead of failing a save while a backup reads the database.
  const db = new DatabaseSync(path, { timeout: 5000 });
  app.addHook('onClose', async () => db.close());
  const codePath = join(directory, 'setup-code');
  const needsSetup = initialize(db, codePath);

  async function createUser({ username, password }, role) {
    const salt = randomBytes(16);
    const hash = await hashPassword(password, salt);
    return db
      .prepare(
        `INSERT INTO users (username, role, salt, password_hash) VALUES (?, ?, ?, ?)
      ON CONFLICT DO NOTHING RETURNING id, username, role`,
      )
      .get(username, role, salt, hash);
  }

  function currentUser(request) {
    const token = request.cookies[cookieName];
    if (!token) return null;
    return db
      .prepare(
        `SELECT id, username, role FROM users JOIN sessions ON users.id = sessions.user_id
      WHERE token_hash = ? AND expires_at > ?`,
      )
      .get(digest(token), Date.now());
  }

  function signIn(reply, user) {
    const token = randomBytes(32).toString('base64url');
    db.prepare('DELETE FROM sessions WHERE expires_at <= ?').run(Date.now());
    db.prepare('INSERT INTO sessions VALUES (?, ?, ?)').run(
      digest(token),
      user.id,
      Date.now() + lifetime * 1000,
    );
    reply.setCookie(cookieName, token, {
      ...cookieOptions(reply.request),
      maxAge: lifetime,
    });
    return { needsSetup: false, user: publicUser(user) };
  }

  app.register(
    async (api) => {
      await api.register(cookie);
      await api.register(rateLimit, { global: false, timeWindow: '1 minute' });
      api.setNotFoundHandler((request, reply) => reply.code(404).send({ error: 'Not found.' }));
      api.setErrorHandler((error, request, reply) => {
        const status = error.statusCode;
        if (status === 429) return reply.code(429).send({ error: 'Too many attempts. Try again later.' });
        if (status >= 400 && status < 500) return reply.code(status).send({ error: 'Invalid request.' });
        return reply.code(500).send({ error: 'Internal error.' });
      });
      api.addHook('onRequest', async (request, reply) => {
        reply.header('Cache-Control', 'no-store');
        if (request.method === 'GET' || request.method === 'HEAD') return;
        const { host, origin } = request.headers;
        // The TLS proxy preserves the public Host; do not trust client-supplied forwarding headers.
        const sameOrigin = origin === undefined || origin === `https://${host}` || localHttp(request);
        if (request.headers['x-lumo'] !== '1' || !sameOrigin) {
          return reply.code(403).send({ error: 'Request forbidden.' });
        }
        if (request.headers['content-type']?.split(';')[0].trim().toLowerCase() !== 'application/json') {
          return reply.code(415).send({ error: 'Expected application/json.' });
        }
      });
      api.get('/session', async (request) => {
        const user = currentUser(request);
        return { needsSetup: needsSetup(), user: user ? publicUser(user) : null };
      });

      api.post('/setup', { config: { rateLimit: { max: 16 } } }, async (request, reply) => {
        if (!needsSetup()) return reply.code(409).send({ error: 'Setup already complete.' });
        const code = readFileSync(codePath, 'utf8').trim();
        if (
          !/^[A-Za-z0-9_-]{43}$/.test(code) ||
          typeof request.body?.code !== 'string' ||
          !timingSafeEqual(digest(code), digest(request.body.code))
        ) {
          return reply.code(403).send({ error: 'Invalid setup code.' });
        }
        if (!validCredentials(request.body))
          return reply.code(400).send({ error: 'Invalid username or password.' });
        // A unique partial index arbitrates concurrent requests across the async hash.
        const user = await createUser(request.body, 'admin');
        if (!user) return reply.code(409).send({ error: 'Setup already complete.' });
        rmSync(codePath, { force: true });
        return signIn(reply, user);
      });

      api.post('/logout', async (request, reply) => {
        const token = request.cookies[cookieName];
        if (token) db.prepare('DELETE FROM sessions WHERE token_hash = ?').run(digest(token));
        reply.clearCookie(cookieName, cookieOptions(request));
        return { needsSetup: needsSetup(), user: null };
      });

      api.post('/login', { config: { rateLimit: { max: 8 } } }, async (request, reply) => {
        if (!validCredentials(request.body))
          return reply.code(400).send({ error: 'Invalid username or password.' });
        const { username, password } = request.body;
        const user = db.prepare('SELECT * FROM users WHERE username = ?').get(username);
        // Do the same expensive work for unknown usernames.
        const hash = await hashPassword(password, user?.salt ?? randomBytes(16));
        if (!user || !timingSafeEqual(hash, user.password_hash)) {
          return reply.code(401).send({ error: 'Invalid username or password.' });
        }
        return signIn(reply, user);
      });

      api.decorateRequest('lumoUser', null);
      async function authenticate(request, reply) {
        request.lumoUser = currentUser(request);
        if (!request.lumoUser) return reply.code(401).send({ error: 'Sign in required.' });
      }

      api.post('/users', { preHandler: authenticate }, async (request, reply) => {
        if (request.lumoUser.role !== 'admin') return reply.code(403).send({ error: 'Admin required.' });
        if (!validCredentials(request.body))
          return reply.code(400).send({ error: 'Invalid username or password.' });
        const user = await createUser(request.body, 'user');
        if (!user) return reply.code(409).send({ error: 'Username already in use.' });
        return reply.code(201).send({ user: publicUser(user) });
      });

      if (metrics) api.get('/metrics', { preHandler: authenticate }, metrics);

      api.get('/discovery', { preHandler: authenticate }, async (request, reply) => {
        if (request.lumoUser.role !== 'admin') return reply.code(403).send({ error: 'Admin required.' });
        return discovery(directory);
      });
      function savedLayout(id) {
        const row = db.prepare('SELECT data FROM dashboard_layouts_v3 WHERE user_id = ?').get(id);
        return row && JSON.parse(row.data);
      }
      function dashboard({ id, role }, version) {
        const row = db.prepare('SELECT data FROM dashboards WHERE user_id = ?').get(id);
        const doc = row
          ? JSON.parse(row.data)
          : { apps: [], favorites: [], widgets: ['apps', 'favorites', 'system'], theme: 'dark' };
        if (role === 'admin' && (version === '2' || version === '3') && row) {
          const layout = db.prepare('SELECT widgets FROM integration_layouts WHERE user_id = ?').get(id);
          if (layout) {
            const full = JSON.parse(layout.widgets);
            // Honor a new base layout saved while running the previous image.
            if (JSON.stringify(full.filter(isBase)) === JSON.stringify(doc.widgets)) doc.widgets = full;
          }
        }
        if (version !== '3') return doc;
        return { ...doc, ...reconcile(doc, savedLayout(id), role) };
      }
      registerAttention(api, directory, authenticate, (user) => dashboard(user, '3').cards);
      function saveDashboard({ id, role }, prior, doc, layout) {
        const legacy = doc.widgets.filter(isBase);
        db.prepare(
          `INSERT INTO dashboards (user_id, data) VALUES (?, ?)
          ON CONFLICT(user_id) DO UPDATE SET data = excluded.data`,
        ).run(id, JSON.stringify({ ...doc, widgets: legacy }));
        if (legacy.length !== doc.widgets.length) {
          db.prepare(
            `INSERT INTO integration_layouts (user_id, widgets) VALUES (?, ?)
            ON CONFLICT(user_id) DO UPDATE SET widgets = excluded.widgets`,
          ).run(id, JSON.stringify(doc.widgets));
        } else db.prepare('DELETE FROM integration_layouts WHERE user_id = ?').run(id);

        if (!layout) {
          const saved = savedLayout(id);
          if (!saved) return;
          // Reconcile both sides so a rollback followed by a legacy PUT cannot revive stale data.
          const current = reconcile(prior, saved, role);
          layout = reconcile(doc, current, role);
        }
        db.prepare(
          `INSERT INTO dashboard_layouts_v3 (user_id, data) VALUES (?, ?)
          ON CONFLICT(user_id) DO UPDATE SET data = excluded.data
          WHERE data <> excluded.data`,
        ).run(id, JSON.stringify(layout));
      }
      const tag = (id, doc) =>
        '"' +
        createHash('sha256')
          .update(JSON.stringify([id, doc]))
          .digest('hex') +
        '"';
      api.get('/dashboard', { preHandler: authenticate }, async (request, reply) => {
        const doc = dashboard(request.lumoUser, request.query.layout);
        reply.header('ETag', tag(request.lumoUser.id, doc));
        return doc;
      });
      api.put('/dashboard', { preHandler: authenticate, bodyLimit: 1024 * 1024 }, async (request, reply) => {
        const v3 = request.query.layout === '3';
        const parsed = parseDashboard(request.body, v3);
        if (!parsed) return reply.code(400).send({ error: 'Invalid dashboard.' });
        const { id, role } = request.lumoUser;
        const { doc, layout } = parsed;
        const privileged = layout ? !layout.cards.every(memberCard) : !doc.widgets.every(isBase);
        if (role !== 'admin' && privileged) return reply.code(403).send({ error: 'Admin required.' });
        // Compare and write all three representations in one synchronous transaction.
        db.exec('BEGIN IMMEDIATE');
        try {
          const prior = dashboard(request.lumoUser, v3 ? '3' : '2');
          const match = request.headers['if-match'];
          if (
            v3 || match !== undefined ? match !== tag(id, prior) : !prior.widgets.every(isBase) || privileged
          ) {
            db.exec('ROLLBACK');
            return reply.code(412).send({ error: 'Your dashboard changed. Reload before saving.' });
          }
          if (!v3 && JSON.stringify(doc.widgets) !== JSON.stringify(prior.widgets)) {
            // A v2 ETag cannot detect v3-only edits. Reject destructive changes from old tabs.
            const current = reconcile(prior, savedLayout(id), role);
            const plain = reconcile(prior, null, role);
            if (JSON.stringify(current.cards) !== JSON.stringify(plain.cards)) {
              db.exec('ROLLBACK');
              return reply.code(412).send({ error: 'Reload Lumo before changing your widgets.' });
            }
          }
          saveDashboard(request.lumoUser, prior, doc, layout);
          db.exec('COMMIT');
        } catch (error) {
          if (db.isTransaction) db.exec('ROLLBACK');
          throw error;
        }
        const result = v3 ? { ...doc, ...layout } : doc;
        reply.header('ETag', tag(id, result));
        return result;
      });
    },
    { prefix: '/api' },
  );
}
