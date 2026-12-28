import { useState } from 'react';
import { Check, Plus, FolderOpen } from 'lucide-react';
import type { Dashboard } from './model';
import type { Group } from './studio';

export function GroupEditor({
  data,
  group,
  busy,
  save,
}: {
  data: Dashboard;
  group?: Group;
  busy: boolean;
  save: (groups: Group[]) => void;
}) {
  const [name, setName] = useState(group?.name ?? '');
  const [items, setItems] = useState(group?.items ?? []);
  const [confirm, setConfirm] = useState(false);
  const others = data.groups.filter((g) => g.id !== group?.id);
  const taken = new Set(others.flatMap((g) => g.items));
  const available = data.apps.filter((a) => !taken.has(a.id));
  const duplicate = others.some((g) => g.name.toLowerCase() === name.trim().toLowerCase());
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        if (busy || !name.trim() || !items.length || duplicate) return;
        const next = { id: group?.id ?? crypto.randomUUID(), name: name.trim(), items };
        save(group ? data.groups.map((g) => (g.id === group.id ? next : g)) : [...data.groups, next]);
      }}
    >
      <label>
        Group name
        <input
          required
          value={name}
          onChange={(e) => setName(e.target.value)}
          maxLength={36}
          placeholder="Media tools"
        />
      </label>
      {duplicate && <small>Choose a different group name.</small>}
      <p>
        {available.length
          ? 'Select shortcuts. Favorites stay on your home screen.'
          : 'Add an ungrouped app first.'}
      </p>
      <div className="groupChoices">
        {available.map((a) => {
          const picked = items.includes(a.id);
          return (
            <button
              type="button"
              className="result"
              key={a.id}
              aria-pressed={picked}
              aria-label={'Include ' + a.name}
              disabled={busy}
              onClick={() => setItems(picked ? items.filter((id) => id !== a.id) : [...items, a.id])}
            >
              {picked ? <Check /> : <Plus />}
              <b>{a.name}</b>
              <small>{new URL(a.url).hostname}</small>
            </button>
          );
        })}
      </div>
      <button className="primary" disabled={busy || !name.trim() || !items.length || duplicate}>
        Save group
      </button>
      {group && (
        <button
          type="button"
          className="danger"
          disabled={busy}
          onClick={() => (confirm ? save(others) : setConfirm(true))}
        >
          <FolderOpen />
          {confirm ? 'Confirm ungroup · Keep apps' : 'Ungroup'}
        </button>
      )}
    </form>
  );
}
