import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import {
  Activity,
  ArrowDown,
  ArrowUp,
  ArrowUpRight,
  Boxes,
  ChartNoAxesCombined,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Clock3,
  Cloud,
  Disc3,
  Film,
  Folder,
  Globe,
  Grid2X2,
  HardDrive,
  Headphones,
  House,
  Image,
  LayoutGrid,
  List,
  LoaderCircle,
  LogOut,
  Monitor,
  Moon,
  Music,
  Pencil,
  Plus,
  Search,
  Server,
  Settings2,
  Star,
  Sun,
  Tv,
  UserPlus,
  Wifi,
  X,
} from 'lucide-react';
import {
  api,
  ApiError,
  capacity,
  matching,
  message,
  safeUrl,
  type Dashboard,
  type Entry,
  type Metrics,
  type Session,
  type User,
} from './model';
import './style.css';
import { Brand, brandIds, brandName, identify } from './library';
import { Discover, StatusMark, fresh, keyFor, suggested, type Feed } from './discover';
import { Compass } from 'lucide-react';

const icons = {
  globe: Globe,
  home: House,
  photos: Image,
  film: Film,
  server: Server,
  cloud: Cloud,
  files: Folder,
  network: Wifi,
  music: Music,
  audio: Headphones,
  monitor: Activity,
  media: Tv,
  graph: ChartNoAxesCombined,
  storage: HardDrive,
  box: Boxes,
  disc: Disc3,
};
const iconNames = Object.keys(icons);
const widgetNames: Record<string, string> = {
  apps: 'Apps',
  favorites: 'Favorites',
  system: 'Lumo',
  storage: 'Storage',
  clock: 'UTC clock',
  plex: 'Plex',
  ha: 'Home Assistant',
  unifi: 'UniFi',
};
const widgetIcons: Record<string, typeof Globe> = {
  apps: LayoutGrid,
  favorites: Star,
  system: Activity,
  storage: HardDrive,
  clock: Clock3,
  plex: Film,
  ha: House,
  unifi: Wifi,
};
const empty: Dashboard = { theme: 'dark', widgets: [], apps: [], favorites: [] };
const localTime = (now: Date, utc = false) =>
  new Intl.DateTimeFormat('en-GB', {
    hour: '2-digit',
    minute: '2-digit',
    hourCycle: 'h23',
    timeZone: utc ? 'UTC' : undefined,
  }).format(now);
const logo = <img className="logo" src="/fold-dark.svg" alt="Lumo" />;
function SymbolIcon({ icon }: { icon: string }) {
  if (brandName(icon)) return <Brand icon={icon} />;
  const Glyph = Object.hasOwn(icons, icon) ? icons[icon as keyof typeof icons] : Globe;
  return (
    <span className={'symbol color-' + (Math.max(0, iconNames.indexOf(icon)) % 8)}>
      <Glyph aria-hidden />
    </span>
  );
}
function Dialog({
  title,
  children,
  close,
  busy,
}: {
  title: string;
  children: ReactNode;
  close: () => void;
  busy: boolean;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const el = ref.current!;
    el.showModal();
    if (title !== 'Discover') el.querySelector<HTMLInputElement>('input')?.focus();
    return () => el.close();
  }, []);
  return (
    <dialog
      ref={ref}
      aria-labelledby="dialog-title"
      onCancel={(e) => {
        e.preventDefault();
        if (!busy) close();
      }}
      onClick={(e) => {
        if (!busy && e.target === ref.current) close();
      }}
    >
      <div className="sheet">
        <div className="between">
          <h2 id="dialog-title">{title}</h2>
          <button className="bare" aria-label="Close" onClick={close} disabled={busy}>
            <X />
          </button>
        </div>
        {children}
      </div>
    </dialog>
  );
}
function Credentials({ create = false }: { create?: boolean }) {
  return (
    <>
      <label>
        Username
        <input
          name="username"
          autoCapitalize="none"
          autoCorrect="off"
          required
          minLength={3}
          maxLength={32}
          pattern={String.raw`[A-Za-z0-9._\-]+`}
          autoComplete="username"
        />
      </label>
      <label>
        Password
        <input
          name="password"
          type="password"
          minLength={12}
          maxLength={128}
          required
          autoComplete={create ? 'new-password' : 'current-password'}
          placeholder={create ? 'At least 12 characters' : undefined}
        />
      </label>
    </>
  );
}
function Welcome({ setup, onDone }: { setup: boolean; onDone: (session: Session) => void }) {
  const [busy, setBusy] = useState(false),
    [error, setError] = useState('');
  async function submit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const fields = Object.fromEntries(new FormData(e.currentTarget));
    setBusy(true);
    setError('');
    try {
      onDone(await api<Session>(setup ? 'setup' : 'login', 'POST', fields));
    } catch (err) {
      setError(message(err));
    } finally {
      setBusy(false);
    }
  }
  return (
    <main className="welcome">
      <div className="welcome-photo" />
      <div className="intro">
        {logo}
        <div>
          <p className="eyebrow">{setup ? 'First launch' : 'Welcome back'}</p>
          <h1>{setup ? 'Make Lumo yours.' : 'Sign in to Lumo.'}</h1>
          <p>
            {setup
              ? 'Create the first administrator. Your apps and preferences stay on your server.'
              : 'Open your personal dashboard.'}
          </p>
        </div>
        <form onSubmit={submit}>
          {setup && (
            <>
              <label>
                Setup code
                <input
                  name="code"
                  required
                  maxLength={160}
                  autoComplete="off"
                  autoCapitalize="none"
                  spellCheck={false}
                />
              </label>
              <small>Use the one-time code from the setup-code file in your server’s data directory.</small>
            </>
          )}
          <Credentials create={setup} />
          {error && <p role="alert">{error}</p>}
          <button disabled={busy} className="primary">
            {setup ? 'Create account' : 'Sign in'}
            <ChevronRight />
          </button>
        </form>
      </div>
    </main>
  );
}
function Editor({
  initial,
  items,
  save,
  remove,
  busy,
}: {
  initial?: Entry;
  items: Entry[];
  save: (e: Entry) => void;
  remove: () => void;
  busy: boolean;
}) {
  const [manual, setManual] = useState(!!initial),
    [brandQuery, setBrandQuery] = useState('');
  const [icon, setIcon] = useState(initial?.icon || 'globe'),
    [error, setError] = useState(''),
    [deleting, setDeleting] = useState(false);
  function submit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const data = new FormData(e.currentTarget);
    const text = (k: string) => String(data.get(k) ?? '').trim();
    const url = safeUrl(text('url'));
    if (!url || !text('name') || !text('category'))
      return setError('Use a name, category and an HTTP or HTTPS address without credentials.');
    save({
      id: initial?.id ?? crypto.randomUUID(),
      name: text('name'),
      url,
      category: text('category'),
      description: text('description'),
      icon,
    });
  }
  if (deleting)
    return (
      <>
        <p>Remove {initial?.name} from your dashboard and favorites? The service itself will not change.</p>
        <div className="between">
          <button onClick={() => setDeleting(false)}>Cancel</button>
          <button className="danger" disabled={busy} onClick={remove}>
            Confirm deletion
          </button>
        </div>
      </>
    );
  return (
    <form onSubmit={submit}>
      <label>
        App name
        <input
          name="name"
          onChange={(e) => {
            if (!manual) setIcon(identify(e.target.value) || 'globe');
          }}
          defaultValue={initial?.name}
          maxLength={48}
          required
          placeholder="Photos"
        />
      </label>
      <label>
        URL
        <input
          name="url"
          type="url"
          defaultValue={initial?.url}
          autoComplete="off"
          autoCapitalize="none"
          maxLength={1024}
          required
          placeholder="https://photos.example.com"
        />
      </label>
      <label>
        Category
        <input
          list="categories"
          name="category"
          defaultValue={initial?.category || 'Home'}
          maxLength={36}
          required
        />
      </label>
      <datalist id="categories">
        {Array.from(
          new Set(['Home', 'Media', 'Network', 'System', 'Servers', ...items.map((a) => a.category)]),
        ).map((c) => (
          <option key={c} value={c} />
        ))}
      </datalist>
      <label>
        Description
        <input
          name="description"
          defaultValue={initial?.description}
          placeholder="Optional · useful for search"
          maxLength={100}
        />
      </label>
      <fieldset>
        <legend>Icon</legend>
        <div className="brand-search">
          <SymbolIcon icon={icon} />
          <input
            aria-label="Find logo"
            type="search"
            value={brandQuery}
            onChange={(e) => setBrandQuery(e.target.value)}
            placeholder="Find a logo, e.g. Plex"
          />
        </div>
        <div className="picker logos">
          {brandIds
            .filter((k) =>
              [brandName(k), k, k === 'brand-ubiquiti' ? 'UniFi' : '']
                .join(' ')
                .toLowerCase()
                .includes(brandQuery.toLowerCase()),
            )
            .map((k) => (
              <button
                type="button"
                title={brandName(k)}
                aria-label={'Logo ' + brandName(k)}
                key={k}
                aria-pressed={icon === k}
                onClick={() => {
                  setIcon(k);
                  setManual(true);
                }}
              >
                <SymbolIcon icon={k} />
              </button>
            ))}
        </div>
        <div className="picker">
          {iconNames.map((k) => (
            <button
              type="button"
              title={k}
              aria-label={'Icon ' + k}
              key={k}
              aria-pressed={icon === k}
              onClick={() => {
                setManual(true);
                setIcon(k);
              }}
            >
              <SymbolIcon icon={k} />
            </button>
          ))}
        </div>
      </fieldset>
      {error && <p role="alert">{error}</p>}
      <button className="primary" disabled={busy}>
        Save app
      </button>
      {initial && (
        <button type="button" className="danger" disabled={busy} onClick={() => setDeleting(true)}>
          Delete app
        </button>
      )}
    </form>
  );
}
function WidgetEditor({
  admin,
  active,
  save,
  busy,
}: {
  admin: boolean;
  active: string[];
  save: (widgets: string[]) => void;
  busy: boolean;
}) {
  const [keys, setKeys] = useState(active);
  function move(k: string, delta: number) {
    const a = keys.slice(),
      i = a.indexOf(k);
    a.splice(i, 1);
    a.splice(i + delta, 0, k);
    setKeys(a);
  }
  return (
    <>
      <p>Three cards per page. Storage stays in a separate row.</p>
      {[
        ...keys,
        ...Object.keys(widgetNames).filter(
          (k) => !keys.includes(k) && (admin || !['plex', 'ha', 'unifi'].includes(k)),
        ),
      ].map((k) => {
        const Mark = widgetIcons[k],
          on = keys.includes(k),
          label = widgetNames[k],
          i = keys.indexOf(k);
        return (
          <div key={k} className="wrow">
            <Mark />
            <b>{label}</b>
            {on && k !== 'storage' && (
              <>
                <button disabled={i === 0} aria-label={'Move up ' + label} onClick={() => move(k, -1)}>
                  <ArrowUp />
                </button>
                <button
                  disabled={i === keys.length - 1 || keys[i + 1] === 'storage'}
                  aria-label={'Move down ' + label}
                  onClick={() => move(k, 1)}
                >
                  <ArrowDown />
                </button>
              </>
            )}
            <button
              className={on ? 'chosen' : ''}
              aria-label={(on ? 'Remove ' : 'Add ') + label}
              onClick={() =>
                setKeys(
                  on
                    ? keys.filter((x) => x !== k)
                    : [...keys.filter((x) => x !== 'storage'), k, ...keys.filter((x) => x === 'storage')],
                )
              }
            >
              {on ? <Check /> : <Plus />}
            </button>
          </div>
        );
      })}
      <button className="primary full" disabled={busy} onClick={() => save(keys)}>
        Save widgets
      </button>
    </>
  );
}
function Cards({
  data,
  now,
  metrics,
  feed,
  act,
}: {
  data: Dashboard;
  now: Date;
  metrics: Metrics | null;
  feed: Feed | null;
  act: (k: string) => void;
}) {
  const [page, setPage] = useState(0),
    start = useRef<number | null>(null);
  const keys = data.widgets.filter((k) => k !== 'storage');
  const pages = Math.ceil(keys.length / 3);
  const current = Math.min(page, Math.max(0, pages - 1));
  const switchPage = (by: number) => setPage((current + pages + by) % pages);
  const categories = new Set(data.apps.map((a) => a.category)).size;
  const live = fresh(feed) ? feed?.metrics : undefined;
  const unavailable: [string, string, string] = [
    '—',
    '',
    feed?.state === 'stale' ? 'Data expired' : 'Unavailable',
  ];
  const values: Record<string, [string, string, string]> = {
    apps: [String(data.apps.length), 'saved', categories === 1 ? '1 category' : `${categories} categories`],
    favorites: [String(data.favorites.length), 'of 8', 'Pinned to home'],
    system: [metrics ? 'Online' : 'Unknown', '', metrics ? `v${metrics.version}` : 'Status unavailable'],
    plex:
      live?.streams != null
        ? [
            String(live.streams),
            live.streams === 1 ? 'stream' : 'streams',
            live.plays == null ? 'Active now' : `${live.plays} plays · 24h`,
          ]
        : unavailable,
    ha:
      live?.lights != null
        ? [
            String(live.lights),
            live.lights === 1 ? 'light on' : 'lights on',
            live.entities == null ? 'Home Assistant' : `${live.entities} entities`,
          ]
        : unavailable,
    unifi:
      live?.clients != null
        ? [
            String(live.clients),
            live.clients === 1 ? 'client' : 'clients',
            live.devices == null ? 'Connected' : `${live.devices} devices`,
          ]
        : unavailable,
    clock: [localTime(now, true), '', 'Universal time'],
  };
  const hasDisk = metrics?.free != null && metrics.total != null && metrics.total > 0;
  return (
    <>
      {keys.length > 0 && (
        <div
          className="cards"
          style={{ gridTemplateColumns: `repeat(${Math.min(3, keys.length - current * 3)},minmax(0,1fr))` }}
          onTouchStart={(e) => {
            start.current = e.touches[0].clientX;
          }}
          onTouchEnd={(e) => {
            const x = e.changedTouches[0].clientX;
            if (start.current != null && pages > 1 && Math.abs(start.current - x) > 45)
              switchPage(start.current > x ? 1 : -1);
            start.current = null;
          }}
        >
          {keys.slice(current * 3, current * 3 + 3).map((k) => {
            const Mark = widgetIcons[k],
              v = values[k];
            return (
              <button key={k} data-widget={k} className={'stat widget-' + k} onClick={() => act(k)}>
                <span>
                  <Mark />
                  {widgetNames[k]}
                </span>
                <strong>
                  {v[0]} <em>{v[1]}</em>
                </strong>
                <small>{v[2]}</small>
                {k === 'favorites' ? (
                  <div className="segments">
                    {Array.from({ length: 8 }, (_, i) => (
                      <i key={i} className={i < data.favorites.length ? 'filled' : ''} />
                    ))}
                  </div>
                ) : k === 'apps' ? (
                  <div className="miniapps">
                    {data.apps.slice(0, 8).map((a) => (
                      <SymbolIcon key={a.id} icon={a.icon} />
                    ))}
                  </div>
                ) : (
                  <div className="caption">
                    {k === 'system'
                      ? metrics?.revision.slice(0, 8)
                      : k === 'clock'
                        ? now.toLocaleDateString('en', { timeZone: 'UTC' })
                        : fresh(feed) && feed?.at
                          ? new Date(feed.at).toLocaleTimeString('en-GB', {
                              hour: '2-digit',
                              minute: '2-digit',
                            })
                          : 'No live data'}
                  </div>
                )}
              </button>
            );
          })}
        </div>
      )}
      {pages > 1 && (
        <div className="pager">
          <button aria-label="Previous widgets" onClick={() => switchPage(-1)}>
            <ChevronLeft />
          </button>
          {current + 1} of {pages}
          <button aria-label="Next widgets" onClick={() => switchPage(1)}>
            <ChevronRight />
          </button>
        </div>
      )}
      {data.widgets.includes('storage') && (
        <button data-widget="storage" className="storage" onClick={() => act('storage')}>
          <HardDrive />
          <b>Data volume</b>
          <div>
            {hasDisk ? (
              <>
                <span>
                  {capacity(metrics.free!)} free of {capacity(metrics.total!)}
                </span>
                <meter min={0} max={metrics.total!} value={metrics.free!} />
              </>
            ) : (
              <span>Storage unavailable</span>
            )}
          </div>
        </button>
      )}
      {data.widgets.includes('storage') &&
        fresh(feed) &&
        feed?.disks.map((d) => (
          <button key={d.name} data-disk={d.name} className="storage" onClick={() => act('storage')}>
            <HardDrive />
            <b>{d.name}</b>
            <div>
              <span>
                {capacity(d.free)} free of {capacity(d.total)}
              </span>
              <meter min={0} max={d.total} value={d.free} />
            </div>
          </button>
        ))}
    </>
  );
}
function Board({ user, signedOut }: { user: User; signedOut: () => void }) {
  const admin = user.role === 'admin';
  const tag = useRef(''),
    generation = useRef(0);
  const [feed, setFeed] = useState<Feed | null>(null),
    [loadError, setLoadError] = useState('');
  const [data, setData] = useState<Dashboard>(empty),
    [loaded, setLoaded] = useState(false),
    [busy, setBusy] = useState(false);
  const [error, setError] = useState(''),
    [panel, setPanel] = useState(''),
    [query, setQuery] = useState(''),
    [active, setActive] = useState<string | null>(null);
  const [editing, setEditing] = useState<Entry>(),
    [list, setList] = useState(false),
    [now, setNow] = useState(new Date()),
    [metrics, setMetrics] = useState<Metrics | null>(null);
  const [page, setPage] = useState('home'),
    [notice, setNotice] = useState('');
  async function reloadFeed() {
    if (!admin) return;
    const n = ++generation.current;
    try {
      const value = await api<Feed>('discovery');
      if (n === generation.current) setFeed(value);
    } catch (e) {
      if (n === generation.current) {
        setFeed(null);
        if (e instanceof ApiError && e.status === 401) signedOut();
      }
    }
  }
  function fail(err: unknown) {
    if (err instanceof ApiError && err.status === 401) signedOut();
    else setError(message(err));
  }
  useEffect(() => {
    let live = true;
    api<Dashboard>('dashboard?layout=2', 'GET', undefined, tag)
      .then((v) => {
        if (live) {
          setData(v);
          setLoaded(true);
        }
      })
      .catch((e) => {
        if (live) {
          if (e instanceof ApiError && e.status === 401) signedOut();
          else setLoadError(message(e));
        }
      });
    const refresh = () =>
      api<Metrics>('metrics')
        .then((m) => {
          if (live) setMetrics(m);
        })
        .catch((e) => {
          if (live) {
            setMetrics(null);
            if (e instanceof ApiError && e.status === 401) signedOut();
          }
        });
    const update = () => {
      if (!document.hidden) {
        setNow(new Date());
        void refresh();
        void reloadFeed();
      }
    };
    update();
    const tick = setInterval(() => setNow(new Date()), 15000);
    const timer = setInterval(update, 60000);
    document.addEventListener('visibilitychange', update);
    return () => {
      live = false;
      generation.current++;
      clearInterval(timer);
      clearInterval(tick);
      document.removeEventListener('visibilitychange', update);
    };
  }, []);
  useEffect(() => {
    const mq = matchMedia('(prefers-color-scheme: light)');
    const apply = () => {
      document.documentElement.dataset.theme =
        data.theme === 'system' ? (mq.matches ? 'light' : 'dark') : data.theme;
    };
    apply();
    mq.addEventListener('change', apply);
    return () => mq.removeEventListener('change', apply);
  }, [data.theme]);
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        if (!panel && !busy && loaded) show('Search');
      }
    };
    document.addEventListener('keydown', key);
    return () => document.removeEventListener('keydown', key);
  }, [panel, busy, loaded]);
  function show(k: string) {
    setError('');
    setQuery('');
    setNotice('');
    setPanel(k);
  }
  function edit(a?: Entry) {
    setEditing(a);
    show(a ? 'Edit app' : 'New app');
  }
  async function save(changes: Partial<Dashboard>, close = true) {
    if (busy) return;
    setBusy(true);
    setError('');
    try {
      const next = await api<Dashboard>('dashboard', 'PUT', { ...data, ...changes }, tag);
      setData(next);
      if (active && !next.apps.some((a) => a.category === active)) setActive(null);
      if (close) show('');
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  }
  function favorite(a: Entry) {
    const f = data.favorites;
    if (f.includes(a.id)) return save({ favorites: f.filter((x) => x !== a.id) }, false);
    if (f.length >= 8) return setError('Remove a favorite to make room for another.');
    return save({ favorites: [...f, a.id] }, false);
  }
  function go(k: string) {
    setPage(k);
    setActive(null);
    setError('');
    window.scrollTo(0, 0);
  }
  async function logout() {
    setBusy(true);
    try {
      await api('logout', 'POST', {});
      signedOut();
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  }
  async function create(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const fields = Object.fromEntries(new FormData(e.currentTarget));
    setBusy(true);
    try {
      await api('users', 'POST', fields);
      show('Account');
      setNotice('Account created. They can now sign in.');
    } catch (err) {
      fail(err);
    } finally {
      setBusy(false);
    }
  }
  const pins = data.favorites.map((id) => data.apps.find((a) => a.id === id)).filter((a): a is Entry => !!a);
  const groups = Array.from(new Set(data.apps.map((a) => a.category))).sort((a, b) => a.localeCompare(b));
  const entries =
    page === 'favorites' ? pins : data.apps.filter((a) => active === null || a.category === active);
  const waiting = suggested(feed, data.apps).length;
  const statusByUrl = new Map((fresh(feed) ? feed?.apps : [])?.map((x) => [keyFor(x.url), x.status]));
  const hit = matching(data.apps, query);
  const linkProps = (a: Entry) => ({
    href: safeUrl(a.url) ?? undefined,
    target: '_blank',
    rel: 'noopener noreferrer',
  });
  const errorBox = error && <p role="alert">{error}</p>;
  const searchButton = (
    <button className="search" onClick={() => show('Search')}>
      <Search />
      Search apps and services… <kbd>⌘ K</kbd>
    </button>
  );
  const home = page === 'home';
  return (
    <>
      <div className={'sky ' + (home ? '' : 'short')} />
      <main className="wrap">
        <header>
          <button className="brand" onClick={() => go('home')}>
            {logo}
          </button>
          {loaded && searchButton}
          <div className="actions">
            {loaded && (
              <button className="widgetBtn" onClick={() => show('Widgets')}>
                <Grid2X2 />
                Widgets
              </button>
            )}
            <button className="user" aria-label="Account" onClick={() => show('Account')}>
              <span>{user.username.slice(0, 2).toUpperCase()}</span>
              <b>{user.username}</b>
              <ChevronDown />
            </button>
          </div>
        </header>
        {!panel && errorBox}
        {!loaded ? (
          loadError ? (
            <>
              <p role="alert">{loadError}</p>
              <button onClick={() => location.reload()}>Reload</button>
            </>
          ) : (
            <LoaderCircle className="spin" />
          )
        ) : (
          <>
            {home && (
              <>
                <div className="clock">
                  <div>{localTime(now)}</div>
                  <p>{now.toLocaleDateString('en-GB', { weekday: 'long', day: 'numeric', month: 'long' })}</p>
                </div>
                <Cards
                  data={data}
                  now={now}
                  metrics={metrics}
                  feed={feed}
                  act={(k) =>
                    k === 'apps' || k === 'favorites' ? go(k) : show(k === 'clock' ? 'Widgets' : 'System')
                  }
                />
                {!!waiting && (
                  <button className="inbox" onClick={() => show('Discover')}>
                    <Compass />
                    <b>
                      {waiting} new {waiting === 1 ? 'app' : 'apps'}
                    </b>
                    <span>Review suggestions</span>
                    <ChevronRight />
                  </button>
                )}
                {!!pins.length && (
                  <section>
                    <div className="between">
                      <h2>Favorites</h2>
                      <button onClick={() => show('Favorites')}>
                        <Settings2 />
                        Edit
                      </button>
                    </div>
                    <div className="dock">
                      {pins.map((a) => (
                        <a key={a.id} {...linkProps(a)}>
                          <SymbolIcon icon={a.icon} />
                          <span>{a.name}</span>
                        </a>
                      ))}
                    </div>
                  </section>
                )}
              </>
            )}
            <section className="catalog">
              <div className="between">
                <h2>
                  {page === 'favorites' ? 'Favorites' : 'All apps'} <em>{entries.length}</em>
                </h2>
                <div className="controls">
                  <button className="discover-btn" aria-label="Discover" onClick={() => show('Discover')}>
                    <Compass />
                    <span>Discover</span>
                  </button>
                  <button
                    className="bare"
                    aria-label={list ? 'Grid view' : 'List view'}
                    onClick={() => setList(!list)}
                  >
                    {list ? <LayoutGrid /> : <List />}
                  </button>
                  <button className="add" onClick={() => edit()}>
                    <Plus />
                    Add app
                  </button>
                </div>
              </div>
              {page !== 'favorites' && groups.length > 0 && (
                <div className="filters">
                  {[null, ...groups].map((c) => (
                    <button
                      key={c === null ? 'all' : 'cat:' + c}
                      aria-pressed={active === c}
                      onClick={() => setActive(c)}
                    >
                      {c ?? 'All'}
                    </button>
                  ))}
                </div>
              )}
              {entries.length === 0 ? (
                <div className="empty">
                  <div className="stack">
                    <SymbolIcon icon="photos" />
                    <SymbolIcon icon="home" />
                    <SymbolIcon icon="film" />
                  </div>
                  <h3>{page === 'favorites' ? 'No favorites yet' : 'Add your first app'}</h3>
                  <p>
                    {page === 'favorites'
                      ? 'Use the star beside an app to pin it here.'
                      : 'Start with a service you use every day. Add its address, then pin it with the star.'}
                  </p>
                  <button className="primary" onClick={() => (page === 'favorites' ? go('apps') : edit())}>
                    {page === 'favorites' ? 'Browse apps' : 'Add a shortcut'}
                    <ChevronRight />
                  </button>
                </div>
              ) : (
                <div className={'grid ' + (list ? 'list' : '')}>
                  {entries.map((a) => (
                    <article key={a.id}>
                      <a {...linkProps(a)}>
                        <span className="marked">
                          <SymbolIcon icon={a.icon} />
                          {admin && <StatusMark status={statusByUrl.get(keyFor(a.url)) ?? 'unknown'} />}
                        </span>
                        <div>
                          <b>{a.name}</b>
                          <small>{a.description || new URL(a.url).hostname}</small>
                        </div>
                      </a>
                      <button
                        aria-label={(pins.includes(a) ? 'Unfavorite ' : 'Favorite ') + a.name}
                        disabled={busy}
                        className={pins.includes(a) ? 'starred' : ''}
                        onClick={() => favorite(a)}
                      >
                        <Star />
                      </button>
                      <button aria-label={'Edit ' + a.name} onClick={() => edit(a)}>
                        <Pencil />
                      </button>
                    </article>
                  ))}
                </div>
              )}
            </section>
          </>
        )}
        <footer>
          Lumo {metrics?.version} · {user.username}
        </footer>
      </main>
      <nav>
        {[
          ['home', 'Home', House],
          ['apps', 'Apps', LayoutGrid],
          ['favorites', 'Favorites', Star],
          ['search', 'Search', Search],
        ].map(([key, title, Icon]) => (
          <button
            key={String(key)}
            className={page === key ? 'on' : ''}
            onClick={() => (key === 'search' ? show('Search') : go(String(key)))}
          >
            <Icon />
            {String(title)}
          </button>
        ))}
      </nav>
      {panel && (
        <Dialog title={panel} busy={busy} close={() => show('')} key={panel}>
          {errorBox}
          {panel === 'Discover' && (
            <Discover
              admin={admin}
              feed={feed}
              existing={data.apps}
              busy={busy}
              save={(entries) => save({ apps: [...data.apps, ...entries] })}
              refresh={reloadFeed}
              Icon={SymbolIcon}
            />
          )}
          {panel === 'Search' && (
            <>
              <input
                aria-label="Search apps"
                placeholder="Name, category or description"
                type="search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Escape') {
                    e.preventDefault();
                    show('');
                  } else if (e.key === 'Enter' && hit.length)
                    e.currentTarget.parentElement?.querySelector('a')?.click();
                }}
              />
              {hit.length ? (
                hit.map((a) => (
                  <a className="result" {...linkProps(a)} key={a.id}>
                    <SymbolIcon icon={a.icon} />
                    <b>{a.name}</b>
                    <small>{a.category}</small>
                    <ArrowUpRight />
                  </a>
                ))
              ) : (
                <p>No matching apps.</p>
              )}
            </>
          )}
          {panel === 'Widgets' && (
            <WidgetEditor
              admin={admin}
              active={data.widgets}
              busy={busy}
              save={(widgets) => save({ widgets })}
            />
          )}
          {panel === 'Favorites' && (
            <>
              <p>Pin up to eight apps. Select them in the order you want.</p>
              {data.apps.map((a) => (
                <button
                  key={a.id}
                  className="result"
                  aria-pressed={pins.includes(a)}
                  disabled={busy}
                  onClick={() => favorite(a)}
                >
                  <SymbolIcon icon={a.icon} />
                  <b>{a.name}</b>
                  {pins.includes(a) ? <Check /> : <Plus />}
                </button>
              ))}
            </>
          )}
          {(panel === 'New app' || panel === 'Edit app') && (
            <Editor
              initial={editing}
              items={data.apps}
              busy={busy}
              save={(a) =>
                save({
                  apps: editing ? data.apps.map((x) => (x.id === editing.id ? a : x)) : [...data.apps, a],
                })
              }
              remove={() =>
                save({
                  apps: data.apps.filter((x) => x.id !== editing?.id),
                  favorites: data.favorites.filter((x) => x !== editing?.id),
                })
              }
            />
          )}
          {panel === 'Account' && (
            <>
              <p>
                Signed in as <b>{user.username}</b> · {user.role}
              </p>
              {notice && <p role="status">{notice}</p>}
              <div className="themes">
                {(['dark', 'light', 'system'] as const).map((t) => (
                  <button
                    key={t}
                    aria-pressed={data.theme === t}
                    disabled={busy || !loaded}
                    onClick={() => save({ theme: t }, false)}
                  >
                    {t === 'dark' ? <Moon /> : t === 'light' ? <Sun /> : <Monitor />}
                    {t[0].toUpperCase() + t.slice(1)}
                  </button>
                ))}
              </div>
              {user.role === 'admin' && (
                <button className="result" onClick={() => show('New user')}>
                  <UserPlus />
                  Create user
                </button>
              )}
              <button className="result" onClick={() => show('System')}>
                <Activity />
                System
              </button>
              <button className="result" onClick={logout} disabled={busy}>
                <LogOut />
                Sign out
              </button>
            </>
          )}
          {panel === 'New user' && (
            <form onSubmit={create}>
              <p>Create a standard account with its own private dashboard.</p>
              <Credentials create />
              <button disabled={busy} className="primary">
                Create user
              </button>
            </form>
          )}
          {panel === 'System' && (
            <>
              {admin && (
                <>
                  <p>
                    Collector:{' '}
                    {feed?.at
                      ? `${fresh(feed) ? 'Updated' : 'Stale'} · ${new Date(feed.at).toLocaleString()}`
                      : 'No feed'}
                  </p>
                  <p>
                    Plex counts sessions. Home Assistant counts light entities on. UniFi counts connected
                    clients. Storage is free space, not used space.
                  </p>
                  <p>
                    Green: HTTP response · Blue: sign-in required · Teal: container running · Red: not
                    responding or stopped · Gray: not checked.
                  </p>
                </>
              )}
              <p>Lumo {metrics?.version ?? '· Status unavailable'}</p>
              <p>Build: {metrics?.revision.slice(0, 12) ?? 'Unknown'}</p>
              <p>
                Data volume shows the filesystem backing Lumo. Additional volumes come from your operator.
              </p>
            </>
          )}
        </Dialog>
      )}
    </>
  );
}
function App() {
  const [session, setSession] = useState<Session | null>(null),
    [error, setError] = useState('');
  useEffect(() => {
    api<Session>('session')
      .then(setSession)
      .catch((e) => setError(message(e)));
  }, []);
  if (!session)
    return (
      <main className="loading">
        {logo}
        {error ? (
          <>
            <p role="alert">{error}</p>
            <button onClick={() => location.reload()}>Retry</button>
          </>
        ) : (
          <LoaderCircle className="spin" />
        )}
      </main>
    );
  if (!session.user) return <Welcome setup={session.needsSetup} onDone={setSession} />;
  return (
    <Board
      user={session.user}
      signedOut={() => {
        delete document.documentElement.dataset.theme;
        setSession({ needsSetup: false, user: null });
      }}
    />
  );
}
createRoot(document.getElementById('root')!).render(<App />);
if ('serviceWorker' in navigator) navigator.serviceWorker.register('/sw.js').catch(() => {});
