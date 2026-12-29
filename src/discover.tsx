import { useState, type ComponentType } from 'react';
import { Check, FileUp, Search, RefreshCw, Plus } from 'lucide-react';
import { identify } from './library';
import { type Entry, safeUrl } from './model';
import './discover.css';
export type Status = 'up' | 'protected' | 'running' | 'down' | 'stopped' | 'unknown';
type Candidate = { name: string; url: string; category: string; sources: string[]; status: Status };
import type { Extras, Drive } from './studio';
export type Feed = Extras & {
  at: number | null;
  state: 'fresh' | 'missing' | 'invalid' | 'stale';
  apps: Candidate[];
  metrics: {
    streams?: number;
    plays?: number;
    lights?: number;
    entities?: number;
    clients?: number;
    devices?: number;
    version?: string;
  };
  disks: Required<Drive>[];
  sources: string[];
};
export const keyFor = (url: string) => (safeUrl(url) ?? '').replace(/\/$/, '');
export const fresh = (feed: Feed | null) =>
  !!feed?.at && feed.state === 'fresh' && Date.now() - feed.at <= 300000;
const description: Record<Status, string> = {
  up: 'Responding',
  down: 'Not responding',
  protected: 'Sign-in required',
  running: 'Container running',
  stopped: 'Container stopped',
  unknown: 'Not checked',
};
export function StatusMark({ status, showLabel = false }: { status: Status; showLabel?: boolean }) {
  if (showLabel) return <small className="app-status">
    <span className="signal" data-status={status} aria-hidden="true" />{description[status]}
  </small>;
  return (
    <span
      className="signal"
      data-status={status}
      aria-label={description[status]}
      title={description[status]}
      role="img"
    />
  );
}
export function suggested(feed: Feed | null, existing: Entry[]) {
  const known = new Set(existing.map((a) => keyFor(a.url)));
  return (feed?.apps ?? []).filter((a) => !known.has(keyFor(a.url)));
}
const sourceName = (source: string) =>
  source === 'Proxy' ? 'NPM' : source === 'Homepage' ? 'Homepage links' : source;

function homepageRows(root: unknown) {
  const apps: Candidate[] = [];
  const walk = (groups: unknown, category: string, depth: number) => {
    if (!Array.isArray(groups) || depth > 6) return;
    for (const row of groups) {
      if (!row || typeof row !== 'object' || Array.isArray(row)) continue;
      for (const [name, body] of Object.entries(row)) {
        if (Array.isArray(body)) {
          walk(body, name, depth + 1);
          continue;
        }
        if (!body || typeof body !== 'object' || !Object.hasOwn(body, 'href')) continue;
        const raw = (body as { href: unknown }).href;
        if (
          typeof raw !== 'string' ||
          raw.length > 1024 ||
          !/^https?:\/\/[^/?#@]+(?:\/|$)/i.test(raw) ||
          /[?#\\\s{}]/.test(raw)
        )
          continue;
        const url = safeUrl(raw);
        if (
          !url ||
          !name.trim() ||
          name.length > 48 ||
          !category.trim() ||
          category.length > 36 ||
          apps.length >= 500
        )
          continue;
        apps.push({
          name: name.trim(),
          url,
          category: category.trim(),
          sources: ['Homepage'],
          status: 'unknown',
        });
      }
    }
  };
  walk(root, 'Imported', 0);
  return apps;
}
export function Discover({
  feed,
  existing,
  busy,
  admin,
  save,
  Icon,
  refresh,
  refreshState,
}: {
  feed: Feed | null;
  existing: Entry[];
  busy: boolean;
  admin: boolean;
  save: (entries: Entry[], fromSuggestions: boolean) => void;
  Icon: ComponentType<{ icon: string }>;
  refresh: () => void;
  refreshState: 'pending' | 'failed' | 'ready';
}) {
  const [tab, setTab] = useState(admin ? 'Suggested' : 'Homepage');
  const [files, setFiles] = useState<Candidate[]>([]),
    [message, setMessage] = useState(''),
    [loading, setLoading] = useState(false);
  const [query, setQuery] = useState(''),
    [filter, setFilter] = useState('All');
  const [selected, setSelected] = useState<Map<string, Candidate>>(new Map());
  const confirmed = refreshState === 'ready';
  const currentFeed = confirmed && fresh(feed);
  const feedLabel = confirmed ? (currentFeed ? 'Updated' : 'Stale') : 'Last confirmed';
  const reviewLocked = busy || loading || (tab === 'Suggested' && !confirmed);
  const known = new Set(existing.map((a) => keyFor(a.url)));
  const pool = tab === 'Homepage' ? files : (feed?.apps ?? []);
  const unique = new Map<string, Candidate>();
  for (const a of pool) {
    const k = keyFor(a.url);
    if (k && !known.has(k) && !unique.has(k)) unique.set(k, a);
  }
  const reviewed = new Map<string, Candidate>();
  for (const [k, before] of selected) {
    const current = unique.get(k);
    if (
      current &&
      current.url === before.url &&
      current.name === before.name &&
      current.category === before.category
    ) {
      reviewed.set(k, current);
    }
  }
  // Forget vanished or changed shortcuts; matching URLs alone do not preserve review.
  if (reviewed.size !== selected.size) setSelected(reviewed);
  const chosen = Array.from(reviewed.values());
  const all = Array.from(unique.values());
  const sources = ['All', ...new Set(all.flatMap((a) => a.sources))];
  const source = sources.includes(filter) ? filter : 'All';
  if (source !== filter) setFilter(source);
  const search = query.trim().toLowerCase();
  const matches = (a: Candidate) =>
    (source === 'All' || a.sources.includes(source)) &&
    [a.name, a.category, a.url].join(' ').toLowerCase().includes(search);
  const filtered = all.filter(matches);
  const outsideFilter = chosen.filter((a) => !matches(a));
  const rows = [...outsideFilter, ...filtered];
  function toggle(a: Candidate) {
    const next = new Map(reviewed);
    const k = keyFor(a.url);
    if (next.has(k)) next.delete(k);
    else next.set(k, a);
    setSelected(next);
  }
  async function load(file: File) {
    setFiles([]);
    setMessage('');
    setQuery('');
    setSelected(new Map());
    setLoading(true);
    try {
      if (file.size > 512 * 1024) throw Error();
      const { parse } = await import('yaml');
      const list = homepageRows(
        parse(await file.text(), {
          schema: 'core',
          maxAliasCount: 0,
          logLevel: 'error',
          prettyErrors: false,
        }),
      );
      setFiles(list);
      if (!list.length) setMessage('No importable links found. Check the file format and links.');
    } catch {
      setMessage('Could not read this file. Use services.yaml under 512 KB without aliases.');
    } finally {
      setLoading(false);
    }
  }
  function add() {
    if (reviewLocked || !chosen.length) return;
    save(
      chosen.map((a) => ({
        name: a.name,
        category: a.category,
        url: a.url,
        icon: identify(a.name) || 'globe',
        description: '',
        id: crypto.randomUUID(),
      })),
      tab === 'Suggested',
    );
  }
  return (
    <div className="discover">
      {admin && (
        <div className="tabs">
          {['Suggested', 'Homepage'].map((t) => (
            <button
              key={t}
              disabled={loading || busy}
              aria-pressed={tab === t}
              onClick={() => {
                if (tab === t) return;
                setTab(t);
                setSelected(new Map());
                setQuery('');
                setFilter('All');
              }}
            >
              {t === 'Homepage' ? 'Import Homepage' : t}
            </button>
          ))}
        </div>
      )}
      {tab === 'Homepage' ? (
        <>
          <p>
            Choose your Homepage services.yaml. Parsing stays in this browser. Widgets, credentials, query
            strings and fragments are excluded. Review each address before adding it.
          </p>
          <label className="file">
            <FileUp />
            Choose services.yaml
            <input
              aria-label="Homepage file"
              type="file"
              accept=".yaml,.yml"
              disabled={busy || loading}
              onChange={(e) => {
                const f = e.currentTarget.files?.[0];
                e.currentTarget.value = '';
                if (f) void load(f);
              }}
            />
          </label>
          <small role="status">
            {loading ? 'Reading file…' : message || (files.length > 0 && (
              all.length
                ? `${all.length} new ${all.length === 1 ? 'link' : 'links'}. Existing URLs and duplicates are hidden.`
                : 'All importable links are already on your dashboard.'
            ))}
          </small>
        </>
      ) : (
        <>
          <div className="feed-info">
            <div>
              <b>
                {all.length} new {all.length === 1 ? 'app' : 'apps'}
              </b>
              <small>
                {feed?.at
                  ? `${feedLabel} · ${new Date(feed.at).toLocaleTimeString('en-GB')}`
                  : (confirmed ? 'No connected feed' : 'No confirmed suggestions')}
              </small>
            </div>
            <button
              aria-label={refreshState === 'failed' ? 'Retry suggestions' : 'Refresh suggestions'}
              disabled={refreshState === 'pending' || loading || busy}
              onClick={refresh}
            >
              <RefreshCw className={refreshState === 'pending' ? 'spin' : ''} />
              {refreshState === 'failed' && 'Retry'}
            </button>
          </div>
          {refreshState === 'pending' ? (
            <p role="status">Refreshing suggestions…</p>
          ) : refreshState === 'failed' ? (
            <p role="alert">Could not refresh suggestions. Retry before adding suggested apps.</p>
          ) : !feed?.at ? (
            <p>Connect an operator feed or import a Homepage file. Nothing is scanned from your browser.</p>
          ) : !all.length ? (
            <p>All caught up. New services will appear here.</p>
          ) : (
            <p>Only selected shortcuts will be added to your dashboard.</p>
          )}
          {all.length > 0 && (
            <div className="source-filter">
              {sources.map((s) => (
                <button
                  aria-label={'Filter: ' + sourceName(s)}
                  key={s}
                  onClick={() => setFilter(s)}
                  aria-pressed={source === s}
                >
                  {sourceName(s)}
                </button>
              ))}
            </div>
          )}
        </>
      )}
      {all.length > 0 && (
        <div className="find">
          <Search />
          <input
            aria-label="Filter suggestions"
            placeholder="Filter by app or address"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
      )}
      {outsideFilter.length > 0 && <p>Selected apps outside the filter are still included.</p>}
      <div className="candidates">
        {rows.map((a) => {
          const on = reviewed.has(keyFor(a.url));
          const flag = tab === 'Suggested' && currentFeed ? a.status : 'unknown';
          return (
            <button
              key={a.url}
              type="button"
              className="candidate"
              aria-label={'Select ' + a.name}
              aria-description={[a.category, a.url, description[flag], ...a.sources].join(' · ')}
              aria-pressed={on}
              disabled={reviewLocked}
              onClick={() => toggle(a)}
            >
              <Icon icon={identify(a.name) || 'globe'} />
              <span className="details">
                <b>{a.name}</b>
                <small>{a.url}</small>
                <small>
                  <StatusMark status={flag} />
                  {description[flag]} · {a.sources.join(' + ')}
                </small>
              </span>
              <span className="pick">{on ? <Check /> : <Plus />}</span>
            </button>
          );
        })}
        {!!all.length && !filtered.length && <p>No results. Try a different filter.</p>}
      </div>
      {all.length > 0 && (
        <div className="selection">
          <button disabled={busy || !chosen.length} onClick={() => setSelected(new Map())}>
            Clear
          </button>
          <button className="primary" disabled={reviewLocked || !chosen.length} onClick={add}>
            Add {chosen.length} {chosen.length === 1 ? 'app' : 'apps'}
          </button>
        </div>
      )}
    </div>
  );
}
