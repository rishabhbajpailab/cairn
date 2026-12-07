<script lang="ts">
  // Canvas view (M3). Each canvas is a saved view (docs/data-model.md § View): its query says
  // which items show, and where each card sits is kept on the view (invariant 4), so it's the
  // same in every browser. Moving cards, linking and dropping onto buckets are all ordinary
  // writes, so the header's Undo takes them back.
  import {
    Background,
    Controls,
    SvelteFlow,
    type Connection,
    type Edge as FlowEdge,
    type OnConnectEnd,
    type Node,
  } from '@xyflow/svelte';
  import '@xyflow/svelte/dist/style.css';
  import { setLifecycle } from '../actions';
  import { api, flag } from '../api';
  import { undo } from '../history.svelte';
  import { subscribe } from '../live';
  import { types } from '../plugins';
  import { openItem } from '../route.svelte';
  import { toast, toastError } from '../toast.svelte';
  import { EDGE_KINDS, type Item, type LayoutEntry, type Query, type TypeInfo, type View } from '../types';
  import ItemNode from './ItemNode.svelte';
  import { isDark } from '../theme.svelte';

  let { ongotoinbox }: { ongotoinbox?: () => void } = $props();

  const LIMIT = 300;
  const VIEW_KEY = 'cairn.canvas.view';
  const nodeTypes = { item: ItemNode };
  let nodes = $state.raw<Node[]>([]);
  let edges = $state.raw<FlowEdge[]>([]);
  let views = $state<View[]>([]);
  let view = $state<View | null>(null);
  let typeList = $state<TypeInfo[]>([]);
  let loaded = $state(false);
  let error = $state('');
  let truncated = $state(false);
  let picked = $state<{ id: string; label: string } | null>(null);
  /** A link drawn by dragging, waiting for its kind. */
  let pending = $state<{ from: string; to: string; fromTitle: string; toTitle: string } | null>(null);
  let lastKind = $state<string>(localStorage.getItem('cairn.canvas.kind') ?? 'relates');
  /** The view settings form (rename, filter), when open. */
  let editing = $state<{ name: string; type: string; tags: string } | null>(null);

  const itemOf = (n: Node) => n.data.item as Item;
  const titleOf = (id: string) => (nodes.find((n) => n.id === id)?.data.item as Item | undefined)?.title || 'item';

  const toFlowEdge = (e: { id: string; from: string; to: string; kind: string }): FlowEdge => ({
    id: e.id,
    source: e.from,
    target: e.to,
    label: e.kind,
    data: { kind: e.kind },
  });

  function remember(id: string) {
    try {
      localStorage.setItem(VIEW_KEY, id);
    } catch {
      /* per-browser nicety only */
    }
  }

  /** The canvases, creating the first one on a fresh Cairn. */
  async function loadViews(): Promise<View | null> {
    let list = (await api.views('canvas')).views;
    if (!list.length && !flag('canvas.created')) {
      flag('canvas.created', true);
      list = [await api.createView('canvas', 'Canvas')];
    }
    views = list;
    let want: string | null = view?.id ?? null;
    try {
      want ??= localStorage.getItem(VIEW_KEY);
    } catch {
      /* ignore */
    }
    return list.find((v) => v.id === want) ?? list[0] ?? null;
  }

  async function load() {
    try {
      const v = await loadViews();
      view = v;
      if (!v) {
        nodes = [];
        edges = [];
        return;
      }
      remember(v.id);
      if (!typeList.length) typeList = [...(await types()).values()];
      const items: Item[] = await api.query({ ...v.query, limit: LIMIT });
      truncated = items.length >= LIMIT;
      // Saved positions first; cards placed on this page but not moved yet keep where they are;
      // the rest go to free grid slots below everything that's placed.
      const here = new Map(nodes.map((n) => [n.id, n.position]));
      const saved = Object.values(v.layout);
      const top = saved.length ? Math.max(...saved.map((e) => e.y)) + 200 : 0;
      let slot = 0;
      const nextSlot = () => {
        const i = slot++;
        return { x: (i % 5) * 320, y: top + Math.floor(i / 5) * 180 };
      };
      nodes = items.map((item) => {
        const at = v.layout[item.id];
        return {
          id: item.id,
          type: 'item',
          position: at ? { x: at.x, y: at.y } : (here.get(item.id) ?? nextSlot()),
          data: { item },
          class: item.type === 'bucket' ? 'is-bucket' : '',
        };
      });
      const all = await Promise.all(items.map((i) => api.edges(i.id)));
      const present = new Set(items.map((i) => i.id));
      const seen = new Set<string>();
      edges = all
        .flat()
        .filter((e) => present.has(e.from) && present.has(e.to) && !seen.has(e.id) && seen.add(e.id))
        .map(toFlowEdge);
      if (picked && !seen.has(picked.id)) picked = null;
      error = '';
    } catch (e) {
      error = (e as Error).message;
    } finally {
      loaded = true;
    }
  }

  // ── links ──

  /** Dragging from a card's dot to another card asks what kind of link it is. Returning
   *  null stops Svelte Flow drawing the edge itself: it appears once it's saved. */
  function onbeforeconnect(c: Connection) {
    if (c.source !== c.target) {
      pending = { from: c.source, to: c.target, fromTitle: titleOf(c.source), toTitle: titleOf(c.target) };
    }
    return null;
  }

  /** Dropping the line anywhere on a card links to it too, not just on its dot. */
  const onconnectend: OnConnectEnd = (event, state) => {
    if (state.isValid || !state.fromNode || pending) return;
    const pt = 'changedTouches' in event ? event.changedTouches[0] : event;
    if (!pt) return;
    const el = document.elementFromPoint(pt.clientX, pt.clientY)?.closest('.svelte-flow__node');
    const other = el?.getAttribute('data-id');
    if (!other || other === state.fromNode.id) return;
    const [from, to] = state.fromHandle?.type === 'target' ? [other, state.fromNode.id] : [state.fromNode.id, other];
    pending = { from, to, fromTitle: titleOf(from), toTitle: titleOf(to) };
  };

  async function link(from: string, to: string, kind: string) {
    pending = null;
    lastKind = kind;
    try {
      localStorage.setItem('cairn.canvas.kind', kind);
    } catch {
      /* ignore */
    }
    // A bucket holds items: "contains" always points from the bucket.
    const isBucket = (id: string) => (nodes.find((n) => n.id === id)?.data.item as Item | undefined)?.type === 'bucket';
    if (kind === 'contains' && isBucket(to) && !isBucket(from)) [from, to] = [to, from];
    try {
      const edge = await api.link(from, to, kind);
      edges = [...edges.filter((e) => e.id !== edge.id), toFlowEdge(edge)];
    } catch (e) {
      toastError(e);
    }
  }

  /** A tap on a card opens it, unless it landed on a control inside the card (a checkbox). */
  function onnodeclick({ node, event }: { node: Node; event: MouseEvent | TouchEvent }) {
    if ((event.target as HTMLElement | null)?.closest('input, button, a, label, select, textarea')) return;
    openItem(node.id);
  }

  // A link is picked when it's the only thing selected: by tapping its line or its label.
  function onselectionchange({ nodes: ns, edges: es }: { nodes: Node[]; edges: FlowEdge[] }) {
    const e = !ns.length && es.length === 1 ? es[0] : null;
    picked = e ? { id: e.id, label: String(e.data?.kind ?? e.label ?? 'link') } : null;
  }

  async function removeEdge(id: string) {
    const e = edges.find((x) => x.id === id);
    if (!e) return;
    try {
      await api.unlink(id);
      edges = edges.filter((x) => x.id !== id);
      picked = null;
      toast(`Removed the “${String(e.data?.kind ?? e.label)}” link.`, { label: 'Undo', run: undo });
    } catch (err) {
      toastError(err);
    }
  }

  // Delete/Backspace: links are removed; cards are moved to the trash. Both can be undone.
  async function onbeforedelete({ nodes: ns, edges: es }: { nodes: Node[]; edges: FlowEdge[] }) {
    if (ns.length) {
      await setLifecycle(ns.map(itemOf), 'trashed');
      await load();
    }
    for (const e of es) if (!ns.some((n) => n.id === e.source || n.id === e.target)) await removeEdge(e.id);
    return false; // the canvas mirrors the server; load() and removeEdge() update it
  }

  // ── moving cards ──

  const size = (n: Node) => ({ w: n.measured?.width ?? 220, h: n.measured?.height ?? 80 });

  /** The bucket card under the middle of `n`, if any. */
  function bucketUnder(n: Node): Node | null {
    const { w, h } = size(n);
    const cx = n.position.x + w / 2;
    const cy = n.position.y + h / 2;
    return (
      nodes.find((b) => {
        if (b.id === n.id || itemOf(b).type !== 'bucket') return false;
        const s = size(b);
        return cx >= b.position.x && cx <= b.position.x + s.w && cy >= b.position.y && cy <= b.position.y + s.h;
      }) ?? null
    );
  }

  async function onnodedragstop({ nodes: moved }: { targetNode: Node | null; nodes: Node[]; event: MouseEvent | TouchEvent }) {
    if (!view || !moved.length) return;
    const entries: Record<string, LayoutEntry> = {};
    for (const n of moved) entries[n.id] = { x: Math.round(n.position.x), y: Math.round(n.position.y) };
    try {
      await api.setLayout(view.id, entries);
    } catch (e) {
      toastError(e);
      return;
    }
    // Dropping one card onto a bucket puts it in the bucket.
    const card = moved.length === 1 ? moved[0] : null;
    const bucket = card && itemOf(card).type !== 'bucket' ? bucketUnder(card) : null;
    if (!card || !bucket) return;
    const already = edges.some((e) => e.source === bucket.id && e.target === card.id && e.data?.kind === 'contains');
    if (already) return;
    try {
      const edge = await api.link(bucket.id, card.id, 'contains');
      edges = [...edges, toFlowEdge(edge)];
      toast(`Added “${itemOf(card).title || 'item'}” to ${itemOf(bucket).title || 'the bucket'}.`, { label: 'Undo', run: undo });
    } catch (e) {
      toastError(e);
    }
  }

  // ── canvases ──

  function pick(id: string) {
    const v = views.find((x) => x.id === id);
    if (!v) return;
    view = v;
    remember(v.id);
    nodes = [];
    edges = [];
    editing = null;
    load();
  }

  async function newCanvas() {
    try {
      const v = await api.createView('canvas', `Canvas ${views.length + 1}`);
      views = [...views, v];
      pick(v.id);
      editing = { name: v.name, type: '', tags: '' };
    } catch (e) {
      toastError(e);
    }
  }

  function edit() {
    if (!view) return;
    editing = {
      name: view.name,
      type: view.query.types?.[0] ?? '',
      tags: (view.query.tags_any ?? []).join(', '),
    };
  }

  async function saveEdit(e: SubmitEvent) {
    e.preventDefault();
    if (!view || !editing) return;
    const query: Query = { ...view.query };
    delete query.types;
    delete query.tags_any;
    if (editing.type) query.types = [editing.type];
    const tags = editing.tags.split(',').map((t) => t.trim()).filter(Boolean);
    if (tags.length) query.tags_any = tags;
    try {
      view = await api.updateView(view.id, { name: editing.name, query });
      editing = null;
      await load();
    } catch (err) {
      toastError(err);
    }
  }

  async function deleteCanvas() {
    if (!view) return;
    const name = view.name;
    try {
      await api.deleteView(view.id);
      view = null;
      editing = null;
      nodes = [];
      await load();
      toast(`Deleted the canvas “${name}”.`, { label: 'Undo', run: undo });
    } catch (e) {
      toastError(e);
    }
  }

  const describe = (v: View) => {
    const parts = [];
    if (v.query.types?.length) parts.push(v.query.types.join(', '));
    if (v.query.tags_any?.length) parts.push(`tagged ${v.query.tags_any.map((t) => `#${t}`).join(' or ')}`);
    return parts.length ? `Shows ${parts.join(', ')}` : 'Shows every active item';
  };

  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && pending) pending = null;
  }

  let timer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    load();
    // Debounced: a bulk change arrives as a burst of events.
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

<svelte:window {onkeydown} />

<div class="toolbar">
  {#if editing}
    <form class="view-edit" onsubmit={saveEdit}>
      <label>Name <input bind:value={editing.name} maxlength="80" required /></label>
      <label>
        Only
        <select bind:value={editing.type}>
          <option value="">every type</option>
          {#each typeList as t}<option value={t.name}>{t.title}</option>{/each}
        </select>
      </label>
      <label>Tagged <input bind:value={editing.tags} placeholder="any tag (comma-separated)" /></label>
      <button type="submit">Save</button>
      <button type="button" onclick={() => (editing = null)}>Cancel</button>
    </form>
  {:else}
    {#if views.length}
      <label>
        <span class="sr-only">Canvas</span>
        <select value={view?.id} onchange={(e) => pick((e.currentTarget as HTMLSelectElement).value)}>
          {#each views as v (v.id)}<option value={v.id}>{v.name}</option>{/each}
        </select>
      </label>
      <button onclick={edit} title="Rename this canvas or change what it shows">Edit</button>
    {/if}
    <button onclick={newCanvas}>+ New canvas</button>
    {#if view}<button class="link" onclick={deleteCanvas}>Delete canvas</button>{/if}
    <span class="muted">
      {#if view}{describe(view)}.{/if}
      Drag a card’s dot onto another card to link them. Drop a card on a bucket to put it in.
    </span>
  {/if}
</div>
{#if error}<p class="error" role="alert">{error}</p>{/if}
{#if truncated}<p class="muted small">Showing the {LIMIT} most recently changed items. Narrow this canvas with Edit to see the rest.</p>{/if}

<div class="canvas">
  <SvelteFlow
    bind:nodes
    bind:edges
    {nodeTypes}
    {onbeforeconnect}
    {onconnectend}
    {onnodeclick}
    {onnodedragstop}
    {onselectionchange}
    {onbeforedelete}
    onpaneclick={() => (picked = null)}
    class={isDark() ? 'dark' : ''}
    fitView
  >
    <Background />
    <Controls />
  </SvelteFlow>
  {#if pending}
    {@const p = pending}
    <div class="canvas-pop" role="dialog" aria-label="Choose the kind of link">
      <span>Link “{p.fromTitle}” to “{p.toTitle}” as</span>
      <span class="kinds">
        {#each EDGE_KINDS as k}
          <button class:primary={k === lastKind} onclick={() => link(p.from, p.to, k)}>{k}</button>
        {/each}
      </span>
      <button class="link" onclick={() => (pending = null)}>Cancel</button>
    </div>
  {:else if picked}
    {@const id = picked.id}
    <div class="canvas-pop" role="toolbar" aria-label="Selected link">
      <span>“{picked.label}” link</span>
      <button class="danger" onclick={() => removeEdge(id)}>Remove link</button>
      <button onclick={() => (picked = null)}>Cancel</button>
    </div>
  {/if}
  {#if loaded && !nodes.length && !error}
    <div class="canvas-empty">
      {#if view && (view.query.types?.length || view.query.tags_any?.length)}
        <h2>Nothing here yet</h2>
        <p>{describe(view)}, and nothing matches right now.</p>
        <p><button onclick={edit}>Change what it shows</button></p>
      {:else}
        <h2>The canvas is empty</h2>
        <p>Every active item becomes a card here, and links between them become arrows.</p>
        <p>
          <button onclick={() => ongotoinbox?.()}>Capture something in the Inbox</button>
        </p>
      {/if}
    </div>
  {/if}
</div>
