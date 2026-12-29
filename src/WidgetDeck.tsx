import { useEffect, useId, useRef, useState, type ReactNode, type Touch } from 'react';
import {
  Activity,
  ArrowDownToLine,
  ArrowUpRight,
  Boxes,
  ChevronLeft,
  ChevronRight,
  Clock3,
  CloudSun,
  Database,
  Globe,
  HardDrive,
  House,
  SlidersHorizontal,
  LayoutGrid,
  Play,
  Settings2,
  ShieldCheck,
  Star,
  Wifi,
  X,
} from 'lucide-react';
import { siProxmox } from 'simple-icons';
import { capacity, safeUrl } from './model';
import type { Card, WidgetProps } from './studio';
import { availability, clusterSummary, driveReadings } from './aggregates';
import './deck.css';

type Item = { card: Card; board: WidgetProps };
type MetricType = Exclude<Card['type'], 'cluster' | 'storage'>;
const metrics = {
  apps: ['Apps', LayoutGrid],
  favorites: ['Favorites', Star],
  system: ['Lumo', Activity],
  clock: ['UTC clock', Clock3],
  plex: ['Plex', Play, 'Plex'],
  ha: ['Home Assistant', House, 'Home Assistant'],
  unifi: ['UniFi', Wifi, 'UniFi'],
  uptime: ['Uptime Kuma', Activity, 'Uptime Kuma'],
  wan: ['Internet', Globe, 'UniFi'],
  dns: ['Pi-hole', ShieldCheck, 'Pi-hole'],
  containers: ['Docker', Boxes, 'Portainer'],
  download: ['Downloads', ArrowDownToLine, 'qBittorrent'],
  weather: ['Weather', CloudSun],
  backup: ['Backups', Database, 'Proxmox Backup Server'],
} as const;
const base = ['apps', 'favorites', 'system', 'storage', 'clock'];
const number = (n: number) => +n.toFixed(2);
const reading = (value: number | null | undefined, unit = '') =>
  value == null ? '—' : `${number(value)}${unit}`;
const time = (at: number | Date, utc = false) =>
  new Date(at).toLocaleTimeString('en-GB', {
    hour: '2-digit',
    minute: '2-digit',
    timeZone: utc ? 'UTC' : undefined,
  });
type Rows = [string, ReactNode][];
function Facts({ rows }: { rows: Rows }) {
  return (
    <dl className="wd-facts">
      {rows.map(([label, value], i) => (
        <div key={i}>
          <dt>{label}</dt>
          <dd>{value ?? '—'}</dd>
        </div>
      ))}
    </dl>
  );
}

function saved(board: WidgetProps, name?: string) {
  const matches = board.data.apps.filter((app) => app.name === name);
  return matches.length === 1 && safeUrl(matches[0].url) ? matches[0] : null;
}

function Modal({
  title,
  children,
  close,
  back,
  action,
  app,
  ...item
}: Item & {
  title: string;
  children: ReactNode;
  close: () => void;
  back?: () => void;
  action?: { label: string; run: () => void; icon?: ReactNode };
  app?: ReturnType<typeof saved>;
}) {
  const { card, board } = item;
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useId();
  useEffect(() => {
    dialog.current?.showModal();
  }, []);
  const dismiss = () => dialog.current?.close();
  const drives = card.type === 'storage';
  return (
    <dialog
      ref={dialog}
      className="wd-modal"
      aria-labelledby={heading}
      onClose={close}
      onClick={(e) => {
        if (e.target === e.currentTarget) dismiss();
      }}
    >
      <div className="sheet">
        <div className="wd-head">
          {back && (
            <button className="bare" aria-label="Back" onClick={back}>
              <ChevronLeft />
            </button>
          )}
          <h2 id={heading}>{title}</h2>
          <button className="bare" aria-label="Close" onClick={dismiss}>
            <X />
          </button>
        </div>
        <div className="wd-content" key={title}>
          {children}
        </div>
        <div className="wd-foot">
          {!back && (
            <button
              disabled={board.busy}
              className={drives ? 'primary' : ''}
              onClick={() => {
                dismiss();
                board.configure(card.id);
              }}
            >
              <Settings2 />
              {drives ? 'Select drives' : 'Configure'}
            </button>
          )}
          {action && (
            <button
              disabled={board.busy}
              className={app ? '' : 'primary'}
              onClick={() => {
                dismiss();
                action.run();
              }}
            >
              {action.icon}
              {action.label}
            </button>
          )}
          {app && (
            <a className="primary" href={app.url} target="_blank" rel="noopener noreferrer">
              Open {app.name}
              <ArrowUpRight />
            </a>
          )}
        </div>
      </div>
    </dialog>
  );
}

function Gear({ card, board, title }: Item & { title: string }) {
  return (
    <button
      className="wd-gear bare"
      aria-label={'Configure ' + title}
      disabled={board.busy}
      onClick={() => board.configure(card.id)}
    >
      <Settings2 />
    </button>
  );
}

function History({ values }: { values: number[] }) {
  const id = useId();
  if (values.length < 2 || !values.every(Number.isFinite)) return null;
  const min = Math.min(...values),
    max = Math.max(...values);
  const path =
    'M' +
    values
      .map(
        (n, i) =>
          `${(240 * i) / (values.length - 1)},${min === max ? 16 : 29 - (26 * (n - min)) / (max - min)}`,
      )
      .join(' L');
  return (
    <svg
      className="wd-chart"
      viewBox="0 0 240 32"
      preserveAspectRatio="none"
      role="img"
      aria-label={`${values.length} readings, range ${min} to ${max}`}
    >
      <defs>
        <linearGradient id={id} x1="0" y1="0" x2="0" y2="1">
          <stop stopColor="currentColor" stopOpacity=".32" />
          <stop offset="1" stopColor="currentColor" stopOpacity="0" />
        </linearGradient>
      </defs>
      <path d={`${path} L240 32 L0 32Z`} fill={`url(#${id})`} />
      <path
        d={path}
        fill="none"
        stroke="currentColor"
        strokeLinejoin="round"
        vectorEffect="non-scaling-stroke"
      />
    </svg>
  );
}
const intervals: Record<string, string> = {
  u: 'Up',
  d: 'Failure',
  '?': 'Unknown or partial',
  '-': 'No samples',
};
function Timeline({ bars }: { bars: string }) {
  return (
    <span
      className="wd-chart wd-bins"
      role="img"
      aria-label={'Oldest to newest: ' + [...bars].map((s) => intervals[s]).join(', ')}
    >
      {[...bars].map((s, i) => (
        <i key={i} data-bin={s} title={intervals[s]} />
      ))}
    </span>
  );
}

type Metric = {
  value: number | string | null | undefined;
  unit?: string;
  hint: string;
  emptyHint?: string;
  rows: Rows;
  extra?: string;
  history?: number[];
  uptime?: ReturnType<typeof availability>;
  issue?: boolean;
};
function metric(type: MetricType, { card, board }: Item): Metric {
  const { feed, data, now, metrics } = board;
  const m = feed?.metrics ?? {},
    s = feed?.stats ?? {},
    history = feed?.history;
  switch (type) {
    case 'apps': {
      const count = new Set(data.apps.map((a) => a.category)).size;
      return {
        value: data.apps.length,
        unit: 'saved',
        hint: count === 1 ? '1 category' : `${count} categories`,
        rows: [
          ['Categories', count],
          ['Groups', data.groups.length],
          ['Favorites', data.favorites.length],
        ],
        extra: `${data.groups.length} groups`,
      };
    }
    case 'favorites':
      return {
        value: data.favorites.length,
        unit: 'pinned',
        hint: 'On your dashboard',
        extra: `${data.apps.length} saved apps`,
        rows: data.favorites.flatMap(id => {
          const app = data.apps.find(a => a.id === id);
          return app ? [[app.name, app.category] as [string, string]] : [];
        }),
      };
    case 'system':
      return {
        value: metrics ? 'Online' : 'Unknown',
        hint: metrics ? `v${metrics.version}` : 'Status unavailable',
        extra: metrics?.revision.slice(0, 8),
        rows: [
          ['Version', metrics?.version],
          ['Build', metrics?.revision.slice(0, 12)],
        ],
      };
    case 'clock': {
      const day = now.toLocaleDateString('en', { timeZone: 'UTC', dateStyle: 'medium' });
      return {
        value: time(now, true),
        hint: 'Universal time',
        extra: day,
        rows: [
          ['UTC date', day],
          ['Local time', time(now)],
        ],
      };
    }
    case 'plex': {
      const key = card.metric === 'plays' ? 'plays' : 'streams';
      return {
        value: m[key],
        unit: key,
        history: history?.[key],
        hint: key === 'plays' ? 'Last 24 hours' : m.plays == null ? 'Active now' : `${m.plays} plays · 24h`,
        rows: [
          ['Active streams', m.streams],
          ['Plays in 24 hours', m.plays],
        ],
      };
    }
    case 'ha': {
      const sensor = feed?.sensors?.find((v) => v.id === card.target);
      return {
        value: card.target ? sensor?.value : m.lights,
        unit: card.target ? sensor?.unit : 'lights on',
        hint: card.target
          ? (sensor?.name ?? 'Home Assistant')
          : m.entities == null
            ? 'Home Assistant'
            : `${m.entities} entities`,
        emptyHint: card.target && feed && !sensor ? 'Configured sensor unavailable' : undefined,
        history: card.target ? undefined : history?.lights,
        rows: [
          ['Lights on', m.lights],
          ['Entities', m.entities],
          ['Version', m.version],
          ...(feed?.sensors ?? []).map(({ name, value, unit }): Rows[number] => [name, `${value} ${unit}`]),
        ],
      };
    }
    case 'unifi':
    case 'wan': {
      const wan = type === 'wan' || card.metric === 'download';
      const down = s.downloadMbps;
      const rows: Rows = [
        ['Download', reading(down, ' Mbit/s')],
        ['Upload', reading(s.uploadMbps, ' Mbit/s')],
        ['Latency', reading(s.latencyMs, ' ms')],
      ];
      if (type === 'unifi') rows.unshift(['Clients', m.clients], ['Network devices', m.devices]);
      return {
        value: wan ? (down == null ? undefined : number(down)) : m.clients,
        unit: wan ? 'Mbit/s' : 'clients',
        rows,
        hint: wan
          ? s.latencyMs == null
            ? 'Download'
            : `${s.latencyMs} ms latency`
          : m.devices == null
            ? 'Connected'
            : `${m.devices} devices`,
        history: wan ? history?.downloadMbps : history?.clients,
      };
    }
    case 'uptime': {
      const uptime = availability(card, feed?.monitors);
      const down = uptime.selected.filter((m) => m.state === 'down');
      const up = uptime.selected.filter((m) => m.state === 'up').length;
      const period = card.period === 'week' ? '7d' : '24h';
      return {
        value: uptime.percent?.toFixed(2),
        unit: '%',
        uptime,
        issue: !!down.length,
        hint: down.length ? `${down.length} down · ${period}` : `Availability · ${period}`,
        extra: uptime.selected.length ? `${up} of ${uptime.selected.length + uptime.missing} up` : undefined,
        rows: [
          [
            `Observed heartbeats · ${period}`,
            uptime.selected.length ? `${uptime.up} up · ${uptime.down} down` : null,
          ],
        ],
      };
    }
    case 'dns':
      return {
        value: s.blockedPercent,
        unit: '%',
        hint: 'Queries blocked',
        rows: [['Blocked', reading(s.blockedPercent, '%')]],
      };
    case 'containers':
      return {
        value: s.running,
        unit: 'running',
        hint: s.stopped == null ? 'Containers' : `${s.stopped} stopped`,
        rows: [
          ['Running', s.running],
          ['Stopped', s.stopped],
        ],
      };
    case 'download': {
      const { downloadBps: rate, queued } = s;
      const queue = queued == null ? undefined : `${queued} queued`;
      return {
        value: rate == null ? undefined : number(rate / 1e6),
        unit: 'MB/s',
        hint: queue ?? 'Download rate',
        emptyHint: queue ?? (feed ? 'Source not connected' : 'Source status unknown'),
        rows: [
          ['Download', reading(rate, ' B/s')],
          ['Queued', queued],
        ],
      };
    }
    case 'weather':
      return {
        value: s.temperatureC,
        unit: '°C',
        hint: 'Temperature',
        rows: [['Temperature', reading(s.temperatureC, ' °C')]],
      };
    case 'backup': {
      const { backupOk: ok, backupFailed: failed, backupAt: at } = s;
      const last = at == null ? undefined : new Date(at).toLocaleString('en-GB');
      return {
        value: ok != null && failed != null ? `${ok}/${ok + failed}` : ok,
        unit: 'successful',
        issue: !!failed,
        hint: failed ? `${failed} failed` : at == null ? 'Backup jobs' : `Last run · ${time(at)}`,
        rows: [
          ['Successful jobs', ok],
          ['Failed jobs', failed],
          ['Last run', last],
        ],
      };
    }
  }
}

function MetricTile({ type, ...item }: Item & { type: MetricType }) {
  const [open, setOpen] = useState(false);
  const { card, board } = item;
  const [name, Icon, appName] = metrics[type];
  const title = card.name || name;
  const { value, unit, hint, emptyHint, extra, issue, rows, uptime, history } = metric(type, item);
  const emptyReason = value == null ? emptyHint : undefined;
  const note = emptyReason ?? (value == null && !issue ? 'No data' : hint);
  const updated = !base.includes(type) && board.feed?.at ? `Updated ${time(board.feed.at)}` : '';
  const chart = uptime?.selected.length ? (
    <Timeline bars={uptime.bars} />
  ) : history?.length && history.length > 1 ? (
    <History values={history} />
  ) : null;
  const action =
    type === 'apps' || type === 'favorites'
      ? { label: 'View ' + name.toLowerCase(), run: () => board.navigate(type) }
      : undefined;
  const showNote = card.size !== 'small' || issue || emptyReason;
  const description = [
    value == null ? 'No data' : [value, unit].filter((v) => v != null).join(' '),
    showNote && note !== 'No data' ? note : null,
    card.size === 'large' ? extra || updated : null,
  ].filter(Boolean).join(' · ');
  const amount = (
    <strong>
      {value ?? '—'}
      {value != null && unit && (
        <>
          {' '}
          <em>{unit}</em>
        </>
      )}
    </strong>
  );
  return (
    <div
      className="wd-tile wd-metric"
      data-widget={type}
      data-size={card.size}
      data-issue={issue || undefined}
    >
      <button className="wd-body" aria-label={'View ' + title} aria-description={description} onClick={() => setOpen(true)}>
        <span className="wd-cap">
          <Icon />
          <b>{title}</b>
        </span>
        {amount}
        {showNote && (
          <small className={emptyReason ? 'wd-empty-reason' : undefined}>{note}</small>
        )}
        {card.size !== 'small' && chart}
        {card.size === 'large' && <span className="wd-extra">{extra || updated}</span>}
      </button>
      <Gear {...item} title={title} />
      {open && (
        <Modal
          {...item}
          title={title}
          close={() => setOpen(false)}
          app={saved(board, appName)}
          action={action}
        >
          <div className="wd-summary">
            {amount}
            <p>{note}</p>
            {chart}
          </div>
          <Facts rows={rows} />
          {uptime && (
            <>
              {uptime.selected.length > 0 && <>
                <p>Availability uses observed heartbeats only. The 24 bars run from oldest to newest.</p>
                <div className="wd-legend">
                  {Object.entries(intervals).map(([bin, label]) => (
                    <span key={bin}><i data-bin={bin} aria-hidden="true" />{label}</span>
                  ))}
                </div>
              </>}
              <h3>Monitors</h3>
              {uptime.missing > 0 && <p>{uptime.missing} selected but unavailable.</p>}
              {!uptime.selected.length ? (
                <p>No monitor data.</p>
              ) : (
                <>
                  <Facts
                    rows={uptime.selected.map((m) => [
                      m.name,
                      <span className="wd-badge" data-state={m.state}>
                        {m.state}
                      </span>,
                    ])}
                  />
                </>
              )}
            </>
          )}
          {updated && <small>{updated}</small>}
        </Modal>
      )}
    </div>
  );
}

function Bar({ percent }: { percent: number | null }) {
  return (
    <span className="wd-bar" aria-hidden="true">
      {percent != null && <i style={{ width: `${percent}%` }} />}
    </span>
  );
}

function StorageTile(item: Item) {
  const { card, board } = item;
  const [detail, select] = useState<string>();
  const title = card.name || 'Storage';
  const drives = board.admin ? card.drives : card.drives?.filter((d) => d.id === 'local');
  const disks = driveReadings({ ...card, drives }, board.metrics, board.feed?.disks);
  const disk = disks.find((d) => d.id === detail);
  return (
    <div className="wd-tile wd-storage" data-widget="storage" data-size={card.size}>
      <div className="wd-cap">
        <HardDrive />
        <b>{title}</b>
        <small>Free space</small>
        <button
          disabled={board.busy}
          aria-label={'Select drives for ' + title}
          onClick={() => board.configure(card.id)}
        >
          <span>Select drives</span>
          <SlidersHorizontal />
        </button>
      </div>
      <div className="wd-drives">
        {disks.map((d) => (
          <button
            key={d.id}
            data-disk={d.name}
            data-low={d.low || undefined}
            onClick={() => select(d.id)}
            aria-label={'View ' + d.label + (d.low ? ' · Low space' : '')}
            aria-description={d.free == null || d.percent == null ? 'No data' : capacity(d.free) + ' free · ' + d.display}
          >
            <b>{d.label}</b>
            {d.low && <small className="wd-warning">Low space</small>}
            {d.percent == null ? (
              <small>No data</small>
            ) : (
              <>
                <span>
                  {capacity(d.free!)}{' '}
                  {card.size !== 'small' && (
                    <small>
                      {disks.length === 1 && `free of ${capacity(d.total!)} `}· {d.display}
                    </small>
                  )}
                </span>
                {card.size === 'large' && (
                  <small>
                    {disks.length === 1
                      ? `Warning below ${card.threshold ?? 15}%`
                      : `of ${capacity(d.total!)}`}
                  </small>
                )}
              </>
            )}
            <Bar percent={d.percent} />
          </button>
        ))}
      </div>
      {detail && (
        <Modal {...item} title={disk?.label ?? title} close={() => select(undefined)}>
          {disk?.name && <h3>{disk.name}</h3>}
          {disk?.percent == null ? (
            <p>Waiting for a fresh reading.</p>
          ) : (
            <>
              <div className="wd-summary" data-low={disk.low || undefined}>
                <span className="wd-badge" data-state={disk.low ? 'low' : 'up'}>
                  {disk.low ? 'Low space' : 'Within threshold'}
                </span>
                <strong>
                  {capacity(disk.free!)} <em>free</em>
                </strong>
                <Bar percent={disk.percent} />
              </div>
            </>
          )}
          <Facts
            rows={[
              ['Free space', disk?.display ?? '—'],
              ['Capacity', disk?.total ? capacity(disk.total) : null],
              ['Warning below', `${card.threshold ?? 15}%`],
            ]}
          />
          <small>The bar shows free space, not disk health.</small>
        </Modal>
      )}
    </div>
  );
}

const state = (online: boolean | null) => (online == null ? 'unknown' : online ? 'up' : 'down');
const status = (online: boolean | null) => (online == null ? 'Unknown' : online ? 'Online' : 'Offline');
function ClusterTile(item: Item) {
  const { card, board } = item;
  const [selection, select] = useState<{ cluster?: string; node?: string }>();
  const clusters = board.feed?.clusters;
  const cluster = card.target ? clusters?.find((c) => c.id === card.target) : clusters?.[0];
  const title = card.name || cluster?.name || 'Proxmox';
  const nodes = cluster?.nodes ?? [];
  const { online, offline, unknown, cpu, ram, vms, containers } = clusterSummary(nodes);
  const issue = offline > 0 || cluster?.quorum === false;
  const quorum = cluster?.quorum == null ? 'Quorum unknown' : cluster.quorum ? 'Quorum OK' : 'No quorum';
  const summary = nodes.length ? `${online}/${nodes.length} online` : 'No data';
  const guests = `${vms ?? '—'} VMs · ${containers ?? '—'} containers`;
  const selected = selection?.cluster === cluster?.id;
  const node = selected ? nodes.find((n) => n.id === selection?.node) : null;
  const app = saved(board, node?.name);
  const action = app
    ? {
        label: board.data.favorites.includes(app.id) ? 'Unpin' : 'Favorite',
        run: () => board.favorite(app.id),
        icon: <Star />,
      }
    : { label: 'Discover', run: board.discover };
  const close = () => select(undefined);
  const open = () => select({ cluster: cluster?.id });
  return (
    <div
      className="wd-tile wd-cluster"
      data-widget="cluster"
      data-size={card.size}
      data-issue={issue || undefined}
    >
      <button className="wd-body" aria-label={'View ' + title} aria-description={summary + ' · ' + quorum} onClick={open}>
        <span className="wd-cap">
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path fill="currentColor" d={siProxmox.path} />
          </svg>
          <b>{title}</b>
          <span
            className="wd-badge"
            data-state={issue ? 'down' : unknown || !nodes.length ? 'unknown' : 'up'}
          >
            {summary}
          </span>
        </span>
        {card.size !== 'small' && (
          <span className="wd-load">
            <span>
              CPU <Bar percent={cpu} />
              <b>{reading(cpu, '%')}</b>
            </span>
            <span>
              RAM <Bar percent={ram} />
              <b>{reading(ram, '%')}</b>
            </span>
          </span>
        )}
        {(card.size === 'large' || cluster?.quorum === false) && (
          <small>
            {card.size === 'large' && guests + ' · '}
            {quorum}
          </small>
        )}
        <span className="wd-nodes">
          {nodes.slice(0, 5).map((n) => (
            <span key={n.id} data-state={state(n.online)} title={`${n.name} · ${status(n.online)}`}>
              <span>{n.name}</span>
              <small>{status(n.online)}</small>
            </span>
          ))}
          {nodes.length > 5 && <span>+{nodes.length - 5}</span>}
        </span>
      </button>
      <Gear {...item} title={title} />
      {selection && (
        <Modal
          {...item}
          title={node?.name ?? title}
          close={close}
          back={selection.node ? open : undefined}
          app={selection.node ? app : selected && cluster ? saved(board, cluster.name) : null}
          action={node ? action : undefined}
        >
          {!selected || !cluster || (selection.node && !node) ? (
            <p>Waiting for a fresh reading.</p>
          ) : node ? (
            <>
              <div className="between">
                <h3>{cluster.name}</h3>
                <span className="wd-badge" data-state={state(node.online)}>
                  {status(node.online)}
                </span>
              </div>
              {!node.online && <p>Live usage is unavailable.</p>}
              <Facts
                rows={[
                  ['CPU', node.online ? reading(node.cpu, '%') : null],
                  ['Memory', node.online ? reading(node.ram, '%') : null],
                  ['Virtual machines', node.online ? node.vms : null],
                  ['Containers', node.online ? node.containers : null],
                ]}
              />
              {!app && <p>To open or favorite this node, import a matching shortcut from Discover.</p>}
            </>
          ) : (
            <>
              <div className="between">
                <div>
                  <h3>{cluster.name}</h3>
                  <p>{guests}</p>
                </div>
                <span className="wd-badge" data-state={state(cluster.quorum)}>
                  {quorum}
                </span>
              </div>
              <p>
                {summary} · {offline} offline · {unknown} unknown
              </p>
              <div>
                <div className="wd-node">
                  <span>Node</span>
                  <span>CPU</span>
                  <span>RAM</span>
                  <span>Guests</span>
                </div>
                {nodes.map((n) => (
                  <button
                    className="wd-node"
                    key={n.id}
                    aria-label={'Details for ' + n.name}
                    onClick={() => select({ cluster: cluster.id, node: n.id })}
                  >
                    <span data-state={state(n.online)}>{n.name}</span>
                    <span>{n.online ? reading(n.cpu, '%') : status(n.online)}</span>
                    <span>{n.online ? reading(n.ram, '%') : '—'}</span>
                    <span>
                      {n.online && n.vms != null && n.containers != null ? n.vms + n.containers : '—'}
                    </span>
                    <ChevronRight />
                  </button>
                ))}
              </div>
              <small>CPU and RAM show averages of available readings from online nodes.</small>
            </>
          )}
        </Modal>
      )}
    </div>
  );
}

export function WidgetDeck(props: WidgetProps) {
  const [page, setPage] = useState(0);
  const swipe = useRef<Touch | null>(null);
  const board = { ...props, feed: props.admin && props.feed?.state === 'fresh' ? props.feed : null };
  const cards = props.cards.filter((c) => props.admin || base.includes(c.type));
  const stats = cards.filter((c) => c.type !== 'storage' && c.type !== 'cluster');
  const pinned = cards.filter((c) => c.type === 'storage' || c.type === 'cluster');
  const pages = Math.ceil(stats.length / 3);
  const current = Math.min(page, Math.max(0, pages - 1));
  const turn = (by: number) => setPage((current + by + pages) % pages);
  return (
    <div className="widget-deck">
      {pages > 1 && (
        <div className="wd-pager">
          <span aria-live="polite" aria-atomic="true">
            {current + 1} / {pages}
          </span>
          <button aria-label="Previous widgets" onClick={() => turn(-1)}>
            <ChevronLeft />
          </button>
          <button aria-label="Next widgets" onClick={() => turn(1)}>
            <ChevronRight />
          </button>
        </div>
      )}
      {pages > 0 && (
        <div
          className="wd-cards"
          onTouchStart={(e) => {
            swipe.current =
              e.touches.length === 1 && !(e.target as Element).closest('dialog') ? e.touches[0] : null;
          }}
          onTouchCancel={() => {
            swipe.current = null;
          }}
          onTouchEnd={(e) => {
            const start = swipe.current;
            swipe.current = null;
            if (!start || pages < 2) return;
            const end = e.changedTouches[0];
            const dx = end.clientX - start.clientX;
            if (Math.abs(dx) > 45 && Math.abs(dx) > Math.abs(end.clientY - start.clientY))
              turn(dx < 0 ? 1 : -1);
          }}
        >
          {stats.slice(current * 3, current * 3 + 3).map((card) => (
            <MetricTile key={card.id} type={card.type as MetricType} card={card} board={board} />
          ))}
        </div>
      )}
      {pinned.length > 0 && (
        <div className="wd-pinned">
          {pinned.map((card) =>
            card.type === 'storage' ? (
              <StorageTile key={card.id} card={card} board={board} />
            ) : (
              <ClusterTile key={card.id} card={card} board={board} />
            ),
          )}
        </div>
      )}
    </div>
  );
}
