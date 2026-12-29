import { useState, type ReactNode } from 'react';
import {
  Activity,
  ArrowDown,
  ArrowDownToLine,
  ArrowUp,
  Boxes,
  Check,
  Clock3,
  CloudSun,
  Database,
  Globe,
  HardDrive,
  Layers,
  LayoutGrid,
  Minus,
  Play,
  Plus,
  Server,
  Settings2,
  ShieldCheck,
  Star,
  Thermometer,
  Wifi,
} from 'lucide-react';
import type { Card, StudioProps } from './studio';
import { driveReadings } from './aggregates';
import { capacity } from './model';
import './studio.css';

type Kind = Card['type'];
const base = new Set<Kind>(['apps', 'favorites', 'system', 'storage', 'clock']);
const library = {
  unifi: ['UniFi', Wifi, 'Clients or download', '#8fdcd9'],
  plex: ['Plex', Play, 'Streams or plays', '#ffc18c'],
  uptime: ['Uptime Kuma', Activity, 'Monitor availability', '#8ae1b1'],
  cluster: ['Proxmox', Layers, 'Cluster or single host', '#ffb984'],
  storage: ['Storage', HardDrive, 'Choose drives', '#90cbff'],
  ha: ['Home Assistant', Thermometer, 'Lights or sensor', '#8cd8ff'],
  wan: ['Internet', Globe, 'Speed and latency', '#a4bdff'],
  dns: ['Pi-hole', ShieldCheck, 'Queries blocked', '#f1a3b2'],
  containers: ['Docker', Boxes, 'Container status', '#91c9ff'],
  download: ['Downloads', ArrowDownToLine, 'Speed and queue', '#87d5ea'],
  weather: ['Weather', CloudSun, 'Temperature', '#ffd091'],
  backup: ['Backups', Database, 'Last run and jobs', '#a9d8bd'],
  apps: ['Apps', LayoutGrid, 'Your library', '#b2bfff'],
  favorites: ['Favorites', Star, 'Pinned shortcuts', '#ffd091'],
  system: ['Lumo', Server, 'Status and version', '#8ae1b1'],
  clock: ['UTC clock', Clock3, 'Universal time', '#b2c2ec'],
} as const satisfies Record<Kind, readonly [string, typeof Wifi, string, string]>;

const pinned = (c: Card) => c.type === 'cluster' || c.type === 'storage';
const title = (s: string) => s[0].toUpperCase() + s.slice(1);

function swap<T>(list: T[], a: T, b: T) {
  return list.map((item) => (item === a ? b : item === b ? a : item));
}

function RowActions<T>({
  list,
  index,
  label,
  move,
  remove,
  children,
}: {
  children?: ReactNode;
  list: T[];
  index: number;
  label: string;
  move: (other: T) => void;
  remove: () => void;
}) {
  return (
    <>
      <button
        className="bare"
        aria-label={`Move ${label} up`}
        disabled={!index}
        onClick={() => move(list[index - 1])}
      >
        <ArrowUp />
      </button>
      <button
        className="bare"
        aria-label={`Move ${label} down`}
        disabled={index === list.length - 1}
        onClick={() => move(list[index + 1])}
      >
        <ArrowDown />
      </button>
      {children}
      <button className="bare" aria-label={'Remove ' + label} onClick={remove}>
        <Minus />
      </button>
    </>
  );
}

function Choices<T extends string | number>({
  label,
  options,
  value,
  change,
  format = (x) => title(String(x)),
}: {
  label: string;
  options: T[];
  value: T;
  change: (value: T) => void;
  format?: (x: T) => string;
}) {
  return (
    <fieldset>
      <legend>{label}</legend>
      <div className="ws-options">
        {options.map((x) => (
          <button key={x} aria-pressed={x === value} onClick={() => change(x)}>
            {format(x)}
          </button>
        ))}
      </div>
    </fieldset>
  );
}

type SettingsProps = Pick<StudioProps, 'feed' | 'metrics'> & {
  card: Card;
  change: (patch: Partial<Card>) => void;
};
type Readings = ReturnType<typeof driveReadings>;

function FreeSpace({ readings }: { readings: Readings }) {
  return (
    <div className="ws-drives">
      {readings.map(({ id, label, percent, low, free }) => (
        <div key={id} className={low ? 'ws-low' : ''}>
          <b>{label}</b>
          {low && <small>Low space · </small>}
          {percent === null || free == null ? (
            <small>Unavailable</small>
          ) : (
            <>
              <strong>{capacity(free)}</strong> <small>· {Math.round(percent)}%</small>
              <div className="ws-bar">
                <span style={{ width: `${percent}%` }} />
              </div>
            </>
          )}
        </div>
      ))}
    </div>
  );
}

function Drives({ card, change, feed, metrics, readings }: SettingsProps & { readings: Readings }) {
  const selected: NonNullable<Card['drives']> = card.drives ?? readings.map(({ id }) => ({ id }));
  const drives = [{ id: 'local' }, ...(feed?.disks ?? []).map(({ id }) => ({ id }))];
  const inventory = driveReadings({ ...card, drives }, metrics, feed?.disks);
  const available = inventory.filter((d) => !selected.some((s) => s.id === d.id));
  function driveName(id: string, name?: string) {
    if (!name) return id;
    return inventory.some((d) => d.id !== id && d.name === name) ? `${name} · ${id}` : name;
  }
  const threshold = card.threshold ?? 15;
  return (
    <>
      <section>
        <div className="between">
          <h3>Drives · {selected.length} / 3</h3>
          <button aria-pressed={!card.drives} onClick={() => change({ drives: undefined })}>
            Automatic
          </button>
        </div>
        <p>
          {!card.drives ? 'Showing up to three drives automatically. ' : ''}
          {selected.length === 3 ? 'Remove one to add another.' : 'Choose up to three drives.'} Bars show free
          space.
        </p>
        {selected.map((drive, i) => {
          const { name, percent, free } = readings[i];
          const label = driveName(drive.id, name);
          return (
            <div className="ws-row" key={drive.id}>
              <div>
                <input
                  aria-label={'Label for ' + label}
                  maxLength={24}
                  placeholder={label}
                  value={drive.label ?? ''}
                  onChange={(e) =>
                    change({
                      drives: selected.map((d) => (d === drive ? { ...d, label: e.target.value } : d)),
                    })
                  }
                />
                <small>
                  {label} · {percent === null || free == null ? 'Unavailable' : capacity(free) + ' free'}
                </small>
              </div>
              <RowActions
                list={selected}
                index={i}
                label={label}
                move={(other) => change({ drives: swap(selected, drive, other) })}
                remove={() => change({ drives: selected.filter((d) => d !== drive) })}
              />
            </div>
          );
        })}
      </section>
      <Choices
        label={`Warn below ${threshold}% free`}
        options={[5, 10, 15, 20]}
        value={threshold}
        format={(x) => x + '%'}
        change={(threshold) => change({ threshold })}
      />
      {!!available.length && (
        <section>
          <h3>Available drives</h3>
          {available.map(({ id, name, free, percent }) => (
            <button
              key={id}
              className="ws-item"
              aria-label={'Add ' + driveName(id, name)}
              disabled={selected.length >= 3}
              onClick={() => change({ drives: [...selected, { id }] })}
            >
              <HardDrive />
              <span>
                {driveName(id, name)}
                <small>{percent === null || free == null ? 'Unavailable' : capacity(free) + ' free'}</small>
              </span>
              <Plus />
            </button>
          ))}
        </section>
      )}
    </>
  );
}

function Target({ card, feed, change }: SettingsProps) {
  const sensor = card.type === 'ha';
  const choices = sensor
    ? (feed?.sensors ?? []).map((s) => ({ id: s.id, name: s.name, detail: `${s.value} ${s.unit}` }))
    : (feed?.clusters ?? []).map((c) => ({
        id: c.id,
        name: c.name,
        detail: c.nodes.length === 1 ? '1 node' : `${c.nodes.length} nodes`,
      }));
  if (card.target && !choices.some((c) => c.id === card.target)) {
    choices.unshift({ id: card.target, name: card.target, detail: 'Unavailable' });
  }
  choices.unshift({
    id: '',
    name: sensor ? 'Lights' : 'Automatic',
    detail: sensor ? 'Lights on' : 'First available source',
  });
  return (
    <section>
      <h3>{sensor ? 'Sensor' : 'Source'}</h3>
      {choices.map(({ id, name, detail }) => {
        const active = id === (card.target ?? '');
        return (
          <button
            key={id}
            className="ws-item"
            aria-pressed={active}
            aria-label={name}
            onClick={() => change({ target: id || undefined })}
          >
            <span>
              {name}
              <small>{detail}</small>
            </span>
            {active ? <Check /> : <Plus />}
          </button>
        );
      })}
    </section>
  );
}

function Monitors({ card, feed, change }: SettingsProps) {
  const available = feed?.monitors ?? [];
  const ids = available.map((m) => m.id);
  const selected = card.monitors ?? ids;
  const missing = selected
    .filter((id) => !ids.includes(id))
    .map((id) => ({ id, name: id, state: 'Unavailable' }));
  function toggle(id: string) {
    change({ monitors: selected.includes(id) ? selected.filter((x) => x !== id) : [...selected, id] });
  }
  return (
    <>
      <Choices<'day' | 'week'>
        label="Time range"
        options={['day', 'week']}
        value={card.period ?? 'day'}
        format={(x) => (x === 'day' ? '24h' : '7d')}
        change={(period) => change({ period })}
      />
      <section>
        <div className="between">
          <h3>Monitors · {card.monitors ? selected.length : 'All'}</h3>
          <div>
            <button aria-pressed={!card.monitors} onClick={() => change({ monitors: undefined })}>
              Select all
            </button>
            <button disabled={!selected.length} onClick={() => change({ monitors: [] })}>
              Clear all
            </button>
          </div>
        </div>
        {!available.length && <p>No monitors available.</p>}
        {card.monitors?.length === 0 && <p>Select at least one monitor.</p>}
        {selected.length >= 128 && <p>Choose up to 128 monitors, or select all.</p>}
        {[...missing, ...available].map(({ id, name, state }) => {
          const active = selected.includes(id);
          return (
            <button
              key={id}
              className="ws-item"
              aria-pressed={active}
              aria-label={'Monitor ' + name}
              disabled={active ? selected.length > 129 : selected.length >= 128}
              onClick={() => toggle(id)}
            >
              <span>
                {name}
                <small>{title(state)}</small>
              </span>
              {active ? <Check /> : <Plus />}
            </button>
          );
        })}
      </section>
    </>
  );
}

function Settings(props: SettingsProps) {
  const { card, change, feed, metrics } = props;
  const readings =
    card.type === 'storage' && card.drives?.length !== 0 ? driveReadings(card, metrics, feed?.disks) : [];
  const [label, Icon, description, color] = library[card.type];
  return (
    <>
      <div className="ws-preview">
        <h3>
          <Icon style={{ color }} />
          {card.name?.trim() || label}
          <small>{card.type === 'storage' ? 'Free space' : description}</small>
        </h3>
        {!!readings.length && <FreeSpace readings={readings} />}
      </div>
      <Choices<Card['size']>
        label="Size"
        options={['small', 'medium', 'large']}
        value={card.size}
        change={(size) => change({ size })}
      />
      <label>
        Display name
        <input
          value={card.name ?? ''}
          maxLength={32}
          placeholder={label}
          onChange={(e) => change({ name: e.target.value })}
        />
      </label>
      {(card.type === 'unifi' || card.type === 'plex') && (
        <Choices<NonNullable<Card['metric']>>
          label="Metric"
          options={card.type === 'plex' ? ['streams', 'plays'] : ['clients', 'download']}
          value={card.metric ?? (card.type === 'plex' ? 'streams' : 'clients')}
          change={(metric) => change({ metric })}
        />
      )}
      {(card.type === 'cluster' || card.type === 'ha') && <Target {...props} />}
      {card.type === 'uptime' && <Monitors {...props} />}
      {card.type === 'storage' && <Drives {...props} readings={readings} />}
    </>
  );
}

function MyWidgets({
  draft,
  setDraft,
  configure,
  focusId,
}: {
  draft: Card[];
  setDraft: (cards: Card[]) => void;
  configure: (card: Card) => void;
  focusId?: string;
}) {
  return (
    <>
      {[false, true].map((isPin) => {
        const group = draft.filter((c) => pinned(c) === isPin);
        return (
          <section key={String(isPin)}>
            <h3>{isPin ? 'Pinned' : 'Overview'}</h3>
            {!group.length && <p>{isPin ? 'No pinned cards.' : 'No overview cards.'}</p>}
            {group.map((c, i) => {
              const label = c.name || library[c.type][0];
              return (
                <div className="ws-row" key={c.id}>
                  <button className="ws-title" aria-label={'Edit ' + label} onClick={() => configure(c)}>
                    {label}
                    <small>
                      {title(c.size)} · {isPin ? 'Pinned' : `Page ${1 + Math.floor(i / 3)}`}
                    </small>
                  </button>
                  <RowActions
                    list={group}
                    index={i}
                    label={label}
                    move={(other) => setDraft(swap(draft, c, other))}
                    remove={() => setDraft(draft.filter((item) => item !== c))}
                  >
                    <button
                      className="bare"
                      autoFocus={focusId === c.id}
                      aria-label={'Configure ' + label}
                      onClick={() => configure(c)}
                    >
                      <Settings2 />
                    </button>
                  </RowActions>
                </div>
              );
            })}
          </section>
        );
      })}
    </>
  );
}

export function WidgetStudio(props: StudioProps) {
  return <Editor key={String(props.admin)} {...props} />;
}

function Editor({ cards, save, close, busy, admin, initialId, feed, metrics }: StudioProps) {
  const allowed = (type: Kind) => admin || base.has(type);
  const [draft, setDraft] = useState(() =>
    cards
      .filter((c) => allowed(c.type))
      .map((c) => {
        if (admin || !c.drives) return c;
        const drives = c.drives.filter((d) => d.id === 'local');
        return { ...c, drives: drives.length ? drives : undefined };
      }),
  );
  const direct = draft.find((c) => c.id === initialId);
  const [editing, setEditing] = useState(direct);
  const full = draft.length >= 32;
  const [browse, setBrowse] = useState(false);
  const [focusId, setFocusId] = useState<string>();
  function configure(card: Card) {
    setFocusId(card.id);
    setEditing(card);
  }
  function add(type: Kind) {
    const id = 'w-' + crypto.getRandomValues(new Uint32Array(4)).join('-');
    setFocusId(id);
    setDraft([...draft, { id, type, size: 'medium' }]);
    setBrowse(false);
  }
  function apply() {
    if (!editing) return;
    const next = { ...editing, name: editing.name?.trim() };
    if (!next.name) delete next.name;
    if (!next.drives) delete next.drives;
    if (!next.target) delete next.target;
    if (!next.monitors) delete next.monitors;
    if (next.drives)
      next.drives = next.drives.map(({ id, label }) =>
        label?.trim() ? { id, label: label.trim() } : { id },
      );
    const updated = draft.map((c) => (c.id === next.id ? next : c));
    if (direct) save(updated);
    else {
      setDraft(updated);
      setEditing(undefined);
    }
  }
  if (editing)
    return (
      <div className="studio">
        <div className="ws-body" key="settings">
          <fieldset disabled={busy}>
            <Settings
              card={editing}
              metrics={metrics}
              feed={admin ? feed : null}
              change={(patch) => setEditing({ ...editing, ...patch })}
            />
          </fieldset>
        </div>
        <fieldset disabled={busy} className="between ws-actions">
          <button onClick={direct ? close : () => setEditing(undefined)}>Cancel</button>
          <button
            className="primary"
            disabled={editing.drives?.length === 0 || editing.monitors?.length === 0}
            onClick={apply}
          >
            {direct ? 'Save changes' : 'Apply'}
          </button>
        </fieldset>
      </div>
    );
  return (
    <div className="studio">
      <div className="ws-body" key={browse ? 'library' : 'mine'}>
        <fieldset disabled={busy}>
          <div className="ws-options">
            <button aria-pressed={!browse} onClick={() => setBrowse(false)}>
              My widgets
            </button>
            <button
              aria-pressed={browse}
              onClick={() => {
                setFocusId(undefined);
                setBrowse(true);
              }}
            >
              Library
            </button>
          </div>
          {full && <p>32 widget limit. Remove a widget to add another.</p>}
          {browse ? (
            <div className="ws-library">
              {(Object.keys(library) as Kind[]).filter(allowed).map((type) => {
                const [label, Icon, description, color] = library[type];
                const count = draft.filter((c) => c.type === type).length;
                return (
                  <button key={type} disabled={full} onClick={() => add(type)} aria-label={'Add ' + label}>
                    <span className="between" style={{ color }}>
                      <Icon />
                      <Plus />
                    </span>
                    <b>{label}</b>
                    <small>{count ? `${count} added · Add another` : description}</small>
                  </button>
                );
              })}
            </div>
          ) : (
            <>
              <p>Three cards per page. Pinned cards stay visible.</p>
              <MyWidgets draft={draft} setDraft={setDraft} configure={configure} focusId={focusId} />
              <button className="ws-add" onClick={() => setBrowse(true)}>
                <Plus /> Add widget
              </button>
            </>
          )}
        </fieldset>
      </div>
      <fieldset disabled={busy} className="between ws-actions">
        <button onClick={close}>Cancel</button>
        <button className="primary" onClick={() => save(draft)}>
          Save widgets
        </button>
      </fieldset>
    </div>
  );
}
