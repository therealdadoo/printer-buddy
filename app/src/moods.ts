import type { Printer } from './api';
import type { Key } from './themes';

/** The pixel printer in the header: which mood the chosen printer is in, and how each mood is drawn. */
export type Mood = 'none' | 'asleep' | 'search' | 'locked' | 'lost' | 'receive' | 'empty' | 'alarm' | 'paused' | 'load' | 'unload' | 'level' | 'busy' | 'heat' | 'print' | 'done' | 'ready';
export interface State { mood: Mood; /** At most 13 letters. */ text: string; tone: string; /** How much is done, 0 to 1. */ part: number }

/** How long a finished print is celebrated. */
const PROUD = 15 * 60_000;
const cold = ([is, want]: [number | null, number | null], by: number) => is != null && !!want && is < want - by;

export function moodOf(p: Printer | undefined, now: number): State {
  const as = (mood: Mood, text: string, tone: string, part = 0): State => ({ mood, text, tone, part });
  if (!p) return as('none', 'no printer', 'dim');
  if (!p.on) {
    if (!p.link) return as('asleep', 'disconnected', 'dim');
    if (p.state === 'connecting') return as('search', 'connecting', 'warn');
    return p.state === 'wrong access code' ? as('locked', 'wrong code', 'bad') : as('lost', 'not reachable', 'bad');
  }
  const part = Math.max(0, Math.min(1, (p.job?.progress ?? 0) / 100)), step = p.step ?? '';
  if (p.filament === false && (p.job || p.alarms?.length)) return as('empty', 'no filament', 'bad', part);
  if (p.alarms?.length) return as('alarm', `alarm ${p.alarms[0]}`, 'bad', part);
  if (p.state === 'fault') return as('alarm', 'fault', 'bad', part);
  if (p.status === 'emergency stop') return as('alarm', 'stopped', 'bad', part);
  if (p.sending && !p.sending.problem) return as('receive', p.sending.step === 'sending' ? `receiving ${Math.min(99, Math.round(p.sending.part * 100))}%` : 'starting', 'ok', p.sending.part);
  if (/^unloading/.test(step)) return as('unload', 'unloading', 'fil');
  if (/^loading/.test(step) || p.status === 'loading or unloading filament') return as('load', step ? 'loading' : 'filament', 'fil');
  if (p.state === 'paused') return as('paused', 'paused', 'warn', part);
  if (step === 'levelling' || p.status === 'levelling the bed') return as('level', 'levelling', 'main');
  if (step === 'homing' || p.status === 'homing') return as('level', 'homing', 'main');
  const nozzle = cold(p.nozzle, 8), bed = cold(p.bed, 4);
  if (/^heating/.test(step) || (p.job && !p.job.layer && (nozzle || bed))) {
    const warm = ([is, want]: [number | null, number | null]) => (is != null && want ? Math.max(0, Math.min(1, is / want)) : 1);
    return as('heat', nozzle ? `nozzle ${Math.round(p.nozzle[0]!)}°` : bed ? `bed ${Math.round(p.bed[0]!)}°` : 'heating up', 'hot', nozzle ? warm(p.nozzle) : bed ? warm(p.bed) : 1);
  }
  if (p.job) return as('print', `printing ${Math.round(part * 100)}%`, 'ok', part);
  if (p.state !== 'ready') return as('busy', ({ updating: 'updating', 'self-check': 'self-check', 'starting up': 'starting up' } as Record<string, string>)[p.status ?? ''] ?? 'busy', 'main');
  if (p.last?.result === 'completed' && now - p.last.ended < PROUD) return as('done', 'finished', 'ok', 1);
  return as('ready', 'ready', 'main');
}

export const W = 40, H = 20;
/** Milliseconds between two pictures. */
export const TICK = 160;
/** 'ink' is what lies on the print head, 'spool' the colour of the filament. */
export type Paint = Key | 'ink' | 'spool' | null;
type Draw = (x: number, y: number, w: number, h: number, c: Paint) => void;

const HEAD: Record<Mood, Key> = { none: 'line', asleep: 'dim', search: 'warn', locked: 'bad', lost: 'dim', receive: 'main', empty: 'bad', alarm: 'bad', paused: 'warn', load: 'main', unload: 'main', level: 'main', busy: 'main', heat: 'hot', print: 'main', done: 'ok', ready: 'main' };
const SIGNS: Record<string, string[]> = {
  z: ['####', '..#.', '.#..', '####'],
  '!': ['##', '##', '##', '..', '##'],
  '?': ['.##.', '#..#', '..#.', '....', '..#.'],
  lock: ['.###.', '.#.#.', '#####', '##.##', '#####'],
};
/** What gets printed, from the bottom up: the little boat that every 3D printer has to print. */
const BOAT = ['.##########.', '############', '...#..#...##', '...#..#.....', '...#####....'];

/**
 * One picture, row by row: a frame, a print head with a face on its rail, the bed, and a spool that feeds the head.
 * `full` tells how much is on the spool, 0 to 1. The same input always gives the same picture.
 */
export function frame(mood: Mood, t: number, part: number, full = 1): Paint[] {
  const px: Paint[] = Array(W * H).fill(null);
  const box: Draw = (x, y, w, h, c) => { for (let j = Math.max(0, y); j < Math.min(H, y + h); j++) for (let i = Math.max(0, x); i < Math.min(W, x + w); i++) px[j * W + i] = c; };
  const put = (s: string, x: number, y: number, c: Paint) => SIGNS[s].forEach((r, j) => [...r].forEach((v, i) => v === '#' && box(x + i, y + j, 1, 1, c)));
  /** Counts 0 to n-1, one step every `every` ticks. */
  const beat = (every: number, n: number) => Math.floor(t / every) % n;
  const swing = (v: number, n: number) => { const k = v % (2 * n); return k < n ? k : 2 * n - k; };
  const c = HEAD[mood], blink = t % 27 === 0, off = mood === 'none' || mood === 'asleep' || mood === 'lost';

  // Frame, room and base. The base has a small display.
  const steel: Paint = mood === 'alarm' && beat(3, 2) ? 'bad' : off ? 'line' : 'dim';
  box(2, 1, 26, 2, steel); box(1, 2, 2, 14, steel); box(27, 2, 2, 14, steel); box(1, 15, 28, 4, steel); box(3, 19, 4, 1, steel); box(23, 19, 4, 1, steel);
  box(3, 3, 24, 12, 'bg'); box(4, 16, 18, 2, 'bg'); box(24, 16, 2, 2, off ? 'bg' : c);
  const bar = (v: number, k: Paint) => { const n = Math.round(v * 18); box(4, 16, n, 2, k); if (n < 18 && beat(3, 2)) box(4 + n, 16, 1, 2, k); };
  const bed = (k: Paint = 'line') => box(6, 14, 18, 1, k);
  bed();

  /** The spool beside the printer: the less is on it, the more of its hub shows. */
  const reel = (turn: number, level = full, k: Paint = 'spool') => {
    const r = level <= 0 ? 0 : level < 0.2 ? 2.3 : level < 0.55 ? 3 : 3.7;
    for (let j = -4; j <= 4; j++) for (let i = -4; i <= 4; i++) { const d = Math.hypot(i, j); if (d < 4.6) box(35 + i, 10 + j, 1, 1, d < 1.2 ? (i || j ? 'text' : 'bg') : d < r ? k : d > 3.7 ? 'text' : 'bg'); }
    // One spoke, so that turning can be seen.
    const [i, j] = [[0, -1], [1, -1], [1, 0], [1, 1], [0, 1], [-1, 1], [-1, 0], [-1, -1]][((turn % 8) + 8) % 8];
    box(35 + i * 2, 10 + j * 2, 1, 1, 'text'); if (!i || !j) box(35 + i * 3, 10 + j * 3, 1, 1, 'text');
  };
  /** Filament from the spool over the top down to the head. `move`: 1 feeds, -1 takes back, 0 rests. */
  const feed = (x: number, y: number, move = 0, end = 0) => {
    const way: [number, number][] = [];
    for (let j = 5; j > 0; j--) way.push([35, j]);
    for (let i = 35; i > x; i--) way.push([i, 0]);
    for (let j = 0; j < y; j++) way.push([x, j]);
    way.slice(0, end || way.length).forEach(([i, j], n) => { if (!move || (((n - move * t) % 5) + 5) % 5 < 3) box(i, j, 1, 1, 'spool'); });
  };

  type Eyes = 'open' | 'shut' | 'wide' | 'cross' | 'smile' | 'half';
  /** The head on its rail. `x` is where the nozzle is, `tip` the row of its tip. */
  const head = (x: number, tip: number, eyes: Eyes, look = 0, down = 0, hot: Paint = 'text') => {
    const y = tip - 6;
    box(3, y + 2, 24, 1, 'line');
    // Crosses need more room between them.
    const wide = eyes === 'cross' ? 1 : 0;
    box(x - 4 - wide, y, 9 + 2 * wide, 5, c); box(x - 1, y + 5, 3, 1, 'text'); box(x, tip, 1, 1, hot);
    [x - 3 - wide, x + 1 + wide].forEach((left) => {
      const e: Draw = (i, j, w, h, k) => box(left + i, y + 1 + j, w, h, k), m = Math.max(0, Math.min(1, look + (left < x ? 1 : 0)));
      if (eyes === 'open') e(m, down, 2, 2, 'ink');
      if (eyes === 'half') e(m, 1, 2, 1, 'ink');
      if (eyes === 'wide') e(m, 0, 2, 3, 'ink');
      if (eyes === 'shut') e(0, 1, 3, 1, 'ink');
      if (eyes === 'smile') { e(0, 0, 3, 1, 'ink'); e(0, 1, 1, 1, 'ink'); e(2, 1, 1, 1, 'ink'); }
      if (eyes === 'cross') { e(0, 0, 1, 1, 'ink'); e(2, 0, 1, 1, 'ink'); e(1, 1, 1, 1, 'ink'); e(0, 2, 1, 1, 'ink'); e(2, 2, 1, 1, 'ink'); }
    });
    return y;
  };
  /** The boat as far as it is printed. The row in work reaches to `to`. */
  const high = part > 0 ? Math.min(5, Math.floor(part * 5) + 1) : 0;
  const boat = (to = 99) => BOAT.slice(0, high).forEach((r, j) => [...r].forEach((v, i) => v === '#' && (j < high - 1 || 9 + i <= to) && box(9 + i, 13 - j, 1, 1, 'spool')));
  const above = 13 - high;

  switch (mood) {
    case 'print': {
      const x = 9 + swing(t, 11);
      boat(t % 22 < 11 ? x : 99);
      feed(x, head(x, Math.max(9, above), blink ? 'half' : 'open', t % 22 < 11 ? 0 : -1, 1, 'hot')); reel(beat(3, 8)); bar(part, 'ok');
      break;
    }
    case 'heat': {
      bed(beat(4, 2) ? 'hot' : 'warn');
      [6, 10, 20, 23].forEach((x, n) => { const y = 13 - ((beat(2, 5) + n * 2) % 5); box(x + (y % 2), y, 1, 1, 'hot'); });
      feed(15, head(15, 10, blink ? 'half' : 'open', 0, 1, beat(2, 2) ? 'hot' : 'warn')); reel(0); bar(part, 'hot');
      break;
    }
    case 'paused': {
      boat(); feed(7, head(7, 9, 'half')); bar(part, 'warn');
      if (beat(4, 2) === 0) { box(32, 6, 3, 9, 'warn'); box(36, 6, 3, 9, 'warn'); } else reel(0);
      break;
    }
    case 'empty': {
      // The end of the filament hangs over the empty spool.
      boat(); const y = head(15, Math.max(9, above), blink ? 'half' : 'wide', 0); for (let j = 0; j < y; j++) box(15, j, 1, 1, 'spool');
      reel(beat(3, 8), 0); if (beat(3, 2)) put('!', 34, 0, 'bad'); bar(part, 'bad');
      break;
    }
    case 'alarm': {
      const x = 15 + (beat(12, 2) ? 0 : [0, 1, 0, -1][t % 4]); boat(); head(x, 9, 'wide');
      if (beat(3, 2)) { box(33, 3, 4, 8, 'bad'); box(33, 13, 4, 3, 'bad'); box(4, 16, 18, 2, 'bad'); }
      break;
    }
    case 'lost': {
      // Snow, as on a screen without a signal.
      for (let j = 3; j < 14; j++) for (let i = 3; i < 27; i++) { let r = Math.imul(i + j * 31 + beat(2, 997) * 1009, 2654435761); r = Math.imul(r ^ (r >>> 15), 2246822519); r = (r ^ (r >>> 13)) & 7; if (r < 1) box(i, j, 1, 1, 'line'); }
      head(15, 12, 'cross'); reel(0, full, 'line');
      break;
    }
    case 'locked': {
      head(9, 10, blink ? 'half' : 'open', t % 16 < 8 ? 0 : -1); put('lock', 18, 7, 'bad'); if (beat(4, 2)) put('?', 33, 6, 'bad');
      break;
    }
    case 'search': {
      const n = beat(3, 4); head(15, 10, 'open', [-1, 0, 0, -1][beat(4, 4)]);
      for (let k = 0; k < 3; k++) box(5 + k * 6, 16, 4, 2, n > k ? 'warn' : 'line');
      // Waves that go out.
      if (n > 0) box(31, 8, 1, 4, 'warn'); if (n > 1) box(34, 6, 1, 8, 'warn'); if (n > 2) box(37, 4, 1, 12, 'warn');
      break;
    }
    case 'asleep': {
      head(15, 13, 'shut'); const n = beat(3, 7); if (n > 0) put('z', 31 + (n % 2) + (n >> 1), 14 - n * 2, n > 5 ? 'line' : 'dim');
      break;
    }
    case 'none': {
      put('?', 13, 6, 'dim');
      break;
    }
    case 'receive': {
      head(15, 10, blink ? 'half' : 'open', 0); bar(part, 'ok');
      // The file comes in piece by piece.
      for (let k = 0; k < 3; k++) { const x = 39 - ((t + k * 4) % 12); if (x > 28) box(x, 16, 2, 2, 'ok'); }
      break;
    }
    case 'load': case 'unload': {
      const y = head(15, 11, blink ? 'half' : 'open', 0, mood === 'load' ? 1 : 0, 'hot'), way = mood === 'load' ? 1 : -1; feed(15, y, way); reel(way * beat(1, 8));
      if (mood === 'load' && beat(2, 2)) box(15, 12 + beat(1, 2), 1, 1, 'spool');
      break;
    }
    case 'level': {
      const n = beat(6, 4), x = 8 + n * 5, down = [0, 1, 2, 2, 1, 0][t % 6];
      for (let k = 0; k < 4; k++) box(8 + k * 5, 14, 1, 1, k < n || (k === n && down === 2) ? 'ok' : 'text');
      feed(x, head(x, 11 + down, 'open', 0, 1)); reel(0);
      break;
    }
    case 'busy': {
      const x = 15 + [0, 1, 2, 1, 0, -1, -2, -1][beat(2, 8)]; feed(x, head(x, 10, blink ? 'half' : 'open')); reel(0);
      for (let k = 0; k < 3; k++) box(5 + k * 6, 16, 4, 2, beat(2, 3) === k ? 'main' : 'line');
      break;
    }
    case 'done': {
      boat(); const x = 15 + [0, 0, 1, 2, 2, 1, 0, 0, -1, -2, -2, -1][t % 12]; feed(x, head(x, 8, 'smile')); reel(0); bar(1, 'ok');
      [[5, 11], [25, 6], [24, 12], [5, 5]].forEach(([i, j], k) => { const s = (beat(2, 8) + k * 2) % 8; if (s === 0 || s === 2) box(i, j, 1, 1, 'fil'); if (s === 1) { box(i - 1, j, 3, 1, 'fil'); box(i, j - 1, 1, 3, 'fil'); } });
      break;
    }
    case 'ready': {
      // Now and then it takes a look at the other side.
      const k = t % 90, x = k < 50 ? 8 : k < 61 ? 8 + (k - 50) : k < 78 ? 19 : 19 - (k - 78);
      feed(x, head(x, 9, blink ? 'half' : k > 63 && k < 75 ? 'smile' : 'open', k > 15 && k < 24 ? -1 : 0)); reel(0);
      break;
    }
  }
  return px;
}

/** The tick that tells most, for those who want no movement. */
export const STILL: Record<Mood, number> = { none: 1, asleep: 9, search: 9, locked: 4, lost: 1, receive: 1, empty: 3, alarm: 15, paused: 1, load: 3, unload: 2, level: 8, busy: 1, heat: 17, print: 6, done: 2, ready: 1 };
