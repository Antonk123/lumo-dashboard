// Keep Watchlist, the reviewed alert text and the widget on the same side of the limit.
export function storageSpace(free, total, limit) {
  const percent = (100 * free) / total;
  const low = percent < limit;
  const rounded = +percent.toFixed(2);
  const display = percent > 0 && rounded === 0 ? '<0.01%' :
    low && rounded === limit ? `<${limit}%` : `${rounded}%`;
  return { percent, low, display };
}
