<script lang="ts">
  import { setLifecycle } from '../actions';
  import { api, flag } from '../api';
  import { subscribe } from '../live';
  import { openItem } from '../route.svelte';
  import type { Item, Lifecycle, Query } from '../types';
  import ItemView from './ItemView.svelte';
  import NewItem from './NewItem.svelte';

  let { ongotocanvas }: { ongotocanvas?: () => void } = $props();

  type Filter = 'recent' | 'all' | 'archived' | 'trashed';
  const FILTERS: { id: Filter; label: string }[] = [
    { id: 'recent', label: 'Last 7 days' },
    { id: 'all', label: 'All' },
    { id: 'archived', label: 'Archived' },
    { id: 'trashed', label: 'Trash' },
  ];
  let filter = $state<Filter>('recent');
  let search = $state('');
  let selecting = $state(false);
  let selected = $state(new Set<string>());
  let creating = $state(false);

  function listQuery(f: Filter, text: string): Query {
    const q: Query = { limit: 200 };
    if (f === 'recent') q.updated_since = '-7d';
    if (f === 'archived' || f === 'trashed') q.lifecycle = [f as Lifecycle];
    if (text.trim()) q.text = text.trim();
    return q;
  }

  const ONBOARDING = 'onboarding';
  const EXAMPLES = [
    { text: 'todo: ', label: 'todo:', hint: 'a to-do with a checkbox' },
    { text: 'htt: ', label: 'htt:', hint: 'hold that thought: park it for later' },
    { text: '', label: 'plain text', hint: 'lands in the inbox tagged #unsorted' },
  ];

  let items = $state<Item[]>([]);
  let steps = $state<Item[]>([]);
  let checklist = $state<Item | null>(null);
  let loaded = $state(false);
  let text = $state('');
  let error = $state('');
  let notice = $state('');
  let busy = $state(false);
  let input: HTMLInputElement;

  // The checklist has its own panel in the default view; elsewhere its steps are ordinary items.
  const plain = $derived(filter === 'recent' && !search.trim());
  const rest = $derived(plain ? items.filter((i) => !i.tags.includes(ONBOARDING)) : items);
  const picked = $derived(rest.filter((i) => selected.has(i.id)));
  const done = $derived(steps.filter((s) => s.payload.done === true).length);

  async function refresh() {
    try {
      const [recent, stepItems, buckets] = await Promise.all([
        api.query(listQuery(filter, search)),
        api.query({ types: ['todo'], tags_any: [ONBOARDING], limit: 50 }),
        api.query({ types: ['bucket'], tags_any: [ONBOARDING], lifecycle: ['active', 'archived', 'trashed'], limit: 1 }),
      ]);
      items = recent;
      selected = new Set([...selected].filter((id) => recent.some((i) => i.id === id)));
      steps = stepItems.sort((a, b) => a.created_at.localeCompare(b.created_at));
      checklist = buckets[0] ?? null;
      error = '';
      if (!loaded) {
        loaded = true;
        await maybeSeed();
      }
    } catch (e) {
      error = (e as Error).message;
      loaded = true;
    }
  }

  /** First visit to a brand-new Cairn: seed the checklist once. The server is idempotent
   *  (it never re-seeds a checklist you archived or trashed); the flag just avoids asking. */
  async function maybeSeed() {
    if (items.length || steps.length || flag('onboarding.offered')) return;
    const anything = await api.query({ lifecycle: ['active', 'archived', 'trashed'], limit: 1 });
    if (anything.length) return;
    flag('onboarding.offered', true);
    await seed();
  }

  async function seed() {
    busy = true;
    try {
      const r = await api.onboard();
      notice = r.created ? 'Added a “Getting started” checklist to walk you through setup.' : 'The checklist already exists (it may be archived).';
      await refresh();
    } catch (e) {
      error = (e as Error).message;
    } finally {
      busy = false;
    }
  }

  async function archiveChecklist() {
    busy = true;
    try {
      await Promise.all([...steps, ...(checklist?.lifecycle === 'active' ? [checklist] : [])].map((i) => api.lifecycle(i.id, 'archived')));
      notice = 'Checklist archived. You’ll find it again under archived items.';
      await refresh();
    } catch (e) {
      error = (e as Error).message;
    } finally {
      busy = false;
    }
  }

  async function capture(e: SubmitEvent) {
    e.preventDefault();
    if (!text.trim()) return;
    // Clear now, not after the reply, so a quick next capture isn't wiped; put it back on error.
    const sent = text;
    text = '';
    try {
      const r = await api.capture(sent);
      // The item appears when the spool consumer writes it; the hub event triggers refresh.
      notice = r.type ? `Captured as ${r.type}. It’ll appear in a moment.` : 'Captured. It’ll appear in a moment.';
      error = '';
    } catch (err) {
      if (!text) text = sent;
      error = (err as Error).message;
    }
  }

  // Re-query when the filter or search changes (search debounced).
  let first = true;
  let searchTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    void filter;
    void search;
    if (first) {
      first = false;
      return;
    }
    clearTimeout(searchTimer);
    searchTimer = setTimeout(refresh, 200);
    return () => clearTimeout(searchTimer);
  });

  function setFilter(f: Filter) {
    filter = f;
    selected = new Set();
  }

  function toggle(id: string) {
    const next = new Set(selected);
    if (!next.delete(id)) next.add(id);
    selected = next;
  }

  function selectAll() {
    selected = picked.length === rest.length ? new Set() : new Set(rest.map((i) => i.id));
  }

  async function bulk(to: Lifecycle) {
    busy = true;
    try {
      if (await setLifecycle(picked, to)) {
        selected = new Set();
        await refresh();
      }
    } finally {
      busy = false;
    }
  }

  /** Tap a row to open it, unless the tap was on something interactive inside it. */
  function onRowClick(e: MouseEvent, item: Item) {
    if ((e.target as HTMLElement).closest('input, button, a, label, select, textarea')) return;
    if (selecting) toggle(item.id);
    else openItem(item.id);
  }

  function useExample(prefix: string) {
    text = prefix;
    input?.focus();
  }

  function replace(next: Item) {
    items = items.map((i) => (i.id === next.id ? next : i));
    steps = steps.map((i) => (i.id === next.id ? next : i));
  }

  $effect(() => {
    refresh();
    // Captures land asynchronously (spool consumer), so refresh when the hub says so.
    return subscribe(() => refresh());
  });
</script>

<form class="capture" onsubmit={capture}>
  <input
    bind:this={input}
    bind:value={text}
    placeholder="What’s on your mind? Try “todo: call the dentist” or “htt: idea for the garden”"
    aria-label="Capture"
  />
  <button type="submit" disabled={!text.trim()}>Capture</button>
</form>
<p class="hints">
  {#each EXAMPLES as ex}
    <button type="button" class="chip" onclick={() => useExample(ex.text)} title={ex.hint}>{ex.label}</button>
  {/each}
  <span class="muted">Reminders with a time (<code>remind:</code>) arrive with Discord in M4.</span>
</p>

{#if notice}<p class="notice" role="status">{notice} <button class="link" onclick={() => (notice = '')}>Dismiss</button></p>{/if}
{#if error}<p class="error" role="alert">{error}</p>{/if}

{#if !loaded}
  <ul class="list skeleton" aria-hidden="true">
    {#each [1, 2, 3] as _}<li><span class="bar"></span></li>{/each}
  </ul>
{:else}
  {#if steps.length && plain}
    <section class="panel">
      <div class="panel-head">
        <h2>{checklist?.title ?? 'Getting started'}</h2>
        <span class="muted">{done} of {steps.length} done</span>
        <progress max={steps.length} value={done}></progress>
      </div>
      <ul class="list">
        {#each steps as step (step.id)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions (the › button is the keyboard path) -->
          <li class="row-link" onclick={(e) => onRowClick(e, step)}>
            <ItemView item={step} kind="detail" onchange={replace} />
            <button class="chev" onclick={() => openItem(step.id)} aria-label={`Open ${step.title}`}>›</button>
          </li>
        {/each}
      </ul>
      <div class="panel-foot">
        {#if done === steps.length}
          <span>All set. Nice work.</span>
          <button onclick={archiveChecklist} disabled={busy}>Archive the checklist</button>
        {:else}
          <button class="link" onclick={archiveChecklist} disabled={busy}>Hide this checklist</button>
        {/if}
      </div>
    </section>
  {/if}

  <div class="list-bar">
    <div class="segmented" role="tablist" aria-label="Which items">
      {#each FILTERS as f (f.id)}
        <button role="tab" aria-selected={filter === f.id} class:active={filter === f.id} onclick={() => setFilter(f.id)}>{f.label}</button>
      {/each}
    </div>
    <input class="search" type="search" bind:value={search} placeholder="Search titles" aria-label="Search titles" />
    <div class="list-tools">
      {#if rest.length}
        <button class="link" onclick={() => { selecting = !selecting; selected = new Set(); }}>{selecting ? 'Done' : 'Select'}</button>
      {/if}
      <button onclick={() => (creating = true)} title="Create an item of a chosen type">+ New</button>
    </div>
  </div>

  {#if selecting}
    <div class="bulk-bar" role="toolbar" aria-label="Selected items">
      <label class="check"><input type="checkbox" checked={!!rest.length && picked.length === rest.length} indeterminate={!!picked.length && picked.length < rest.length} onchange={selectAll} /> {picked.length} selected</label>
      <span class="push">
        {#if filter === 'trashed'}
          <button onclick={() => bulk('active')} disabled={busy || !picked.length}>Restore</button>
        {:else}
          {#if filter === 'archived'}
            <button onclick={() => bulk('active')} disabled={busy || !picked.length}>Unarchive</button>
          {:else}
            <button onclick={() => bulk('archived')} disabled={busy || !picked.length}>Archive</button>
          {/if}
          <button class="danger" onclick={() => bulk('trashed')} disabled={busy || !picked.length}>Delete</button>
        {/if}
      </span>
    </div>
  {/if}

  {#if filter === 'trashed' && rest.length}
    <p class="muted small">Items in the trash are deleted for good once the trash retention passes (30 days by default). Open one to restore it.</p>
  {/if}

  {#if rest.length}
    <ul class="list">
      {#each rest as item (item.id)}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions (the › button and checkbox are the keyboard path) -->
        <li class="row-link" class:selected={selected.has(item.id)} onclick={(e) => onRowClick(e, item)}>
          {#if selecting}
            <input type="checkbox" class="pick" checked={selected.has(item.id)} onchange={() => toggle(item.id)} aria-label={`Select ${item.title}`} />
          {/if}
          <span class="badge">{item.type}</span>
          <ItemView {item} onchange={replace} />
          <span class="row-tags">{#each item.tags as tag}<span class="tag">#{tag}</span>{/each}</span>
          {#if item.pinned}<span class="pin" title="Pinned">★</span>{/if}
          {#if !selecting}<button class="chev" onclick={() => openItem(item.id)} aria-label={`Open ${item.title}`}>›</button>{/if}
        </li>
      {/each}
    </ul>
  {:else if !plain && !error}
    <p class="muted empty-filter">
      {search.trim() ? `Nothing matches “${search.trim()}”.` : filter === 'trashed' ? 'The trash is empty.' : filter === 'archived' ? 'Nothing archived yet.' : 'No items yet.'}
    </p>
  {:else if !error}
    <div class="empty">
      <h2>{steps.length ? 'Nothing captured yet' : 'Your inbox is clear'}</h2>
      <p>Everything you capture from the last seven days shows up here, newest first. A few ways to add things:</p>
      <ul>
        <li><strong>Here:</strong> type in the box above. Prefixes pick the type; tap one of the chips to try it.</li>
        <li><strong>Your phone:</strong> an iOS Shortcut that POSTs to <code>/api/v1/capture</code> with a capture-only token.</li>
        <li><strong>Webhooks and Discord:</strong> configured in <code>config/cairn.toml</code>; see <code>docs/ingest.md</code>.</li>
      </ul>
      <p>
        Once you have a few items, open the <button class="link" onclick={() => ongotocanvas?.()}>Canvas</button> to arrange and link them.
      </p>
      {#if !steps.length && !checklist}
        <p><button onclick={seed} disabled={busy}>Add the “Getting started” checklist</button></p>
      {/if}
    </div>
  {/if}
{/if}

{#if creating}<NewItem onclose={() => (creating = false)} />{/if}
