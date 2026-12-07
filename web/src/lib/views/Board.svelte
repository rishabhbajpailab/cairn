<script lang="ts">
  // Board view (M3): buckets as columns. A card is in a column when the bucket `contains` it;
  // an item in two buckets shows in both. Drag a card to another column (or use its Move menu
  // on a phone) to move it: one undo step. Smart buckets list what their query finds and
  // can't take drops.
  import { api } from '../api';
  import { undo } from '../history.svelte';
  import { subscribe } from '../live';
  import { openItem } from '../route.svelte';
  import { toast, toastError } from '../toast.svelte';
  import type { Item, Query } from '../types';
  import ItemView from './ItemView.svelte';

  const NONE = '';
  const HIDDEN = new Set(['bucket', 'task', 'task-run']);
  const LIMIT = 500;

  interface Column {
    id: string; // bucket id, or NONE for "Not in a bucket"
    bucket: Item | null;
    smart: boolean;
    items: Item[];
  }

  let columns = $state<Column[]>([]);
  let loaded = $state(false);
  let error = $state('');
  let truncated = $state(false);
  let dragging = $state<{ item: string; from: string } | null>(null);
  let over = $state<string | null>(null);
  let newName = $state('');
  let showEmpty = $state(true);

  async function load() {
    try {
      const [buckets, items] = await Promise.all([
        api.query({ types: ['bucket'], limit: 100, sort: [{ field: 'title' }] }),
        api.query({ limit: LIMIT }),
      ]);
      truncated = items.length >= LIMIT;
      const visible = items.filter((i) => !HIDDEN.has(i.type));
      const byId = new Map(visible.map((i) => [i.id, i]));
      const placed = new Set<string>();
      const cols: Column[] = await Promise.all(
        buckets.map(async (b): Promise<Column> => {
          const smart = b.payload.smart === true && typeof b.payload.query === 'object' && b.payload.query !== null;
          let members: Item[];
          if (smart) {
            members = (await api.query({ ...(b.payload.query as Query), limit: 100 })).filter((i) => !HIDDEN.has(i.type));
          } else {
            const edges = await api.edges(b.id);
            members = edges
              .filter((e) => e.from === b.id && e.kind === 'contains')
              .map((e) => byId.get(e.to))
              .filter((i): i is Item => !!i);
          }
          if (!smart) members.forEach((m) => placed.add(m.id));
          return { id: b.id, bucket: b, smart, items: members };
        }),
      );
      const loose = visible.filter((i) => !placed.has(i.id));
      columns = [...cols, { id: NONE, bucket: null, smart: false, items: loose }];
      error = '';
    } catch (e) {
      error = (e as Error).message;
    } finally {
      loaded = true;
    }
  }

  const nameOf = (c: Column) => (c.bucket ? String(c.bucket.payload.name ?? c.bucket.title) : 'Not in a bucket');

  async function move(item: Item, from: string, to: string) {
    if (from === to) return;
    const target = columns.find((c) => c.id === to);
    if (target?.smart) return;
    try {
      await api.move(item.id, from || null, to || null);
      const where = target ? nameOf(target) : 'the board';
      toast(to ? `Moved “${item.title || 'item'}” to ${where}.` : `Took “${item.title || 'item'}” out of its bucket.`, {
        label: 'Undo',
        run: undo,
      });
      await load();
    } catch (e) {
      toastError(e);
    }
  }

  function ondragstart(e: DragEvent, item: Item, col: Column) {
    dragging = { item: item.id, from: col.smart ? NONE : col.id };
    e.dataTransfer?.setData('text/plain', item.id);
    if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move';
  }

  function ondragover(e: DragEvent, col: Column) {
    if (!dragging || col.smart) return;
    e.preventDefault();
    over = col.id;
  }

  function ondrop(e: DragEvent, col: Column) {
    e.preventDefault();
    const d = dragging;
    dragging = null;
    over = null;
    if (!d || col.smart) return;
    const item = columns.flatMap((c) => c.items).find((i) => i.id === d.item);
    if (item) move(item, d.from, col.id);
  }

  function open(e: Event, id: string) {
    if ((e.target as HTMLElement | null)?.closest('input, button, a, label, select, textarea')) return;
    openItem(id);
  }

  async function addBucket(e: SubmitEvent) {
    e.preventDefault();
    const name = newName.trim();
    if (!name) return;
    try {
      await api.create('bucket', { name });
      newName = '';
      await load();
    } catch (err) {
      toastError(err);
    }
  }

  const shown = $derived(showEmpty ? columns : columns.filter((c) => c.items.length || !c.bucket));
  const targets = $derived(columns.filter((c) => !c.smart));

  let timer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    load();
    const off = subscribe(() => {
      clearTimeout(timer);
      timer = setTimeout(load, 250);
    });
    return () => {
      clearTimeout(timer);
      off();
    };
  });
</script>

<div class="toolbar">
  <form class="inline-form" onsubmit={addBucket}>
    <input bind:value={newName} placeholder="New bucket name" aria-label="New bucket name" maxlength="80" />
    <button type="submit" disabled={!newName.trim()}>+ Bucket</button>
  </form>
  <label><input type="checkbox" bind:checked={showEmpty} /> Show empty buckets</label>
  <span class="muted">Drag a card to another column to move it. On a phone, use a card’s Move menu.</span>
</div>
{#if error}<p class="error" role="alert">{error}</p>{/if}
{#if truncated}<p class="muted small">Showing the {LIMIT} most recently changed items.</p>{/if}

{#if loaded && columns.length === 1 && !columns[0].items.length}
  <div class="empty">
    <h2>Nothing on the board yet</h2>
    <p>Buckets become columns here. Make one above, then drag items into it.</p>
  </div>
{:else}
  <div class="board">
    {#each shown as col (col.id)}
      <section
        class="column"
        class:over={over === col.id}
        class:smart={col.smart}
        aria-label={nameOf(col)}
        ondragover={(e) => ondragover(e, col)}
        ondragleave={() => over === col.id && (over = null)}
        ondrop={(e) => ondrop(e, col)}
      >
        <header class="column-head">
          {#if col.bucket}
            <button class="link column-title" onclick={() => col.bucket && openItem(col.bucket.id)}>{nameOf(col)}</button>
          {:else}
            <strong class="column-title">{nameOf(col)}</strong>
          {/if}
          <span class="muted small">{col.items.length}{col.smart ? ' · smart' : ''}</span>
        </header>
        <ul class="column-cards">
          {#each col.items as item (item.id)}
            <li
              class="board-card"
              class:lifting={dragging?.item === item.id}
              draggable={!col.smart || !!targets.length}
              ondragstart={(e) => ondragstart(e, item, col)}
              ondragend={() => ((dragging = null), (over = null))}
            >
              <div
                class="board-card-body"
                role="button"
                tabindex="0"
                onclick={(e) => open(e, item.id)}
                onkeydown={(e) => e.key === 'Enter' && open(e, item.id)}
              >
                <span class="badge">{item.type}</span>
                <ItemView {item} kind="card" />
              </div>
              {#if !col.smart}
                <select
                  class="move-menu"
                  aria-label="Move to bucket"
                  value=""
                  onchange={(e) => {
                    const to = (e.currentTarget as HTMLSelectElement).value;
                    (e.currentTarget as HTMLSelectElement).value = '';
                    if (to !== '') move(item, col.id, to === '-' ? NONE : to);
                  }}
                >
                  <option value="" disabled>Move…</option>
                  {#each targets as t (t.id)}
                    {#if t.id !== col.id}<option value={t.id || '-'}>{t.bucket ? nameOf(t) : 'Out of the bucket'}</option>{/if}
                  {/each}
                </select>
              {/if}
            </li>
          {:else}
            <li class="muted small column-empty">{col.smart ? 'Nothing matches.' : 'Drop cards here.'}</li>
          {/each}
        </ul>
      </section>
    {/each}
  </div>
{/if}
