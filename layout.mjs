const baseTypes = new Set(['apps', 'favorites', 'system', 'storage', 'clock']);
export const isBase = (type) => baseTypes.has(type);
export const widgetIds = new Set([...baseTypes, 'plex', 'ha', 'unifi']);

export function memberCard(card) {
  return isBase(card.type) && !card.drives?.some((drive) => drive.id !== 'local');
}

const cardTypes = new Set([
  ...widgetIds,
  'uptime',
  'cluster',
  'wan',
  'dns',
  'containers',
  'download',
  'weather',
  'backup',
]);
const cardFields = [
  'id',
  'type',
  'size',
  'name',
  'drives',
  'threshold',
  'monitors',
  'period',
  'target',
  'metric',
];

export function validText(value, maxLength, optional = false) {
  return (
    typeof value === 'string' &&
    value.isWellFormed() &&
    [...value].length <= maxLength &&
    (optional || value.trim().length > 0)
  );
}

const validId = (id) => typeof id === 'string' && /^[A-Za-z0-9_-]{1,64}$/.test(id);
const onlyFields = (value, fields) =>
  value !== null &&
  typeof value === 'object' &&
  !Array.isArray(value) &&
  Object.keys(value).every((key) => fields.includes(key));

function distinctEntries(entries, max, valid) {
  return (
    Array.isArray(entries) &&
    entries.length <= max &&
    entries.every(valid) &&
    new Set(entries.map((entry) => entry.id)).size === entries.length
  );
}

function validDrive(drive) {
  return (
    onlyFields(drive, ['id', 'label']) &&
    validId(drive.id) &&
    (drive.label === undefined || validText(drive.label, 24))
  );
}

function validCard(card) {
  if (!onlyFields(card, cardFields)) return false;
  const { id, type, size, name, drives, threshold, monitors, period, target, metric } = card;
  return (
    validId(id) &&
    cardTypes.has(type) &&
    ['small', 'medium', 'large'].includes(size) &&
    (name === undefined || validText(name, 32)) &&
    (drives === undefined ||
      (type === 'storage' && distinctEntries(drives, 3, validDrive) && drives.length > 0)) &&
    (threshold === undefined || (type === 'storage' && [5, 10, 15, 20].includes(threshold))) &&
    (monitors === undefined ||
      (type === 'uptime' &&
        Array.isArray(monitors) &&
        monitors.length > 0 &&
        monitors.length <= 128 &&
        monitors.every(validId) &&
        new Set(monitors).size === monitors.length)) &&
    (period === undefined || (type === 'uptime' && ['day', 'week'].includes(period))) &&
    (target === undefined || (['cluster', 'ha'].includes(type) && validId(target))) &&
    (metric === undefined ||
      (type === 'plex' && ['streams', 'plays'].includes(metric)) ||
      (type === 'unifi' && ['clients', 'download'].includes(metric)))
  );
}

export function validCards(cards) {
  return distinctEntries(cards, 32, validCard);
}

export function validGroups(groups, apps) {
  const available = new Set(apps.map((app) => app.id));
  return distinctEntries(
    groups,
    32,
    (group) =>
      onlyFields(group, ['id', 'name', 'items']) &&
      validId(group.id) &&
      validText(group.name, 36) &&
      Array.isArray(group.items) &&
      group.items.length > 0 &&
      group.items.every((id) => available.delete(id)),
  );
}

export function project(cards) {
  return [...new Set(cards.map((card) => card.type).filter((type) => widgetIds.has(type)))];
}

// Old clients can remove apps without knowing about their group memberships.
export function reconcile(doc, saved, role) {
  // Compare against the effective v2 order: a rollback image can change either legacy table.
  const matches = saved && JSON.stringify(project(saved.cards)) === JSON.stringify(doc.widgets);
  const cards =
    matches && (role === 'admin' || saved.cards.every(memberCard))
      ? saved.cards
      : doc.widgets.map((type) => ({ id: type, type, size: 'medium' }));
  const ids = new Set(doc.apps.map((app) => app.id));
  const groups = (saved?.groups ?? [])
    .map((group) => ({ ...group, items: group.items.filter((id) => ids.has(id)) }))
    .filter((group) => group.items.length > 0);
  return { cards, groups };
}
