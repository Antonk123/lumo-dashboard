import { createHash, randomUUID } from 'node:crypto';
import { closeSync, constants, fstatSync, fsyncSync, lstatSync, openSync, readSync,
  renameSync, unlinkSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { discovery } from './discovery.mjs';

const WATCHLIST = 'attention-watchlist.json';
const MAX_CHECKS = 24;
const MAX_HERMES_MESSAGE_BYTES = 600;
const RUN_EXPIRY = 10 * 60_000;
const UUID = /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/;
const isUuid = value => typeof value === 'string' && UUID.test(value);
const KEY = /^(?:(?:monitor|disk):[A-Za-z0-9_-]{1,64}|backup)$/;
const isKey = key => typeof key === 'string' && KEY.test(key);
const sourceFor = key => key === 'backup' ? 'Proxmox Backup Server' : key.startsWith('monitor:') ? 'Uptime Kuma' : 'Storage collector';
const rank = { down: 0, warning: 1, stale: 2, unknown: 3, ok: 4 };
const backup = { key: 'backup', label: 'Backup jobs', source: sourceFor('backup') };
const validLabel = label => typeof label === 'string' && label.trim() && label.length <= 64 &&
  !/[\x00-\x1f\x7f]/.test(label) && label.isWellFormed();
const validSelection = keys => Array.isArray(keys) && keys.length <= MAX_CHECKS && keys.every(isKey) && new Set(keys).size === keys.length;
// Even safe-mode Hermes can expand built-in @ references before the model turn.
const hermesDirective = /@(?:(?:file|folder|git|url):|(?:diff|staged)\b)/;
const validMessage = message => typeof message === 'string' && message.isWellFormed() &&
  Buffer.byteLength(message, 'utf8') <= MAX_HERMES_MESSAGE_BYTES && !!message.replace(/[\u200c\u200d]/g, '').trim() &&
  !/(?:[\x00-\x08\x0b-\x1f\x7f-\x9f\u2028\u2029]|(?![\u200c\u200d])\p{Cf})/u.test(message) &&
  !message.trimStart().startsWith('/') && !hermesDirective.test(message);
// Telemetry, worker state, and catalogue labels refresh independently of the editor's saved keys.
const watchTag = keys => '"' + createHash('sha256').update(JSON.stringify(keys)).digest('hex') + '"';

// A small bounded file read: an absent file and malformed existing data are distinct.
function readJson(path, limit = 16384) {
  let fd;
  try {
    fd = openSync(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    const st = fstatSync(fd);
    if (!st.isFile() || st.uid !== process.getuid() || st.nlink !== 1 || st.size > limit || (st.mode & 0o077)) return null;
    const bytes = Buffer.alloc(st.size + 1);
    let length = 0;
    while (length < bytes.length) {
      const n = readSync(fd, bytes, length, bytes.length - length, length);
      if (!n) break;
      length += n;
    }
    return length === st.size ? JSON.parse(bytes.subarray(0, length).toString('utf8')) : null;
  } catch (e) {
    return e.code === 'ENOENT' ? undefined : null;
  } finally {
    if (fd !== undefined) closeSync(fd);
  }
}

function writeJson(dir, name, value) {
  const temp = join(dir, '.attention-' + randomUUID());
  const fd = openSync(temp, 'wx', 0o600);
  let moved = false;
  try {
    try {
      writeFileSync(fd, JSON.stringify(value) + '\n');
      fsyncSync(fd);
    } finally {
      closeSync(fd);
    }
    renameSync(temp, join(dir, name));
    moved = true;
    const parent = openSync(dir, constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW);
    try { fsyncSync(parent); } finally { closeSync(parent); }
  } finally {
    if (!moved) unlinkSync(temp);
  }
}

function selected(directory) {
  const doc = readJson(join(directory, WATCHLIST));
  if (doc === undefined) return [];
  if (doc?.version !== 1 || !Array.isArray(doc.items) || !validSelection(doc.items.map(x => x?.key)) ||
    !doc.items.every(item => validLabel(item.label))) return null;
  return doc.items;
}

const metadata = ({ key, label }) => ({ key, label, source: sourceFor(key) });
function sources(feed) {
  const catalog = [
    ...(feed.monitors ?? []).map(m => ({ key: 'monitor:' + m.id, label: m.name, monitor: m })),
    ...(feed.disks ?? []).map(d => ({ key: 'disk:' + d.id, label: d.name, disk: d })),
    ...(Number.isSafeInteger(feed.stats?.backupOk) && Number.isSafeInteger(feed.stats?.backupFailed)
      ? [backup] : []),
  ];
  return new Map(catalog.filter(x => isKey(x.key) && validLabel(x.label)).map(x => [x.key, x]));
}

function sourceUrl(source, apps) {
  // Reuse a unique operator-approved catalogue destination. Never follow it from the server.
  const matches = apps.filter(a => a.name.toLowerCase() === source.toLowerCase());
  return matches.length === 1 ? matches[0].url : null;
}

const pct = new Intl.NumberFormat('en', { maximumFractionDigits: 1 });
function storageWarning(cards, id) {
  const matching = cards?.find(card => card.type === 'storage' && card.drives?.some(slot => slot.id === id));
  return matching?.threshold ?? 15;
}

function check(item, actual, feed, cards) {
  const entry = metadata(actual ?? item);
  const url = sourceUrl(entry.source, feed.apps);
  const withStatus = (state, summary, at = feed.at) => ({ ...entry, state, summary, at, url });
  if (feed.state === 'stale') return withStatus('stale', 'No fresh discovery snapshot');
  if (!actual) return withStatus('unknown', 'No reading in the current snapshot', null);
  if (actual.monitor) {
    if (actual.monitor.group) return withStatus('unknown', 'Kuma group is not an individual check', null);
    if (actual.monitor.state === 'down') return withStatus('down', 'Monitor reports down');
    if (actual.monitor.state === 'up') return withStatus('ok', 'Monitor reports up');
    return withStatus('unknown', 'Monitor state is unconfirmed');
  }
  if (actual.disk) {
    const { id, free, total } = actual.disk;
    const limit = storageWarning(cards, id);
    const ratio = 100 * (free / total);
    return withStatus(ratio < limit ? 'warning' : 'ok', `${pct.format(ratio)}% free · warns below ${limit}%`);
  }
  const { backupOk: ok, backupFailed: failed } = feed.stats;
  if (failed > 0) return withStatus('warning', `${failed} backup ${failed === 1 ? 'job failed' : 'jobs failed'} in the last 24h`);
  if (ok > 0) return withStatus('ok', `${ok} successful backup ${ok === 1 ? 'job' : 'jobs'} in the last 24h · no failures reported`);
  return withStatus('unknown', 'No completed backup jobs reported', null);
}

function collect(feed, items, cards) {
  const current = sources(feed);
  const known = new Map([...current].filter(([, item]) => !item.monitor?.group));
  for (const item of items) if (!known.has(item.key)) known.set(item.key, current.get(item.key) ?? item);
  return {
    selected: items.map(x => x.key),
    available: [...known.values()].map(item => ({
      ...metadata(item), ...(item.monitor?.group ? { retainOnly: true } : {}),
    })),
    checks: items.map(item => check(item, current.get(item.key), feed, cards)).sort((a,b) => rank[a.state]-rank[b.state]),
  };
}

const epoch = n => Number.isSafeInteger(n) && n > 0 && n < 8.64e15;
function spool(directory, now) {
  const dir = join(directory, 'attention-hermes');
  try {
    const st = lstatSync(dir);
    if (!st.isDirectory() || st.uid !== process.getuid() || (st.mode & 0o777) !== 0o700) return {};
  } catch {
    return {};
  }
  const heartbeat = readJson(join(dir, 'heartbeat.json'), 256);
  const ready = heartbeat?.version === 1 && isUuid(heartbeat.generation) && epoch(heartbeat.at) && heartbeat.at <= now + 30_000 &&
    now - heartbeat.at < 150_000;
  const generation = ready ? heartbeat.generation : null;
  const event = readJson(join(dir, 'request.json'), 4096);
  if (event === undefined) return { dir, ready, generation };
  // v1 is read-only here so an existing result remains visible across upgrades.
  if ((event?.version !== 1 && (event?.version !== 2 || !validMessage(event.message) || Object.keys(event).length !== 6)) ||
      !isUuid(event.id) || !isUuid(event.generation) || !isKey(event.key) ||
      !epoch(event.queuedAt) || event.queuedAt > now + 30_000) return { dir, ready: false };
  const result = readJson(join(dir, 'result.json'), 32768);
  const job = { id: event.id, key: event.key, state: 'queued' };
  if (result?.version === 1 && result.id === job.id) {
    if (result.state === 'failed') job.state = 'failed';
    if (result.state === 'completed' && typeof result.answer === 'string' && result.answer.trim() &&
        Array.from(result.answer).length <= 500 && result.answer.isWellFormed() && !/[\x00-\x1f\x7f]/.test(result.answer)) {
      job.state = 'completed';
      job.answer = result.answer;
    }
  }
  if (job.state === 'queued' && now - event.queuedAt >= RUN_EXPIRY) job.state = 'failed';
  return { dir, ready, generation, queuedAt: event.queuedAt, job };
}

export function registerAttention(api, directory, authenticate, getCards) {
  const preHandler = [authenticate, async (request, reply) => {
    if (request.lumoUser?.role !== 'admin') return reply.code(403).send({ error: 'Admin required.' });
  }];
  const view = (request, reply, feed, items) => {
    const worker = spool(directory, Date.now());
    const snapshot = collect(feed, items, getCards(request.lumoUser));
    reply.header('ETag', watchTag(snapshot.selected));
    return { ...snapshot, maxChecks: MAX_CHECKS, agentAvailable: worker.ready === true, job: worker.job ?? null };
  };
  api.get('/attention', { preHandler }, async (request, reply) => {
    const feed = await discovery(directory);
    const items = selected(directory);
    if (!items) return reply.code(503).send({ error: 'Unable to read watchlist.' });
    return view(request, reply, feed, items);
  });
  api.put('/attention', { preHandler, bodyLimit: 3072 }, async (request, reply) => {
    if (Array.isArray(request.body?.selected) && request.body.selected.length > MAX_CHECKS)
      return reply.code(400).send({ error: `Select up to ${MAX_CHECKS} checks. Deselect a check to add another.` });
    if (!request.body || Object.keys(request.body).length !== 1 || !validSelection(request.body.selected))
      return reply.code(400).send({ error: 'Invalid watchlist.' });
    const match = request.headers['if-match'];
    if (match === undefined) return reply.code(428).send({ error: 'Reload Lumo before saving the watchlist.' });
    const feed = await discovery(directory);
    // Compare and publish synchronously on the single Lumo instance.
    const prior = selected(directory);
    if (!prior) return reply.code(503).send({ error: 'Unable to read watchlist.' });
    if (match !== watchTag(prior.map(item => item.key)))
      return reply.code(412).send({ error: 'The saved watchlist changed. Reload the saved selection before saving again.' });
    const known = new Map(collect(feed, prior, []).available.map(x => [x.key, x.label]));
    if (!request.body.selected.every(id => known.has(id)))
      return reply.code(400).send({ error: 'Select checks from the current catalogue.' });
    const items = request.body.selected.map(key => ({ key, label: known.get(key) }));
    writeJson(directory, WATCHLIST, { version: 1, items });
    return view(request, reply, feed, items);
  });
  api.post('/attention/hermes', { preHandler, bodyLimit: 4096 }, async (request, reply) => {
    const body = request.body;
    if (!body || Array.isArray(body) || !isKey(body.key))
      return reply.code(400).send({ error: 'Select one check.' });
    if (Object.keys(body).length !== 2 || !validMessage(body.message))
      return reply.code(400).send({ error: 'Enter 1–600 UTF-8 bytes of plain text without Hermes directives or unsafe controls.' });
    const { key, message } = body;
    const items = selected(directory);
    if (!items) return reply.code(503).send({ error: 'Unable to read watchlist.' });
    if (!items.some(item => item.key === key)) return reply.code(404).send({ error: 'Check not in the watchlist.' });
    // No await from state read to atomic publish, so simultaneous requests on the
    // single Lumo instance cannot admit two jobs. Do not retry unconfirmed runs.
    const now = Date.now(), worker = spool(directory, now);
    if (!worker.ready) return reply.code(503).send({ error: 'Hermes is not connected.' });
    if (worker.job?.state === 'queued') return reply.code(409).send({ error: 'A request is already in progress.' });
    if (worker.queuedAt && now - worker.queuedAt < 30_000)
      return reply.code(429).send({ error: 'Wait before sending another check.' });
    const id = randomUUID();
    writeJson(worker.dir, 'request.json', { version:2, id, generation:worker.generation, key, message, queuedAt:now });
    return reply.code(202).send({ job: { id, key, state: 'queued' } });
  });
}
