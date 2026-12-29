import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { Activity, ArrowUpRight, ChevronLeft, ChevronRight, Database, HardDrive, Settings2, X } from 'lucide-react';
import { api, ApiError, message, safeUrl } from './model';
import './attention.css';

type CheckState = 'down' | 'warning' | 'stale' | 'unknown' | 'ok';
type CheckOption = { key: string; label: string; source: string; retainOnly?: boolean; missing?: boolean };
type Diagnostic = { kind: 'http_status'; status: number } | { kind: 'timeout' | 'dns' | 'tls' | 'refused' };
type Check = CheckOption & { state: CheckState; summary: string; observedAt?: number; at: number | null; url: string | null; shareContext?: string; contextTag?: string; diagnostic?: Diagnostic };
type Job = { queuedAt?: number; id: string; key: string; state: 'queued' | 'completed' | 'failed'; answer?: string };
type View = { snapshotAt?: number | null; selected: string[]; available: CheckOption[]; maxChecks?: number; checks: Check[]; agentAvailable: boolean; job: Job | null };
type Snapshot = View & { tag: string };
type Draft = Pick<Snapshot, 'selected' | 'available' | 'tag'> & { maxChecks: number };
type Panel = { kind: 'list' | 'edit' | 'result' } | { kind: 'detail' | 'confirm'; key: string };
type Sync = { read: symbol | null; writing: boolean; loaded: boolean; refresh: () => Promise<void> };
const refreshInterval = 10_000;
const maxQuestionBytes = 600;
const textEncoder = new TextEncoder();
// Match the API gate; the worker independently checks again before model submission.
const questionControls = /(?:[\x00-\x08\x0b-\x1f\x7f-\x9f\u2028\u2029]|(?![\u200c\u200d])\p{Cf})/u;
const questionDirective = /@(?:(?:file|folder|git|url):|(?:diff|staged)\b)/;
const questionFrame = '\n\nQuestion:\n';

function questionSuggestions(check: Check) {
  // The alert itself is attached separately, so a suggestion can stay short.
  if (check.state === 'down' && check.diagnostic) {
    const detail = check.diagnostic;
    if (detail.kind === 'http_status' && Number.isInteger(detail.status) && detail.status >= 400 && detail.status <= 599) {
      const code = detail.status;
      const label = `What does HTTP ${code} mean?`;
      const advice = code === 401 || code === 403 ? 'Could the monitor need different access?'
        : code === 404 ? 'Could the monitor be checking the wrong path?'
        : code === 429 ? 'Could the monitor be hitting a rate limit?'
        : [502, 503, 504].includes(code) ? 'Could the proxy or upstream be involved?'
        : 'How do I narrow down where it failed?';
      return [{ label, text: `What does HTTP ${code} mean for this check?` },
        { label: `What should I check after HTTP ${code}?`, text: `What should I check first after this HTTP ${code} response?` },
        { label: advice, text: advice }];
    }
    const prompts = {
      timeout: ['What should I check when it times out?', 'How do I tell a slow reply from no reply?'],
      dns: ['What should I check for a DNS error?', 'How can I verify that the monitor resolves the name?'],
      tls: ['What should I check for a TLS error?', 'How can I tell if the certificate is involved?'],
      refused: ['What does connection refused mean?', 'How can I tell if the service is listening?'],
    } as const;
    if (detail.kind !== 'http_status' && Object.hasOwn(prompts, detail.kind))
      return prompts[detail.kind].map(label => ({ label, text: label }));
  }
  const storage = check.source === 'Storage collector';
  const backup = check.source === 'Proxmox Backup Server';
  const prompts = {
    down: ['What should I check first?', 'How can I find the error in the monitor history?'],
    warning: storage
      ? ['Is this urgent?', 'What’s a safe first check?', 'When should I free up space?']
      : backup
        ? ['What should I check first?', 'Can I tell if a recent backup succeeded?', 'Is this urgent?']
        : ['Is this urgent?', 'What should I check first?', 'What does this warning mean?'],
    stale: ['How can I check if it’s still a problem?', 'Why might the reading be old?'],
    unknown: ['How can I check it myself?', 'Why might the reading be missing?'],
    ok: ['What does this check tell me?', 'What would be a sign of trouble?'],
  }[check.state];
  return prompts.map((label) => ({ label, text: label }));
}

async function watchlist(tag = '', selected?: string[]): Promise<Snapshot> {
  // Each response owns its tag; an abandoned poll must not update the editor precondition.
  const version = { current: tag };
  const view = await api<View>('attention', selected === undefined ? 'GET' : 'PUT',
    selected === undefined ? undefined : { selected }, version);
  return { ...view, tag: version.current };
}

const states = {
  down: { label: 'Down', rank: 0 },
  warning: { label: 'Warning', rank: 1 },
  stale: { label: 'Stale data', rank: 2 },
  unknown: { label: 'Unknown', rank: 3 },
  ok: { label: 'OK', rank: 4 },
} satisfies Record<CheckState, { label: string; rank: number }>;
const clock = new Intl.DateTimeFormat('en-GB', { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });
const timestamp = new Intl.DateTimeFormat('en-GB', {
  day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit', hourCycle: 'h23', timeZoneName: 'short',
});
const countLabel = (count: number, noun: string) => `${count} ${noun}${count === 1 ? '' : 's'}`;

function CheckTime({ at, full = false }: { at: number | null; full?: boolean }) {
  if (at === null) return <>Unavailable</>;
  const minutes = Math.floor((Date.now() - at) / 60_000);
  const age = minutes < 1 ? 'just now' : minutes < 60 ? minutes + ' min ago'
    : minutes < 1440 ? Math.floor(minutes / 60) + ' hr ago' : Math.floor(minutes / 1440) + ' d ago';
  return <time dateTime={new Date(at).toISOString()}>{age}{full && <> · {timestamp.format(at)}</>}</time>;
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
    summary: `${sorted.length} checked${latest ? ` · latest snapshot ${clock.format(latest)}` : ''}`,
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

function CheckRow({ check, inspect, snapshotAt }: { check: Check; inspect: () => void; snapshotAt: number | null }) {
  const at = check.observedAt ?? check.at ?? snapshotAt;
  const description = useId();
  return (
    <li>
      <button type="button" className="attention-row" aria-label={`Inspect ${check.label}`} aria-describedby={description} onClick={inspect}>
        <CheckIcon source={check.source} />
        <span className="attention-row-info">
          <strong>{check.label}</strong>
          <span id={description} className="attention-row-description">
            <small>{check.summary}</small>
            <small>{check.source} · {at === null ? 'No snapshot' : <>
              {check.observedAt ? 'Observed' : 'Snapshot'} <CheckTime at={at} />
            </>}</small>
            <span className="visually-hidden">{states[check.state].label}</span>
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
    queued: ['Hermes request queued', inspect
      ? 'Queued in Lumo. Open this request to read the analysis when it is ready.'
      : 'Queued in Lumo. Not yet confirmed by Hermes. The analysis will appear here. Reopen it from Watchlist → View Hermes request.'],
    completed: ['Previous Hermes analysis', 'This earlier reply does not confirm current status.'],
    failed: ['Hermes analysis failed', 'No analysis was returned. You can try again when Hermes is available.'],
  }[job.state];
  return (
    <aside className="attention-job" aria-label="Hermes request">
      <div role="status">
        <strong>{title}</strong>
        {name && <p>{name}</p>}
        {job.queuedAt && <p>Requested <CheckTime at={job.queuedAt} full /></p>}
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

export function Attention({ active = true, settingsRequest = 0, onInitialLoadError }: {
  active?: boolean; settingsRequest?: number; onInitialLoadError?: (error: string) => void;
}) {
  const [view, setView] = useState<Snapshot | null>(null);
  const [error, setError] = useState('');
  const [panel, setPanel] = useState<Panel | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [question, setQuestion] = useState('');
  const [composer, setComposer] = useState<Check | null>(null);
  const [alertChanged, setAlertChanged] = useState(false);
  const [conflict, setConflict] = useState(false);
  const [busy, setBusy] = useState(false);
  const [writeError, setWriteError] = useState('');
  const opener = useRef<HTMLElement | null>(null);
  const settings = useRef({ seen: 0, pending: false, opened: false, active, opener: null as HTMLElement | null });
  const sync = useRef<Sync | null>(null);
  const description = useId();
  const count = useId();
  const agentHint = useId();
  const questionId = useId();
  const questionHint = useId();
  const contextHeading = useId();

  useEffect(() => {
    if (!active) {
      setPanel(null);
      setBusy(false);
      setWriteError('');
      return;
    }
    const scope: Sync = { read: null, writing: false, loaded: false, refresh };
    sync.current = scope;
    onInitialLoadError?.('');
    async function refresh() {
      if (scope.read || scope.writing) return;
      const read = Symbol();
      scope.read = read;
      const current = () => sync.current === scope && scope.read === read;
      try {
        const next = await watchlist();
        if (current()) {
          if (!scope.loaded) onInitialLoadError?.('');
          scope.loaded = true;
          setView(next);
          setError('');
        }
      } catch (failure) {
        if (current()) {
          const reason = message(failure);
          setError(reason);
          if (!scope.loaded) {
            // A background recovery should not reopen an edit that already failed.
            settings.current.pending = false;
            onInitialLoadError?.(reason);
          }
        }
      } finally {
        if (current()) scope.read = null;
      }
    }
    const whileVisible = () => { if (!document.hidden) void refresh(); };
    void refresh();
    const timer = window.setInterval(whileVisible, refreshInterval);
    document.addEventListener('visibilitychange', whileVisible);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener('visibilitychange', whileVisible);
      sync.current = null;
    };
  }, [active, onInitialLoadError]);

  const resetDraft = useCallback(({ selected, available, tag, maxChecks = 24 }: Snapshot) => {
    setDraft({ selected, available, tag, maxChecks });
    setConflict(false);
    setWriteError('');
  }, []);

  useEffect(() => {
    const request = settings.current;
    // Zero cancels the entry point when leaving the Watchlist section. Each positive token runs once.
    if (!settingsRequest || (!active && request.active)) request.pending = false;
    if (request.opened && (!settingsRequest || !active)) {
      request.opened = false;
      setPanel(null);
    }
    request.active = active;
    const isNew = settingsRequest > request.seen;
    if (isNew) {
      request.seen = settingsRequest;
      request.pending = true;
      request.opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    }
    if (!request.pending || !active) return;
    if (panel || busy) {
      request.pending = false;
      return;
    }
    const scope = sync.current;
    if (!scope?.loaded || !view) {
      if (isNew) void scope?.refresh();
      return;
    }
    request.pending = false;
    opener.current = request.opener;
    request.opened = true;
    resetDraft(view);
    setPanel({ kind: 'edit' });
  }, [active, busy, panel, resetDraft, settingsRequest, view]);

  async function write<T>(request: () => Promise<T>, apply: (result: T) => void, onFailure?: (error: unknown) => void) {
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
      if (sync.current === scope) {
        setWriteError(message(failure));
        onFailure?.(failure);
      }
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
  const snapshotAt = view?.snapshotAt ?? check?.at ?? null;
  const missingMonitor = check?.source === 'Uptime Kuma' && check.state === 'unknown' &&
    view?.available.some(item => item.key === check.key && item.missing);
  const job = view?.job;
  const latestCheck = job && rows.find(({ key }) => key === job.key);
  const jobName = latestCheck?.label ?? view?.available.find(({ key }) => key === job?.key)?.label;
  const agentReason = error ? 'Cannot refresh the watchlist. Wait for a current reading before asking Hermes.'
    : !view?.agentAvailable ? 'Hermes integration is unavailable. The fixed agent is not connected.'
    : job?.state === 'queued' ? 'A Hermes request is already queued.' : '';
  const openList = () => { setWriteError(''); setPanel({ kind: 'list' }); };
  const inspect = (key: string) => { setWriteError(''); setPanel({ kind: 'detail', key }); };
  const openEditor = () => {
    if (!view) return;
    resetDraft(view);
    setPanel({ kind: 'edit' });
  };
  const applySnapshot = (saved: Snapshot) => {
    setView(saved);
    setError('');
  };
  const save = () => {
    if (!draft?.tag || conflict) return;
    void write(() => watchlist(draft.tag, draft.selected), (saved) => {
      applySnapshot(saved);
      setPanel((current) => current?.kind === 'edit' ? { kind: 'list' } : current);
    }, (failure) => {
      if (failure instanceof ApiError && failure.status === 412) setConflict(true);
    });
  };
  const reloadSelection = () => void write(() => watchlist(), (latest) => {
    applySnapshot(latest);
    resetDraft(latest);
  });
  const sharedAlert = composer?.shareContext || '';
  const contextTag = composer?.contextTag || '';
  const canReviewAlert = !!sharedAlert && !!contextTag;
  const questionTooLong = textEncoder.encode(sharedAlert + questionFrame + question).length > maxQuestionBytes;
  const questionInvalid = /[\ud800-\udfff]/u.test(question) || questionControls.test(question)
    || question.trimStart().startsWith('/') || questionDirective.test(question);
  const canSend = canReviewAlert && !alertChanged && !!question.replace(/[\u200c\u200d]/g, '').trim()
    && !questionTooLong && !questionInvalid;
  const refreshAlert = () => {
    if (!check || panel?.kind !== 'confirm') return;
    void write(() => watchlist(), (latest) => {
      const current = latest.checks.find(item => item.key === check.key && latest.selected.includes(item.key));
      applySnapshot(latest);
      if (!current) {
        setPanel({ kind: 'list' });
        return;
      }
      setComposer(current);
      setAlertChanged(false);
    });
  };
  const ask = () => {
    if (!check || panel?.kind !== 'confirm' || composer?.key !== check.key || agentReason || !canSend) return;
    const { key } = check;
    void write(() => api<{ job: Job }>('attention/hermes', 'POST', { key, message: question, context: sharedAlert, contextTag }), ({ job: queued }) => {
      setView((current) => current && { ...current, job: queued });
      setQuestion('');
      setComposer(null);
      inspect(key);
    }, (failure) => {
      if (failure instanceof ApiError && failure.status === 412) setAlertChanged(true);
    });
  };
  const editing = panel?.kind === 'edit' && !!draft;
  const atLimit = !!draft && draft.selected.length >= draft.maxChecks;
  const confirming = panel?.kind === 'confirm' && !!check;
  const viewingResult = panel?.kind === 'result' && !!job;
  const backToCheck = check ? () => inspect(check.key) : undefined;
  return (
    <>
      <section className="attention-strip" aria-label="Selected service status" data-state={head.state}>
        <button type="button" className="attention-open" aria-label="Open watchlist" aria-describedby={'count' in head ? `${description} ${count}` : description} aria-haspopup="dialog"
          onClick={(event) => { opener.current = event.currentTarget; openList(); }}>
          <Mark state={head.state} />
          <span className="attention-strip-copy" id={description}><strong aria-live="polite">{head.title}</strong><small>{head.summary}</small></span>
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
          title={editing ? 'Edit watchlist' : confirming ? 'Ask Hermes' : viewingResult ? 'Hermes request' : check?.label ?? 'Watchlist'}
          screen={editing ? 'edit' : viewingResult ? 'result' : check ? `${panel.kind}:${check.key}` : 'list'} busy={busy}
          close={() => { settings.current.opened = false; setPanel(null); opener.current?.focus(); }}
          back={confirming ? backToCheck : check || viewingResult ? openList : undefined}
          backLabel={confirming ? 'Back to check details' : undefined}
          body={editing && draft ? (
            <>
              <p>Only selected checks can appear in Needs attention. This does not change monitors, widget settings or notifications.</p>
              {draft.available.length ? (
                <ul className="attention-rows">
                  {draft.available.map(({ key, label, source, retainOnly, missing }) => (
                    <li key={key}>
                      <label className="attention-row attention-option">
                        <CheckIcon source={source} />
                        <span className="attention-row-info"><strong>{label}</strong><small>{retainOnly ? 'Kuma group · keep or remove'
                          : missing ? source + ' · missing from snapshot' : source}</small></span>
                        <input type="checkbox" checked={draft.selected.includes(key)} disabled={busy || (atLimit && !draft.selected.includes(key))}
                          onChange={({ currentTarget: { checked } }) => setDraft((current) => current && ({
                            ...current,
                            selected: checked
                              ? current.selected.length < current.maxChecks ? [...current.selected, key] : current.selected
                              : current.selected.filter((value) => value !== key),
                          }))} />
                      </label>
                    </li>
                  ))}
                </ul>
              ) : <p>No checks are available to add.</p>}
            </>
          ) : confirming && check && composer ? (
            <>
              <div className="attention-intro attention-question-context"><strong>{composer.label}</strong><Badge state={composer.state} /></div>
              <section className="attention-shared-context" aria-labelledby={contextHeading}>
                <h3 id={contextHeading}>Included with your question</h3>
                <p>{canReviewAlert ? sharedAlert : 'The alert details are unavailable. Refresh the alert before sending.'}</p>
                {(alertChanged || !canReviewAlert) && <button type="button" onClick={refreshAlert} disabled={busy}>Refresh alert</button>}
              </section>
              <div className="attention-suggestions" role="group" aria-label="Suggested questions">
                {questionSuggestions(composer).map(({ label, text }) => <button key={label} type="button"
                  disabled={busy} onClick={() => setQuestion(text)}>{label}</button>)}
              </div>
              <div className="attention-question">
                <label htmlFor={questionId}>Your question</label>
                <textarea id={questionId} value={question} onChange={(event) => setQuestion(event.currentTarget.value)}
                  placeholder="Pick a suggestion or write your own…" rows={3} disabled={busy}
                  aria-describedby={questionHint} aria-invalid={questionTooLong || questionInvalid || undefined} />
                <p id={questionHint} className={questionTooLong || questionInvalid ? 'attention-error' : ''}>
                  {questionTooLong ? 'Try a shorter question.' : questionInvalid ? 'Use plain text without commands or attachment references.'
                    : 'The alert details above and your question go to Hermes and its model provider. Leave out passwords and private links.'}
                </p>
              </div>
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
              {error && <p role="alert">Refresh failed. Showing the last received status.</p>}
              <dl className="attention-facts">
                <div><dt>Source</dt><dd>{check.source}</dd></div>
                {check.source === 'Uptime Kuma' && <div><dt>Observation</dt><dd>
                  {check.observedAt != null ? <CheckTime at={check.observedAt} full />
                    : check.at === null || check.state === 'stale' ? 'No current reading' : 'Time unavailable'}
                </dd></div>}
                <div><dt>Snapshot time</dt><dd><CheckTime at={snapshotAt} full /></dd></div>
              </dl>
              {missingMonitor ? (
                <>
                  <p>Check whether the monitor is paused in Uptime Kuma. If the monitor was removed, Lumo will clear it when a complete inventory arrives.</p>
                  <button type="button" className="attention-link" onClick={openEditor}><Settings2 aria-hidden="true" />Edit watchlist</button>
                </>
              ) : check.state === 'stale' || snapshotAt === null ? (
                <p>Check the discovery collector and wait for a fresh snapshot.</p>
              ) : check.state === 'unknown' && <p>Check the latest readings in {check.source} or review your watchlist selection.</p>}
              {url && <a className="attention-link" href={url} target="_blank" rel="noopener noreferrer">Open {check.source}<ArrowUpRight aria-hidden="true" /></a>}
              {job?.key === check.key && <HermesResult job={job} />}
              {agentReason && <p id={agentHint} className="attention-agent-hint">{agentReason}</p>}
            </>
          ) : viewingResult && job ? <HermesResult job={job} name={jobName} /> : (
            <>
              <div className="attention-intro">
                <Mark state={head.state} />
                <div><h3>{head.title}</h3><p>{view ? countLabel(view.selected.length, 'selected check') : head.summary}</p></div>
              </div>
              {view && error && <p className="attention-error" role="status">{head.summary}. {error}</p>}
              {job && <HermesResult job={job} name={jobName}
                inspect={() => latestCheck ? inspect(latestCheck.key) : setPanel({ kind: 'result' })} />}
              {rows.length ? (
                <ul className="attention-rows">
                  {rows.map((row) => <CheckRow key={row.key} check={row} snapshotAt={snapshotAt} inspect={() => inspect(row.key)} />)}
                </ul>
              ) : view && <p>{view.selected.length ? 'No readings are available yet.' : 'Your dashboard stays quiet until you choose a check.'}</p>}
            </>
          )}
          footer={(dismiss) => editing ? (
            <>
              <p className="attention-editor-status" role="status">
                {draft.selected.length} / {draft.maxChecks} selected.{atLimit && <> <span>Limit reached. Deselect a check to add another.</span></>}
              </p>
              {(writeError || !draft.tag) && <p className="attention-editor-status attention-error" role="alert">
                {writeError || 'Reload the saved selection before saving.'}{conflict && ' Reloading discards this draft.'}
              </p>}
              <button type="button" onClick={openList} disabled={busy}>Cancel</button>
              {(conflict || !draft.tag) && <button type="button" onClick={reloadSelection} disabled={busy}>Reload saved selection</button>}
              <button type="button" className="primary attention-primary" onClick={save} disabled={busy || conflict || !draft?.tag}>{busy ? 'Working…' : 'Save watchlist'}</button>
            </>
          ) : confirming ? (
            <>
              <button type="button" onClick={backToCheck} disabled={busy}>Cancel</button>
              <button type="button" className="primary attention-primary" onClick={ask} disabled={busy || !!agentReason || !canSend}
                aria-describedby={agentReason ? agentHint : undefined}>{busy ? 'Sending…' : 'Send to Hermes'}</button>
            </>
          ) : (
            <>
              {check ? <button type="button" disabled={!!agentReason} aria-describedby={agentReason ? agentHint : undefined}
                onClick={() => { setQuestion(''); setComposer(check); setAlertChanged(false); setWriteError(''); setPanel({ kind: 'confirm', key: check.key }); }}>Ask Hermes</button>
                : !viewingResult && <button type="button" disabled={!view} onClick={openEditor}><Settings2 aria-hidden="true" />Edit watchlist</button>}
              <button type="button" className="primary attention-primary" onClick={dismiss}>Done</button>
            </>
          )}
        />
      )}
    </>
  );
}
