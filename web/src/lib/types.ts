// Mirrors crates/cairn-domain. Keep in sync with docs/data-model.md.

export type Lifecycle = 'active' | 'archived' | 'trashed';

export interface Item {
  id: string;
  type: string;
  type_version: number;
  title: string;
  payload: Record<string, unknown>;
  idx: Record<string, unknown>;
  tags: string[];
  lifecycle: Lifecycle;
  pinned: boolean;
  source: { kind: string; ref?: string; label?: string };
  created_at: string;
  updated_at: string;
  archived_at?: string;
  trashed_at?: string;
}

export interface Edge {
  id: string;
  from: string;
  to: string;
  kind: string;
  props: Record<string, unknown>;
  created_at: string;
}

export interface Query {
  types?: string[];
  tags_all?: string[];
  tags_any?: string[];
  tags_none?: string[];
  lifecycle?: Lifecycle[];
  where?: { field: string; op: string; value: unknown }[];
  text?: string;
  related_to?: { item: string; kind?: string; depth?: number };
  updated_since?: string;
  sort?: { field: string; dir?: 'asc' | 'desc' }[];
  limit?: number;
}

export interface TypeInfo {
  name: string;
  version: number;
  title: string;
  icon?: string;
  index: Record<string, string>;
  actions: Record<string, { discord_button?: string }>;
  views?: string;
  /** URL of the payload's JSON Schema (drives the generic editor). */
  schema?: string;
  /** false for types only the scheduler writes (task, task-run). */
  creatable?: boolean;
  /** payload field the title is derived from */
  title_from?: string;
}

export const EDGE_KINDS = ['relates', 'contains', 'blocks', 'derived-from', 'remind-about'] as const;

export type Scope = 'capture' | 'read' | 'write' | 'admin';

/** A row of the Integrations page (`GET /api/v1/tokens`). Never carries the token or its hash. */
export interface ApiToken {
  id: string | null;
  name: string;
  scopes: Scope[];
  /** `stored`: made in the app, revocable. `config`: from CAIRN_TOKENS in deploy/cairn.env. */
  source: 'stored' | 'config';
  created_at: string | null;
  revoked: boolean;
  /** The token this browser is using. */
  current: boolean;
}

export type ViewKind = 'canvas' | 'board' | 'table' | 'calendar';

export interface LayoutEntry {
  x: number;
  y: number;
  w?: number;
  h?: number;
  collapsed?: boolean;
}

/** A saved view (docs/data-model.md § View). Layout lives here, never on items. */
export interface View {
  id: string;
  kind: ViewKind;
  name: string;
  query: Query;
  layout: Record<string, LayoutEntry>;
  config: Record<string, unknown>;
}

export interface HistoryTop {
  batch: string;
  summary: string;
  at: string;
}

/** `GET /api/v1/history`: what undo and redo would do now. */
export interface HistoryState {
  undo: HistoryTop | null;
  redo: HistoryTop | null;
}
