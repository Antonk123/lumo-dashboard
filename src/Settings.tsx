import { useRef, useState, type ReactNode } from 'react';
import { Activity, AppWindow, ChevronLeft, ChevronRight, CircleUserRound, Database, Grid2X2, Info, LogOut, Plus, Search, UserPlus } from 'lucide-react';
import type { Dashboard, Entry, User } from './model';
import type { Feed } from './discover';
import './settings.css';

const sections = [
  { id: 'apps', label: 'Apps & groups', description: 'Shortcuts, categories and favorites', Icon: AppWindow },
  { id: 'dashboard', label: 'Dashboard', description: 'Widget Studio and appearance', Icon: Grid2X2 },
  { id: 'watchlist', label: 'Watchlist', description: 'Checks shown in Needs attention', Icon: Activity },
  { id: 'sources', label: 'Sources', description: 'Discovery and telemetry status', Icon: Database },
  { id: 'account', label: 'Account', description: 'Profile and sign-in options', Icon: CircleUserRound },
] as const;
type Section = (typeof sections)[number]['id'];
type Props = {
  data: Dashboard; user: User; busy: boolean; feed: Feed | null; currentFeed: Feed | null; feedFailed: boolean;
  notice: string; appearance: ReactNode; renderApp: (entry: Entry) => ReactNode;
  newApp: () => void; newGroup: () => void; editGroup: (id: string) => void; openFavorites: () => void;
  openWidgets: () => void; openWatchlist: () => void; openDiscover: () => void; openSystem: () => void;
  cancelWatchlist: () => void; watchlistError: string;
  newUser: () => void; logout: () => void;
};

function SettingRow({ title, description, children }: { title: string; description: ReactNode; children?: ReactNode }) {
  return <div className="settings-row"><div><strong>{title}</strong><small>{description}</small></div>{children}</div>;
}

export function Settings(p: Props) {
  const [picked, setPicked] = useState<Section | null>(null);
  const [query, setQuery] = useState('');
  const [filter, setFilter] = useState('');
  const heading = useRef<HTMLHeadingElement>(null);
  const menuHeading = useRef<HTMLHeadingElement>(null);
  const id = picked ?? 'apps';
  const admin = p.user.role === 'admin';
  const available = sections.filter((s) => s.id !== 'watchlist' || admin);
  const section = available.find((s) => s.id === id) ?? available[0];
  const categories = [...new Set(p.data.apps.map((app) => app.category))].sort((a, b) => a.localeCompare(b));
  const search = query.trim().toLowerCase();
  const displayed = p.data.apps.filter((app) => (!filter || !categories.includes(filter) || app.category === filter) &&
    [app.name, app.category, app.url, app.description].some((value) => value.toLowerCase().includes(search)));
  const open = (next: Section | null) => {
    if (section.id === 'watchlist' && next !== 'watchlist') p.cancelWatchlist();
    setPicked(next);
    requestAnimationFrame(() => (next ? heading : menuHeading).current?.focus());
  };
  const at = p.feed?.at;
  const hasSnapshot = typeof at === 'number' && Number.isFinite(at);
  const qbit = p.currentFeed?.stats;
  const hasRate = typeof qbit?.downloadBps === 'number';
  const hasQueue = typeof qbit?.queued === 'number';
  const downloadState = !p.currentFeed ? 'Unavailable' : hasRate && hasQueue ? 'Connected' : hasRate || hasQueue ? 'Partial data' : 'Not connected';
  const downloadDescription = hasRate && hasQueue ? 'Aggregate download speed and queued downloads.'
    : hasRate ? 'Download speed only; queued downloads are unavailable.'
    : hasQueue ? 'Queued downloads only; download speed is unavailable.'
    : 'The shortcut and the Downloads data source are separate.';
  return (
    <div className="settings-page" data-detail={picked !== null}>
      <div className="settings-intro">
        <p>Your workspace</p><h1 id="settings-heading" ref={menuHeading} tabIndex={-1}>Settings</h1>
        <p>Manage your shortcuts, dashboard and data sources in one place.</p>
      </div>
      <div className="settings-layout">
        <div className="settings-rail" role="navigation" aria-label="Settings sections">
          {available.map(({ id: key, label, description, Icon }) => (
            <button type="button" className="settings-navitem" key={key} onClick={() => open(key)}
              aria-current={section.id === key ? 'page' : undefined}>
              <Icon aria-hidden="true"/><span><strong>{label}</strong><small>{description}</small></span><ChevronRight aria-hidden="true"/>
            </button>
          ))}
        </div>
        <div className="settings-detail">
          <button type="button" className="settings-mobile-back" onClick={() => open(null)}><ChevronLeft aria-hidden="true"/>All settings</button>
          <section className="settings-box" aria-labelledby="settings-title">
            <div className="settings-head"><div><h2 id="settings-title" ref={heading} tabIndex={-1}>{section.label}</h2><p>{section.description}</p></div>
              {section.id === 'apps' && <button className="primary" disabled={p.busy} onClick={p.newApp}><Plus aria-hidden="true"/>Add app</button>}
              {section.id === 'watchlist' && <button className="primary" aria-haspopup="dialog" disabled={p.busy} onClick={p.openWatchlist}>
                {p.watchlistError ? 'Retry watchlist' : 'Edit watchlist'}
              </button>}
            </div>
            {section.id === 'apps' && <>
              <div className="settings-filter">
                <label><Search aria-hidden="true"/><input aria-label="Find an app" placeholder="Find an app" value={query} onChange={(e) => setQuery(e.currentTarget.value)}/></label>
                <label><select aria-label="Category" value={categories.includes(filter) ? filter : ''} onChange={(e) => setFilter(e.currentTarget.value)}>
                  <option value="">All categories</option>{categories.map((category) => <option key={category}>{category}</option>)}
                </select></label>
              </div>
              <div className="settings-apps">
                {displayed.length ? displayed.map(p.renderApp) : <p>{p.data.apps.length ? 'No apps match your search.' : 'No apps yet. Add a shortcut to get started.'}</p>}
              </div>
              <div className="settings-rows">
                <SettingRow title="Groups" description={`${p.data.groups.length} shortcut ${p.data.groups.length === 1 ? 'group' : 'groups'}`}>
                  <button disabled={p.busy || !p.data.apps.length || p.data.groups.length >= 32} onClick={p.newGroup}>New group</button>
                </SettingRow>
                {p.data.groups.map((group) => <SettingRow key={group.id} title={group.name} description={`${group.items.length} ${group.items.length === 1 ? 'app' : 'apps'}`}>
                  <button aria-label={`Edit group ${group.name}`} disabled={p.busy} onClick={() => p.editGroup(group.id)}>Edit</button>
                </SettingRow>)}
                <SettingRow title="Favorites" description={`${p.data.favorites.length} of 8 pinned`}>
                  <button onClick={p.openFavorites} disabled={p.busy || !p.data.apps.length}>Edit favorites</button>
                </SettingRow>
              </div>
              <p className="settings-foot"><Info aria-hidden="true"/>These changes affect your Lumo shortcuts, not the services they open.</p>
            </>}
            {section.id === 'dashboard' && <div className="settings-rows">
              <SettingRow title="Widget Studio" description="Add, resize and arrange dashboard cards."><button aria-label="Open Widget Studio" disabled={p.busy} onClick={p.openWidgets}>Open</button></SettingRow>
              <div className="settings-theme"><strong>Appearance</strong><small>Applies to this profile.</small>{p.appearance}</div>
            </div>}
            {section.id === 'watchlist' && <div className="settings-rows">
              {p.watchlistError && <p className="settings-watchlist-error" role="alert">{p.watchlistError}</p>}
              <SettingRow title="Needs attention" description="Choose individual service, storage and backup checks. Send a check to Hermes from its status detail on Home."/>
            </div>}
            {section.id === 'sources' && <>
              <div className="settings-rows">
                <SettingRow title="Discovery" description={admin ? 'Review suggestions or import a Homepage file.' : 'Import shortcuts from a Homepage file.'}>
                  <button aria-label="Review Discovery" onClick={p.openDiscover} disabled={p.busy}>Review</button>
                </SettingRow>
                {admin && <>
                  <SettingRow title="Collector" description={p.feedFailed ? 'Could not read the collector feed.' : hasSnapshot ? `Last received ${new Date(at).toLocaleString()}` : 'No snapshot received.'}>
                    <span className="settings-state">{p.feedFailed ? 'Unavailable' : !hasSnapshot ? 'No snapshot' : p.currentFeed ? 'Fresh' : 'Stale'}</span>
                  </SettingRow>
                  <SettingRow title="Uptime Kuma" description="Service checks for Uptime and Watchlist."><span className="settings-state">{p.currentFeed?.monitors?.length ? 'Connected' : 'Unavailable'}</span></SettingRow>
                  <SettingRow title="qBittorrent" description={downloadDescription}>
                    <span className="settings-state">{downloadState}</span>
                  </SettingRow>
                </>}
                <SettingRow title="Lumo system" description="Version and app health information."><button disabled={p.busy} onClick={p.openSystem}>View</button></SettingRow>
              </div>
              <p className="settings-foot"><Info aria-hidden="true"/>Source access is managed outside Lumo.</p>
            </>}
            {section.id === 'account' && <div className="settings-rows">
              <SettingRow title={p.user.username} description={admin ? 'Owner' : 'Member'}/>
              {p.notice && <p role="status">{p.notice}</p>}
              {admin && <SettingRow title="Users" description="Create a standard account with its own private dashboard.">
                <button disabled={p.busy} onClick={p.newUser}><UserPlus aria-hidden="true"/>Create user</button>
              </SettingRow>}
              <SettingRow title="Session" description="End your current browser session."><button disabled={p.busy} onClick={p.logout}><LogOut aria-hidden="true"/>Sign out</button></SettingRow>
            </div>}
          </section>
        </div>
      </div>
    </div>
  );
}
