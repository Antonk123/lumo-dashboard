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
  ChevronRight,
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
  Settings as Gear,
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
import './groups.css';
import { Brand, brandIds, brandName, identify } from './library';
import { Discover, StatusMark, fresh, keyFor, suggested, type Feed } from './discover';
import { WidgetStudio } from './WidgetStudio';
import { WidgetDeck } from './WidgetDeck';
import { Attention } from './Attention';
import { GroupEditor } from './Groups';
import { Settings } from './Settings';
import { FolderPlus, Compass } from 'lucide-react';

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
const empty: Dashboard = { theme: 'dark', cards: [], groups: [], widgets: [], apps: [], favorites: [] };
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
    if (title !== 'Discover' && title !== 'Widgets') el.querySelector<HTMLInputElement>('input')?.focus();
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
      <div className={title === 'Search' || title === 'Favorites' ? 'sheet list-sheet' : 'sheet'}>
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
function FavoritePicker({ apps, pins, busy, toggle, reorder }: {
  apps: Entry[];
  pins: Entry[];
  busy: boolean;
  toggle: (app: Entry) => void;
  reorder: (ids: string[]) => void;
}) {
  const [filter, setFilter] = useState('');
  const list = useRef<HTMLDivElement>(null);
  const items = matching([...pins, ...apps.filter(a => !pins.includes(a))], filter);
  function move(index: number, by: number) {
    const ids = pins.map(a => a.id);
    ids.splice(index + by, 0, ...ids.splice(index, 1));
    reorder(ids);
  }
  return (
    <>
      <p aria-live="polite">{pins.length} of 8 pinned · Changes save immediately.</p>
      <input type="search" aria-label="Search favorites and apps" placeholder="Search favorites and apps"
        value={filter} onChange={event => {
          setFilter(event.target.value);
          list.current?.scrollTo(0, 0);
        }} />
      <div className="sheet-results" ref={list} aria-busy={busy}>
        {items.map(a => {
          const index = pins.indexOf(a);
          const pinned = index >= 0;
          return (
            <div className="favorite-row" key={a.id}>
              <button className="result" aria-pressed={pinned} aria-disabled={busy} onClick={() => !busy && toggle(a)}>
                {pinned && <span className="pin-number">{index + 1}</span>}
                <SymbolIcon icon={a.icon} />
                <b>{a.name}</b>
                {pinned ? <Check /> : <Plus />}
              </button>
              {pinned && <>
                <button className="bare" aria-label={'Move ' + a.name + ' up'} disabled={!index}
                  aria-disabled={busy || !index} onClick={() => !busy && move(index, -1)}><ArrowUp /></button>
                <button className="bare" aria-label={'Move ' + a.name + ' down'} disabled={index === pins.length - 1}
                  aria-disabled={busy || index === pins.length - 1} onClick={() => !busy && move(index, 1)}><ArrowDown /></button>
              </>}
            </div>
          );
        })}
        {!items.length && <p>{apps.length ? 'No matching apps.' : 'Add an app before choosing favorites.'}</p>}
      </div>
    </>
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
  const cancelDelete = useRef<HTMLButtonElement>(null);
  const startDelete = useRef<HTMLButtonElement>(null);
  useEffect(() => { if (deleting) cancelDelete.current?.focus(); }, [deleting]);
  return (
    <>
      {deleting && <>
        <p>Remove {initial?.name} from your dashboard and favorites? The service itself will not change.</p>
        <div className="between">
          <button ref={cancelDelete} disabled={busy} onClick={() => { setDeleting(false); requestAnimationFrame(() => startDelete.current?.focus()); }}>Cancel</button>
          <button className="danger" disabled={busy} onClick={remove}>Confirm deletion</button>
        </div>
      </>}
    <form onSubmit={submit} hidden={deleting} style={deleting ? { display: 'none' } : undefined}>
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
        <button ref={startDelete} type="button" className="danger" disabled={busy} onClick={() => setDeleting(true)}>
          Delete app
        </button>
      )}
    </form></>
  );
}
function Board({ user, signedOut }: { user: User; signedOut: () => void }) {
  const admin = user.role === 'admin';
  const tag = useRef(''),
    sample = useRef(0),
    feedGeneration = useRef(0);
  const [loadError, setLoadError] = useState('');
  const [feedRequest, setFeedRequest] = useState({
    snapshot: null as Feed | null,
    generation: 0,
    pending: true,
    failed: false,
  });
  // Only Discover keeps the review snapshot when the feed request fails.
  const feed = feedRequest.failed ? null : feedRequest.snapshot;
  const [data, setData] = useState<Dashboard>(empty),
    [loaded, setLoaded] = useState(false),
    [busy, setBusy] = useState(false);
  const [error, setError] = useState(''),
    [panel, setPanel] = useState(''),
    [query, setQuery] = useState(''),
    [active, setActive] = useState<string | null>(null);
  const [cardId, setCardId] = useState<string>();
  const [groupId, setGroupId] = useState('');
  const [editing, setEditing] = useState<Entry>(),
    [list, setList] = useState(false),
    [now, setNow] = useState(new Date()),
    [metrics, setMetrics] = useState<Metrics | null>(null);
  const [page, setPage] = useState('home'),
    [notice, setNotice] = useState('');
  const [watchlistError, setWatchlistError] = useState('');
  const [settingsVisit, setSettingsVisit] = useState(0);
  const [settingsRequest, setSettingsRequest] = useState(0);
  const settingsRequestSequence = useRef(0);
  async function reloadFeed() {
    if (!admin) return;
    const n = ++feedGeneration.current;
    setFeedRequest((previous) => ({ ...previous, generation: n, pending: true }));
    try {
      const value = await api<Feed>('discovery');
      if (value.state === 'invalid') throw new Error('Invalid discovery feed');
      if (n === feedGeneration.current) {
        setFeedRequest({ snapshot: value, generation: n, pending: false, failed: false });
      }
    } catch (e) {
      if (n === feedGeneration.current) {
        setFeedRequest((previous) => ({ ...previous, pending: false, failed: true }));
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
    api<Dashboard>('dashboard?layout=3', 'GET', undefined, tag)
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
    const refresh = () => {
      const current = ++sample.current;
      return api<Metrics>('metrics')
        .then((m) => {
          if (live && current === sample.current) setMetrics(m);
        })
        .catch((e) => {
          if (live && current === sample.current) {
            setMetrics(null);
            if (e instanceof ApiError && e.status === 401) signedOut();
          }
        });
    };
    const update = () => {
      if (!document.hidden) {
        setNow(new Date());
        void refresh();
        void reloadFeed();
      }
    };
    // A background-opened board still needs an initial sample. Only pause subsequent polling.
    void refresh();
    void reloadFeed();
    const tick = setInterval(() => setNow(new Date()), 15000);
    const timer = setInterval(update, 60000);
    document.addEventListener('visibilitychange', update);
    return () => {
      live = false;
      feedGeneration.current++;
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
        if (!panel && !busy && loaded && !document.querySelector('dialog[open]')) show('Search');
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
    setCardId(undefined);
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
      const next = await api<Dashboard>('dashboard?layout=3', 'PUT', { ...data, ...changes }, tag);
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
    if (k === 'settings') {
      setSettingsVisit((visit) => visit + 1);
      setSettingsRequest(0);
      requestAnimationFrame(() => document.getElementById('settings-heading')?.focus({ preventScroll: true }));
    }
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
      show(page === 'settings' ? '' : 'Account');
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
  const byId = new Map(data.apps.map((a) => [a.id, a]));
  const selected = data.groups.find((g) => g.id === groupId);
  const inFolders = new Set(data.groups.flatMap((g) => g.items));
  const inOverview = active === null && page !== 'favorites';
  const singles = inOverview ? entries.filter((a) => !inFolders.has(a.id)) : entries;
  const memberApps = (ids: string[]) => ids.map((id) => byId.get(id)).filter((a): a is Entry => !!a);
  function folder(id: string) {
    setGroupId(id);
    show('App group');
  }
  const freshFeed = admin && fresh(feed) ? feed : null;
  const deck = (cards: Dashboard['cards']) => (
    <WidgetDeck
      data={data}
      cards={cards}
      now={now}
      metrics={metrics}
      feed={freshFeed}
      admin={admin}
      busy={busy}
      navigate={go}
      configure={(id) => {
        show('Widgets');
        setCardId(id);
      }}
      discover={() => show('Discover')}
      favorite={(id) => {
        const app = byId.get(id);
        if (app) void favorite(app);
      }}
    />
  );
  const waiting = suggested(feed, data.apps).length;
  const statusByUrl = new Map((fresh(feed) ? feed?.apps : [])?.map((x) => [keyFor(x.url), x.status]));
  const groupHits = query.trim()
    ? data.groups.filter((g) => g.name.toLowerCase().includes(query.trim().toLowerCase()))
    : [];
  const hit = matching(data.apps, query);
  const linkProps = (a: Entry) => ({
    href: safeUrl(a.url) ?? undefined,
    target: '_blank',
    rel: 'noopener noreferrer',
  });
  const errorBox = error && <p role="alert">{error}</p>;
  const appearance = (
    <div className="themes">
      {(['dark', 'light', 'system'] as const).map((t) => (
        <button key={t} aria-pressed={data.theme === t} disabled={busy || !loaded} onClick={() => save({ theme: t }, false)}>
          {t === 'dark' ? <Moon /> : t === 'light' ? <Sun /> : <Monitor />}
          {t[0].toUpperCase() + t.slice(1)}
        </button>
      ))}
    </div>
  );
  const searchButton = (
    <button className="search" onClick={() => show('Search')}>
      <Search />
      <span>Search apps and services…</span> <kbd>⌘ K</kbd>
    </button>
  );
  const appRow = (a: Entry) => (
    <article key={a.id}>
      <a {...linkProps(a)}>
        <SymbolIcon icon={a.icon} />
        <div>
          <b>{a.name}</b>
          <small>{a.description || new URL(a.url).hostname}</small>
          {admin && <StatusMark showLabel status={statusByUrl.get(keyFor(a.url)) ?? 'unknown'} />}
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
  );
  const home = page === 'home';
  const settings = page === 'settings';
  return (
    <>
      <div className={'sky ' + (home ? '' : 'short')} />
      <main className="wrap">
        {!settings && <h1 className="visually-hidden">{home ? 'Dashboard' : page === 'favorites' ? 'Favorites' : 'All apps'}</h1>}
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
            {loaded && <button className="settings-trigger" aria-label="Settings" aria-current={settings ? 'page' : undefined} onClick={() => go('settings')}>
              <Gear aria-hidden="true" /><span>Settings</span>
            </button>}
            <button className="user" aria-label="Account" aria-description={user.username} onClick={() => show('Account')}>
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
        ) : <>
          {admin && (home || settings) && <div className={'attention-host' + (settings ? ' settings-attention' : '')}>
            <Attention active={!panel} settingsRequest={settings ? settingsRequest : 0} onInitialLoadError={setWatchlistError} />
          </div>}
          {settings ? (
            <Settings key={settingsVisit} data={data} user={user} busy={busy} feed={feed} currentFeed={freshFeed} feedFailed={feedRequest.failed} notice={notice}
              appearance={appearance} renderApp={(a) => (
                <div className="settings-app" key={a.id}>
                  <div className="settings-app-summary"><SymbolIcon icon={a.icon} /><div>
                    <strong>{a.name}</strong><small>{new URL(a.url).hostname} · {a.category}</small>
                  </div></div>
                  <button className={'bare ' + (pins.includes(a) ? 'starred' : '')} aria-label={(pins.includes(a) ? 'Unfavorite ' : 'Favorite ') + a.name}
                    aria-pressed={pins.includes(a)} disabled={busy} onClick={() => favorite(a)}><Star aria-hidden="true" /></button>
                  <button aria-label={'Edit ' + a.name} disabled={busy} onClick={() => edit(a)}>Edit</button>
                </div>
              )}
              newApp={() => edit()}
              newGroup={() => { setGroupId(''); show('New group'); }}
              editGroup={(id) => { setGroupId(id); show('Edit group'); }}
              openFavorites={() => show('Favorites')} openWidgets={() => show('Widgets')}
              openWatchlist={() => setSettingsRequest(++settingsRequestSequence.current)}
              cancelWatchlist={() => setSettingsRequest(0)}
              watchlistError={watchlistError}
              openDiscover={() => show('Discover')} openSystem={() => show('System')}
              newUser={() => show('New user')} logout={logout} />
          ) : (
          <>
            {home && (
              <>
                <div className="clock">
                  <div>{localTime(now)}</div>
                  <p>{now.toLocaleDateString('en-GB', { weekday: 'long', day: 'numeric', month: 'long' })}</p>
                </div>
                {deck(data.cards)}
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
                  {page !== 'favorites' && data.apps.length > 0 && data.groups.length < 32 && (
                    <button
                      className="groupAdd"
                      aria-label="New group"
                      title="New group"
                      onClick={() => {
                        setGroupId('');
                        show('New group');
                      }}
                    >
                      <FolderPlus />
                      <span>Group</span>
                    </button>
                  )}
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
                  <button className="add" aria-label="Add app" onClick={() => edit()}>
                    <Plus />
                    <span>Add app</span>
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
                  {inOverview &&
                    data.groups.map((g) => (
                      <button
                        key={g.id}
                        className="appGroup"
                        aria-label={'Open group ' + g.name}
                        onClick={() => folder(g.id)}
                      >
                        <span className="groupMosaic">
                          {memberApps(g.items)
                            .slice(0, 4)
                            .map((a) => (
                              <SymbolIcon key={a.id} icon={a.icon} />
                            ))}
                        </span>
                        <span>
                          <b>{g.name}</b>
                          <small>
                            {g.items.length} {g.items.length === 1 ? 'app' : 'apps'}
                          </small>
                        </span>
                        <ChevronRight />
                      </button>
                    ))}
                  {singles.map(appRow)}
                </div>
              )}
            </section>
          </>
          )}
        </>}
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
              feed={feedRequest.snapshot}
              refreshState={feedRequest.pending ? 'pending' : feedRequest.failed ? 'failed' : 'ready'}
              existing={data.apps}
              busy={busy}
              save={(entries, fromSuggestions) => {
                // A refresh may have started before React committed the pending UI.
                if (
                  fromSuggestions &&
                  (feedRequest.pending || feedRequest.failed || feedRequest.generation !== feedGeneration.current)
                ) {
                  return;
                }
                void save({ apps: [...data.apps, ...entries] });
              }}
              refresh={reloadFeed}
              Icon={SymbolIcon}
            />
          )}
          {panel === 'App group' && selected && (
            <>
              <div className="between folderTitle">
                <h3>{selected.name}</h3>
                <button onClick={() => show('Edit group')} disabled={busy}>
                  <Settings2 />
                  Edit group
                </button>
              </div>
              <div className="folderEntries">{memberApps(selected.items).map(appRow)}</div>
            </>
          )}
          {(panel === 'New group' || panel === 'Edit group') && (
            <GroupEditor data={data} busy={busy} group={selected} save={(groups) => save({ groups })} />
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
                  } else if (e.key === 'Enter' && !e.nativeEvent.isComposing) {
                    e.preventDefault();
                    e.currentTarget.parentElement?.querySelector<HTMLElement>('.result')?.click();
                  }
                }}
              />
              <div className="sheet-results" key={query}>
                {groupHits.map((g) => (
                  <button key={g.id} className="result" onClick={() => folder(g.id)}>
                    <Folder />
                    <b>{g.name}</b>
                    <small>Group</small>
                    <ChevronRight />
                  </button>
                ))}
                {hit.length
                  ? hit.map((a) => (
                      <a className="result" {...linkProps(a)} key={a.id}>
                        <SymbolIcon icon={a.icon} />
                        <b>{a.name}</b>
                        <small>{a.category}</small>
                        <ArrowUpRight />
                      </a>
                    ))
                  : !groupHits.length && <p>No matching apps.</p>}
              </div>
            </>
          )}
          {panel === 'Widgets' && (
            <WidgetStudio
              cards={data.cards}
              feed={freshFeed}
              metrics={metrics}
              admin={admin}
              busy={busy}
              preview={(card) => deck([card])}
              initialId={cardId}
              close={() => show('')}
              save={(cards) => save({ cards })}
            />
          )}
          {panel === 'Favorites' && (
            <FavoritePicker apps={data.apps} pins={pins} busy={busy} toggle={favorite}
              reorder={favorites => void save({ favorites }, false)} />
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
                  groups: data.groups
                    .map((g) => ({ ...g, items: g.items.filter((id) => id !== editing?.id) }))
                    .filter((g) => g.items.length > 0),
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
              {appearance}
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
