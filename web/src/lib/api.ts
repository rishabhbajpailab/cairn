import type { ApiToken, Edge, HistoryState, Item, LayoutEntry, Query, Scope, TypeInfo, View, ViewKind } from './types';

// The web UI sits behind the GitHub sign-in (ADR 0015); the API still wants a write-scoped token.
// Browser storage is a per-browser convenience only, so guard every access.
const TOKEN_KEY = 'cairn.token';

export function getToken(): string | null {
  try {
    return localStorage.getItem(TOKEN_KEY);
  } catch {
    return null;
  }
}

export function setToken(t: string) {
  try {
    localStorage.setItem(TOKEN_KEY, t);
  } catch {
    /* storage unavailable: token lives for this page only */
  }
  memoryToken = t;
}

export function clearToken() {
  try {
    localStorage.removeItem(TOKEN_KEY);
  } catch {
    /* nothing stored */
  }
  memoryToken = null;
}

/** Per-browser flags (e.g. "checklist already offered"). Never relied on for correctness. */
export function flag(name: string, set?: boolean): boolean {
  const key = `cairn.${name}`;
  try {
    if (set !== undefined) localStorage.setItem(key, set ? '1' : '');
    return localStorage.getItem(key) === '1';
  } catch {
    return !!set;
  }
}

let memoryToken: string | null = null;

export class ApiError extends Error {
  constructor(public status: number, public code: string, message: string) {
    super(message);
  }
}

async function call<T>(method: string, path: string, body?: unknown, contentType = 'application/json'): Promise<T> {
  const token = memoryToken ?? getToken();
  const res = await fetch(path, {
    method,
    headers: {
      ...(token ? { authorization: `Bearer ${token}` } : {}),
      ...(body !== undefined ? { 'content-type': contentType } : {}),
    },
    body: body === undefined ? undefined : contentType === 'application/json' ? JSON.stringify(body) : String(body),
  });
  if (res.status === 204) return undefined as T;
  const json = await res.json().catch(() => null);
  if (!res.ok) throw new ApiError(res.status, json?.error?.code ?? 'http', json?.error?.message ?? res.statusText);
  return json as T;
}

export const api = {
  capture: (text: string) => call<{ capture_id: string; item_id: string | null; type: string | null }>('POST', '/api/v1/capture', text, 'text/plain'),
  query: (q: Query) => call<Item[]>('POST', '/api/v1/query', q),
  item: (id: string) => call<Item>('GET', `/api/v1/items/${id}`),
  /** Shallow merge into the payload; a `null` value clears that field. */
  patch: (id: string, payload: Record<string, unknown>) => call<Item>('PATCH', `/api/v1/items/${id}`, { payload }),
  update: (id: string, body: { payload?: Record<string, unknown>; tags?: string[]; pinned?: boolean }) =>
    call<Item>('PATCH', `/api/v1/items/${id}`, body),
  create: (type: string, payload: Record<string, unknown>, tags: string[] = []) =>
    call<Item>('POST', '/api/v1/items', { type, payload, tags }),
  /** Run a plugin-declared action (`actions` in the type's plugin.json). */
  action: (id: string, name: string) => call<Item>('POST', `/api/v1/items/${id}/actions/${encodeURIComponent(name)}`),
  lifecycle: (id: string, to: 'active' | 'archived' | 'trashed') => call<void>('POST', `/api/v1/items/${id}/lifecycle`, { to }),
  edges: (id: string) => call<Edge[]>('GET', `/api/v1/items/${id}/edges`),
  link: (from: string, to: string, kind: string) => call<Edge>('POST', '/api/v1/edges', { from, to, kind }),
  unlink: (edgeId: string) => call<void>('DELETE', `/api/v1/edges/${edgeId}`),
  /** Between buckets as one undo step; leave out `from` to add, `to` to take out. */
  move: (id: string, from: string | null, to: string | null) =>
    call<{ edge: Edge | null }>('POST', `/api/v1/items/${id}/move`, { from, to }),
  types: () => call<{ types: TypeInfo[] }>('GET', '/api/v1/types'),
  /** Seed the "Getting started" checklist; a no-op if one was ever seeded. */
  onboard: () => call<{ created: boolean; bucket: string | null; steps: number }>('POST', '/api/v1/onboarding'),
  tokens: () => call<{ tokens: ApiToken[]; can_admin: boolean }>('GET', '/api/v1/tokens'),
  /** The token itself comes back once, here; Cairn keeps only its hash. */
  createToken: (name: string, scopes: Scope[]) =>
    call<{ token: string; entry: ApiToken }>('POST', '/api/v1/tokens', { name, scopes }),
  revokeToken: (id: string) => call<void>('DELETE', `/api/v1/tokens/${id}`),
  views: (kind?: ViewKind) => call<{ views: View[] }>('GET', `/api/v1/views${kind ? `?kind=${kind}` : ''}`),
  view: (id: string) => call<View>('GET', `/api/v1/views/${id}`),
  createView: (kind: ViewKind, name: string, query: Query = {}, config: Record<string, unknown> = {}) =>
    call<View>('POST', '/api/v1/views', { kind, name, query, config }),
  updateView: (id: string, body: { name?: string; query?: Query; config?: Record<string, unknown> }) =>
    call<View>('PATCH', `/api/v1/views/${id}`, body),
  deleteView: (id: string) => call<void>('DELETE', `/api/v1/views/${id}`),
  /** One batch, so one undo step. `null` takes an item's entry off the view. */
  setLayout: (id: string, entries: Record<string, LayoutEntry | null>) =>
    call<void>('PUT', `/api/v1/views/${id}/layout`, { entries }),
  history: () => call<HistoryState>('GET', '/api/v1/history'),
  /** `batch` is what the UI showed; the server refuses if something else is on top by now. */
  undo: (batch?: string) => call<{ batch: string; summary: string }>('POST', '/api/v1/undo', { batch }),
  redo: (batch?: string) => call<{ batch: string; summary: string }>('POST', '/api/v1/redo', { batch }),
};
