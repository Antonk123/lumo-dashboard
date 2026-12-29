import assert from 'node:assert/strict';
import test from 'node:test';
import * as deck from '../src/aggregates.ts';

const sample = (up, down, bins) => ({ up, down, bars: bins.padEnd(24, '-') });
const monitors = [
  { id: 'a', state: 'up', week: sample(80, 0, 'uuuu'), day: sample(2, 0, 'uu') },
  { id: 'b', state: 'down', week: sample(10, 10, 'ud?'), day: sample(0, 0, '') },
  { id: 'c', state: 'down', week: sample(0, 40, 'dddd') },
];

test('Availability counts only selected observed heartbeats; a failure wins its time bin', () => {
  const summary = deck.availability({ period: 'week', monitors: ['a', 'b'] }, monitors);
  assert.equal(summary.percent, 90);
  assert.equal(summary.bars, 'ud??'.padEnd(24, '-'));
  assert.equal(summary.up, 90);
  assert.equal(summary.down, 10);
  assert.equal(summary.selected.length, 2);
});

test('Missing monitors stay unknown without switching to available monitors', () => {
  const absent = deck.availability({ monitors: ['b', 'gone'] }, monitors);
  assert.equal(absent.percent, null);
  assert.equal(absent.missing, 1);
  assert.equal(absent.bars, '-'.repeat(24));
  const partial = deck.availability({ monitors: ['a', 'gone'] }, monitors);
  assert.equal(partial.percent, 100);
  assert.equal(partial.bars, '??'.padEnd(24, '-'));
  assert.equal(deck.availability({}).percent, null);
});

test('Cluster averages only measured online nodes and never reports partial guest totals', () => {
  const nodes = [
    { online: true, cpu: 0, ram: 80, vms: 1, containers: 0 },
    { online: true, cpu: 30, ram: null, vms: 3, containers: null },
    { online: false, cpu: 60, ram: 1, vms: 0, containers: 3 },
    { online: null, cpu: 70, ram: 1, vms: 1, containers: 3 },
  ];
  assert.deepEqual(deck.clusterSummary(nodes), {
    online: 2,
    offline: 1,
    unknown: 1,
    cpu: 15,
    ram: 80,
    vms: null,
    containers: null,
  });
  assert.equal(deck.clusterSummary(nodes.slice(0, 2)).vms, 4);
  assert.equal(deck.clusterSummary(nodes.slice(0, 1)).containers, 0);
  assert.equal(deck.clusterSummary([]).vms, null);
  assert.equal(deck.clusterSummary(nodes.slice(2)).cpu, null);
});

test('Auto storage includes local first, custom storage keeps order, names and unavailable slots', () => {
  const metrics = { free: 0, total: 100 };
  const disks = ['a', 'b', 'c'].map((id) => ({ id, name: id.toUpperCase(), free: 149, total: 1000 }));
  assert.deepEqual(deck.driveReadings({ drives: [] }, metrics, disks), []);
  const auto = deck.driveReadings({}, metrics, disks);
  assert.deepEqual(
    auto.map((d) => d.id),
    ['local', 'a', 'b'],
  );
  assert.equal(auto[0].percent, 0);
  assert.ok(auto[0].low);
  const card = { drives: [{ id: 'c', label: 'Archive' }, { id: 'gone' }], threshold: 15 };
  const custom = deck.driveReadings(card, metrics, disks);
  assert.equal(custom[0].label, 'Archive');
  assert.equal(custom[0].name, 'C');
  assert.ok(custom[0].low);
  assert.equal(custom[1].percent, null);
  assert.equal(custom[1].low, false);
  assert.equal(deck.driveReadings({}, null, [])[0].percent, null);
  assert.equal(deck.driveReadings({}, { free: 1, total: 0 })[0].percent, null);
});
