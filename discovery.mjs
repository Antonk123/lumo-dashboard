// No user-supplied address is ever fetched by this application. The operator owns the feed.
import { createHash } from 'node:crypto';
import { closeSync, constants as fs, fstatSync, lstatSync, openSync, readSync } from 'node:fs';
import { open } from 'node:fs/promises';
import { join } from 'node:path';
const limit = 512 * 1024;
const MAX_SNAPSHOT_AGE = 300_000;
const MAX_SNAPSHOT_SKEW = 30_000;
function snapshotTimeState(at, now) {
  if (!nonnegative(at) || at > now + MAX_SNAPSHOT_SKEW) return 'invalid';
  return now - at > MAX_SNAPSHOT_AGE ? 'stale' : 'fresh';
}
export const freshSnapshot = (at, now) => snapshotTimeState(at, now) === 'fresh';
export const freshObservation = (at, snapshotAt, now) => Number.isSafeInteger(at) && at > 0 &&
  at <= Math.min(now, snapshotAt) && now - at <= MAX_SNAPSHOT_AGE;
const empty = (state) => ({ state, at: null, apps: [], metrics: {}, disks: [], sources: [] });
const sources = ['Portainer', 'Proxy', 'Homepage', 'Manual'];
const flags = ['up', 'protected', 'down', 'running', 'stopped', 'unknown'];
// Public product names only. Names from one installation belong in its private alias file.
const productAliases = [
  'Proxmox', 'Proxmox Backup Server', 'Plex', 'qBittorrent for Plex', 'qBittorrent',
  'Portainer', 'Tautulli', 'Audiobookshelf', 'qBittorrent for Audiobookshelf', 'Immich', 'Speedtest',
];
const ALIAS_FILE = 'hermes-aliases.json';
const MAX_ALIASES = 64;
// Aliases reach the model text, so exclude the characters of hosts, paths, directives and markup.
const monitorAlias = /^[\p{L}\p{N}](?:[\p{L}\p{N} ()-]{0,46}[\p{L}\p{N})])?$/u;
const volumeAlias = /^[A-Za-z0-9_-]{1,32}$/;

// A small bounded file read: an absent file and malformed existing data are distinct.
export function readJson(path, limit = 16384) {
  let fd;
  try {
    fd = openSync(path, fs.O_RDONLY | fs.O_NOFOLLOW | fs.O_NONBLOCK);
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

// The operator lists extra reviewed names. A missing or malformed file adds none.
export function reviewedNames(directory) {
  const doc = readJson(join(directory, ALIAS_FILE));
  const valid = (names, pattern) =>
    Array.isArray(names) &&
    names.length <= MAX_ALIASES &&
    names.every((name) => typeof name === 'string' && pattern.test(name));
  const usable =
    doc?.version === 1 &&
    Object.keys(doc).length === 3 &&
    valid(doc.monitors, monitorAlias) &&
    valid(doc.volumes, volumeAlias);
  return {
    monitors: new Set([...productAliases, ...(usable ? doc.monitors : [])]),
    volumes: new Set(usable ? doc.volumes : []),
  };
}

function text(v, n) {
  return typeof v === 'string' && v.trim() && v.length <= n && !/[\x00-\x1f\x7f]/.test(v);
}
function nonnegative(v) {
  return Number.isSafeInteger(v) && v >= 0;
}
function identifier(v) {
  return typeof v === 'string' && /^[A-Za-z0-9_-]{1,64}$/.test(v);
}
// Only expose named, bounded counters. Never forward provider payloads, endpoints or monitor messages.
function projectRows(input, max, project) {
  const rows = new Map();
  if (Array.isArray(input))
    for (const row of input) {
      if (rows.size >= max) break;
      if (!identifier(row?.id) || !text(row.name, 64) || rows.has(row.id)) continue;
      const fields = project(row);
      if (fields) rows.set(row.id, { id: row.id, name: row.name, ...fields });
    }
  return [...rows.values()];
}
function interval(value) {
  if (
    !nonnegative(value?.up) ||
    !nonnegative(value.down) ||
    typeof value.bars !== 'string' ||
    !/^[ud?-]{24}$/.test(value.bars)
  )
    return null;
  return { up: value.up, down: value.down, bars: value.bars };
}
const flag = (v) => typeof v === 'boolean' || v === null;
const percent = (v) => Number.isFinite(v) && v >= 0 && v <= 100;
function projectCluster({ nodes, quorum }) {
  if (!flag(quorum) || !Array.isArray(nodes) || !nodes.length || nodes.length > 64) return null;
  const members = projectRows(nodes, 64, ({ online, cpu, ram, vms, containers }) => {
    if (
      !flag(online) ||
      ![cpu, ram].every((n) => n === null || percent(n)) ||
      ![vms, containers].every((n) => n === null || nonnegative(n))
    )
      return null;
    return { online, cpu, ram, vms, containers };
  });
  // Avoid reporting a healthy partial cluster if validation lost a node.
  return members.length === nodes.length ? { quorum, nodes: members } : null;
}
function monitorDiagnostic(value) {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return undefined;
  const { kind, status } = value;
  const fields = Object.keys(value).length;
  if (kind === 'http_status' && fields === 2 && Number.isInteger(status) && status >= 400 && status <= 599)
    return { kind, status };
  if (fields === 1 && ['timeout', 'dns', 'tls', 'refused'].includes(kind)) return { kind };
  return undefined;
}

function extras(data, now, monitorAliases) {
  const clusters = projectRows(data.clusters, 16, projectCluster);
  const monitors = projectRows(data.monitors, 128, (row) => {
    // Legacy feeds may omit the flag; a malformed flag cannot identify an individual check.
    if (Object.hasOwn(row, 'group') && typeof row.group !== 'boolean') return null;
    const day = interval(row.day),
      week = interval(row.week);
    if (!day || !week || !['up', 'down', 'unknown'].includes(row.state)) return null;
    const monitor = { state: row.state, day, week };
    if (typeof row.group === 'boolean') monitor.group = row.group;
    if (!row.group) {
      if (monitorAliases.has(row.modelAlias)) monitor.modelAlias = row.modelAlias;
      const { observedAt } = row;
      if (freshObservation(observedAt, data.at, now)) {
        monitor.observedAt = observedAt;
        const diagnostic = row.group === false && row.state === 'down' && monitorDiagnostic(row.diagnostic);
        if (diagnostic) monitor.diagnostic = diagnostic;
      }
    }
    return monitor;
  });
  const sensors = projectRows(data.sensors, 128, ({ value, unit }) =>
    Number.isFinite(value) && text(unit, 16) ? { value, unit } : null,
  );
  const stats = {},
    history = {};
  for (const key of [
    'running',
    'stopped',
    'queued',
    'backupOk',
    'backupFailed',
    'backupAt',
    'downloadMbps',
    'uploadMbps',
    'latencyMs',
    'blockedPercent',
    'downloadBps',
    'temperatureC',
  ]) {
    const n = data.stats?.[key];
    if (!Number.isFinite(n)) continue;
    if (key === 'backupAt' && Number.isNaN(new Date(n).getTime())) continue;
    if (
      key === 'blockedPercent'
        ? percent(n)
        : key === 'temperatureC'
          ? n >= -100 && n <= 100
          : ['downloadMbps', 'uploadMbps', 'latencyMs', 'downloadBps'].includes(key)
            ? n >= 0
            : nonnegative(n)
    )
      stats[key] = n;
  }
  for (const key of ['clients', 'streams', 'plays', 'lights', 'downloadMbps']) {
    const series = data.history?.[key];
    if (
      Array.isArray(series) &&
      series.length >= 2 &&
      series.length <= 120 &&
      series.every((v) => Number.isFinite(v) && v >= 0)
    )
      history[key] = series;
  }
  return { monitors, clusters, sensors, stats, history };
}
function snapshot(data, monitorAliases) {
  const now = Date.now();
  const state = snapshotTimeState(data?.at, now);
  if (
    data?.version !== 1 ||
    state === 'invalid' ||
    !Array.isArray(data.apps) ||
    data.apps.length > 500
  )
    return empty('invalid');
  const stale = state === 'stale';
  const byUrl = new Map();
  for (const row of data.apps) {
    if (
      !sources.includes(row?.source) ||
      !text(row.name, 48) ||
      !text(row.url, 1024) ||
      !/^https?:\/\/[^/?#@]+(?:\/|$)/i.test(row.url) ||
      /[?#\\\s]/.test(row.url)
    )
      continue;
    const u = URL.parse(row.url);
    if (!u || u.username || u.password || !u.hostname) continue;
    const key = u.href.replace(/\/$/, '');
    const item = byUrl.get(key) ?? {
      url: u.href,
      name: row.name.trim(),
      category: text(row.category, 36) ? row.category.trim() : 'Other',
      sources: [],
      status: 'unknown',
    };
    if (!item.sources.includes(row.source)) item.sources.push(row.source);
    if (!stale && flags.includes(row.status) && flags.indexOf(row.status) < flags.indexOf(item.status))
      item.status = row.status;
    byUrl.set(key, item);
  }
  const metrics = {},
    disks = [];
  if (!stale) {
    for (const name of ['streams', 'plays', 'lights', 'clients', 'entities', 'devices']) {
      const v = data.metrics?.[name];
      if (nonnegative(v)) metrics[name] = v;
    }
    if (/^\d[\d.]{1,22}$/.test(String(data.metrics?.version))) metrics.version = String(data.metrics.version);
    for (const d of Array.isArray(data.disks) ? data.disks : []) {
      if (
        disks.length < 64 &&
        (d?.id === undefined || (identifier(d.id) && d.id !== 'local')) &&
        text(d?.name, 32) &&
        nonnegative(d.free) &&
        nonnegative(d.total) &&
        d.total > 0 &&
        d.free <= d.total
      ) {
        const id = d.id ?? 'vol-' + createHash('sha256').update(d.name).digest('hex').slice(0, 24);
        if (!disks.some((x) => x.id === id)) disks.push({ id, name: d.name, free: d.free, total: d.total });
      }
    }
  }
  return {
    state,
    at: data.at,
    apps: [...byUrl.values()],
    metrics,
    disks,
    ...(!stale ? extras(data, now, monitorAliases) : {}),
    sources: sources.filter((s) => data.apps.some((a) => a?.source === s)),
  };
}
const fileIdentity = ({ dev, ino, size, mtimeNs, ctimeNs }) => ({ dev, ino, size, mtimeNs, ctimeNs });
const sameFile = (identity, stat) => Object.keys(identity).every(field => identity[field] === stat[field]);
const snapshotPath = directory => join(directory, 'discovery.json');

export function discoveryIsCurrent(directory, identity) {
  if (!identity) return false;
  try {
    const stat = lstatSync(snapshotPath(directory), { bigint: true });
    return stat.isFile() && sameFile(identity, stat);
  } catch {
    return false;
  }
}

// A telemetry sample can omit paused monitors or even an entire unavailable source.
// Only an explicit, complete inventory from the same snapshot authorizes removals.
function monitorInventory(data, feed) {
  const inventory = data.monitorInventory;
  if (feed.state !== 'fresh' || inventory?.complete !== true || !Array.isArray(inventory.ids) ||
      inventory.ids.length > 1024 || !inventory.ids.every(identifier) ||
      !Array.isArray(data.monitors) || data.monitors.length !== feed.monitors.length) return null;
  const ids = new Set(inventory.ids);
  if (ids.size !== inventory.ids.length || !feed.monitors.every(m => ids.has(m.id))) return null;
  return ids;
}

export async function readDiscovery(directory) {
  try {
    const file = await open(snapshotPath(directory), fs.O_RDONLY | fs.O_NOFOLLOW | fs.O_NONBLOCK);
    try {
      const stat = await file.stat({ bigint: true });
      if (!stat.isFile() || stat.size > BigInt(limit)) return { feed: empty('invalid') };
      const identity = fileIdentity(stat);
      const buf = Buffer.alloc(Number(stat.size));
      let pos = 0;
      while (pos < buf.length) {
        const { bytesRead } = await file.read(buf, pos, buf.length - pos, pos);
        if (!bytesRead) return { feed: empty('invalid') };
        pos += bytesRead;
      }
      if (!sameFile(identity, await file.stat({ bigint: true }))) return { feed: empty('invalid') };
      const data = JSON.parse(buf.toString('utf8'));
      const feed = snapshot(data, reviewedNames(directory).monitors);
      return feed.state === 'invalid' ? { feed } : { feed, identity, inventory: monitorInventory(data, feed) };
    } finally {
      await file.close();
    }
  } catch (error) {
    return { feed: empty(error.code === 'ENOENT' ? 'missing' : 'invalid') };
  }
}

export async function discovery(directory) {
  return (await readDiscovery(directory)).feed;
}
