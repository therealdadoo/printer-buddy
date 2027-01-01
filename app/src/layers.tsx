import { useEffect, useMemo, useRef, useState } from 'react';
import { call, type FileRow, type Layer, type Layers, type LineKind, type PlateLook } from './api';
import { useApp } from './ctx';
import { useKept } from './screens/Files';
import { bed, drawBed, getMesh, getShape, ink, Solid, Views, type Handle, type Lines, type Mesh, type Shape, type V3 } from './solid';
import { t, tr } from './i18n';

/** What is drawn in one colour. The colours stay apart for all kinds of colour vision, on the dark sheet that they are drawn on. */
const PENS: { id: string; name: string; color: string; kinds: LineKind[] }[] = [
  { id: 'outer', name: t('Outer wall'), color: '#d1963d', kinds: ['outer'] },
  { id: 'inner', name: t('Inner walls'), color: '#f1f1c5', kinds: ['inner'] },
  { id: 'infill', name: t('Infill'), color: '#4162ea', kinds: ['infill'] },
  { id: 'solid', name: t('Solid, top and bottom'), color: '#fc83fc', kinds: ['solid', 'top', 'bottom', 'gap', 'ironing'] },
  { id: 'bridge', name: t('Overhangs and bridges'), color: '#da1866', kinds: ['overhang', 'bridge'] },
  { id: 'support', name: t('Supports'), color: '#15f915', kinds: ['support', 'support_face'] },
  { id: 'other', name: t('Skirt, brim and other'), color: '#8f98c4', kinds: ['edge', 'tower', 'other'] },
  { id: 'travel', name: t('Moves without printing'), color: '#5d6796', kinds: ['travel'] },
];
const penOf = new Map(PENS.flatMap((p) => p.kinds.map((k) => [k, p] as const)));
const GHOST = '#2b3464', PLATE = '#4f5a96', WIDTH = 0.42, KEPT = 6;

/** In the order that layers.rs has. */
const KINDS: LineKind[] = ['other', 'outer', 'inner', 'overhang', 'infill', 'solid', 'top', 'bottom', 'bridge', 'gap', 'support', 'support_face', 'edge', 'tower', 'ironing', 'travel'];
const INKS = new Float32Array(KINDS.flatMap((k) => ink(penOf.get(k)!.color))), MODEL = ink('#7f93f0');
/** One layer in the form that the graphics card reads. */
function solidLayer(l: Layer, high: number, { from, unit }: Lines): Lines {
  const out = new Uint16Array(l.lines.reduce((n, [, q]) => n + q.length * 2, 0)), h = Math.round(Math.min(20, Math.max(0.04, high)) * 100) << 5;
  const put = (v: number) => Math.min(65535, Math.max(0, Math.round(v))), z = put(l.z / unit);
  let i = 0;
  for (const [kind, q] of l.lines) for (let k = 0; k < q.length; k += 2) { out[i++] = put((q[k] / 100 - from[0]) / unit); out[i++] = put((q[k + 1] / 100 - from[1]) / unit); out[i++] = z; out[i++] = h | (k + 2 >= q.length ? 16 : 0) | KINDS.indexOf(kind); }
  return { points: out, from, unit };
}
const keysFor = (view: { current: Handle | null }): Record<string, () => void> => ({ ArrowLeft: () => view.current?.turn(-0.2, 0), ArrowRight: () => view.current?.turn(0.2, 0), 'ctrl ArrowLeft': () => view.current?.turn(-0.2, 0), 'ctrl ArrowRight': () => view.current?.turn(0.2, 0), 'ctrl ArrowUp': () => view.current?.turn(0, 0.2), 'ctrl ArrowDown': () => view.current?.turn(0, -0.2), '+': () => view.current?.zoom(1.3), '=': () => view.current?.zoom(1.3), '-': () => view.current?.zoom(1 / 1.3), 0: () => view.current?.reset() });
const press = (keys: Record<string, () => void>) => (e: React.KeyboardEvent) => { const f = keys[(e.ctrlKey || e.metaKey ? 'ctrl ' : '') + e.key]; if (f && !e.altKey) { e.preventDefault(); f(); } };

/** A model that is not sliced yet, on the plate of the printer. */
function ModelView({ f, said, fail }: { f: FileRow; said: string; fail: () => void }) {
  const { printer: p } = useApp(), view = useRef<Handle>(null);
  const [m, setM] = useState<{ mesh: Mesh; room: PlateLook['room'] }>(), [bad, setBad] = useState(false);
  useEffect(() => {
    let on = true;
    Promise.all([getMesh({ path: f.path, plate: f.plate, most: 500_000 }), call<PlateLook>('plate_look', { printer: p?.id, items: [] })]).then(([mesh, { room }]) => on && setM({ mesh, room }), () => on && setBad(true));
    return () => { on = false; };
  }, [f.path, f.plate, f.changed, p?.id]);
  const plate = useMemo(() => m && bed({ x: [-m.room.size[0] / 2, m.room.size[0] / 2], y: [-m.room.size[1] / 2, m.room.size[1] / 2], round: m.room.round, blocked: m.room.blocked }), [m]);
  if (bad || !m) return <div className="sheet empty"><span>{bad ? said : t('Opening the file...')}</span></div>;
  const [w, d, h] = m.mesh.size;
  return <div className="layers">
    <div className="sheet" role="application" tabIndex={0} aria-label={t('Model. Turn it with the arrow keys.')} onKeyDown={press({ ...keysFor(view), ArrowUp: () => view.current?.turn(0, 0.2), ArrowDown: () => view.current?.turn(0, -0.2) })}>
      <Solid ref={view} middle={[0, 0, h / 2]} radius={Math.max(5, Math.hypot(w, d, h) / 2)} fail={fail} when={[m, plate]} paint={(pen) => { drawBed(pen, plate!); pen.mesh(m.mesh, { ink: MODEL }); }} />
    </div>
    <div>{said}</div>
    <div className="dim">{t('Drag to turn it, with the right mouse button to move it. The wheel zooms, a double-click resets.')}</div>
  </div>;
}

type Box = [[number, number], [number, number]];
/** The sliced file in 3D or from above, up to a layer. The file stays closed until this is shown. */
export function LayerView({ f }: { f: FileRow }) {
  const { printer: p } = useApp();
  const [got, setGot] = useState<{ info?: Layers; bad?: string }>({});
  const [three, setThree] = useKept('layers.3d', true), [flat, setFlat] = useState(false), solid = three && !flat, turned = useRef<Handle>(null);
  // Until the user chooses one, the 3D view shows the whole print and the other one the first layer.
  const [own, setN] = useState<number | null>(null), [layer, setLayer] = useState<{ n: number; l: Layer; under?: Layer }>();
  const [hidden, setHidden] = useState<string[]>(['travel']);
  const box = useRef<HTMLDivElement>(null), canvas = useRef<HTMLCanvasElement>(null);
  const kept = useRef(new Map<number, Layer>()), opened = useRef(0);
  // Zoom, and how far it is moved, in pixels.
  const view = useRef({ zoom: 1, x: 0, y: 0 }), drag = useRef<[number, number] | null>(null);
  const x = f.exact, key = f.ready ? [p?.id, f.path, f.plate, f.changed, x?.took, x?.by].join('|') : '';
  useEffect(() => {
    if (!key) return;
    let on = true;
    const mine = ++opened.current;
    call<Layers>('layers', { printer: p?.id, path: f.path, plate: f.plate }).then((info) => {
      if (!on) return;
      kept.current.clear(); setLayer(undefined); setGot({ info });
      setShape(undefined); setN((v) => (v == null ? v : Math.min(v, info.heights.length - 1)));
    }, (e) => on && setGot({ bad: tr(String(e)) }));
    return () => { on = false; setTimeout(() => { if (opened.current === mine) call('layers_close', {}).catch(() => {}); }, 0); };
  }, [key]);
  const info = got.info, last = (info?.heights.length ?? 1) - 1, n = Math.min(last, own ?? (solid ? last : 0));
  useEffect(() => {
    if (!info) return;
    let on = true;
    const read = async (i: number) => {
      const old = kept.current.get(i);
      if (old) return old;
      const l = await call<Layer>('layer', { n: i });
      kept.current.set(i, l);
      // Only a few are kept, the oldest goes first.
      for (const k of kept.current.keys()) { if (kept.current.size <= KEPT) break; kept.current.delete(k); }
      return l;
    };
    // While the slider moves, only the layer where it rests is read.
    const wait = setTimeout(async () => {
      try {
        const under = n > 0 ? await read(n - 1) : undefined;
        if (!on) return;
        const l = await read(n);
        if (on) setLayer({ n, l, under });
      } catch (e) { if (on) setGot({ bad: tr(String(e)) }); }
    }, 25);
    return () => { on = false; clearTimeout(wait); };
  }, [info, n]);

  // In 3D, only what can be seen from outside is read, unless the user takes the outside away.
  const [shape, setShape] = useState<{ of: Layers; all: boolean; s: Shape }>(), all = hidden.includes('outer') || hidden.includes('solid');
  const enough = !!shape && shape.of === info && (shape.all || !all);
  useEffect(() => {
    if (!info || !solid || enough) return;
    let on = true;
    getShape(all).then((s) => on && setShape({ of: info, all, s }), (e) => on && setGot({ bad: tr(String(e)) }));
    return () => { on = false; };
  }, [info, solid, all, enough]);
  const plate = useMemo(() => info?.room && bed({ x: info.room[0], y: info.room[1], round: info.round }), [info]);
  const body = shape?.of === info ? shape?.s : undefined;
  const top = useMemo(() => { if (!info || !body || !layer || !solid) return; const z = info.heights[layer.n], low = layer.n ? info.heights[layer.n - 1] : 0; return solidLayer(layer.l, z > low ? z - low : 0.2, body); }, [info, body, layer, solid]);
  const ball = useMemo(() => {
    const [[x0, x1], [y0, y1]] = info?.reach ?? info?.room ?? [[0, 1], [0, 1]], h = info?.heights.reduce((a, b) => Math.max(a, b), 0) ?? 0;
    return { middle: [(x0 + x1) / 2, (y0 + y1) / 2, h / 2] as V3, radius: Math.max(5, Math.hypot(x1 - x0, y1 - y0, h) / 2) };
  }, [info]);
  const show = KINDS.reduce((bits, k, i) => bits | (hidden.includes(penOf.get(k)!.id) ? 0 : 1 << i), 0);

  const draw = () => {
    const c = canvas.current, b = box.current;
    if (!c || !b || !info) return;
    const dpr = window.devicePixelRatio || 1, w = b.clientWidth, h = b.clientHeight;
    if (c.width !== Math.round(w * dpr) || c.height !== Math.round(h * dpr)) { c.width = Math.round(w * dpr); c.height = Math.round(h * dpr); }
    const g = c.getContext('2d');
    const frame: Box | null = info.reach ?? info.room;
    if (!g || !frame) return;
    g.setTransform(1, 0, 0, 1, 0, 0); g.clearRect(0, 0, c.width, c.height);
    const [[x0, x1], [y0, y1]] = frame, v = view.current;
    const s = Math.min(w / (x1 - x0 + 4), h / (y1 - y0 + 4)) * v.zoom;
    // Hundredths of a millimetre to pixels; the back of the plate is at the top.
    const k = (s / 100) * dpr;
    g.setTransform(k, 0, 0, -k, (w / 2 + v.x - ((x0 + x1) / 2) * s) * dpr, (h / 2 + v.y + ((y0 + y1) / 2) * s) * dpr);
    g.lineCap = 'round'; g.lineJoin = 'round';
    const pixel = dpr / k;
    if (info.room) { const [[a, b1], [c1, d]] = info.room; g.strokeStyle = PLATE; g.lineWidth = pixel; g.strokeRect(a * 100, c1 * 100, (b1 - a) * 100, (d - c1) * 100); }
    const trace = (lines: number[][]) => { g.beginPath(); for (const q of lines) { g.moveTo(q[0], q[1]); for (let i = 2; i < q.length; i += 2) g.lineTo(q[i], q[i + 1]); } g.stroke(); };
    const wide = Math.max((info.width ?? WIDTH) * 100, pixel);
    if (layer?.under) { g.strokeStyle = GHOST; g.lineWidth = wide; trace(layer.under.lines.filter(([kind]) => kind !== 'travel').map((l) => l[1])); }
    for (const pen of [...PENS].reverse()) {
      if (!layer || hidden.includes(pen.id)) continue;
      g.strokeStyle = pen.color;
      // A little narrower than printed, so that lines beside each other can be told apart.
      g.lineWidth = pen.id === 'travel' ? pixel : Math.max(wide * 0.8, pixel);
      trace(layer.l.lines.filter(([kind]) => penOf.get(kind) === pen).map((l) => l[1]));
    }
  };
  const latest = useRef(draw), asked = useRef(0);
  latest.current = draw;
  const soon = () => { cancelAnimationFrame(asked.current); asked.current = requestAnimationFrame(() => latest.current()); };
  useEffect(soon, [layer, hidden, info, solid]);
  useEffect(() => {
    const b = box.current;
    if (!b || solid) return;
    const seen = new ResizeObserver(soon);
    seen.observe(b);
    // React listens to the wheel without the right to stop the page from scrolling.
    const wheel = (e: WheelEvent) => { e.preventDefault(); const r = b.getBoundingClientRect(); zoom(Math.exp(-e.deltaY * 0.0015), e.clientX - r.left - r.width / 2, e.clientY - r.top - r.height / 2); };
    b.addEventListener('wheel', wheel, { passive: false });
    return () => { seen.disconnect(); b.removeEventListener('wheel', wheel); cancelAnimationFrame(asked.current); };
  }, [!!info, solid]);
  const zoom = (by: number, x = 0, y = 0) => {
    const v = view.current, z = Math.min(200, Math.max(0.2, v.zoom * by)), f = z / v.zoom;
    view.current = { zoom: z, x: x - (x - v.x) * f, y: y - (y - v.y) * f };
    soon();
  };
  const reset = () => { view.current = { zoom: 1, x: 0, y: 0 }; soon(); };
  const go = (i: number) => setN(solid && i >= last ? null : Math.max(0, Math.min(last, i)));
  const there = new Set(layer?.l.lines.map((l) => penOf.get(l[0])!.id));
  const said = got.bad && key ? got.bad : key ? t('Reading the layers...') : f.slicing ? t('The layers appear here when the file is sliced.') : t('Slice this file to see its layers.');
  if (!key && !flat && f.slices && !/\.(step|stp)$/i.test(f.path)) return <ModelView f={f} said={said} fail={() => setFlat(true)} />;
  if (!key || got.bad || !info) return <div className="sheet empty"><span>{said}</span></div>;
  const steps = { ArrowUp: () => go(n + 1), ArrowDown: () => go(n - 1), PageUp: () => go(n + 10), PageDown: () => go(n - 10), Home: () => go(0), End: () => go(last) };
  return <div className="layers">
    <div className="sheet" ref={box} role="application" tabIndex={0} aria-label={solid ? t('Print up to layer {} of {}, in 3D. Arrow up and down change the layer, left and right turn the view, plus and minus the size.', n + 1, last + 1) : t('Layer {} of {}, from above. Arrow up and down change the layer, plus and minus the size.', n + 1, last + 1)}
      {...(solid ? {} : {
        onPointerDown: (e: React.PointerEvent) => { drag.current = [e.clientX, e.clientY]; e.currentTarget.setPointerCapture(e.pointerId); },
        onPointerMove: (e: React.PointerEvent) => { const d = drag.current; if (!d) return; drag.current = [e.clientX, e.clientY]; view.current.x += e.clientX - d[0]; view.current.y += e.clientY - d[1]; soon(); },
        onPointerUp: () => { drag.current = null; }, onPointerCancel: () => { drag.current = null; }, onDoubleClick: reset,
      })}
      onKeyDown={press(solid ? { ...keysFor(turned), ...steps } : { ...steps, '+': () => zoom(1.3), '=': () => zoom(1.3), '-': () => zoom(1 / 1.3), 0: reset })}>
      {solid ? <Solid ref={turned} {...ball} when={[info, body, top, layer, n, show, plate]} fail={() => setFlat(true)} paint={(pen) => {
        if (plate) drawBed(pen, plate);
        if (!body) return;
        const o = { wide: info.width ?? WIDTH, inks: INKS, show }, ready = top && layer?.n === n;
        // While the slider moves, the outside of the layer stands for it.
        pen.lines(body, body.starts[ready ? n : n + 1], { ...o, dim: n < last ? 0.6 : 1 });
        if (ready) pen.lines(top, top.points.length / 4, o);
      }} /> : <canvas ref={canvas} data-layer={layer?.n} />}
      {solid && !enough && <span className="wait" role="status">{t('Preparing the 3D view...')}</span>}
    </div>
    <div className="row steps"><Views three={solid} none={flat} set={(v) => { setN(n); setThree(v); }} /><button type="button" className="btn" aria-label={t('One layer down')} disabled={n <= 0} onClick={() => go(n - 1)}>−</button><input type="range" min={0} max={last} value={n} aria-label={t('Layer')} aria-valuetext={t('Layer {} of {}, {} mm', n + 1, last + 1, info.heights[n])} onChange={(e) => go(+e.target.value)} /><button type="button" className="btn" aria-label={t('One layer up')} disabled={n >= last} onClick={() => go(n + 1)}>+</button><span className="at">{t('Layer {} of {}, {} mm', n + 1, last + 1, info.heights[n])}</span></div>
    <div className="pens" role="group" aria-label={t('Show')}>{PENS.map((pen) => { const on = !hidden.includes(pen.id); return <button type="button" key={pen.id} className={`${on ? 'pen on' : 'pen'}${solid || there.has(pen.id) ? '' : ' none'}`} aria-pressed={on} onClick={() => setHidden(on ? [...hidden, pen.id] : hidden.filter((h) => h !== pen.id))}><span className="ink" aria-hidden="true" style={{ background: pen.color }} />{pen.name}</button>; })}</div>
    <div className="dim">{layer?.l.cut ? t('This layer has more lines than the app draws. ') : ''}{solid && body && body.step > 1 ? t('This print is large, so the 3D view shows one layer out of {}. ', body.step) : ''}{solid ? t('Drag to turn it, with the right mouse button to move it. The wheel zooms, a double-click resets.') : t('Turn the wheel to zoom, drag to move, double-click to reset. The layer below is dark.')}</div>
  </div>;
}
