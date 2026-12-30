import { createHash, randomBytes, scryptSync } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { gzipSync } from 'node:zlib';

const digest = bytes => createHash('sha256').update(bytes).digest();

// The old single-admin schema, before the layout 3 table existed. Make both
// a volume with a live session and a v1 backup with the session already removed.
export function legacyBackupFixture(directory, owner, member, dashboard) {
  const file = join(directory, 'lumo.sqlite');
  const db = new DatabaseSync(file);
  const token = randomBytes(32).toString('base64url');
  let database;
  try {
    db.exec(`
      CREATE TABLE users (
        id INTEGER PRIMARY KEY,
        username TEXT NOT NULL COLLATE NOCASE UNIQUE,
        role TEXT NOT NULL CHECK (role IN ('admin', 'user')),
        salt BLOB NOT NULL,
        password_hash BLOB NOT NULL
      ) STRICT;
      CREATE UNIQUE INDEX single_admin ON users(role) WHERE role = 'admin';
      CREATE TABLE sessions (
        token_hash BLOB PRIMARY KEY,
        user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        expires_at INTEGER NOT NULL
      ) STRICT;
      CREATE TABLE dashboards (
        user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
        data TEXT NOT NULL
      ) STRICT;
      CREATE TABLE integration_layouts (
        user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
        widgets TEXT NOT NULL
      ) STRICT;
    `);
    const insert = db.prepare('INSERT INTO users VALUES (?, ?, ?, ?, ?)');
    for (const [id, { username, password }, role] of [[1, owner, 'admin'], [2, member, 'user']]) {
      const salt = randomBytes(16);
      const hash = scryptSync(password, salt, 64, { N: 32768, r: 8, p: 3, maxmem: 64 * 1024 * 1024 });
      insert.run(id, username, role, salt, hash);
    }
    db.prepare('INSERT INTO dashboards VALUES (1, ?)').run(JSON.stringify({
      ...dashboard, widgets: dashboard.widgets.filter(type => type !== 'plex'),
    }));
    db.prepare('INSERT INTO integration_layouts VALUES (1, ?)').run(JSON.stringify(dashboard.widgets));
    database = readFileSync(file);
    db.prepare('INSERT INTO sessions VALUES (?, 1, ?)').run(digest(token), Date.now() + 60 * 60 * 1000);
  } finally {
    db.close();
  }

  const settings = Buffer.from(JSON.stringify({ label: 'My <Lumo>' }));
  writeFileSync(join(directory, 'settings.json'), settings, { mode: 0o600 });
  const entry = data => ({ sha256: digest(data).toString('hex'), data: data.toString('base64') });
  return {
    cookie: 'lumo_session=' + token,
    backup: gzipSync(JSON.stringify({
      format: 'lumo-backup',
      formatVersion: 1,
      version: '0.1.0',
      createdAt: new Date().toISOString(),
      files: { 'lumo.sqlite': entry(database), 'settings.json': entry(settings) },
    })),
  };
}
