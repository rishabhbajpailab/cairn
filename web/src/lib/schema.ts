// Turns a type plugin's payload JSON Schema (plugins/types/*/schema.json) into form fields
// for the generic editor. The server validates every write against the same schema, so this
// only has to be good enough to build a sensible form; it never decides what's valid.
import { types } from './plugins';

type JsonSchema = {
  type?: string | string[];
  enum?: unknown[];
  format?: string;
  description?: string;
  default?: unknown;
  minimum?: number;
  maximum?: number;
  properties?: Record<string, JsonSchema>;
  required?: string[];
};

export type FieldKind = 'text' | 'longtext' | 'bool' | 'int' | 'number' | 'enum' | 'datetime' | 'color' | 'json';

export interface Field {
  key: string;
  label: string;
  kind: FieldKind;
  required: boolean;
  options?: string[];
  min?: number;
  max?: number;
  help?: string;
  default?: unknown;
}

/** Free-text fields that read better as a multi-line box. */
const LONG = new Set(['notes', 'context', 'description', 'body', 'summary']);

const cache = new Map<string, Promise<Field[]>>();

export function fields(typeName: string): Promise<Field[]> {
  if (!cache.has(typeName)) cache.set(typeName, load(typeName));
  return cache.get(typeName)!;
}

async function load(typeName: string): Promise<Field[]> {
  const info = (await types()).get(typeName);
  if (!info?.schema) return [];
  try {
    const res = await fetch(info.schema);
    if (!res.ok) return [];
    return fromSchema((await res.json()) as JsonSchema, info.title_from);
  } catch {
    return [];
  }
}

export function fromSchema(schema: JsonSchema, titleFrom?: string): Field[] {
  const required = new Set(schema.required ?? []);
  const out: Field[] = [];
  for (const [key, s] of Object.entries(schema.properties ?? {})) {
    const t = Array.isArray(s.type) ? s.type.find((x) => x !== 'null') : s.type;
    let kind: FieldKind;
    if (s.enum) kind = 'enum';
    else if (t === 'boolean') kind = 'bool';
    else if (t === 'integer') kind = 'int';
    else if (t === 'number') kind = 'number';
    else if (t === 'string' && s.format === 'date-time') kind = 'datetime';
    else if (t === 'string' && key === 'color') kind = 'color';
    else if (t === 'string') kind = key !== titleFrom && LONG.has(key) ? 'longtext' : 'text';
    else kind = 'json';
    out.push({
      key,
      label: humanize(key),
      kind,
      required: required.has(key),
      options: s.enum?.map(String),
      min: s.minimum,
      max: s.maximum,
      help: s.description,
      default: s.default,
    });
  }
  // The title field first, then required fields, then the rest in schema order.
  const rank = (f: Field) => (f.key === titleFrom ? 0 : f.required ? 1 : 2);
  return out.map((f, i) => [f, i] as const).sort((a, b) => rank(a[0]) - rank(b[0]) || a[1] - b[1]).map(([f]) => f);
}

function humanize(key: string): string {
  const s = key.replace(/[_-]+/g, ' ');
  return s.charAt(0).toUpperCase() + s.slice(1);
}

// ── values <-> form inputs ───────────────────────────────────────────────────

/** What an <input>/<select>/<textarea> holds for a field. Booleans stay booleans. */
export type Draft = Record<string, string | boolean>;

export function toDraft(fs: Field[], payload: Record<string, unknown>): Draft {
  const d: Draft = {};
  for (const f of fs) {
    const v = payload[f.key];
    if (f.kind === 'bool') d[f.key] = v === undefined ? f.default === true : v === true;
    else if (v === undefined || v === null) d[f.key] = '';
    else if (f.kind === 'datetime') d[f.key] = toLocalInput(String(v));
    else if (f.kind === 'json') d[f.key] = JSON.stringify(v, null, 2);
    else d[f.key] = String(v);
  }
  return d;
}

export class FieldError extends Error {
  constructor(public field: string, message: string) {
    super(message);
  }
}

/** Parse a draft back into payload values. Empty optional fields become `null` (clear). */
export function fromDraft(fs: Field[], d: Draft): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const f of fs) {
    const raw = d[f.key];
    if (f.kind === 'bool') {
      out[f.key] = raw === true;
      continue;
    }
    const s = typeof raw === 'string' ? raw : '';
    if (f.kind === 'text' || f.kind === 'longtext') {
      // Keep text as typed; an empty optional field is cleared rather than stored as "".
      out[f.key] = s.trim() === '' && !f.required ? null : s;
      continue;
    }
    if (s.trim() === '') {
      if (f.required) throw new FieldError(f.key, `${f.label} is required`);
      out[f.key] = null;
      continue;
    }
    switch (f.kind) {
      case 'int':
      case 'number': {
        const n = Number(s);
        if (!Number.isFinite(n) || (f.kind === 'int' && !Number.isInteger(n))) {
          throw new FieldError(f.key, `${f.label} must be a ${f.kind === 'int' ? 'whole number' : 'number'}`);
        }
        out[f.key] = n;
        break;
      }
      case 'datetime': {
        const t = new Date(s);
        if (Number.isNaN(t.getTime())) throw new FieldError(f.key, `${f.label} isn't a valid date`);
        out[f.key] = t.toISOString();
        break;
      }
      case 'json':
        try {
          out[f.key] = JSON.parse(s);
        } catch {
          throw new FieldError(f.key, `${f.label} isn't valid JSON`);
        }
        break;
      default:
        out[f.key] = s;
    }
  }
  return out;
}

/** Parse only the fields the user changed (so a save is a minimal patch and untouched
 *  values, such as a datetime with seconds, are never rewritten). */
export function changes(fs: Field[], initial: Draft, current: Draft): Record<string, unknown> {
  const changed = fs.filter((f) => initial[f.key] !== current[f.key]);
  return fromDraft(changed, current);
}

export function isDirty(initial: Draft, current: Draft): boolean {
  return Object.keys(current).some((k) => initial[k] !== current[k]);
}

/** For a create: drop the cleared (null) fields entirely. */
export function compact(p: Record<string, unknown>): Record<string, unknown> {
  return Object.fromEntries(Object.entries(p).filter(([, v]) => v !== null));
}

/** ISO instant -> value for <input type="datetime-local"> in the browser's zone. */
export function toLocalInput(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return '';
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}
