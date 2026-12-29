import { createHash } from 'node:crypto';
import fs from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { buffer } from 'node:stream/consumers';
import { pathToFileURL } from 'node:url';
import { gunzipSync, gzipSync } from 'node:zlib';

const DATABASE = 'lumo.sqlite';
const SETTINGS = 'settings.json';
// Everything a person or operator entered. The setup code, the discovery snapshot and the
// Hermes spool are runtime state: their owners recreate them, and a job must never run twice.
const FILES = [DATABASE, SETTINGS, 'attention-watchlist.json', 'hermes-aliases.json'];
// SQLite side files belong to the database they were written for and must leave with it.
const SIDE_FILES = ['-journal', '-wal', '-shm'].map((suffix) => DATABASE + suffix);
const PENDING = 'restore-pending';
const MANIFEST = 'restore.json';
const SCRATCH = '.backup-';
const LIMIT = 32 * 1024 * 1024;

const sha256 = (bytes) => createHash('sha256').update(bytes).digest('hex');
const own = { mode: 0o600, flag: 'wx', flush: true };

export function validSettings(data) {
  return typeof data?.label === 'string' && Boolean(data.label.trim()) && data.label.length <= 80;
}

function parse(bytes, message) {
  try {
    return JSON.parse(bytes.toString('utf8'));
  } catch {
    throw new Error(message);
  }
}

// The data directory is the only writable place in the container. A killed run can leave a
// scratch copy behind, so the next one removes those that no live run can still be using.
function withScratch(directory, use) {
  for (const name of fs.readdirSync(directory)) {
    if (!name.startsWith(SCRATCH)) continue;
    const age = Date.now() - (fs.statSync(join(directory, name), { throwIfNoEntry: false })?.mtimeMs ?? 0);
    if (age > 60 * 60 * 1000) fs.rmSync(join(directory, name), { recursive: true, force: true });
  }
  const scratch = fs.mkdtempSync(join(directory, SCRATCH));
  try {
    return use(scratch);
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
}

function checkDatabase(path) {
  let db;
  try {
    db = new DatabaseSync(path);
    const sound =
      db.prepare('PRAGMA integrity_check').get().integrity_check === 'ok' &&
      !db.prepare('PRAGMA foreign_key_check').get();
    db.prepare('SELECT user_id, data FROM dashboards LIMIT 1').get();
    // Without an administrator the restored instance would offer first-run enrollment.
    const admin = db.prepare("SELECT salt, password_hash FROM users WHERE role = 'admin'").get();
    if (sound && admin) return;
  } catch {
    // Reported below, without SQLite details.
  } finally {
    db?.close();
  }
  throw new Error('The database is damaged or has no administrator');
}

/** Return a consistent backup of a data directory. Lumo may be running. */
export function createBackup(directory, version) {
  const source = join(directory, DATABASE);
  // Opening a missing database would create an empty one.
  if (!fs.existsSync(source)) throw new Error(`No Lumo database in ${directory}`);
  return withScratch(directory, (scratch) => {
    const copy = join(scratch, DATABASE);
    const live = new DatabaseSync(source, { timeout: 10000 });
    try {
      live.prepare('VACUUM INTO ?').run(copy);
    } finally {
      live.close();
    }
    const db = new DatabaseSync(copy);
    try {
      // A restored backup must not revive old sign-ins. VACUUM drops the deleted pages.
      db.exec('DELETE FROM sessions; VACUUM');
    } finally {
      db.close();
    }
    checkDatabase(copy);
    const files = {};
    let total = 0;
    for (const name of FILES) {
      let bytes;
      try {
        bytes = fs.readFileSync(name === DATABASE ? copy : join(directory, name));
      } catch (error) {
        if (error.code === 'ENOENT' && name !== SETTINGS) continue;
        throw new Error(`Unable to read ${name}`);
      }
      total += bytes.length;
      files[name] = { sha256: sha256(bytes), data: bytes.toString('base64') };
    }
    if (total > LIMIT) throw new Error('The data is larger than a backup can hold');
    if (!validSettings(parse(Buffer.from(files[SETTINGS].data, 'base64'), 'Invalid settings.json')))
      throw new Error('Invalid settings.json');
    return gzipSync(
      JSON.stringify({ format: 'lumo-backup', formatVersion: 1, createdAt: new Date().toISOString(), version, files }),
    );
  });
}

/** Check a backup completely and return its contents. */
function readBackup(bytes) {
  let text;
  try {
    // Base64 needs 4/3 of the file size; the rest is a little JSON.
    text = gunzipSync(bytes, { maxOutputLength: LIMIT * 1.5 });
  } catch {
    throw new Error('Not a Lumo backup, or the file is incomplete');
  }
  const doc = parse(text, 'Not a Lumo backup');
  if (doc?.format !== 'lumo-backup') throw new Error('Not a Lumo backup');
  if (doc.formatVersion !== 1) throw new Error('This backup needs a newer version of Lumo');
  if (Number.isNaN(Date.parse(doc.createdAt)) || !doc.files || typeof doc.files !== 'object')
    throw new Error('The backup is damaged');
  const files = new Map();
  for (const [name, file] of Object.entries(doc.files)) {
    // Names become paths, so only the known ones are accepted.
    if (!FILES.includes(name) || typeof file?.data !== 'string') throw new Error('The backup is damaged');
    const content = Buffer.from(file.data, 'base64');
    if (sha256(content) !== file.sha256) throw new Error('The backup is damaged');
    if (name !== DATABASE) parse(content, 'The backup is damaged');
    files.set(name, content);
  }
  if (!files.has(DATABASE) || !files.has(SETTINGS) || !validSettings(parse(files.get(SETTINGS))))
    throw new Error('The backup is damaged');
  return { createdAt: new Date(doc.createdAt).toISOString(), files };
}

function unpack(scratch, bytes) {
  const { createdAt, files } = readBackup(bytes);
  const next = join(scratch, 'new');
  fs.mkdirSync(next, { mode: 0o700 });
  for (const [name, content] of files) fs.writeFileSync(join(next, name), content, own);
  checkDatabase(join(next, DATABASE));
  return { createdAt, files: [...files.keys()] };
}

/** Check a backup, including its database, without changing any data. */
export function verifyBackup(directory, bytes) {
  return withScratch(directory, (scratch) => unpack(scratch, bytes));
}

/** Check a backup and stage it. The next start of Lumo puts it in place. */
export function stageRestore(directory, bytes) {
  const pending = join(directory, PENDING);
  const refuse = () => {
    // It may be half applied and hold the only copy of the replaced data.
    if (fs.existsSync(pending)) throw new Error('A restore is already waiting. Restart Lumo to finish it first');
  };
  refuse();
  return withScratch(directory, (scratch) => {
    const manifest = { ...unpack(scratch, bytes), stagedAt: new Date().toISOString() };
    const staged = join(scratch, 'staged');
    fs.mkdirSync(staged, { mode: 0o700 });
    fs.renameSync(join(scratch, 'new'), join(staged, 'new'));
    fs.writeFileSync(join(staged, MANIFEST), JSON.stringify(manifest) + '\n', own);
    refuse();
    fs.renameSync(staged, pending);
    return manifest;
  });
}

/**
 * Put a staged restore in place. Must run before anything opens the data directory.
 *
 * Replaced files move into the staging directory, which is renamed as the last step. Every step
 * can be repeated, so an interrupted start continues where it stopped.
 */
export function applyRestore(directory) {
  const pending = join(directory, PENDING);
  if (!fs.existsSync(pending)) return null;
  const { files, createdAt, stagedAt } = JSON.parse(fs.readFileSync(join(pending, MANIFEST), 'utf8'));
  for (const name of [...SIDE_FILES, ...FILES]) {
    const live = join(directory, name);
    const next = join(pending, 'new', name);
    // A listed file that is no longer staged is already in place.
    if (files.includes(name) && !fs.existsSync(next)) continue;
    if (fs.existsSync(live)) fs.renameSync(live, join(pending, name));
    if (files.includes(name)) fs.renameSync(next, live);
  }
  fs.rmSync(join(pending, 'new'), { recursive: true, force: true });
  const previous = 'before-restore-' + stagedAt.replace(/[^0-9TZ]/g, '');
  fs.renameSync(pending, join(directory, previous));
  return { createdAt, previous };
}

const usage = `Usage: node backup.mjs create > FILE
       node backup.mjs verify < FILE
       node backup.mjs restore < FILE
`;

async function main([command, ...rest]) {
  const directory = process.env.DATA_DIR || './data';
  if (rest.length || !['create', 'verify', 'restore'].includes(command)) throw new Error(usage.trimEnd());
  if (command === 'create') {
    if (process.stdout.isTTY) throw new Error('Redirect the output to a file. With Docker, add -T (Compose) or omit -t');
    const { version } = JSON.parse(fs.readFileSync(new URL('./package.json', import.meta.url), 'utf8'));
    process.stdout.write(createBackup(directory, version));
    return;
  }
  if (process.stdin.isTTY) throw new Error('Send the backup file on standard input');
  const bytes = await buffer(process.stdin);
  if (command === 'verify') {
    const { createdAt, files } = verifyBackup(directory, bytes);
    console.log(`Valid backup from ${createdAt}: ${files.join(', ')}`);
  } else {
    const { createdAt } = stageRestore(directory, bytes);
    console.log(`Backup from ${createdAt} is ready. Restart Lumo now to put it in place.`);
  }
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  try {
    await main(process.argv.slice(2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
