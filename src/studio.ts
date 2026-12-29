import type { Feed } from './discover';
import type { Dashboard, Metrics } from './model';

export type Card = {
  id: string;
  type:
    | 'apps'
    | 'favorites'
    | 'system'
    | 'storage'
    | 'clock'
    | 'plex'
    | 'ha'
    | 'unifi'
    | 'uptime'
    | 'cluster'
    | 'wan'
    | 'dns'
    | 'containers'
    | 'download'
    | 'weather'
    | 'backup';
  size: 'small' | 'medium' | 'large';
  name?: string; // 1..32 if present
  drives?: { id: string; label?: string }[]; // label 1..24, max 3 distinct IDs
  threshold?: number; // 5,10,15,20 percent
  monitors?: string[]; // distinct, max 128
  period?: 'day' | 'week';
  target?: string; // source id for cluster, or HA sensor id
  metric?: 'clients' | 'download' | 'streams' | 'plays';
};
export type Group = { id: string; name: string; items: string[] };
export type Layout = { cards: Card[]; groups: Group[] };
export type Interval = { up: number; down: number; bars: string }; // counted observed heartbeats, bars 24 chars [ud?-] oldest first; any failed heartbeat = d, unknown ? or no data -
export type Monitor = {
  id: string;
  name: string;
  state: 'up' | 'down' | 'unknown';
  day: Interval;
  week: Interval;
};
export type NodeStat = {
  id: string;
  name: string;
  online: boolean | null;
  cpu: number | null;
  ram: number | null;
  vms: number | null;
  containers: number | null;
};
export type Cluster = { id: string; name: string; quorum: boolean | null; nodes: NodeStat[] };
export type Drive = { id?: string; name: string; free: number; total: number }; // stable id required in new feeds; legacy map id server-side
export type Sensor = { id: string; name: string; value: number; unit: string };
export type Extras = {
  clusters?: Cluster[];
  monitors?: Monitor[];
  sensors?: Sensor[];
  stats?: Partial<
    Record<
      | 'downloadMbps'
      | 'uploadMbps'
      | 'latencyMs'
      | 'blockedPercent'
      | 'running'
      | 'stopped'
      | 'downloadBps'
      | 'queued'
      | 'temperatureC'
      | 'backupOk'
      | 'backupFailed'
      | 'backupAt',
      number
    >
  >;
  history?: Partial<Record<'clients' | 'streams' | 'lights' | 'plays' | 'downloadMbps', number[]>>;
};
type BoardProps = {
  cards: Card[];
  feed: Feed | null;
  metrics: Metrics | null;
  admin: boolean;
  busy: boolean;
};
export type StudioProps = BoardProps & {
  preview: (card: Card) => React.ReactNode;
  initialId?: string;
  save: (cards: Card[]) => void;
  close: () => void;
};
export type WidgetProps = BoardProps & {
  now: Date;
  data: Dashboard;
  configure: (id: string) => void;
  favorite: (id: string) => void;
  discover: () => void;
  navigate: (page: 'apps' | 'favorites') => void;
};
