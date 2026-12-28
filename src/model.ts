export type User = { username: string; role: 'admin' | 'user' };
export type Session = { needsSetup: boolean; user: User | null };
export type Entry = {
  id: string;
  name: string;
  url: string;
  category: string;
  description: string;
  icon: string;
};
export type Theme = 'system' | 'light' | 'dark';
import type { Layout } from './studio';
export type Dashboard = Layout & { apps: Entry[]; favorites: string[]; widgets: string[]; theme: Theme };
export type Metrics = { version: string; revision: string; free: number | null; total: number | null };
export class ApiError extends Error {
  constructor(
    message: string,
    public status: number,
  ) {
    super(message);
  }
}
export async function api<T>(
  path: string,
  method = 'GET',
  value?: unknown,
  tag?: { current: string },
): Promise<T> {
  const response = await fetch('/api/' + path, {
    method,
    cache: 'no-store',
    credentials: 'same-origin',
    redirect: 'error',
    headers:
      value === undefined
        ? {}
        : {
            'X-Lumo': '1',
            'Content-Type': 'application/json',
            ...(tag?.current ? { 'If-Match': tag.current } : {}),
          },
    body: value === undefined ? undefined : JSON.stringify(value),
    signal: AbortSignal.timeout(15000),
  });
  const result = response.status === 204 ? null : await response.json();
  if (!response.ok) throw new ApiError(result?.error || 'Request failed. Please try again.', response.status);
  if (tag) tag.current = response.headers.get('etag') || '';
  return result;
}
export function message(error: unknown) {
  return error instanceof ApiError
    ? error.message
    : 'Cannot reach Lumo. Check your connection and try again.';
}
export function safeUrl(input: string) {
  try {
    const u = new URL(input);
    if (!['http:', 'https:'].includes(u.protocol) || u.username || u.password) return null;
    return u.href;
  } catch {
    return null;
  }
}
export function matching(items: Entry[], query: string) {
  const terms = query.toLowerCase().trim().split(/\s+/);
  return items.filter((a) => {
    const text = [a.name, a.description, a.category, new URL(a.url).hostname].join(' ').toLowerCase();
    return terms.every((t) => text.includes(t));
  });
}
const capacityNumber = new Intl.NumberFormat('en', { maximumFractionDigits: 1 });
export function capacity(bytes: number) {
  if (bytes >= 1e12) return `${capacityNumber.format(bytes / 1e12)} TB`;
  // Use smaller units only where GB would round positive space to zero.
  if (bytes === 0 || bytes >= 0.05e9) return `${capacityNumber.format(bytes / 1e9)} GB`;
  if (bytes >= 1e6) return `${capacityNumber.format(bytes / 1e6)} MB`;
  if (bytes >= 1e3) return `${capacityNumber.format(bytes / 1e3)} KB`;
  return bytes < 1 ? '<1 B' : `${capacityNumber.format(bytes)} B`;
}
