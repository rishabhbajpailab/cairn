// Colour themes: a base mode (light | dark | auto) plus two accent colours. Everything else
// (text, muted, lines, readable accent text, button text) is derived here, so a custom
// theme with any two colours stays legible. Client-side only; the choice is a per-browser
// convenience in localStorage.

export type RGB = [number, number, number];
export type Mode = 'light' | 'dark' | 'auto';

export interface Theme {
  id: string;
  label: string;
  mode: Mode;
  accent1: RGB;
  accent2: RGB;
}

export const THEMES: Theme[] = [
  { id: 'cairn', label: 'Cairn', mode: 'auto', accent1: [13, 148, 136], accent2: [245, 158, 11] },
  { id: 'paper', label: 'Paper', mode: 'light', accent1: [234, 88, 12], accent2: [202, 138, 4] },
  { id: 'meadow', label: 'Meadow', mode: 'light', accent1: [22, 163, 74], accent2: [14, 165, 233] },
  { id: 'dusk', label: 'Dusk', mode: 'dark', accent1: [139, 92, 246], accent2: [236, 72, 153] },
  { id: 'ocean', label: 'Ocean', mode: 'dark', accent1: [14, 165, 233], accent2: [16, 185, 129] },
  { id: 'ember', label: 'Ember', mode: 'dark', accent1: [239, 68, 68], accent2: [251, 146, 60] },
];

export const CUSTOM_ID = 'custom';

/** Effect id from lib/backdrop/effects.ts, or 'random' (a new pick each page load) or 'off'. */
export type EffectChoice = string;

interface Saved {
  theme: string;
  custom: Theme;
  effect: EffectChoice;
}

const KEY = 'cairn.appearance';
const DEFAULTS: Saved = {
  theme: 'cairn',
  custom: { id: CUSTOM_ID, label: 'Custom', mode: 'auto', accent1: [99, 102, 241], accent2: [20, 184, 166] },
  effect: 'random',
};

function load(): Saved {
  try {
    const raw = localStorage.getItem(KEY);
    if (raw) {
      const s = JSON.parse(raw) as Partial<Saved>;
      return { ...DEFAULTS, ...s, custom: { ...DEFAULTS.custom, ...s.custom, id: CUSTOM_ID, label: 'Custom' } };
    }
  } catch {
    /* storage unavailable or corrupt: defaults */
  }
  return structuredClone(DEFAULTS);
}

const media = typeof matchMedia === 'function' ? matchMedia('(prefers-color-scheme: dark)') : null;

export const appearance = $state({
  ...load(),
  systemDark: media?.matches ?? false,
  /** Reroll to get a different random effect and different motion. */
  seed: Math.floor(Math.random() * 2 ** 31),
});

media?.addEventListener('change', (e) => (appearance.systemDark = e.matches));

export function save() {
  const { theme, custom, effect } = appearance;
  try {
    localStorage.setItem(KEY, JSON.stringify({ theme, custom, effect }));
  } catch {
    /* fine: lasts for this page */
  }
}

export function activeTheme(): Theme {
  if (appearance.theme === CUSTOM_ID) return appearance.custom;
  return THEMES.find((t) => t.id === appearance.theme) ?? THEMES[0];
}

export function isDark(): boolean {
  const m = activeTheme().mode;
  return m === 'auto' ? appearance.systemDark : m === 'dark';
}

// ── colour maths ────────────────────────────────────────────────────────────

export const mix = (a: RGB, b: RGB, t: number): RGB => [0, 1, 2].map((i) => Math.round(a[i] + (b[i] - a[i]) * t)) as RGB;
export const rgb = (c: RGB) => `rgb(${c[0]} ${c[1]} ${c[2]})`;
export const rgba = (c: RGB, a: number) => `rgb(${c[0]} ${c[1]} ${c[2]} / ${a})`;

function luminance(c: RGB): number {
  const [r, g, b] = c.map((v) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function contrast(a: RGB, b: RGB): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/** Move `c` toward `toward` until it reaches `ratio` contrast against `bg`. */
function readable(c: RGB, bg: RGB, toward: RGB, ratio = 4.5): RGB {
  for (let t = 0; t <= 1; t += 0.05) {
    const m = mix(c, toward, t);
    if (contrast(m, bg) >= ratio) return m;
  }
  return toward;
}

export interface Palette {
  dark: boolean;
  bg: RGB;
  fg: RGB;
  accent1: RGB;
  accent2: RGB;
}

export function palette(): Palette {
  const t = activeTheme();
  const dark = isDark();
  return {
    dark,
    bg: dark ? [24, 22, 21] : [250, 250, 249],
    fg: dark ? [245, 245, 244] : [28, 25, 23],
    accent1: t.accent1,
    accent2: t.accent2,
  };
}

/** Write the palette to CSS custom properties on :root. */
export function applyCss(p: Palette) {
  const white: RGB = [255, 255, 255];
  const black: RGB = [0, 0, 0];
  const onAccent = contrast(white, p.accent1) >= contrast(black, p.accent1) ? white : black;
  const vars: Record<string, string> = {
    '--bg': rgb(p.bg),
    '--fg': rgb(p.fg),
    '--muted': rgb(mix(p.fg, p.bg, 0.42)),
    '--line': rgb(mix(p.fg, p.bg, 0.85)),
    '--surface': rgba(p.bg, p.dark ? 0.78 : 0.72),
    '--accent': rgb(readable(p.accent1, p.bg, p.fg)),
    '--accent2': rgb(readable(p.accent2, p.bg, p.fg)),
    '--accent-fill': rgb(p.accent1),
    '--on-accent': rgb(onAccent),
  };
  const root = document.documentElement;
  for (const [k, v] of Object.entries(vars)) root.style.setProperty(k, v);
  root.style.colorScheme = p.dark ? 'dark' : 'light';
  root.dataset.theme = p.dark ? 'dark' : 'light';
}

export const toHex = (c: RGB) => '#' + c.map((v) => v.toString(16).padStart(2, '0')).join('');
export const fromHex = (h: string): RGB => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16) || 0) as RGB;
