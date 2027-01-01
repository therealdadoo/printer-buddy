const KEYS = ['bg', 'panel', 'raise', 'line', 'text', 'dim', 'main', 'fil', 'hot', 'bed', 'plan', 'ok', 'warn', 'bad'] as const;
export type Key = (typeof KEYS)[number];
export type Palette = Record<Key, string>;
const pal = (s: string) => Object.fromEntries(s.split(' ').map((v, i) => [KEYS[i], `#${v}`])) as Palette;

export const THEMES: Record<string, Palette> = {
  Midnight: pal('10142b 1a2042 262e59 4f5a96 eef0ff aab3dc 6fc3ff ffc45e ff8f63 f58abb bba2ff 6fe0a5 ffd86b ff8790'),
  Neon: pal('1b0f30 281a4d 382565 7350ab f9f0ff c9b5e6 ff83cd 63e2ff ffa05f ffdc57 c0a4ff 7df0b0 ffdc57 ff8a94'),
  Ember: pal('1f130e 2e1d16 42291f 85604d fff2e8 d8baa8 ffab57 7fd4c8 ff8a6b f5a3b5 d6b0f0 a9d97c ffd76e ff9086'),
  Reef: pal('07252a 0d353c 15484f 377b86 e8fbfa a3cfce 54e2cb ffc873 ff9d7a f7a1c4 b5b3ff 8fe592 ffde78 ff9590'),
  Daylight: pal('d9e0ec ffffff eaeff8 9aa8bf 172033 4a566b 1b57c4 0a6478 ae3d0c 9c2766 5f3cbd 0b6b3d 7a5000 ab1f1a'),
  Phosphor: pal('0a120d 111d16 1b2c22 466552 e6f5ea a3bfac 7fdc8c 7fdc8c ffc06a ffc06a a9e6b2 7fdc8c ffc06a ff9a8c'),
};
export const PICK: [Key, string][] = [['bg', 'Background'], ['text', 'Text'], ['main', 'Main colour'], ['fil', 'Filament'], ['hot', 'Nozzle heat'], ['plan', 'Planning']];

const rgb = (h: string) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
const mix = (a: string, b: string, p: number) => { const y = rgb(b); return `#${rgb(a).map((v, i) => Math.round(v + (y[i] - v) * p).toString(16).padStart(2, '0')).join('')}`; };
const lum = (h: string) => { const [r, g, b] = rgb(h).map((n) => { const v = n / 255; return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
export const contrast = (a: string, b: string) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
const inkFor = (c: string) => (contrast(c, '#0b0e1f') >= contrast(c, '#ffffff') ? '#0b0e1f' : '#ffffff');

/** Text needs 4.5 to 1 on whatever it stands on, and the edge of a button or a field 3 to 1 (WCAG 2.2, level AA). */
export const TEXT = 4.5, EDGE = 3;
const INKS = ['text', 'dim', 'main', 'fil', 'hot', 'bed', 'plan', 'ok', 'warn', 'bad'] as const;
const GROUNDS = ['bg', 'panel', 'raise'] as const;
const worst = (ink: string, c: Palette) => Math.min(...GROUNDS.map((g) => contrast(ink, c[g])));
/** The colour itself if it can be seen well enough, else the nearest one towards white or black that can. */
function seen(ink: string, c: Palette, need: number) {
  const pole = worst('#ffffff', c) >= worst('#000000', c) ? '#ffffff' : '#000000';
  let v = ink;
  for (let p = 1; worst(v, c) < need && p <= 40; p++) v = mix(ink, pole, p / 40);
  return v;
}
/** The palette with every colour made readable, whatever the user picked. */
export function readable(old: Palette): Palette {
  const c = { ...old };
  if (Math.max(worst('#ffffff', c), worst('#000000', c)) < TEXT + 0.1) {
    // On a medium background the panels go away from the text, or nothing could be read on them.
    const away = contrast('#ffffff', c.bg) >= contrast('#000000', c.bg) ? '#000000' : '#ffffff';
    c.panel = mix(c.bg, away, 0.1); c.raise = mix(c.bg, away, 0.2);
  }
  for (const k of INKS) c[k] = seen(c[k], c, TEXT + 0.05);
  return c;
}

/** A stored palette is only used if every colour in it is a colour. */
export function parsePalette(s: string | null): Palette | null {
  try {
    const c = JSON.parse(s ?? '');
    return KEYS.every((k) => /^#[0-9a-f]{6}$/i.test(c[k])) ? (c as Palette) : null;
  } catch { return null; }
}

export function withColour(old: Palette, key: Key, value: string): Palette {
  const c = { ...old, [key]: value };
  const shades = () => { c.panel = mix(c.bg, c.text, 0.06); c.raise = mix(c.bg, c.text, 0.13); c.line = mix(c.bg, c.text, 0.36); c.dim = mix(c.text, c.bg, 0.25); };
  if (key === 'bg' && lum(c.bg) > 0.3 !== lum(old.bg) > 0.3) {
    const base = THEMES[lum(c.bg) > 0.3 ? 'Daylight' : 'Midnight'];
    for (const k of ['main', 'fil', 'hot', 'bed', 'plan', 'ok', 'warn', 'bad', 'text'] as Key[]) c[k] = base[k];
  }
  if (key === 'bg' || key === 'text') shades();
  return c;
}

/** The palette as the style sheet's variables. */
export function vars(c: Palette): Record<string, string> {
  return { ...Object.fromEntries(KEYS.map((k) => [`--${k}`, c[k]])), '--edge': seen(c.line, c, EDGE + 0.05), '--ink': inkFor(c.main), '--ink-warn': inkFor(c.warn), 'color-scheme': lum(c.bg) > 0.3 ? 'light' : 'dark' };
}
export const paint = (c: Palette) => { for (const [k, v] of Object.entries(vars(c))) document.documentElement.style.setProperty(k, v); };
