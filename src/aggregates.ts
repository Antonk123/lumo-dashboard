import { storageSpace } from './storage.mjs';
import type { Card, Monitor, NodeStat, WidgetProps } from './studio';

export function availability(card: Card, monitors: Monitor[] = []) {
  const period = card.period ?? 'day';
  const selected = monitors.filter((m) => !card.monitors || card.monitors.includes(m.id));
  const missing = card.monitors ? card.monitors.length - selected.length : 0;
  const intervals = selected.map((m) => m[period]);
  const up = intervals.reduce((n, i) => n + i.up, 0);
  const down = intervals.reduce((n, i) => n + i.down, 0);
  const bars = Array.from({ length: 24 }, (_, i) => {
    const states = intervals.map((v) => v.bars[i]);
    if (states.includes('d')) return 'd';
    if (states.every((s) => s === '-')) return '-';
    return !missing && states.every((s) => s === 'u') ? 'u' : '?';
  }).join('');
  return { selected, missing, up, down, bars, percent: up + down ? (100 * up) / (up + down) : null };
}

export function clusterSummary(nodes: NodeStat[]) {
  const active = nodes.filter((n) => n.online === true);
  const offline = nodes.filter((n) => n.online === false).length;
  function mean(key: 'cpu' | 'ram') {
    const values = active.map((n) => n[key]).filter((n): n is number => Number.isFinite(n));
    return values.length ? Math.round(values.reduce((a, b) => a + b) / values.length) : null;
  }
  function total(key: 'vms' | 'containers') {
    if (!active.length || active.length !== nodes.length || active.some((n) => n[key] == null)) return null;
    return active.reduce((sum, n) => sum + n[key]!, 0);
  }
  return {
    online: active.length,
    offline,
    unknown: nodes.length - active.length - offline,
    cpu: mean('cpu'),
    ram: mean('ram'),
    vms: total('vms'),
    containers: total('containers'),
  };
}

export function driveReadings(
  card: Card,
  metrics: WidgetProps['metrics'],
  disks: NonNullable<WidgetProps['feed']>['disks'] = [],
) {
  const local = { id: 'local', name: 'Data volume', free: metrics?.free, total: metrics?.total };
  const choices = [local, ...disks];
  // An explicit empty draft has no readings. Only Automatic omits drives.
  const selected = card.drives ?? choices.slice(0, 3).map(({ id }) => ({ id, label: '' }));
  return selected.map(({ id, label }) => {
    const disk = choices.find((d) => d.id === id);
    const { free, total, name } = disk ?? {};
    const space = free != null && total && total > 0 && free >= 0 && free <= total
      ? storageSpace(free, total, card.threshold ?? 15)
      : { percent: null, low: false, display: '—' };
    return { id, label: label || name || 'Unavailable', name, free, total, ...space };
  });
}
