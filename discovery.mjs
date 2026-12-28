// No user-supplied address is ever fetched by this application. The operator owns the feed.
import { createHash } from 'node:crypto';
import { constants as fs } from 'node:fs';
import { open } from 'node:fs/promises';
import { join } from 'node:path';
const limit = 512 * 1024;
const empty = (state) => ({ state, at: null, apps: [], metrics: {}, disks: [], sources: [] });
const sources = ['Portainer', 'Proxy', 'Homepage', 'Manual'];
const flags = ['up', 'protected', 'down', 'running', 'stopped', 'unknown'];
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
function extras(data) {
  const clusters = projectRows(data.clusters, 16, projectCluster);
  const monitors = projectRows(data.monitors, 128, (row) => {
    // Legacy feeds may omit the flag; a malformed flag cannot identify an individual check.
    if (Object.hasOwn(row, 'group') && typeof row.group !== 'boolean') return null;
    const day = interval(row.day),
      week = interval(row.week);
    return day && week && ['up', 'down', 'unknown'].includes(row.state)
      ? { state: row.state, day, week, ...(typeof row.group === 'boolean' ? { group: row.group } : {}) }
      : null;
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
function snapshot(data) {
  const now = Date.now();
  if (
    data?.version !== 1 ||
    !nonnegative(data.at) ||
    data.at > now + 30000 ||
    !Array.isArray(data.apps) ||
    data.apps.length > 500
  )
    return empty('invalid');
  const stale = now - data.at > 300000;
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
    state: stale ? 'stale' : 'fresh',
    at: data.at,
    apps: [...byUrl.values()],
    metrics,
    disks,
    ...(!stale ? extras(data) : {}),
    sources: sources.filter((s) => data.apps.some((a) => a?.source === s)),
  };
}
export async function discovery(directory) {
  let file;
  try {
    file = await open(join(directory, 'discovery.json'), fs.O_RDONLY | fs.O_NOFOLLOW | fs.O_NONBLOCK);
    const stat = await file.stat();
    if (!stat.isFile() || stat.size > limit) return empty('invalid');
    const buf = Buffer.alloc(stat.size);
    let pos = 0;
    while (pos < buf.length) {
      const { bytesRead } = await file.read(buf, pos, buf.length - pos, pos);
      if (!bytesRead) return empty('invalid');
      pos += bytesRead;
    }
    return snapshot(JSON.parse(buf.toString('utf8')));
  } catch (error) {
    return empty(error.code === 'ENOENT' ? 'missing' : 'invalid');
  } finally {
    await file?.close();
  }
}
