<script lang="ts">
  // Animated background behind everything. Cheap by construction: a ~160 px wide canvas
  // stretched by CSS, at most 24 frames a second (less if the effect asks), paused while the tab is hidden, and a
  // single still frame when the OS asks for reduced motion.
  import type { Palette } from '../theme.svelte';
  import { pick, seeded } from './effects';

  let { choice, seed, palette }: { choice: string; seed: number; palette: Palette } = $props();

  const WIDTH = 160;
  const FPS = 24;
  const epoch = performance.now() - Math.random() * 600_000; // start mid-motion, not at t=0

  let canvas = $state<HTMLCanvasElement>();
  const chosen = $derived(pick(choice, seed));

  $effect(() => {
    const fx = chosen;
    const p = palette;
    const el = canvas;
    const ctx = el?.getContext('2d', { alpha: false });
    if (!el || !ctx || !fx) return;
    const draw = fx.create(seeded(seed));
    const still = matchMedia('(prefers-reduced-motion: reduce)');

    const size = () => {
      el.width = WIDTH;
      el.height = Math.max(16, Math.round((WIDTH * innerHeight) / Math.max(innerWidth, 1)));
    };
    const frame = (now: number) => draw(ctx, el.width, el.height, (now - epoch) / 1000, p);

    let raf = 0;
    let last = 0;
    const loop = (now: number) => {
      raf = requestAnimationFrame(loop);
      if (now - last < 1000 / (fx.fps ?? FPS)) return;
      last = now;
      frame(now);
    };
    const start = () => {
      cancelAnimationFrame(raf);
      if (still.matches || document.hidden) frame(performance.now());
      else raf = requestAnimationFrame(loop);
    };
    const onResize = () => {
      size();
      frame(performance.now());
    };

    size();
    start();
    addEventListener('resize', onResize);
    document.addEventListener('visibilitychange', start);
    still.addEventListener('change', start);
    return () => {
      cancelAnimationFrame(raf);
      removeEventListener('resize', onResize);
      document.removeEventListener('visibilitychange', start);
      still.removeEventListener('change', start);
    };
  });
</script>

{#if chosen}<canvas class="backdrop" bind:this={canvas} aria-hidden="true"></canvas>{/if}
