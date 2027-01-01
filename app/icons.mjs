// Draws the app's icons: the pixel printer of the header (src/buddy.ts) in a square, in the colours of
// the Midnight theme. Each small size is a drawing of its own, so that every pixel stays sharp.
// The installer gets two larger pictures of it as well.
// Run in this folder with `node icons.mjs`; it writes src-tauri/icons.
import { mkdirSync, writeFileSync } from 'node:fs';
import { crc32, deflateSync } from 'node:zlib';

const INK = { '#': '10142b', s: 'aab3dc', l: '4f5a96', m: '6fc3ff', e: '10142b', w: 'eef0ff', h: 'ff8f63', f: 'ffc45e', g: '6fe0a5', r: '1a2042' };
const BOAT = ['.##########.', '############', '...#..#...##', '...#..#.....', '...#####....'], SKIFF = ['.######.', '########', '..#.#.##'], RAFT = ['.####.', '######', '.#.#..'];

/** What belongs to each size: frame, head and base, all in pixels. */
const SIZES = {
  16: (box) => { box(1, 2, 14, 13, 's'); box(2, 4, 12, 8, 'r'); box(7, 0, 2, 2, 'f'); box(4, 3, 8, 5, 'm'); box(5, 5, 2, 2, 'e'); box(9, 5, 2, 2, 'e'); box(7, 8, 2, 1, 'w'); box(4, 11, 8, 1, 'f'); box(5, 10, 6, 1, 'f'); box(3, 13, 6, 1, 'g'); box(12, 13, 1, 1, 'm'); },
  20: (box, boat) => { box(1, 2, 18, 16, 's'); box(3, 18, 3, 1, 's'); box(14, 18, 3, 1, 's'); box(3, 4, 14, 10, 'r'); box(9, 0, 2, 3, 'f'); box(3, 6, 14, 1, 'l'); box(5, 3, 10, 6, 'm'); box(7, 5, 2, 2, 'e'); box(11, 5, 2, 2, 'e'); box(9, 9, 2, 1, 'w'); box(4, 14, 12, 1, 'l'); boat(RAFT, 7, 13); box(3, 15, 9, 2, 'e'); box(3, 15, 7, 2, 'g'); box(14, 15, 2, 2, 'm'); },
  24: (box, boat) => { box(1, 3, 22, 18, 's'); box(3, 21, 4, 1, 's'); box(17, 21, 4, 1, 's'); box(3, 5, 18, 12, 'r'); box(11, 0, 2, 4, 'f'); box(3, 8, 18, 1, 'l'); box(6, 4, 12, 7, 'm'); box(8, 6, 3, 3, 'e'); box(13, 6, 3, 3, 'e'); box(10, 11, 4, 1, 'w'); box(11, 12, 2, 1, 'h'); box(5, 16, 14, 1, 'l'); boat(SKIFF, 8, 15); box(4, 18, 11, 2, 'e'); box(4, 18, 8, 2, 'g'); box(18, 18, 2, 2, 'm'); },
  32: (box, boat) => { box(2, 4, 28, 1, 's'); box(1, 5, 30, 23, 's'); box(4, 28, 5, 2, 's'); box(23, 28, 5, 2, 's'); box(4, 7, 24, 16, 'r'); box(15, 0, 2, 6, 'f'); box(4, 10, 24, 1, 'l'); box(8, 6, 16, 8, 'm'); box(11, 8, 3, 4, 'e'); box(18, 8, 3, 4, 'e'); box(14, 14, 4, 1, 'w'); box(15, 15, 2, 1, 'h'); box(6, 22, 20, 1, 'l'); boat(BOAT, 10, 21); box(4, 24, 17, 3, 'e'); box(4, 24, 12, 3, 'g'); box(25, 24, 3, 3, 'm'); },
};

/** One drawing as colour names, with a dark line around it so that it shows on a light desktop too. */
function draw(n) {
  const px = Array.from({ length: n }, () => Array(n).fill(null));
  const box = (x, y, w, h, c) => { for (let j = y; j < y + h; j++) for (let i = x; i < x + w; i++) px[j][i] = c; };
  SIZES[n](box, (rows, x, y) => rows.forEach((r, j) => [...r].forEach((v, i) => v === '#' && box(x + i, y - j, 1, 1, 'f'))));
  return px.map((r, y) => r.map((c, x) => c ?? ([[0, 1], [0, -1], [1, 0], [-1, 0]].some(([a, b]) => px[y + b]?.[x + a]) ? '#' : null)));
}

function png(px, by) {
  const n = px.length * by, raw = Buffer.alloc(n * (n * 4 + 1));
  for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) { const c = px[Math.floor(y / by)][Math.floor(x / by)]; if (c) raw.write(INK[c] + 'ff', y * (n * 4 + 1) + 1 + x * 4, 'hex'); }
  const chunk = (name, data) => { const b = Buffer.concat([Buffer.from(name), data]), o = Buffer.alloc(b.length + 8); o.writeUInt32BE(data.length); b.copy(o, 4); o.writeUInt32BE(crc32(b), b.length + 4); return o; };
  const head = Buffer.alloc(13); head.writeUInt32BE(n); head.writeUInt32BE(n, 4); head.set([8, 6], 8);
  return Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), chunk('IHDR', head), chunk('IDAT', deflateSync(raw, { level: 9 })), chunk('IEND', Buffer.alloc(0))]);
}

/** The older form of a picture in an .ico file. The installer's own window reads no other for small sizes. */
function bmp(px, by) {
  const n = px.length * by, mask = Math.ceil(n / 32) * 4, o = Buffer.alloc(40 + n * n * 4 + mask * n);
  o.writeUInt32LE(40); o.writeInt32LE(n, 4); o.writeInt32LE(n * 2, 8); o.writeUInt16LE(1, 12); o.writeUInt16LE(32, 14); o.writeUInt32LE(n * n * 4 + mask * n, 20);
  for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) {
    const c = px[Math.floor(y / by)][Math.floor(x / by)], up = n - 1 - y;
    if (c) o.set([...Buffer.from(INK[c], 'hex').reverse(), 255], 40 + (up * n + x) * 4); else o[40 + n * n * 4 + up * mask + (x >> 3)] |= 0x80 >> (x & 7);
  }
  return o;
}

/** Tauri takes the first picture for the window and the taskbar. */
const all = [[32, 1], [16, 1], [20, 1], [24, 1], [20, 2], [24, 2], [32, 2], [32, 4], [32, 8]].map(([n, by]) => ({ size: n * by, data: n * by === 256 ? png(draw(n), by) : bmp(draw(n), by) }));
const ico = [Buffer.from([0, 0, 1, 0, all.length, 0])];
let at = 6 + 16 * all.length;
for (const { size, data } of all) { const e = Buffer.alloc(16); e.set([size % 256, size % 256]); e.writeUInt16LE(1, 4); e.writeUInt16LE(32, 6); e.writeUInt32LE(data.length, 8); e.writeUInt32LE(at, 12); at += data.length; ico.push(e); }

const to = new URL('src-tauri/icons/', import.meta.url);
mkdirSync(to, { recursive: true });
const put = (name, data) => writeFileSync(new URL(name, to), data);
put('icon.ico', Buffer.concat([...ico, ...all.map((x) => x.data)]));
put('32x32.png', png(draw(32), 1)); put('128x128.png', png(draw(32), 4)); put('icon.png', png(draw(32), 16));
for (const n of [16, 20, 24]) put(`tray-${n}.png`, png(draw(n), 1));

/** A plain picture for the installer's pages: the printer on one colour, its filament coming from above. */
function page(w, h, n, by, left, top, back, thread) {
  const px = draw(n), row = Math.ceil((w * 3) / 4) * 4, o = Buffer.alloc(54 + row * h), mid = n / 2;
  o.write('BM'); o.writeUInt32LE(o.length, 2); o.writeUInt32LE(54, 10); o.writeUInt32LE(40, 14); o.writeInt32LE(w, 18); o.writeInt32LE(h, 22); o.writeUInt16LE(1, 26); o.writeUInt16LE(24, 28);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    const i = Math.floor((x - left) / by), j = Math.floor((y - top) / by), c = px[j]?.[i];
    o.set(Buffer.from(c ? INK[c] : thread && j < 0 && (i === mid - 1 || i === mid) ? INK.f : back, 'hex').reverse(), 54 + (h - 1 - y) * row + x * 3);
  }
  return o;
}
put('side.bmp', page(164, 314, 32, 4, 18, 93, INK.r, true));
put('head.bmp', page(150, 57, 24, 2, 96, 4, 'ffffff', false));
