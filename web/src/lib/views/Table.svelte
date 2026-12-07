<script lang="ts">
  // Table view (M2): every item as a row, filtered by type, tags, lifecycle, title and the
  // plugin-declared indexed fields (the only payload fields the core can query, invariant 3).
  // A filter can be saved as a table view, so it's one click away in any browser.
  import { api } from '../api';
  import { undo } from '../history.svelte';
  import { subscribe } from '../live';
  import { types } from '../plugins';
  import { openItem } from '../route.svelte';
  import { toast, toastError } from '../toast.svelte';
  import type { Item, Lifecycle, Query, TypeInfo, View } from '../types';

  const LIMIT = 500;
  type Op = 'eq' | 'ne' | 'lt' | 'lte' | 'gt' | 'gte' | 'contains' | 'exists';
  interface Filter {
    field: string;
    op: Op;
    value: string;
  }
  const OPS: Record<string, { op: Op; label: string }[]> = {
    bool: [
      { op: 'eq', label: 'is' },
      { op: 'exists', label: 'is set' },
    ],
    datetime: [
      { op: 'lt', label: 'before' },
      { op: 'gt', label: 'after' },
      { op: 'exists', label: 'is set' },
    ],
    int: [
      { op: 'eq', label: '=' },
      { op: 'ne', label: '≠' },
      { op: 'lt', label: '<' },
      { op: 'lte', label: '≤' },
      { op: 'gt', label: '>' },
      { op: 'gte', label: '≥' },
      { op: 'exists', label: 'is set' },
    ],
    string: [
      { op: 'eq', label: 'is' },
      { op: 'ne', label: 'is not' },
      { op: 'contains', label: 'contains' },
      { op: 'exists', label: 'is set' },
    ],
  };
  const opsFor = (kind: string) => OPS[kind] ?? OPS.string;

  let typeMap = $state<Map<string, TypeInfo>>(new Map());
  let type = $state('');
  let lifecycle = $state<Lifecycle | 'any'>('active');
  let text = $state('');
  let tagsAll = $state('');
  let tagsAny = $state('');
  let tagsNone = $state('');
  let filters = $state<Filter[]>([]);
  let sort = $state<{ field: string; dir: 'asc' | 'desc' }>({ field: 'updated_at', dir: 'desc' });

  let rows = $state<Item[]>([]);
  let error = $state('');
  let loaded = $state(false);
  let views = $state<View[]>([]);
  let current = $state<View | null>(null);
  let saving = $state<string | null>(null); // name being typed for a new saved view
  /** The form as it was when `current` was loaded or saved, to tell if it has changed. */
  let baseline = $state('');

  /** Indexed fields to filter on and show as columns: the chosen type's, or every type's. */
  const fields = $derived.by(() => {
    const out = new Map<string, string>();
    const list = type ? [typeMap.get(type)].filter((t): t is TypeInfo => !!t) : [...typeMap.values()];
    for (const t of list) for (const [k, kind] of Object.entries(t.index ?? {})) if (!out.has(k)) out.set(k, kind);
    return out;
  });
  const columns = $derived.by(() => {
    // With no type picked, only fields some row actually has (keeps the table narrow).
    const keys = [...fields.keys()];
    return type ? keys : keys.filter((k) => rows.some((r) => r.idx[k] !== undefined)).slice(0, 6);
  });

  const list = (s: string) =>
    s
      .split(',')
      .map((t) => t.trim().replace(/^#/, '').toLowerCase())
      .filter(Boolean);

  /** Number inputs bind numbers, the rest strings. */
  const raw = (f: Filter) => String(f.value ?? '').trim();

  function value(f: Filter, kind: string): unknown {
    const v = raw(f);
    if (kind === 'bool') return v !== 'false';
    if (kind === 'int') return Number(v);
    if (kind === 'datetime') {
      if (/^\d{4}-\d{2}-\d{2}$/.test(v)) return new Date(`${v}T00:00`).toISOString();
      return v; // "+2d", "-1w" or RFC 3339: the server resolves and canonicalises it
    }
    return v;
  }

  function buildQuery(): Query {
    const q: Query = { limit: LIMIT, sort: [{ field: sort.field, dir: sort.dir }] };
    if (type) q.types = [type];
    if (lifecycle === 'any') q.lifecycle = ['active', 'archived', 'trashed'];
    else if (lifecycle !== 'active') q.lifecycle = [lifecycle];
    if (text.trim()) q.text = text.trim();
    if (list(tagsAll).length) q.tags_all = list(tagsAll);
    if (list(tagsAny).length) q.tags_any = list(tagsAny);
    if (list(tagsNone).length) q.tags_none = list(tagsNone);
    const where = filters
      .filter((f) => f.field && (f.op === 'exists' || raw(f) !== ''))
      .map((f) => {
        const kind = fields.get(f.field) ?? 'string';
        return { field: `idx.${f.field}`, op: f.op, value: f.op === 'exists' ? true : value(f, kind) };
      });
    if (where.length) q.where = where;
    return q;
  }

  /** Put a saved view's query back into the form. */
  function applyQuery(q: Query) {
    type = q.types?.[0] ?? '';
    const lc = q.lifecycle ?? [];
    lifecycle = lc.length === 3 ? 'any' : ((lc[0] as Lifecycle) ?? 'active');
    text = q.text ?? '';
    tagsAll = (q.tags_all ?? []).join(', ');
    tagsAny = (q.tags_any ?? []).join(', ');
    tagsNone = (q.tags_none ?? []).join(', ');
    filters = (q.where ?? []).map((w) => ({
      field: w.field.replace(/^idx\./, ''),
      op: w.op as Op,
      value: w.op === 'exists' ? '' : String(w.value),
    }));
    const s = q.sort?.[0];
    sort = s ? { field: s.field, dir: s.dir ?? 'asc' } : { field: 'updated_at', dir: 'desc' };
  }

  async function refresh() {
    try {
      rows = await api.query(buildQuery());
      error = '';
    } catch (e) {
      error = (e as Error).message;
    } finally {
      loaded = true;
    }
  }

  async function loadViews() {
    try {
      views = (await api.views('table')).views;
      if (current) current = views.find((v) => v.id === current?.id) ?? null;
    } catch {
      /* saved views are optional */
    }
  }

  function toggleSort(field: string) {
    sort = sort.field === field ? { field, dir: sort.dir === 'asc' ? 'desc' : 'asc' } : { field, dir: field.endsWith('_at') ? 'desc' : 'asc' };
  }

  function addFilter() {
    const first = [...fields.keys()][0];
    if (!first) return;
    filters = [...filters, { field: first, op: opsFor(fields.get(first) ?? 'string')[0].op, value: '' }];
  }

  function clearAll() {
    current = null;
    applyQuery({});
  }

  const snapshot = () => JSON.stringify({ ...buildQuery(), limit: undefined });

  function pickView(id: string) {
    const v = views.find((x) => x.id === id) ?? null;
    current = v;
    if (v) applyQuery(v.query);
    baseline = snapshot();
  }

  async function saveNew(e: SubmitEvent) {
    e.preventDefault();
    if (!saving?.trim()) return;
    try {
      const q = buildQuery();
      delete q.limit;
      current = await api.createView('table', saving.trim(), q);
      baseline = snapshot();
      saving = null;
      await loadViews();
      toast(`Saved the view “${current.name}”.`);
    } catch (err) {
      toastError(err);
    }
  }

  async function saveCurrent() {
    if (!current) return;
    try {
      const q = buildQuery();
      delete q.limit;
      current = await api.updateView(current.id, { query: q });
      baseline = snapshot();
      await loadViews();
      toast(`Updated “${current.name}”.`, { label: 'Undo', run: undo });
    } catch (err) {
      toastError(err);
    }
  }

  async function deleteCurrent() {
    if (!current) return;
    const name = current.name;
    try {
      await api.deleteView(current.id);
      current = null;
      await loadViews();
      toast(`Deleted the view “${name}”.`, { label: 'Undo', run: undo });
    } catch (err) {
      toastError(err);
    }
  }

  function cell(item: Item, key: string, kind: string): string {
    const v = item.idx[key];
    if (v === undefined || v === null) return '';
    if (kind === 'bool') return v ? '✓' : '';
    if (kind === 'datetime' && typeof v === 'string') {
      const d = new Date(v);
      return isNaN(d.getTime()) ? v : d.toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
    }
    return String(v);
  }

  const when = (s: string) => new Date(s).toLocaleDateString(undefined, { month: 'short', day: 'numeric', year: 'numeric' });

  // Re-query whenever a filter changes (debounced for typing), and on live changes.
  let timer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    JSON.stringify([type, lifecycle, text, tagsAll, tagsAny, tagsNone, filters, sort]);
    clearTimeout(timer);
    timer = setTimeout(refresh, 200);
  });
  $effect(() => {
    types().then((m) => (typeMap = m));
    loadViews();
    let t2: ReturnType<typeof setTimeout> | undefined;
    const off = subscribe((e) => {
      clearTimeout(t2);
      t2 = setTimeout(() => (e.kind === 'view.changed' ? loadViews() : refresh()), 250);
    });
    return () => {
      clearTimeout(t2);
      clearTimeout(timer);
      off();
    };
  });

  const dirty = $derived(!!current && snapshot() !== baseline);
</script>

<div class="toolbar">
  <label>
    <span class="sr-only">Saved view</span>
    <select value={current?.id ?? ''} onchange={(e) => pickView((e.currentTarget as HTMLSelectElement).value)}>
      <option value="">Unsaved filter</option>
      {#each views as v (v.id)}<option value={v.id}>{v.name}</option>{/each}
    </select>
  </label>
  {#if saving !== null}
    <form class="inline-form" onsubmit={saveNew}>
      <input bind:value={saving} placeholder="Name this view" aria-label="View name" maxlength="80" />
      <button type="submit" disabled={!saving.trim()}>Save</button>
      <button type="button" onclick={() => (saving = null)}>Cancel</button>
    </form>
  {:else}
    {#if current}
      <button onclick={saveCurrent} disabled={!dirty}>Save changes</button>
      <button class="link" onclick={deleteCurrent}>Delete view</button>
    {/if}
    <button onclick={() => (saving = '')}>Save as view…</button>
    <button class="link" onclick={clearAll}>Clear filters</button>
  {/if}
</div>

<form class="table-filters panel" onsubmit={(e) => e.preventDefault()}>
  <label>
    Type
    <select bind:value={type}>
      <option value="">Any</option>
      {#each [...typeMap.values()] as t (t.name)}<option value={t.name}>{t.title}</option>{/each}
    </select>
  </label>
  <label>
    Status
    <select bind:value={lifecycle}>
      <option value="active">Active</option>
      <option value="archived">Archived</option>
      <option value="trashed">Trash</option>
      <option value="any">Any</option>
    </select>
  </label>
  <label class="grow">Title <input type="search" bind:value={text} placeholder="Words in the title" /></label>
  <label>All of these tags <input bind:value={tagsAll} placeholder="admin, urgent" /></label>
  <label>Any of these <input bind:value={tagsAny} placeholder="home, work" /></label>
  <label>None of these <input bind:value={tagsNone} placeholder="someday" /></label>

  {#each filters as f, i (i)}
    {@const kind = fields.get(f.field) ?? 'string'}
    <div class="where-row">
      <select bind:value={f.field} aria-label="Field" onchange={() => (f.op = opsFor(fields.get(f.field) ?? 'string')[0].op)}>
        {#each [...fields.keys()] as k}<option value={k}>{k}</option>{/each}
      </select>
      <select bind:value={f.op} aria-label="Comparison">
        {#each opsFor(kind) as o}<option value={o.op}>{o.label}</option>{/each}
      </select>
      {#if f.op !== 'exists'}
        {#if kind === 'bool'}
          <select bind:value={f.value} aria-label="Value">
            <option value="true">yes</option>
            <option value="false">no</option>
          </select>
        {:else if kind === 'int'}
          <input type="number" bind:value={f.value} aria-label="Value" />
        {:else if kind === 'datetime'}
          <input bind:value={f.value} aria-label="Value" placeholder="+2d, -1w or 2027-01-31" />
        {:else}
          <input bind:value={f.value} aria-label="Value" />
        {/if}
      {/if}
      <button type="button" class="icon small" aria-label="Remove filter" onclick={() => (filters = filters.filter((_, j) => j !== i))}>✕</button>
    </div>
  {/each}
  {#if fields.size}
    <button type="button" class="link" onclick={addFilter}>+ Filter on a field</button>
  {/if}
</form>

{#if error}<p class="error" role="alert">{error}</p>{/if}

<div class="table-wrap">
  <table class="items-table">
    <thead>
      <tr>
        {#each [['title', 'Title'], ['type', 'Type']] as [f, label]}
          <th aria-sort={sort.field === f ? (sort.dir === 'asc' ? 'ascending' : 'descending') : undefined}>
            <button class="th-sort" onclick={() => toggleSort(f)}>{label}{sort.field === f ? (sort.dir === 'asc' ? ' ▲' : ' ▼') : ''}</button>
          </th>
        {/each}
        <th>Tags</th>
        {#each columns as k (k)}
          {@const f = `idx.${k}`}
          <th aria-sort={sort.field === f ? (sort.dir === 'asc' ? 'ascending' : 'descending') : undefined}>
            <button class="th-sort" onclick={() => toggleSort(f)}>{k}{sort.field === f ? (sort.dir === 'asc' ? ' ▲' : ' ▼') : ''}</button>
          </th>
        {/each}
        <th aria-sort={sort.field === 'updated_at' ? (sort.dir === 'asc' ? 'ascending' : 'descending') : undefined}>
          <button class="th-sort" onclick={() => toggleSort('updated_at')}>Updated{sort.field === 'updated_at' ? (sort.dir === 'asc' ? ' ▲' : ' ▼') : ''}</button>
        </th>
      </tr>
    </thead>
    <tbody>
      {#each rows as item (item.id)}
        <tr class="row-link" tabindex="0" onclick={() => openItem(item.id)} onkeydown={(e) => e.key === 'Enter' && openItem(item.id)}>
          <td class="title-cell">{#if item.pinned}<span class="pin" title="Pinned">★</span> {/if}{item.title || '(untitled)'}</td>
          <td class="muted">{typeMap.get(item.type)?.title ?? item.type}</td>
          <td>{#each item.tags as t}<span class="tag">#{t}</span> {/each}</td>
          {#each columns as k (k)}<td>{cell(item, k, fields.get(k) ?? 'string')}</td>{/each}
          <td class="muted nowrap">{when(item.updated_at)}</td>
        </tr>
      {:else}
        {#if loaded}
          <tr><td colspan={4 + columns.length} class="muted empty-filter">Nothing matches these filters.</td></tr>
        {/if}
      {/each}
    </tbody>
  </table>
</div>
{#if rows.length >= LIMIT}<p class="muted small">Showing the first {LIMIT}. Narrow the filters to see the rest.</p>{/if}
