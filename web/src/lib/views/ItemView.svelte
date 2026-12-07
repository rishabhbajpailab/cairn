<script lang="ts">
  // Mounts a plugin renderer (card | node | detail | editor) into a plain DOM element.
  import { api } from '../api';
  import type { Mounted, RendererKind } from '../plugin-api';
  import { renderer } from '../plugins';
  import { isDark } from '../theme.svelte';
  import { openItem } from '../route.svelte';
  import { toastError } from '../toast.svelte';
  import type { Item, Query } from '../types';

  let { item, kind = 'card', onchange }: { item: Item; kind?: RendererKind; onchange?: (i: Item) => void } = $props();

  let host: HTMLDivElement;
  let mounted: Mounted | null = null;
  let mountedType = '';

  const ctx = {
    patch: async (partial: Record<string, unknown>) => {
      const next = await api.patch(item.id, partial);
      onchange?.(next);
    },
    action: async (name: string) => {
      try {
        onchange?.(await api.action(item.id, name));
      } catch (e) {
        toastError(e);
      }
    },
    link: async (to: string, kind: string) => void (await api.link(item.id, to, kind)),
    navigate: (id: string) => openItem(id),
    query: (q: Query) => api.query(q),
    edges: () => api.edges(item.id),
    get theme() {
      return (isDark() ? 'dark' : 'light') as 'light' | 'dark';
    },
  };

  $effect(() => {
    const current = item;
    if (mounted && mountedType === current.type) {
      mounted.update(current);
      return;
    }
    let cancelled = false;
    renderer(current.type, kind).then((r) => {
      if (cancelled) return;
      mounted?.destroy();
      mounted = r(host, current, ctx);
      mountedType = current.type;
    });
    return () => {
      cancelled = true;
    };
  });

  $effect(() => () => mounted?.destroy());
</script>

<div class="item" data-type={item.type} bind:this={host}></div>
