// Background effect pool. Each effect draws one frame onto a small canvas (~160 px wide,
// stretched to the viewport by CSS, which smooths it for free) as a pure function of time,
// so dropped frames don't matter and there is no per-effect state to tear down.
//
// To add an effect: write a `create(rand)` that returns a `draw(ctx, w, h, t, p)` and add it
// to EFFECTS. Use only the palette's colours, start from `p.bg`, and keep `strength(p)` as
// the ceiling on opacity: the content is the point, the background is not.
import { mix, rgba, type Palette, type RGB } from '../theme.svelte';

export type Draw = (ctx: CanvasRenderingContext2D, w: number, h: number, t: number, p: Palette) => void;

export interface Effect {
  id: string;
  label: string;
  /** Frame-rate ceiling; slow, costly effects should ask for less. Default 24. */
  fps?: number;
  create(rand: () => number): Draw;
}

/** Maximum accent opacity. Dark backgrounds take a little more before it's noticeable. */
export const strength = (p: Palette) => (p.dark ? 0.3 : 0.2);

const TAU = Math.PI * 2;

function base(ctx: CanvasRenderingContext2D, w: number, h: number, p: Palette) {
  ctx.globalAlpha = 1;
  ctx.fillStyle = rgba(p.bg, 1);
  ctx.fillRect(0, 0, w, h);
}

function blob(ctx: CanvasRenderingContext2D, x: number, y: number, r: number, c: RGB, a: number) {
  const g = ctx.createRadialGradient(x, y, 0, x, y, Math.max(r, 1));
  g.addColorStop(0, rgba(c, a));
  g.addColorStop(1, rgba(c, 0));
  ctx.fillStyle = g;
  ctx.fillRect(x - r, y - r, r * 2, r * 2);
}

/** Soft colour fields wandering on slow, unsynchronised orbits (a mesh-gradient feel). */
const drift: Effect = {
  id: 'drift',
  label: 'Drift',
  create(rand) {
    const blobs = Array.from({ length: 4 }, (_, i) => ({
      fx: 0.012 + rand() * 0.02, // rad/s: one orbit every 3 to 9 minutes
      fy: 0.012 + rand() * 0.02,
      px: rand() * TAU,
      py: rand() * TAU,
      r: 0.45 + rand() * 0.3,
      tone: i % 3, // accent1, accent2, or a blend
    }));
    return (ctx, w, h, t, p) => {
      base(ctx, w, h, p);
      const s = strength(p);
      const m = Math.max(w, h);
      for (const b of blobs) {
        const c = b.tone === 0 ? p.accent1 : b.tone === 1 ? p.accent2 : mix(p.accent1, p.accent2, 0.5);
        const x = w * (0.5 + 0.45 * Math.sin(t * b.fx + b.px));
        const y = h * (0.5 + 0.45 * Math.cos(t * b.fy + b.py));
        blob(ctx, x, y, m * b.r, c, s);
      }
    };
  },
};

/** Two glows in opposite corners that slowly swell and fade, out of phase, like breathing. */
const breathing: Effect = {
  id: 'breathing',
  label: 'Breathing',
  create(rand) {
    const period = 9 + rand() * 4; // seconds per breath
    const corner = rand() < 0.5;
    return (ctx, w, h, t, p) => {
      base(ctx, w, h, p);
      const s = strength(p);
      const m = Math.max(w, h);
      const phase = (t / period) * TAU;
      const inhale = 0.5 + 0.5 * Math.sin(phase);
      const exhale = 0.5 + 0.5 * Math.sin(phase + Math.PI);
      const [ax, bx] = corner ? [0.15, 0.85] : [0.85, 0.15];
      blob(ctx, w * ax, h * 0.2, m * (0.55 + 0.12 * inhale), p.accent1, s * (0.55 + 0.45 * inhale));
      blob(ctx, w * bx, h * 0.85, m * (0.55 + 0.12 * exhale), p.accent2, s * (0.55 + 0.45 * exhale));
    };
  },
};

/** Faint rings that open out from random points every few seconds over a soft wash. */
const pulse: Effect = {
  id: 'pulse',
  label: 'Pulse',
  create(rand) {
    const every = 4.5 + rand() * 2; // seconds between rings
    const life = 14; // seconds a ring lasts
    const salt = rand() * 1000;
    const hash = (n: number) => {
      const x = Math.sin(n * 127.1 + salt) * 43758.5453;
      return x - Math.floor(x);
    };
    return (ctx, w, h, t, p) => {
      base(ctx, w, h, p);
      const s = strength(p);
      const m = Math.max(w, h);
      blob(ctx, w * 0.2, h * 0.1, m * 0.7, p.accent1, s * 0.45);
      blob(ctx, w * 0.9, h * 0.95, m * 0.7, p.accent2, s * 0.45);
      const first = Math.max(0, Math.floor((t - life) / every));
      for (let k = first; k <= Math.floor(t / every); k++) {
        const age = (t - k * every) / life;
        if (age < 0 || age > 1) continue;
        const x = w * (0.1 + 0.8 * hash(k));
        const y = h * (0.1 + 0.8 * hash(k + 0.5));
        const r = m * 0.75 * (1 - (1 - age) ** 3); // ease out
        const a = s * 0.9 * (1 - age) ** 1.5;
        const c = k % 2 ? p.accent1 : p.accent2;
        const g = ctx.createRadialGradient(x, y, r * 0.6, x, y, Math.max(r, 1));
        g.addColorStop(0, rgba(c, 0));
        g.addColorStop(0.75, rgba(c, a));
        g.addColorStop(1, rgba(c, 0));
        ctx.fillStyle = g;
        ctx.fillRect(x - r, y - r, r * 2, r * 2);
      }
    };
  },
};

/** Domain-warped fractal noise: slow marbled clouds of the two accents. */
const fractal: Effect = {
  id: 'fractal',
  label: 'Fractal',
  fps: 8, // the clouds move a few pixels a second; more frames buy nothing
  create(rand) {
    const salt = rand() * 100;
    const hash = (x: number, y: number) => {
      const n = Math.sin(x * 127.1 + y * 311.7 + salt) * 43758.5453;
      return n - Math.floor(n);
    };
    const noise = (x: number, y: number) => {
      const ix = Math.floor(x);
      const iy = Math.floor(y);
      const fx = x - ix;
      const fy = y - iy;
      const ux = fx * fx * (3 - 2 * fx);
      const uy = fy * fy * (3 - 2 * fy);
      const a = hash(ix, iy);
      const b = hash(ix + 1, iy);
      const c = hash(ix, iy + 1);
      const d = hash(ix + 1, iy + 1);
      return a + (b - a) * ux + (c - a) * uy + (a - b - c + d) * ux * uy;
    };
    const fbm = (x: number, y: number) => {
      let v = 0;
      let amp = 0.5;
      for (let o = 0; o < 3; o++) {
        v += amp * noise(x, y);
        x *= 2.03;
        y *= 2.03;
        amp *= 0.5;
      }
      return v;
    };
    const smooth = (e0: number, e1: number, x: number) => {
      const k = Math.min(1, Math.max(0, (x - e0) / (e1 - e0)));
      return k * k * (3 - 2 * k);
    };
    // The noise field is tiny (48 px wide) and drawn scaled up onto the main canvas.
    const off = document.createElement('canvas');
    const octx = off.getContext('2d');
    let img: ImageData | null = null;
    return (ctx, w, h, t, p) => {
      if (!octx) return base(ctx, w, h, p);
      const fw = 48;
      const fh = Math.max(8, Math.round((48 * h) / w));
      if (!img || img.width !== fw || img.height !== fh) {
        off.width = fw;
        off.height = fh;
        img = octx.createImageData(fw, fh);
      }
      const s = strength(p) * 1.3;
      const tt = t * 0.035;
      const d = img.data;
      for (let y = 0; y < fh; y++) {
        for (let x = 0; x < fw; x++) {
          const u = (x / fw) * 3;
          const v = (y / fh) * 3 * (fh / fw);
          const wx = fbm(u + tt, v - tt * 0.7);
          const wy = fbm(u - tt * 0.5 + 5.2, v + tt + 1.3);
          const n = fbm(u + 1.8 * wx, v + 1.8 * wy);
          const w1 = smooth(0.42, 0.72, n) * s;
          const w2 = smooth(0.5, 0.85, wy) * s;
          const i = (y * fw + x) * 4;
          for (let ch = 0; ch < 3; ch++) {
            d[i + ch] = p.bg[ch] + (p.accent1[ch] - p.bg[ch]) * w1 + (p.accent2[ch] - p.bg[ch]) * w2;
          }
          d[i + 3] = 255;
        }
      }
      octx.putImageData(img, 0, 0);
      ctx.globalAlpha = 1;
      ctx.imageSmoothingEnabled = true;
      ctx.drawImage(off, 0, 0, w, h);
    };
  },
};

export const EFFECTS: Effect[] = [drift, breathing, pulse, fractal];

/** Small seeded PRNG (mulberry32) so a seed reproduces the same motion. */
export function seeded(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

export function pick(choice: string, seed: number): Effect | null {
  if (choice === 'off') return null;
  return EFFECTS.find((e) => e.id === choice) ?? EFFECTS[seed % EFFECTS.length];
}
