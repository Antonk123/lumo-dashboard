// No user-supplied address is ever fetched by this application. The operator owns the feed.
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
        disks.length < 3 &&
        text(d?.name, 32) &&
        nonnegative(d.free) &&
        nonnegative(d.total) &&
        d.total > 0 &&
        d.free <= d.total &&
        !disks.some((x) => x.name === d.name)
      )
        disks.push({ name: d.name, free: d.free, total: d.total });
    }
  }
  return {
    state: stale ? 'stale' : 'fresh',
    at: data.at,
    apps: [...byUrl.values()],
    metrics,
    disks,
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
