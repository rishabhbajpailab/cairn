// Contract for plugins/types/*/views.js (ADR 0006). Plugins are plain ES modules.
//
// Editing has three levels; a plugin picks the least it needs:
//   1. nothing:   the base form, generated from schema.json, edits the payload
//   2. `form`:    tweak the base form: relabel, hide or reorder fields, give a field its own
//                 UI (`render`), add validation (`validate`) or adjust what's saved (`beforeSave`)
//   3. `editor`:  replace the payload form entirely with your own renderer
// Tags, pin, links and archive/delete/restore belong to every item and are always the app's.
import type { Edge, Item, Query } from './types';

export interface RendererCtx {
  patch(partial: Record<string, unknown>): Promise<void>;
  /** Run one of the type's `actions` from plugin.json (patch, snooze, lifecycle). */
  action(name: string): Promise<void>;
  link(toId: string, kind: string): Promise<void>;
  /** Open another item in a window on top (the back button closes it). */
  navigate(id: string): void;
  /** Read-only: items matching a query (docs/data-model.md § Query). Since 1.1.0. */
  query(q: Query): Promise<Item[]>;
  /** Read-only: every link touching this item. Since 1.1.0. */
  edges(): Promise<Edge[]>;
  theme: 'light' | 'dark';
}

export interface Mounted {
  update(item: Item): void;
  destroy(): void;
}

export type Renderer = (el: HTMLElement, item: Item, ctx: RendererCtx) => Mounted;

export type RendererKind = 'card' | 'node' | 'detail' | 'editor';

/** A field input of the plugin's own. `value` is the payload value (undefined when unset);
 *  call `set(v)` on every change (`undefined` clears an optional field). */
export type FieldRenderer = (
  el: HTMLElement,
  field: { key: string; label: string; required: boolean; value: unknown; readonly: boolean; set(v: unknown): void },
) => { update(value: unknown): void; destroy(): void };

export interface FieldOverride {
  label?: string;
  help?: string;
  hidden?: boolean;
  render?: FieldRenderer;
}

/** Field key -> message, or one message for the whole form. Empty/undefined means valid. */
export type ValidationResult = Record<string, string> | string | undefined | null;

export interface FormHooks {
  /** Per-field overrides, keyed by payload field. */
  fields?: Record<string, FieldOverride>;
  /** Field keys to show first, in this order; the rest follow in schema order. */
  order?: string[];
  /** Runs before every save, on the payload as it would be after the save. */
  validate?(payload: Record<string, unknown>, item: Item | null): ValidationResult;
  /** Adjust the outgoing change set (create: the full payload; edit: only changed keys,
   *  `null` clears). Return the object to send. */
  beforeSave?(changes: Record<string, unknown>, ctx: { payload: Record<string, unknown>; item: Item | null }): Record<string, unknown>;
}

export interface TypeViews {
  card?: Renderer;
  node?: Renderer;
  detail?: Renderer;
  editor?: Renderer;
  form?: FormHooks;
}
