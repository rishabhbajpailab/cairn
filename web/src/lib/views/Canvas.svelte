<script lang="ts">
  // Canvas view (M3). Layout is kept per view (invariant 4). Persisting it is TODO
  // (`view.layout` via ViewLayout ops); for now positions are local to this page.
  import { Background, Controls, SvelteFlow, type Connection, type Edge as FlowEdge, type Node } from '@xyflow/svelte';
  import '@xyflow/svelte/dist/style.css';
  import { setLifecycle } from '../actions';
  import { api } from '../api';
  import { subscribe } from '../live';
  import { openItem } from '../route.svelte';
  import { toast, toastError } from '../toast.svelte';
  import { EDGE_KINDS, type Item } from '../types';
  import ItemNode from './ItemNode.svelte';
  import { isDark } from '../theme.svelte';

  let { ongotoinbox }: { ongotoinbox?: () => void } = $props();

  const nodeTypes = { item: ItemNode };
  let nodes = $state.raw<Node[]>([]);
  let edges = $state.raw<FlowEdge[]>([]);
  let edgeKind = $state<string>('relates');
  let loaded = $state(false);
  let error = $state('');
  let picked = $state<{ kind: 'edge'; id: string; label: string } | null>(null);

  const toFlowEdge = (e: { id: string; from: string; to: string; kind: string }): FlowEdge => ({
    id: e.id,
    source: e.from,
    target: e.to,
    label: e.kind,
    data: { kind: e.kind },
  });

  async function load() {
    try {
      const items: Item[] = await api.query({ limit: 150 });
      // Keep where cards were dragged to; new cards go to the next free grid slot.
      const placed = new Map(nodes.map((n) => [n.id, n.position]));
      let slot = nodes.length;
      nodes = items.map((item) => ({
        id: item.id,
        type: 'item',
        position: placed.get(item.id) ?? (() => {
          const i = slot++;
          return { x: (i % 6) * 260, y: Math.floor(i / 6) * 160 };
        })(),
        data: { item },
      }));
      const all = await Promise.all(items.map((i) => api.edges(i.id)));
      const present = new Set(items.map((i) => i.id));
      const seen = new Set<string>();
      edges = all
        .flat()
        .filter((e) => present.has(e.from) && present.has(e.to) && !seen.has(e.id) && seen.add(e.id))
        .map(toFlowEdge);
      if (picked?.kind === 'edge' && !seen.has(picked.id)) picked = null;
      error = '';
    } catch (e) {
      error = (e as Error).message;
    } finally {
      loaded = true;
    }
  }

  async function onconnect(c: Connection) {
    try {
      const edge = await api.link(c.source, c.target, edgeKind);
      edges = [...edges, toFlowEdge(edge)];
    } catch (e) {
      toastError(e);
    }
  }

  /** A tap on a card opens it, unless it landed on a control inside the card (a checkbox). */
  function onnodeclick({ node, event }: { node: Node; event: MouseEvent | TouchEvent }) {
    if ((event.target as HTMLElement | null)?.closest('input, button, a, label, select, textarea')) return;
    openItem(node.id);
  }

  // A link is picked when it's the only thing selected: by tapping its line or its label
  // (the label selects without an edge click), or from the keyboard.
  function onselectionchange({ nodes: ns, edges: es }: { nodes: Node[]; edges: FlowEdge[] }) {
    const e = !ns.length && es.length === 1 ? es[0] : null;
    picked = e ? { kind: 'edge', id: e.id, label: String(e.data?.kind ?? e.label ?? 'link') } : null;
  }

  async function removeEdge(id: string) {
    const e = edges.find((x) => x.id === id);
    if (!e) return;
    try {
      await api.unlink(id);
      edges = edges.filter((x) => x.id !== id);
      picked = null;
      const kind = String(e.data?.kind ?? e.label);
      toast(`Removed the “${kind}” link.`, {
        label: 'Undo',
        run: async () => {
          try {
            const back = await api.link(e.source, e.target, kind);
            edges = [...edges, toFlowEdge(back)];
          } catch (err) {
            toastError(err);
          }
        },
      });
    } catch (err) {
      toastError(err);
    }
  }

  // Delete/Backspace: links are removed (with undo); cards are moved to the trash (with undo).
  async function onbeforedelete({ nodes: ns, edges: es }: { nodes: Node[]; edges: FlowEdge[] }) {
    if (ns.length) {
      await setLifecycle(ns.map((n) => n.data.item as Item), 'trashed');
      await load();
    }
    for (const e of es) if (!ns.some((n) => n.id === e.source || n.id === e.target)) await removeEdge(e.id);
    return false; // the canvas mirrors the server; load() and removeEdge() update it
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

<div class="toolbar">
  <label>
    New links are
    <select bind:value={edgeKind}>
      {#each EDGE_KINDS as k}<option value={k}>{k}</option>{/each}
    </select>
  </label>
  <span class="muted">Tap a card to open and edit it. Drag from the dot on a card’s right edge to another card to link them; tap a link to remove it. Positions aren’t saved yet.</span>
</div>
{#if error}<p class="error" role="alert">{error}</p>{/if}

<div class="canvas">
  <SvelteFlow
    bind:nodes
    bind:edges
    {nodeTypes}
    {onconnect}
    {onnodeclick}
    {onselectionchange}
    {onbeforedelete}
    onpaneclick={() => (picked = null)}
    class={isDark() ? 'dark' : ''}
    fitView
  >
    <Background />
    <Controls />
  </SvelteFlow>
  {#if picked?.kind === 'edge'}
    {@const id = picked.id}
    <div class="canvas-pop" role="toolbar" aria-label="Selected link">
      <span>“{picked.label}” link</span>
      <button class="danger" onclick={() => removeEdge(id)}>Remove link</button>
      <button onclick={() => (picked = null)}>Cancel</button>
    </div>
  {/if}
  {#if loaded && !nodes.length && !error}
    <div class="canvas-empty">
      <h2>The canvas is empty</h2>
      <p>Every active item becomes a card here, and links between them become arrows.</p>
      <p>
        <button onclick={() => ongotoinbox?.()}>Capture something in the Inbox</button>
      </p>
    </div>
  {/if}
</div>
