<script lang="ts">
  // Item detail and editing: payload (schema-driven form or the plugin's own `editor`), tags,
  // pin, links, and lifecycle (archive, trash, restore). One glass window in the stack
  // (lib/route.svelte.ts): following a link opens the next window on top, and the windows
  // behind step back, still visible; tapping one returns to it. Live: refetches when the hub
  // reports a change to this item.
  import { tick } from 'svelte';
  import { setLifecycle } from '../actions';
  import { ApiError, api } from '../api';
  import { subscribe } from '../live';
  import { hasRenderer, types } from '../plugins';
  import { closeItem, closeTo, guardUnsaved, openItem } from '../route.svelte';
  import { FieldError, changes, finish, form as loadForm, isDirty, toDraft, type Draft, type Field } from '../schema';
  import type { FormHooks } from '../plugin-api';
  import { toast, toastError } from '../toast.svelte';
  import { EDGE_KINDS, type Edge, type Item, type TypeInfo } from '../types';
  import ItemForm from './ItemForm.svelte';
  import ItemView from './ItemView.svelte';

  /** `depth`: 0 for the bottom window; `count`: windows open in all. */
  let { id, depth = 0, count = 1 }: { id: string; depth?: number; count?: number } = $props();
  const above = $derived(count - 1 - depth);
  const top = $derived(above === 0);
  /** Only the top few windows fan out; deeper ones wait, hidden, at the back. */
  const SHOWN = 4;
  const shown = $derived(Math.min(count, SHOWN));
  const slot = $derived(Math.max(0, depth - (count - shown)));

  /** Written only by the scheduler: shown, never edited. */
  const READ_ONLY = new Set(['task-run']);

  let item = $state<Item | null>(null);
  let info = $state<TypeInfo | undefined>();
  let fieldList = $state<Field[]>([]);
  let hooks: FormHooks = {};
  let pluginEditor = $state(false);
  /** The plugin's own read-only overview (`detail` renderer), shown above the form. */
  let pluginDetail = $state(false);
  let initial = $state<Draft>({});
  let draft = $state<Draft>({});
  let edges = $state<Edge[]>([]);
  let others = $state<Record<string, Item | null>>({});
  let loadError = $state('');
  let formError = $state('');
  let errorField = $state('');
  let saving = $state(false);
  let staleNotice = $state(false);
  let tagInput = $state('');
  let linking = $state(false);
  let linkKind = $state<string>('relates');
  let linkQuery = $state('');
  let linkResults = $state<Item[]>([]);
  let closeBtn = $state<HTMLButtonElement>();

  const readonly = $derived(!!item && (READ_ONLY.has(item.type) || item.lifecycle === 'trashed'));
  const dirty = $derived(isDirty(initial, draft));

  async function load(target: string) {
    loadError = '';
    try {
      const next = await api.item(target);
      if (target !== id) return;
      // Payload editing, least to most custom: the base form from schema.json, the plugin's
      // `form` tweaks to it, or the plugin's own `editor` in its place (lib/plugin-api.ts).
      const [typeMap, f, own, overview] = await Promise.all([
        types(),
        loadForm(next.type),
        hasRenderer(next.type, 'editor'),
        hasRenderer(next.type, 'detail'),
      ]);
      pluginDetail = overview;
      info = typeMap.get(next.type);
      fieldList = f.fields;
      hooks = f.hooks;
      pluginEditor = own;
      setItem(next, true);
      await loadEdges(target);
    } catch (e) {
      loadError = e instanceof ApiError && e.status === 404 ? 'This item no longer exists.' : (e as Error).message;
    }
  }

  function setItem(next: Item, resetDraft: boolean) {
    item = next;
    if (resetDraft || !dirty) {
      initial = toDraft(fieldList, next.payload);
      draft = { ...initial };
      staleNotice = false;
    } else {
      staleNotice = true;
    }
  }

  async function loadEdges(target: string) {
    const es = await api.edges(target);
    if (target !== id) return;
    edges = es;
    const ids = [...new Set(es.map((e) => (e.from === target ? e.to : e.from)))].filter((x) => !(x in others));
    const got = await Promise.all(ids.map((x) => api.item(x).catch(() => null)));
    others = { ...others, ...Object.fromEntries(ids.map((x, i) => [x, got[i]])) };
  }

  $effect(() => {
    const target = id;
    item = null;
    edges = [];
    linking = false;
    load(target);
    return subscribe((e) => {
      if (e.kind.startsWith('edge.')) loadEdges(target).catch(() => {});
      else if (e.id === target) api.item(target).then((n) => target === id && setItem(n, false), () => {});
      else if (e.id in others) api.item(e.id).then((n) => (others = { ...others, [e.id]: n }), () => {});
    });
  });

  // Move focus into the panel once per opened item (not on every refresh).
  let focusedFor = '';
  $effect(() => {
    if (item && focusedFor !== item.id) {
      focusedFor = item.id;
      tick().then(() => closeBtn?.focus({ preventScroll: true }));
    }
  });

  // ── payload ──
  async function save(e?: SubmitEvent) {
    e?.preventDefault();
    if (!item || !dirty || saving) return;
    formError = '';
    errorField = '';
    let patch: Record<string, unknown>;
    try {
      patch = finish(hooks, item, changes(fieldList, initial, draft));
    } catch (err) {
      if (err instanceof FieldError) {
        formError = err.message;
        errorField = err.field;
        return;
      }
      throw err;
    }
    saving = true;
    try {
      setItem(await api.patch(item.id, patch), true);
      toast('Saved.');
    } catch (err) {
      formError = (err as Error).message;
    } finally {
      saving = false;
    }
  }

  function revert() {
    draft = { ...initial };
    formError = '';
    errorField = '';
    staleNotice = false;
  }

  // ── tags and pin (saved immediately) ──
  async function setTags(tags: string[]) {
    if (!item) return;
    try {
      setItem(await api.update(item.id, { tags }), false);
    } catch (e) {
      toastError(e);
    }
  }

  function addTags() {
    if (!item) return;
    const fresh = tagInput
      .split(/[,\s]+/)
      .map((t) => t.replace(/^#/, '').trim().toLowerCase())
      .filter((t) => t && !item!.tags.includes(t));
    tagInput = '';
    if (fresh.length) setTags([...item.tags, ...new Set(fresh)]);
  }

  function onTagKey(e: KeyboardEvent) {
    if (e.key === 'Enter' || e.key === ',') {
      e.preventDefault();
      addTags();
    } else if (e.key === 'Backspace' && !tagInput && item?.tags.length) {
      setTags(item.tags.slice(0, -1));
    }
  }

  async function togglePin() {
    if (!item) return;
    try {
      setItem(await api.update(item.id, { pinned: !item.pinned }), false);
    } catch (e) {
      toastError(e);
    }
  }

  // ── lifecycle ──
  async function lifecycle(to: 'active' | 'archived' | 'trashed') {
    if (!item) return;
    if (await setLifecycle([item], to)) {
      if (to === 'trashed') closeItem();
      else item = { ...item, lifecycle: to };
    }
  }

  // ── links ──
  let searchTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    if (!linking) return;
    const q = linkQuery.trim();
    clearTimeout(searchTimer);
    searchTimer = setTimeout(async () => {
      try {
        const found = await api.query(q ? { text: q, limit: 12 } : { limit: 12 });
        linkResults = found.filter((i) => i.id !== id);
      } catch {
        linkResults = [];
      }
    }, 200);
    return () => clearTimeout(searchTimer);
  });

  async function addLink(to: Item) {
    if (!item) return;
    try {
      await api.link(item.id, to.id, linkKind);
      others = { ...others, [to.id]: to };
      linking = false;
      linkQuery = '';
      await loadEdges(item.id);
    } catch (e) {
      toastError(e instanceof ApiError && e.status === 409 ? new Error('Those two are already linked that way.') : e);
    }
  }

  async function removeLink(edge: Edge) {
    try {
      await api.unlink(edge.id);
      edges = edges.filter((e) => e.id !== edge.id);
      toast(`Removed the “${edge.kind}” link.`, {
        label: 'Undo',
        run: async () => {
          try {
            await api.link(edge.from, edge.to, edge.kind);
            await loadEdges(id);
          } catch (e) {
            toastError(e);
          }
        },
      });
    } catch (e) {
      toastError(e);
    }
  }

  function otherTitle(x: string) {
    const o = others[x];
    if (o === undefined) return '…';
    if (o === null) return '(no longer exists)';
    return o.title || o.type;
  }

  // ── closing (the router asks before discarding unsaved edits) ──
  $effect(() => guardUnsaved(id, () => dirty));

  function requestClose() {
    closeItem();
  }

  function onKey(e: KeyboardEvent) {
    if (!top) return;
    if (e.key === 'Escape' && !e.defaultPrevented) {
      e.preventDefault();
      if (linking) linking = false;
      else requestClose();
    } else if (e.key === 'Enter' && (e.metaKey || e.ctrlKey) && dirty) {
      e.preventDefault();
      save();
    }
  }

  const fmt = (s?: string) => (s ? new Date(s).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' }) : '');
</script>

<svelte:window onkeydown={onKey} />

<div class="window" class:top class:buried={above >= SHOWN} style:--depth={depth} style:--above={above} style:--slot={slot} style:--shown={shown}>
<div class="sheet" role="dialog" aria-modal={top} aria-labelledby={`detail-title-${id}`} inert={!top}>
  <header class="sheet-head">
    <button bind:this={closeBtn} class="icon" onclick={requestClose} aria-label="Close" title="Close (Esc)">
      <span aria-hidden="true">✕</span>
    </button>
    <div class="sheet-title">
      <span class="badge">{info?.title ?? item?.type ?? ''}</span>
      <h2 id={`detail-title-${id}`}>{item?.title || (loadError ? 'Not found' : 'Loading…')}</h2>
    </div>
    {#if item}
      <button
        class="icon"
        class:on={item.pinned}
        onclick={togglePin}
        aria-pressed={item.pinned}
        aria-label={item.pinned ? 'Unpin' : 'Pin'}
        title={item.pinned ? 'Pinned: never archived or purged automatically. Click to unpin.' : 'Pin: keep it safe from automatic clean-up'}
      >
        <span aria-hidden="true">{item.pinned ? '★' : '☆'}</span>
      </button>
    {/if}
  </header>

  <div class="sheet-body">
    {#if loadError}
      <p class="error" role="alert">{loadError}</p>
    {:else if !item}
      <div class="skeleton"><span class="bar"></span><span class="bar"></span></div>
    {:else}
      {#if item.lifecycle !== 'active'}
        <p class="notice" role="status">
          {#if item.lifecycle === 'trashed'}
            In the trash since {fmt(item.trashed_at)}. It’s deleted for good once the trash retention passes (30 days by default). Restore it to edit.
          {:else}
            Archived {fmt(item.archived_at)}. It’s kept and searchable, just out of the way.
          {/if}
        </p>
      {/if}

      {#if pluginDetail && !pluginEditor}
        <section aria-label="Overview" class="overview">
          <ItemView {item} kind="detail" onchange={(n) => setItem(n, false)} />
        </section>
      {/if}

      <section aria-label="Content">
        {#if pluginEditor && !readonly}
          <ItemView {item} kind="editor" onchange={(n) => setItem(n, true)} />
        {:else}
          <form onsubmit={save} class="detail-form">
            <ItemForm fields={fieldList} bind:draft {readonly} {errorField} idPrefix={`d-${item.id}`} />
            {#if staleNotice}
              <p class="notice">This item changed somewhere else while you were editing. <button type="button" class="link" onclick={revert}>Load the latest</button></p>
            {/if}
            {#if formError}<p class="error" role="alert">{formError}</p>{/if}
            {#if !readonly}
              <div class="form-actions">
                <button type="button" onclick={revert} disabled={!dirty || saving}>Cancel</button>
                <button type="submit" disabled={!dirty || saving}>{saving ? 'Saving…' : 'Save'}</button>
              </div>
            {/if}
          </form>
        {/if}
      </section>

      <section aria-labelledby="tags-h">
        <h3 id="tags-h">Tags</h3>
        <div class="tag-edit">
          {#each item.tags as t (t)}
            <span class="tag-chip">
              #{t}
              {#if item.lifecycle !== 'trashed'}
                <button type="button" onclick={() => setTags(item!.tags.filter((x) => x !== t))} aria-label={`Remove tag ${t}`}>✕</button>
              {/if}
            </span>
          {/each}
          {#if item.lifecycle !== 'trashed'}
            <input
              bind:value={tagInput}
              onkeydown={onTagKey}
              onblur={addTags}
              placeholder={item.tags.length ? 'Add a tag' : 'Add tags (Enter to add)'}
              aria-label="Add a tag"
              autocapitalize="none"
              autocomplete="off"
            />
          {/if}
        </div>
      </section>

      <section aria-labelledby="links-h">
        <div class="section-head">
          <h3 id="links-h">Links</h3>
          {#if item.lifecycle !== 'trashed' && !linking}
            <button type="button" class="link" onclick={() => (linking = true)}>+ Link to…</button>
          {/if}
        </div>
        {#if linking}
          <div class="link-picker">
            <div class="row">
              <select bind:value={linkKind} aria-label="Link kind">
                {#each EDGE_KINDS as k}<option value={k}>{k}</option>{/each}
              </select>
              <!-- svelte-ignore a11y_autofocus -->
              <input bind:value={linkQuery} placeholder="Search by title" aria-label="Find an item to link" autofocus autocomplete="off" />
              <button type="button" onclick={() => (linking = false)}>Cancel</button>
            </div>
            <ul class="picker-results">
              {#each linkResults as r (r.id)}
                <li><button type="button" onclick={() => addLink(r)}><span class="badge">{r.type}</span> {r.title || '(untitled)'}</button></li>
              {:else}
                <li class="muted">{linkQuery ? 'No matches.' : 'Nothing to link yet.'}</li>
              {/each}
            </ul>
          </div>
        {/if}
        {#if edges.length}
          <ul class="links">
            {#each edges as e (e.id)}
              {@const out = e.from === item.id}
              {@const other = out ? e.to : e.from}
              <li>
                <span class="edge-kind" title={out ? 'This item → other' : 'Other → this item'}>{out ? '→' : '←'} {e.kind}</span>
                <button type="button" class="link grow" onclick={() => openItem(other)}>{otherTitle(other)}</button>
                {#if item.lifecycle !== 'trashed'}
                  <button type="button" class="icon small" onclick={() => removeLink(e)} aria-label={`Remove ${e.kind} link to ${otherTitle(other)}`} title="Remove link">✕</button>
                {/if}
              </li>
            {/each}
          </ul>
        {:else if !linking}
          <p class="muted">No links yet.</p>
        {/if}
      </section>

      <details class="meta">
        <summary>Details</summary>
        <dl>
          <dt>Created</dt><dd>{fmt(item.created_at)}</dd>
          <dt>Updated</dt><dd>{fmt(item.updated_at)}</dd>
          <dt>Source</dt><dd>{item.source.kind}{item.source.label ? ` (${item.source.label})` : ''}</dd>
          <dt>Id</dt><dd><code>{item.id}</code></dd>
        </dl>
      </details>
    {/if}
  </div>

  {#if item}
    <footer class="sheet-foot">
      {#if item.lifecycle === 'trashed'}
        <button onclick={() => lifecycle('active')}>Restore</button>
      {:else}
        {#if item.lifecycle === 'archived'}
          <button onclick={() => lifecycle('active')}>Unarchive</button>
        {:else}
          <button onclick={() => lifecycle('archived')} title="Keep it, but out of the way">Archive</button>
        {/if}
        <button class="danger" onclick={() => lifecycle('trashed')} title="Moves it to the trash; you can undo or restore it">Delete</button>
      {/if}
    </footer>
  {/if}
</div>
  {#if !top}
    <button class="window-cover" onclick={() => closeTo(depth)} aria-label={`Back to ${item?.title || 'this item'}`} title="Back to this item"></button>
  {/if}
</div>
