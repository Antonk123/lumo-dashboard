import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { Activity, ArrowUpRight, ChevronLeft, ChevronRight, Database, HardDrive, Settings2, X } from 'lucide-react';
import { api, message, safeUrl } from './model';
import './attention.css';

type CheckState = 'down' | 'warning' | 'stale' | 'unknown' | 'ok';
type CheckOption = { key: string; label: string; source: string };
type Check = CheckOption & { state: CheckState; summary: string; at: number | null; url: string | null };
type Job = { id: string; key: string; state: 'queued' | 'completed' | 'failed'; answer?: string };
type View = { selected: string[]; available: CheckOption[]; checks: Check[]; agentAvailable: boolean; job: Job | null };
type Panel = { kind: 'list' } | { kind: 'detail' | 'confirm'; key: string } | { kind: 'edit' };
type Sync = { read: symbol | null; writing: boolean };
const refreshInterval = 10_000;

const states = {
  down: { label: 'Down', rank: 0 },
  warning: { label: 'Warning', rank: 1 },
  stale: { label: 'Stale data', rank: 2 },
  unknown: { label: 'No data', rank: 3 },
  ok: { label: 'OK', rank: 4 },
} satisfies Record<CheckState, { label: string; rank: number }>;
const clock = new Intl.DateTimeFormat('en-GB', { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });
const timestamp = new Intl.DateTimeFormat('en-GB', {
  day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit', hourCycle: 'h23', timeZoneName: 'short',
});
const countLabel = (count: number, noun: string) => `${count} ${noun}${count === 1 ? '' : 's'}`;

function CheckTime({ at, full = false }: { at: number | null; full?: boolean }) {
  if (at === null) return <>No sample yet</>;
  return <time dateTime={new Date(at).toISOString()}>{(full ? timestamp : clock).format(at)}</time>;
}

function headline(view: View | null, sorted: Check[], error: string) {
  if (!view) return {
    title: error ? 'Watchlist unavailable' : 'Checking watchlist',
    summary: error || 'Loading selected service status',
    state: 'unknown',
  } as const;
  if (error) return { title: 'Watchlist refresh failed', summary: 'Showing last received checks', state: 'unknown' } as const;
  if (!view.selected.length) return { title: 'No checks selected', summary: 'Choose what to watch', state: 'unknown' } as const;
  const issues = sorted.filter(({ state }) => state === 'down' || state === 'warning');
  if (issues.length) {
    const top = issues[0];
    return {
      title: 'Needs attention',
      summary: top.state === 'down' && top.summary === 'Monitor did not get a response'
        ? `${top.label} not responding` : `${top.label} · ${top.summary}`,
      state: top.state,
      count: countLabel(issues.length, 'issue'),
    };
  }
  const unconfirmed = view.selected.length - sorted.filter(({ state }) => state === 'ok').length;
  if (unconfirmed) return {
    title: 'Status unconfirmed', summary: 'Some readings are unavailable or stale',
    state: sorted[0]?.state === 'stale' ? 'stale' : 'unknown', count: `${unconfirmed} unconfirmed`,
  } as const;
  const latest = Math.max(...sorted.map(({ at }) => at ?? 0));
  return {
    title: 'All selected checks OK', state: 'ok',
    summary: `${sorted.length} checked${latest ? ` · latest sample ${clock.format(latest)}` : ''}`,
  } as const;
}

function Mark({ state }: { state: CheckState }) {
  return <span className="attention-mark" data-state={state}><Activity aria-hidden="true" /></span>;
}

function Badge({ state }: { state: CheckState }) {
  return <span className="attention-badge" data-state={state}>{states[state].label}</span>;
}

function CheckIcon({ source }: { source: string }) {
  const Icon = source === 'Storage collector' ? HardDrive : source === 'Proxmox Backup Server' ? Database : Activity;
  return <Icon className="attention-check-icon" aria-hidden="true" />;
}

function CheckRow({ check, inspect }: { check: Check; inspect: () => void }) {
  const description = useId();
  return (
    <li>
      <button type="button" className="attention-row" aria-label={`Inspect ${check.label}`} aria-describedby={description} onClick={inspect}>
        <CheckIcon source={check.source} />
        <span className="attention-row-info">
          <strong>{check.label}</strong>
          <span id={description} className="attention-row-description">
            <small>{check.summary}</small>
            <small>{check.source} · {check.state === 'stale' && check.at !== null ? 'Last sample ' : ''}<CheckTime at={check.at} /></small>
            <span className="attention-visually-hidden">{states[check.state].label}</span>
          </span>
        </span>
        <span aria-hidden="true"><Badge state={check.state} /></span>
        <ChevronRight className="attention-chevron" aria-hidden="true" />
      </button>
    </li>
  );
}

function HermesResult({ job, name, inspect }: { job: Job; name?: string; inspect?: () => void }) {
  const [title, note] = {
    queued: ['Hermes request queued', 'Queued in Lumo. Not yet confirmed by Hermes.'],
    completed: ['Hermes analysis completed', ''],
    failed: ['Hermes analysis failed', 'No analysis was returned. You can try again when Hermes is available.'],
  }[job.state];
  return (
    <aside className="attention-job" aria-label="Hermes request">
      <div role="status">
        <strong>{title}</strong>
        {name && <p>{name}</p>}
        {note && <p>{note}</p>}
      </div>
      {inspect ? <button type="button" className="attention-result-link" onClick={inspect}>View Hermes request<ChevronRight aria-hidden="true" /></button>
        : job.answer && job.state === 'completed' && <p className="attention-reply">{job.answer}</p>}
    </aside>
  );
}

// The dashboard's native dialogs use the shared .sheet styles; neither wrapper is exported.
function AttentionSheet({ title, screen, close, back, backLabel = 'Back to watchlist', busy, body, footer }: {
  title: string; screen: string; close: () => void; back?: () => void; backLabel?: string; busy: boolean;
  body: ReactNode; footer: (dismiss: () => void) => ReactNode;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const id = useId();
  useEffect(() => {
    const el = dialog.current!;
    el.showModal();
    return () => el.close();
  }, []);
  useEffect(() => {
    heading.current?.focus();
  }, [screen]);
  const dismiss = () => {
    if (busy) return;
    dialog.current?.close();
    close();
  };
  return (
    <dialog
      ref={dialog} className="attention-dialog" aria-labelledby={id}
      onCancel={(event) => { event.preventDefault(); dismiss(); }}
      onClick={(event) => { if (event.target === event.currentTarget) dismiss(); }}
    >
      <div className="sheet attention-sheet">
        <div className="attention-sheet-head">
          {back && <button type="button" className="bare" aria-label={backLabel} disabled={busy} onClick={back}><ChevronLeft aria-hidden="true" /></button>}
          <h2 id={id} ref={heading} tabIndex={-1}>{title}</h2>
          <button type="button" className="bare" aria-label="Close" disabled={busy} onClick={dismiss}><X aria-hidden="true" /></button>
        </div>
        <div className="attention-sheet-body" key={screen}>{body}</div>
        <div className="attention-sheet-foot">{footer(dismiss)}</div>
      </div>
    </dialog>
  );
}

export function Attention({ active = true }: { active?: boolean }) {
  const [view, setView] = useState<View | null>(null);
  const [error, setError] = useState('');
  const [panel, setPanel] = useState<Panel | null>(null);
  const [draft, setDraft] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [writeError, setWriteError] = useState('');
  const opener = useRef<HTMLButtonElement | null>(null);
  const sync = useRef<Sync | null>(null);
  const description = useId();
  const count = useId();
  const agentHint = useId();

  useEffect(() => {
    if (!active) {
      setPanel(null);
      setBusy(false);
      setWriteError('');
      return;
    }
    const scope: Sync = { read: null, writing: false };
    sync.current = scope;
    const refresh = async () => {
      if (scope.read || scope.writing) return;
      const read = Symbol();
      scope.read = read;
      const current = () => sync.current === scope && scope.read === read;
      try {
        const next = await api<View>('attention');
        if (current()) {
          setView(next);
          setError('');
        }
      } catch (failure) {
        if (current()) setError(message(failure));
      } finally {
        if (current()) scope.read = null;
      }
    };
    const whileVisible = () => { if (!document.hidden) void refresh(); };
    void refresh();
    const timer = window.setInterval(whileVisible, refreshInterval);
    document.addEventListener('visibilitychange', whileVisible);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', whileVisible);
      sync.current = null;
    };
  }, [active]);

  async function write<T>(request: () => Promise<T>, apply: (result: T) => void) {
    const scope = sync.current;
    if (!scope || scope.writing) return;
    scope.writing = true;
    // A GET begun before a mutation must not publish that older snapshot afterward.
    scope.read = null;
    setBusy(true);
    setWriteError('');
    try {
      const result = await request();
      if (sync.current === scope) apply(result);
    } catch (failure) {
      if (sync.current === scope) setWriteError(message(failure));
    } finally {
      if (sync.current === scope) {
        scope.writing = false;
        setBusy(false);
      }
    }
  }

  if (!active) return null;
  const rows = (view?.checks ?? []).filter(({ key }) => view?.selected.includes(key))
    .sort((a, b) => states[a.state].rank - states[b.state].rank);
  const head = headline(view, rows, error);
  const check = panel && 'key' in panel ? rows.find(({ key }) => key === panel.key) : undefined;
  const url = check?.url ? safeUrl(check.url) : null;
  const job = view?.job;
  const latestCheck = job && rows.find(({ key }) => key === job.key);
  const agentReason = error ? 'Cannot refresh the watchlist. Wait for a current reading before asking Hermes.'
    : !view?.agentAvailable ? 'Hermes integration is unavailable. The fixed agent is not connected.'
    : job?.state === 'queued' ? 'A Hermes request is already queued.' : '';
  const openList = () => { setWriteError(''); setPanel({ kind: 'list' }); };
  const inspect = (key: string) => { setWriteError(''); setPanel({ kind: 'detail', key }); };
  const openEditor = () => {
    if (!view) return;
    setDraft([...view.selected]);
    setWriteError('');
    setPanel({ kind: 'edit' });
  };
  const save = () => void write(() => api<View>('attention', 'PUT', { selected: draft }), (saved) => {
    setView(saved);
    setError('');
    openList();
  });
  const ask = () => {
    if (!check || panel?.kind !== 'confirm' || agentReason) return;
    const { key } = check;
    void write(() => api<{ job: Job }>('attention/hermes', 'POST', { key }), ({ job: queued }) => {
      setView((current) => current && { ...current, job: queued });
      inspect(key);
    });
  };
  const editing = panel?.kind === 'edit' && !!view;
  const confirming = panel?.kind === 'confirm' && !!check;
  const backToCheck = check ? () => inspect(check.key) : undefined;
  return (
    <>
      <section className="attention-strip" aria-label="Selected service status" data-state={head.state}>
        <button type="button" className="attention-open" aria-label="Open watchlist" aria-describedby={'count' in head ? `${description} ${count}` : description} aria-haspopup="dialog"
          onClick={(event) => { opener.current = event.currentTarget; openList(); }}>
          <Mark state={head.state} />
          <span className="attention-strip-copy" id={description}><strong>{head.title}</strong><small>{head.summary}</small></span>
          {'count' in head && <span id={count} className="attention-count">{head.count}</span>}
          <ChevronRight className="attention-chevron" aria-hidden="true" />
        </button>
        <button type="button" className="bare attention-gear" aria-label="Edit watchlist" aria-haspopup="dialog" disabled={!view}
          onClick={(event) => { opener.current = event.currentTarget; openEditor(); }}>
          <Settings2 aria-hidden="true" />
        </button>
      </section>
      {panel && (
        <AttentionSheet
          title={editing ? 'Edit watchlist' : confirming ? 'Ask Hermes' : check?.label ?? 'Watchlist'}
          screen={editing ? 'edit' : check ? `${panel.kind}:${check.key}` : 'list'} busy={busy}
          close={() => { setPanel(null); opener.current?.focus(); }}
          back={confirming ? backToCheck : check ? openList : undefined}
          backLabel={confirming ? 'Back to check details' : undefined}
          body={editing && view ? (
            <>
              <p>Only selected checks can appear in Needs attention. This does not change monitors, widget settings or notifications.</p>
              {view.available.length ? (
                <ul className="attention-rows">
                  {view.available.map(({ key, label, source }) => (
                    <li key={key}>
                      <label className="attention-row attention-option">
                        <CheckIcon source={source} />
                        <span className="attention-row-info"><strong>{label}</strong><small>{source}</small></span>
                        <input type="checkbox" checked={draft.includes(key)} disabled={busy}
                          onChange={({ currentTarget: { checked } }) => setDraft((current) => checked ? [...current, key] : current.filter((value) => value !== key))} />
                      </label>
                    </li>
                  ))}
                </ul>
              ) : <p>No checks are available to add.</p>}
              {writeError && <p className="attention-error" role="alert">{writeError}</p>}
            </>
          ) : confirming && check ? (
            <>
              <p>Request a read-only analysis of <strong>{check.label}</strong> from the fixed Hermes agent.</p>
              <p>Lumo queues the check’s identifier, display label, source, status, summary and observed time. The agent receives only the source, status, observed time and relevant storage percentages or backup counts.</p>
              <p>No URLs or free text are sent to the agent. This request does not contact or change the monitored service.</p>
              {agentReason && <p id={agentHint} className="attention-error" role="status">{agentReason}</p>}
              {writeError && <p className="attention-error" role="alert">{writeError}</p>}
            </>
          ) : check ? (
            <>
              <div className="attention-intro">
                <Mark state={check.state} />
                <h3>{check.summary}</h3>
                <Badge state={check.state} />
              </div>
              <dl className="attention-facts">
                <div><dt>Source</dt><dd>{check.source}</dd></div>
                <div><dt>{check.state === 'stale' ? 'Last received' : 'Snapshot time'}</dt><dd><CheckTime at={check.at} full /></dd></div>
              </dl>
              {url && <a className="attention-link" href={url} target="_blank" rel="noopener noreferrer">Open {check.source}<ArrowUpRight aria-hidden="true" /></a>}
              {job?.key === check.key && <HermesResult job={job} />}
              {agentReason && <p id={agentHint} className="attention-agent-hint">{agentReason}</p>}
            </>
          ) : (
            <>
              <div className="attention-intro">
                <Mark state={head.state} />
                <div><h3>{head.title}</h3><p>{view ? countLabel(view.selected.length, 'selected check') : head.summary}</p></div>
              </div>
              {view && error && <p className="attention-error" role="status">{head.summary}. {error}</p>}
              {rows.length ? (
                <ul className="attention-rows">
                  {rows.map((row) => <CheckRow key={row.key} check={row} inspect={() => inspect(row.key)} />)}
                </ul>
              ) : view && <p>{view.selected.length ? 'No readings are available yet.' : 'Your dashboard stays quiet until you choose a check.'}</p>}
              {job && <HermesResult job={job} name={latestCheck?.label ?? view?.available.find(({ key }) => key === job.key)?.label}
                inspect={latestCheck ? () => inspect(latestCheck.key) : undefined} />}
            </>
          )}
          footer={(dismiss) => editing ? (
            <>
              <button type="button" onClick={openList} disabled={busy}>Cancel</button>
              <button type="button" className="primary attention-primary" onClick={save} disabled={busy}>{busy ? 'Saving…' : 'Save watchlist'}</button>
            </>
          ) : confirming ? (
            <>
              <button type="button" onClick={backToCheck} disabled={busy}>Cancel</button>
              <button type="button" className="primary attention-primary" onClick={ask} disabled={busy || !!agentReason}
                aria-describedby={agentReason ? agentHint : undefined}>{busy ? 'Queueing…' : 'Queue analysis'}</button>
            </>
          ) : (
            <>
              {check ? <button type="button" disabled={!!agentReason} aria-describedby={agentReason ? agentHint : undefined}
                onClick={() => setPanel({ kind: 'confirm', key: check.key })}>Ask Hermes</button>
                : <button type="button" disabled={!view} onClick={openEditor}><Settings2 aria-hidden="true" />Edit watchlist</button>}
              <button type="button" className="primary attention-primary" onClick={dismiss}>Done</button>
            </>
          )}
        />
      )}
    </>
  );
}
