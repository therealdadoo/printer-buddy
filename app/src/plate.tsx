import { useEffect, useMemo, useRef, useState } from 'react';
import { flushSync } from 'react-dom';
import { call, type FileRow, type PlateItem, type PlateLook } from './api';
import { useApp } from './ctx';
import { number, useChanged } from './parts';
import { Thumb } from './preview';
import { useKept } from './screens/Files';
import { Browse } from './browse';
import { bed, drawBed, getMesh, ink, shown, Solid, under, Views, type Handle, type Mesh, type Pen } from './solid';
import { Window } from './window';
import { t, tr } from './i18n';

/** The app's own folder with the plates, among the print folders. */
export const PLATES = -1;
export const canLie = (f: FileRow) => f.slices && f.folder !== PLATES && !/\.(step|stp)$/i.test(f.path);

const INK = { sheet: '#10142b', plate: '#181d3d', grid: '#262d57', edge: '#8f98c4', part: '#33479b', line: '#a9b4ee', on: '#4162ea', ring: '#f1f1c5', bad: '#8f1d12', warn: '#ff9d85', text: '#ffffff' };
const SOLID = { part: ink('#7f93f0'), on: ink('#f1f1c5'), bad: ink('#ff4a36') }, INK_NONE = ink('#000000');
type Point = [number, number];
const round = (v: number, by = 100) => Math.round(v * by) / by;
const angle = (v: number) => round(((v % 360) + 360) % 360, 10);
const inside = (rings: Point[][], [x, y]: Point) => {
  let is = false;
  for (const r of rings) for (let i = 0, j = r.length - 1; i < r.length; j = i++) if ((r[i][1] > y) !== (r[j][1] > y) && x < ((r[j][0] - r[i][0]) * (y - r[i][1])) / (r[j][1] - r[i][1]) + r[i][0]) is = !is;
  return is;
};
const fresh = (path: string): PlateItem => ({ path, scale: 100, turn: 0, at: [0, 0] });
/** What is stored of a part. The rest comes with every look. */
const bare = ({ path, pose, scale, turn, at }: PlateItem): PlateItem => ({ path, pose, scale, turn, at });

/** A field for a number. It counts when the user leaves it or presses Enter. */
function Num({ label, value, unit, min, max, save }: { label: string; value: number; unit: string; min: number; max: number; save: (v: number) => void }) {
  const [text, setText] = useState(String(value)), n = number(text), good = n != null && n >= min && n <= max;
  useEffect(() => setText(String(value)), [value]);
  const done = () => { if (!good) setText(String(value)); else if (n !== value) save(n); };
  return <label className="num"><span>{label}</span><input className="box" inputMode="decimal" aria-label={label} title={unit} value={text} aria-invalid={!good} onChange={(e) => setText(e.target.value)} onBlur={done} onKeyDown={(e) => { if (e.key === 'Enter') { e.preventDefault(); done(); } }} /><span className="dim">{unit}</span></label>;
}

/** Several models or copies on one plate. `path`: a plate that was saved before; `first`: the model to begin with. */
export function PlateWindow({ path, first, files, close }: { path?: string; first?: string; files: FileRow[]; close: (saved?: string) => void }) {
  const { printer: p, act, said } = useApp(), [old] = useState(said);
  const [s, setS] = useState<PlateLook>(), [bad, setBad] = useState(''), [busy, setBusy] = useState(true);
  const [on, setOn] = useState(0), [room, setRoom] = useState<number>(), [find, setFind] = useState(''), [copies, setCopies] = useState(1);
  const [name, setName] = useState(''), [sure, setSure] = useState(false), [edited, setEdited] = useState(false), [note, setNote] = useState('');
  const [sides, setSides] = useState<{ path: string; list: { pose: number[]; area: number }[] }>();
  const past = useRef<PlateItem[][]>([]), asked = useRef(0), here = useRef(true);
  const now = useRef(s);
  now.current = s;
  const items = s?.items ?? [], one = items[on] as PlateLook['items'][number] | undefined;
  const models = useMemo(() => files.filter(canLie), [files]);

  /** Shows the parts, and has them checked. `wait`: their outlines change too, so nothing else may happen meanwhile. */
  const look = async (next: PlateItem[], { wait = false, ...more }: { wait?: boolean; arrange?: boolean; stay?: number[]; gap?: number } = {}) => {
    const mine = ++asked.current;
    if (wait) setBusy(true); else setS((v) => v && { ...v, items: next.map((i, n) => ({ ...v.items[n], ...i })) });
    try {
      const got = await call<PlateLook>('plate_look', { printer: p?.id, path, items: next.map(bare), gap: room, ...more });
      if (!here.current || asked.current !== mine) return;
      setS(got); setBad('');
      if (more.arrange) setNote(got.left.length ? t('No room on the plate for these parts: {}. They lie beside it.', got.left.map((n) => n + 1).join(', ')) : got.close != null ? t('There is little room: the parts come as near as {} mm to the edge of the plate.', got.close) : '');
    } catch (e) { if (here.current && asked.current === mine) setBad(tr(String(e))); }
    if (here.current && asked.current === mine) setBusy(false);
  };
  const change = (next: PlateItem[], o?: Parameters<typeof look>[1]) => {
    past.current = [...past.current.slice(-49), items.map(bare)];
    setEdited(true); setNote('');
    return look(next, o);
  };
  const back = () => { const last = past.current.pop(); if (last) { setNote(''); setOn((n) => Math.min(n, Math.max(0, last.length - 1))); look(last, { wait: true }); } };
  const set = (o: Partial<PlateItem>, wait = false) => one && change(items.map((i, n) => (n === on ? { ...i, ...o } : i)), { wait });
  const add = (more: PlateItem[]) => { if (busy) return; const n = items.length; setOn(n); change([...items, ...more], { wait: true, arrange: true, stay: items.map((_, i) => i) }); };
  const drop = () => { if (!one || busy) return; setOn(Math.max(0, Math.min(on, items.length - 2))); change(items.filter((_, n) => n !== on), { wait: true }); };
  const step = (dx: number, dy: number) => one && set({ at: [round(one.at[0] + dx), round(one.at[1] + dy)] });

  useEffect(() => {
    here.current = true;
    (async () => {
      let first_: PlateItem[] = first ? [fresh(first)] : [];
      if (path) try { const l = await call<{ items: PlateItem[]; gap: number }>('plate_open', { path }); first_ = l.items; setRoom(l.gap); } catch (e) { setBad(tr(String(e))); setBusy(false); return; }
      look(first_, { wait: true, arrange: !path });
    })();
    return () => { here.current = false; };
  }, []);
  // Another printer, or its plate has become known.
  useChanged(String(p?.id), () => look(items, { wait: true }));
  useEffect(() => { if (!edited) setSure(false); }, [edited]);
  useEffect(() => {
    if (!one || one.problem || sides?.path === one.path) return;
    let is = true;
    const { path } = one;
    call<{ pose: number[]; area: number }[]>('plate_sides', { path }).then((list) => is && setSides({ path, list }), () => {});
    return () => { is = false; };
  }, [one?.path, one?.problem]);

  const save = async (slice: boolean) => {
    setBusy(true);
    const saved = await act<string>('plate_save', { printer: p?.id, path: path ?? null, name, gap, items: items.map(bare) }, t('The plate is saved. It is in the list under Plates.'));
    if (saved && slice) await act('slice', { printer: p?.id, path: saved }, t('The plate is saved, and is being sliced.'));
    if (saved) close(saved); else if (here.current) setBusy(false);
  };
  // Until the user chooses a distance, it follows the print settings.
  const gap = room ?? s?.gap ?? 5, need = s?.need;
  const leave = () => (edited ? setSure(true) : close());

  const wrong = (n: number) => { const i = items[n]; return i?.problem ? tr(i.problem) : s?.out.includes(n) ? t('Not on the plate') : s?.tall.includes(n) ? t('Too tall for the printer') : s?.touch.includes(n) ? t('Touches another part') : ''; };
  const faults = items.filter((_, n) => wrong(n)).length, broken = items.some((i) => i.problem);
  const [w, d] = s?.room.size ?? [256, 256];
  const usual = one?.pose?.every((v, i) => v === (i % 4 ? 0 : 1)) ?? true;
  const side = usual ? -1 : sides?.list.findIndex((x) => x.pose.every((v, i) => Math.abs(v - (one!.pose![i] ?? 0)) < 1e-6)) ?? -1;

  // The plate from above.
  const box = useRef<HTMLDivElement>(null), canvas = useRef<HTMLCanvasElement>(null);
  const view = useRef({ zoom: 1, x: 0, y: 0 }), drag = useRef<{ from: Point; part: number | null; was: Point; moved: boolean } | null>(null);
  const frame = () => {
    const b = box.current!, v = view.current;
    let far = [w / 2, d / 2];
    for (const i of items) if (i.shape != null) { const r = Math.hypot(...(s!.shapes[i.shape].size.slice(0, 2) as Point)) / 2 * i.scale / 100; far = [Math.max(far[0], Math.min(w * 1.5, Math.abs(i.at[0]) + r)), Math.max(far[1], Math.min(d * 1.5, Math.abs(i.at[1]) + r))]; }
    const k = Math.min(b.clientWidth / (far[0] * 2 + 16), b.clientHeight / (far[1] * 2 + 16)) * v.zoom;
    return { k, x: b.clientWidth / 2 + v.x, y: b.clientHeight / 2 + v.y };
  };
  const held = useRef<ReturnType<typeof frame> | null>(null);
  const placed = (i: PlateItem, q: Point): Point => { const a = (i.turn * Math.PI) / 180, c = Math.cos(a), n = Math.sin(a), z = i.scale / 100; return [(q[0] * c - q[1] * n) * z + i.at[0], (q[0] * n + q[1] * c) * z + i.at[1]]; };
  const draw = () => {
    const c = canvas.current, b = box.current, g = c?.getContext('2d');
    if (!c || !b || !g || !s) return;
    const dpr = window.devicePixelRatio || 1;
    if (c.width !== Math.round(b.clientWidth * dpr) || c.height !== Math.round(b.clientHeight * dpr)) { c.width = Math.round(b.clientWidth * dpr); c.height = Math.round(b.clientHeight * dpr); }
    g.setTransform(dpr, 0, 0, dpr, 0, 0); g.fillStyle = INK.sheet; g.fillRect(0, 0, c.width, c.height);
    const m = held.current ?? frame(), px = (q: Point): Point => [m.x + q[0] * m.k, m.y - q[1] * m.k];
    const area = () => { g.beginPath(); if (s.room.round) g.ellipse(m.x, m.y, (w / 2) * m.k, (d / 2) * m.k, 0, 0, 7); else g.rect(m.x - (w / 2) * m.k, m.y - (d / 2) * m.k, w * m.k, d * m.k); };
    area(); g.fillStyle = INK.plate; g.fill();
    g.save(); g.clip(); g.strokeStyle = INK.grid; g.lineWidth = 1; g.beginPath();
    for (let x = 0; x <= w; x += 10) { const [a] = px([x - w / 2, 0]); g.moveTo(a, m.y - (d / 2) * m.k); g.lineTo(a, m.y + (d / 2) * m.k); }
    for (let y = 0; y <= d; y += 10) { const [, a] = px([0, y - d / 2]); g.moveTo(m.x - (w / 2) * m.k, a); g.lineTo(m.x + (w / 2) * m.k, a); }
    g.stroke();
    if (s.room.blocked) {
      const [[x0, x1], [y0, y1]] = s.room.blocked, [a, e] = px([x0, y1]), [f, h] = px([x1, y0]);
      g.beginPath(); g.rect(a, e, f - a, h - e); g.fillStyle = INK.sheet; g.fill(); g.clip(); g.strokeStyle = INK.edge; g.beginPath();
      for (let x = a - (h - e); x < f; x += 7) { g.moveTo(x, h); g.lineTo(x + (h - e), e); }
      g.stroke();
    }
    g.restore();
    area(); g.strokeStyle = INK.edge; g.lineWidth = 1.5; g.stroke();
    g.font = '600 14px system-ui, sans-serif'; g.textAlign = 'center'; g.textBaseline = 'middle';
    // The chosen one lies on top.
    const order = items.map((_, n) => n).sort((a, b) => +(a === on) - +(b === on));
    for (const n of order) {
      const i = items[n];
      if (i.shape == null || !s.shapes[i.shape]) continue;
      g.beginPath();
      for (const r of s.shapes[i.shape].rings) r.forEach((q, j) => { const [x, y] = px(placed(i, q)); if (j) g.lineTo(x, y); else g.moveTo(x, y); });
      g.closePath();
      const no = !!wrong(n);
      g.fillStyle = no ? INK.bad : n === on ? INK.on : INK.part; g.fill('evenodd');
      g.strokeStyle = n === on ? INK.ring : no ? INK.warn : INK.line; g.lineWidth = n === on ? 2.5 : 1.25; g.stroke();
      const [x, y] = px(i.at);
      g.lineWidth = 3; g.strokeStyle = INK.sheet; g.strokeText(String(n + 1), x, y); g.fillStyle = INK.text; g.fillText(String(n + 1), x, y);
    }
  };
  const [three, setThree] = useKept('plate.3d', true), [flat, setFlat] = useState(false), solid = three && !flat, turned = useRef<Handle>(null);
  const latest = useRef(draw), frames = useRef(0);
  latest.current = draw;
  const soon = () => { cancelAnimationFrame(frames.current); frames.current = requestAnimationFrame(() => latest.current()); };
  useEffect(soon, [s, on, solid]);
  const zoom = (by: number, x = 0, y = 0) => { const v = view.current, z = Math.min(40, Math.max(0.3, v.zoom * by)), f = z / v.zoom; view.current = { zoom: z, x: x - (x - v.x) * f, y: y - (y - v.y) * f }; soon(); };
  useEffect(() => {
    const b = box.current;
    if (!b || solid) return;
    const seen = new ResizeObserver(soon);
    seen.observe(b);
    const wheel = (e: WheelEvent) => { e.preventDefault(); const r = b.getBoundingClientRect(); zoom(Math.exp(-e.deltaY * 0.0015), e.clientX - r.left - r.width / 2, e.clientY - r.top - r.height / 2); };
    b.addEventListener('wheel', wheel, { passive: false });
    return () => { seen.disconnect(); b.removeEventListener('wheel', wheel); cancelAnimationFrame(frames.current); };
  }, [solid]);
  /** A number that is being typed counts for the part that was chosen until now. */
  const settle = () => flushSync(() => { if (document.activeElement instanceof HTMLInputElement) document.activeElement.blur(); });
  const down = (e: React.PointerEvent) => {
    if (busy || e.button) return;
    settle();
    const s = now.current, items = s?.items ?? [];
    if (!s) return;
    const r = box.current!.getBoundingClientRect(), m = frame(), q: Point = [(e.clientX - r.left - m.x) / m.k, -(e.clientY - r.top - m.y) / m.k];
    const hit = items.map((_, n) => n).sort((a, b) => +(b === on) - +(a === on)).find((n) => { const i = items[n]; return i.shape != null && inside(s.shapes[i.shape].rings.map((ring) => ring.map((c) => placed(i, c))), q); });
    if (hit != null) { setOn(hit); held.current = m; }
    drag.current = { from: [e.clientX, e.clientY], part: hit ?? null, was: hit == null ? [view.current.x, view.current.y] : items[hit].at, moved: false };
    e.currentTarget.setPointerCapture(e.pointerId);
  };
  const slide = (part: number, to: Point) => setS((v) => v && { ...v, items: v.items.map((i, n) => (n === part ? { ...i, at: to } : i)) });
  const move = (e: React.PointerEvent) => {
    const g = drag.current;
    if (!g) return;
    const dx = e.clientX - g.from[0], dy = e.clientY - g.from[1];
    // A click must not push a part away.
    if (!g.moved && Math.hypot(dx, dy) < 3) return;
    g.moved = true;
    if (g.part == null) { view.current.x = g.was[0] + dx; view.current.y = g.was[1] + dy; soon(); return; }
    const k = held.current!.k;
    slide(g.part, [round(g.was[0] + dx / k, 10), round(g.was[1] - dy / k, 10)]);
  };
  const up = () => {
    const g = drag.current;
    drag.current = null; held.current = null;
    const items = now.current?.items ?? [];
    if (g?.moved && g.part != null) { past.current = [...past.current.slice(-49), items.map((i, n) => bare(n === g.part ? { ...i, at: g.was } : i))]; setEdited(true); setNote(''); look(items); }
  };

  // The same in 3D. A model is read once for each side that it lies on, and coarser when there are many.
  const [meshes, setMeshes] = useState(() => new Map<string, { most: number; m: Mesh | null }>());
  const shapeOf = (i: PlateItem) => JSON.stringify([i.path, i.pose, i.stamp]), most = items.length <= 6 ? 500_000 : items.length <= 30 ? 100_000 : 20_000;
  const missing = solid ? items.find((i) => { const m = meshes.get(shapeOf(i)); return !i.problem && (!m || (m.m && m.most !== most)); }) : undefined, lacks = missing && shapeOf(missing);
  useEffect(() => {
    if (!missing || !lacks) return;
    let is = true;
    const put = (m: Mesh | null) => is && setMeshes((v) => { const all = new Map(v); all.set(lacks, { most, m }); for (const k of all.keys()) { if (all.size <= 30) break; if (!now.current?.items.some((i) => shapeOf(i) === k)) all.delete(k); } return all; });
    getMesh({ path: missing.path, pose: missing.pose, most }).then(put, () => put(null));
    return () => { is = false; };
  }, [lacks, most]);
  const plate = useMemo(() => bed({ x: [-w / 2, w / 2], y: [-d / 2, d / 2], round: !!s?.room.round, blocked: s?.room.blocked }), [w, d, s?.room.round, JSON.stringify(s?.room.blocked)]);
  const high = (i: PlateLook['items'][number]) => (i.shape == null ? 0 : (s!.shapes[i.shape]?.size[2] ?? 0) * i.scale / 100), tallest = Math.max(1, ...items.map(high));
  const each = (f: (i: PlateLook['items'][number], n: number, m: Mesh) => void) => items.forEach((i, n) => { const m = meshes.get(shapeOf(i))?.m; if (m && i.shape != null) f(i, n, m); });
  const paint = (pen: Pen, g: CanvasRenderingContext2D, dpr: number) => {
    drawBed(pen, plate);
    each((i, n, m) => pen.mesh(m, { ink: wrong(n) ? SOLID.bad : n === on ? SOLID.on : SOLID.part, turn: i.turn, scale: i.scale / 100, at: [...i.at, 0] }));
    g.font = `600 ${14 * dpr}px system-ui, sans-serif`; g.textAlign = 'center'; g.textBaseline = 'middle'; g.lineWidth = 3 * dpr; g.strokeStyle = INK.sheet; g.fillStyle = INK.text; g.lineJoin = 'round';
    each((i, n) => { const q = shown(pen.e, [...i.at, high(i)]); if (q) { g.strokeText(String(n + 1), ...q); g.fillText(String(n + 1), ...q); } });
  };
  const grab = (pen: Pen, x: number, y: number) => {
    if (busy) return null;
    settle();
    each((i, n, m) => pen.mesh(m, { ink: INK_NONE, turn: i.turn, scale: i.scale / 100, at: [...i.at, 0], name: n + 1, top: tallest }));
    const { name, high: part } = pen.under(x, y), n = name - 1, was = now.current?.items[n]?.at, z = part * tallest, e = pen.e, from = under(e, x, y, z);
    if (!was || !from) return null;
    setOn(n); drag.current = { from: [x, y], part: n, was, moved: false };
    return {
      up, move: (x: number, y: number) => {
        const g = drag.current, to = under(e, x, y, z);
        // Close to the horizon a pixel would be a long way.
        if (!g || !to || Math.hypot(to[0], to[1]) > 1.5 * (w + d) || (!g.moved && Math.hypot(x - g.from[0], y - g.from[1]) < 4)) return;
        g.moved = true; slide(n, [round(was[0] + to[0] - from[0], 10), round(was[1] + to[1] - from[1], 10)]);
      },
    };
  };
  const press = (e: React.KeyboardEvent) => {
    const turn = solid && (e.ctrlKey || e.metaKey) && { ArrowLeft: [-0.2, 0], ArrowRight: [0.2, 0], ArrowUp: [0, 0.2], ArrowDown: [0, -0.2] }[e.key];
    if (turn) { e.preventDefault(); turned.current?.turn(turn[0], turn[1]); return; }
    if (busy) return;
    if ((e.ctrlKey || e.metaKey) && e.key === 'z') { e.preventDefault(); back(); return; }
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const larger = (by: number) => (solid ? turned.current?.zoom(by) : zoom(by)), far = e.shiftKey ? 10 : 1, next = (by: number) => items.length && setOn((on + by + items.length) % items.length);
    const f = { ArrowLeft: () => step(-far, 0), ArrowRight: () => step(far, 0), ArrowUp: () => step(0, far), ArrowDown: () => step(0, -far), PageDown: () => next(1), PageUp: () => next(-1), r: () => one && set({ turn: angle(one.turn + 90) }), Delete: drop, '+': () => larger(1.3), '=': () => larger(1.3), '-': () => larger(1 / 1.3), 0: () => { turned.current?.reset(); view.current = { zoom: 1, x: 0, y: 0 }; soon(); } }[e.key];
    if (f) { e.preventDefault(); f(); }
  };
  const size = (i: PlateItem) => { const q = i.shape == null ? null : s?.shapes[i.shape].size; return q ? t('{} mm', q.map((v) => round((v * i.scale) / 100, 10)).join(' x ')) : ''; };

  return <Window name="plate" cls="plate" label={path ? t('Change the plate') : t('New plate')} leave={leave} head={<>
      {path ? <h2 className="any">{path.split(/[\\/]/).pop()}</h2> : <label className="name"><span className="dim">{t('Name of the plate')}</span><input className="box" value={name} maxLength={60} onChange={(e) => setName(e.target.value)} placeholder={t('such as Six hooks')} /></label>}
      <span className="dim">{s && (s.room.known ? p ? t('Plate of {}, {} mm', p.name, `${round(w, 1)} x ${round(d, 1)}`) : t('Plate of {} mm', `${round(w, 1)} x ${round(d, 1)}`) : t('The size of the plate is not known. The app assumes {} mm.', `${round(w, 1)} x ${round(d, 1)}`))}</span>
      <button type="button" className="btn" disabled={busy || broken || !items.length || (!path && !name.trim())} onClick={() => save(false)}>{t('Save')}</button>
      <button type="button" className="go" disabled={busy || !!faults || !items.length || (!path && !name.trim())} onClick={() => save(true)}>{t('Save and slice')}</button>
      <button type="button" className="btn" onClick={leave}>{t('Close')}</button>
    </>}>
    <div role="status" className={said === old || !said[0] ? '' : said[1] ? 'said any bad' : 'said any ok'}>{said === old ? '' : said[0]}</div>
    {sure && <div className="confirm" role="group" aria-label={t('Close')}><div>{t('The plate is not saved. Your changes are lost when you close this.')}</div><div className="row"><button type="button" className="btn" onClick={() => close()}>{t('Close without saving')}</button><button type="button" className="go" onClick={() => setSure(false)}>{t('Stay here')}</button></div></div>}
    <div className="two">
      <div className="layers">
        <div className="sheet" ref={box} role="application" tabIndex={0} aria-busy={busy} aria-label={solid ? t('The plate in 3D. The arrow keys move the chosen part, with Ctrl they turn the view. Page up and Page down choose another part.') : t('The plate from above. The arrow keys move the chosen part, Page up and Page down choose another one.')} {...(solid ? {} : { onPointerDown: down, onPointerMove: move, onPointerUp: up, onPointerCancel: up })} onKeyDown={press}>
          {solid ? <Solid ref={turned} middle={[0, 0, tallest / 3]} radius={Math.max(Math.hypot(w, d) / 2, tallest * 0.7)} when={[s, on, meshes, plate]} fail={() => setFlat(true)} paint={paint} grab={grab} /> : <canvas ref={canvas} />}
          {lacks && <span className="wait" role="status">{t('Preparing the 3D view...')}</span>}
        </div>
        <div className="row">
          <Views three={solid} none={flat} set={setThree} />
          <button type="button" className="go" disabled={busy || !items.length} onClick={() => change(items, { wait: true, arrange: true })}>{t('Arrange all')}</button>
          <Num label={t('Room between')} value={gap} unit="mm" min={1} max={50} save={(v) => { setRoom(v); setEdited(true); }} />
          <button type="button" className="btn" disabled={busy || !past.current.length} onClick={back}>{t('Undo')}</button>
          <span role="status" className={bad || faults ? 'warn' : 'ok'}>{busy ? t('One moment...') : bad || (faults ? t('Parts with a problem: {}', faults) : items.length ? t('Everything has its place.') : '')}</span>
        </div>
        {need?.why && gap < need.gap && <div className="warn">{need.why === 'brim' ? t('With the brim of these print settings, parts need about {} mm between them.', need.gap) : t('With the supports of these print settings, parts need about {} mm between them.', need.gap)}</div>}
        {note && <div className="warn" role="status">{note}</div>}
        <div className="dim">{solid ? t('Drag a part to move it. Arrow keys: 1 mm, with Shift 10 mm. R turns it by 90°, Delete removes it. The wheel zooms, dragging beside the parts turns the view, and the right mouse button moves it.') : t('Drag a part to move it. Arrow keys: 1 mm, with Shift 10 mm. R turns it by 90°, Delete removes it. The wheel zooms, dragging beside the parts moves the view.')}</div>
      </div>
      <div className="side view">
        {!!items.length && <section aria-label={t('Parts')}><h3>{t('Parts on the plate: {}', items.length)}</h3>
          <div className="parts">{items.map((i, n) => <button type="button" key={n} className={n === on ? 'part on' : 'part'} aria-pressed={n === on} onClick={() => setOn(n)}><span>{n + 1}</span><span className="any">{i.name}{wrong(n) && <span className="warn"> {wrong(n)}</span>}</span></button>)}</div>
        </section>}
        {one && <section aria-label={t('Chosen part')}><h3 className="any">{on + 1}: {one.name}</h3>
          <div className="dim">{size(one)}</div>
          {!one.problem && <>
            <div className="nums" key={on}>
              <Num label={t('From the left')} value={round(one.at[0] + w / 2, 10)} unit="mm" min={-500} max={2000} save={(v) => set({ at: [v - w / 2, one.at[1]] })} />
              <Num label={t('From the front')} value={round(one.at[1] + d / 2, 10)} unit="mm" min={-500} max={2000} save={(v) => set({ at: [one.at[0], v - d / 2] })} />
              <Num label={t('Turned')} value={one.turn} unit="°" min={-360} max={360} save={(v) => set({ turn: angle(v) })} />
              <Num label={t('Size')} value={one.scale} unit="%" min={1} max={1000} save={(v) => set({ scale: v })} />
            </div>
            <label className="lie"><span>{t('Lies on')}</span><select className="box" aria-label={t('Lies on')} disabled={busy || !sides || sides.path !== one.path} value={side} onChange={(e) => set({ pose: +e.target.value < 0 ? undefined : sides!.list[+e.target.value].pose }, true)}>
              <option value={-1}>{usual ? t('as in the file') : t('as in the file, or another side')}</option>{sides?.path === one.path && sides.list.map((x, n) => <option key={n} value={n}>{t('side {}, {} mm² flat', n + 1, Math.round(x.area))}</option>)}</select></label>
            <div className="row"><Num label={t('Copies')} value={copies} unit="" min={1} max={100} save={(v) => setCopies(Math.round(v))} /><button type="button" className="btn" disabled={busy} onClick={() => add(Array.from({ length: copies }, () => bare(one)))}>{t('Add copies')}</button></div>
          </>}
          <button type="button" className="btn gap" disabled={busy} onClick={drop}>{t('Take it off the plate')}</button>
        </section>}
        <section className="adding" aria-label={t('Add a model')}><h3>{t('Add a model')}</h3>
          <input className="box" value={find} onChange={(e) => setFind(e.target.value)} aria-label={t('Find a model')} placeholder={t('part of a file name')} />
          <div className="parts models"><Browse name="plate.open" files={models} find={find}>{(f) => <button type="button" className="part" disabled={busy} title={t('Put {} on the plate', f.name)} onClick={() => add([fresh(f.path)])}><Thumb f={f} /><span className="any">{f.name}</span></button>}</Browse></div>
          <div className="dim gap">{t('Of a 3MF project only the shapes are used. Choose the print settings for the whole plate when it is saved.')}</div>
        </section>
      </div>
    </div>
  </Window>;
}
