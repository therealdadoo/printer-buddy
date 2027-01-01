import { useEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { t } from './i18n';

interface Box { x: number; y: number; w: number; h: number }
const LEAST = { w: 420, h: 380 }, RIM = 16;
const read = (key: string): Box | null => { try { const b = JSON.parse(localStorage.getItem(key) ?? '') as Box | null; return b && [b.x, b.y, b.w, b.h].every(Number.isFinite) ? b : null; } catch { return null; } };
/** The place that a window has if the user has not chosen one. */
const usual = (most: number, high = Infinity): Box => { const w = Math.min(most, innerWidth - 2 * RIM), h = Math.min(high, innerHeight - 2 * RIM); return { x: (innerWidth - w) / 2, y: (innerHeight - h) / 2, w, h }; };
/** No part of it lies outside, and it is never too small to use. */
const fitted = (b: Box): Box => {
  const w = Math.min(innerWidth, Math.max(LEAST.w, b.w)), h = Math.min(innerHeight, Math.max(LEAST.h, b.h));
  return { x: Math.min(innerWidth - w, Math.max(0, b.x)), y: Math.min(innerHeight - h, Math.max(0, b.y)), w, h };
};
const EDGES = ['n', 's', 'w', 'e', 'nw', 'ne', 'sw'] as const;

/** A window over the page. It can be made larger and smaller at every edge, moved by its top bar, and keeps its size. */
export function Window({ name, label, cls = '', leave, head, children }: { name: string; label: string; cls?: string; leave: () => void; head: ReactNode; children: ReactNode }) {
  const at = useRef<HTMLDialogElement>(null), key = `window.${name}`;
  const [own, setOwn] = useState(() => read(key)), [, again] = useState(0);
  const now = useRef(own), drag = useRef<{ edge: string; from: [number, number]; was: Box } | null>(null);
  const put = (b: Box | null) => { now.current = b; setOwn(b); };
  const keep = () => { try { localStorage.setItem(key, JSON.stringify(now.current)); } catch { /* it then lasts until the window closes */ } };
  useEffect(() => {
    const d = at.current, turn = () => again((n) => n + 1);
    d?.showModal(); addEventListener('resize', turn);
    return () => { removeEventListener('resize', turn); d?.close(); };
  }, []);
  const b = own && fitted(own);

  const change = (edge: string, dx: number, dy: number, was: Box) => {
    if (edge === 'move') { put(fitted({ ...was, x: was.x + dx, y: was.y + dy })); return; }
    const n = { ...was };
    // The other edge stays where it is.
    if (edge.includes('e')) n.w = Math.min(innerWidth - was.x, Math.max(LEAST.w, was.w + dx));
    if (edge.includes('s')) n.h = Math.min(innerHeight - was.y, Math.max(LEAST.h, was.h + dy));
    if (edge.includes('w')) { n.w = Math.min(was.x + was.w, Math.max(LEAST.w, was.w - dx)); n.x = was.x + was.w - n.w; }
    if (edge.includes('n')) { n.h = Math.min(was.y + was.h, Math.max(LEAST.h, was.h - dy)); n.y = was.y + was.h - n.h; }
    put(fitted(n));
  };
  const here = () => fitted(now.current ?? (cls.startsWith('pick') ? usual(900, cls.includes('update') ? 640 : undefined) : usual(1500)));
  const hold = (edge: string) => ({
    onPointerDown: (e: React.PointerEvent<HTMLElement>) => {
      if (e.button || (edge === 'move' && (e.target as Element).closest('button, input, label, select, a'))) return;
      drag.current = { edge, from: [e.clientX, e.clientY], was: here() }; e.currentTarget.setPointerCapture(e.pointerId);
    },
    onPointerMove: (e: React.PointerEvent) => { const d = drag.current; if (d && (now.current || Math.hypot(e.clientX - d.from[0], e.clientY - d.from[1]) > 3)) change(d.edge, e.clientX - d.from[0], e.clientY - d.from[1], d.was); },
    onPointerUp: () => { if (drag.current) { drag.current = null; keep(); } }, onPointerCancel: () => { drag.current = null; },
  });
  const press = (e: React.KeyboardEvent) => {
    const d = { ArrowLeft: [-20, 0], ArrowRight: [20, 0], ArrowUp: [0, -20], ArrowDown: [0, 20] }[e.key];
    if (!d) return;
    e.preventDefault(); change('se', d[0], d[1], here()); keep();
  };
  const full = () => { put(null); keep(); };

  // Beside the page, whose rules for the narrow column do not count here.
  return createPortal(<dialog className={`bench ${cls}`} ref={at} aria-label={label} style={b ? { left: b.x, top: b.y, right: 'auto', bottom: 'auto', margin: 0, width: b.w, height: b.h } : undefined} onCancel={(e) => { e.preventDefault(); leave(); }}>
    <div className="inner">
      <header {...hold('move')} onDoubleClick={(e) => { if (!(e.target as Element).closest('button, input, label')) full(); }}>{head}</header>
      {children}
    </div>
    {EDGES.map((e) => <div key={e} className={`edge ${e}`} aria-hidden="true" {...hold(e)} />)}
    <button type="button" className="edge se" aria-label={t('Size of this window. The arrow keys change it, Home makes it as large as it can be.')} title={t('Drag an edge to change the size, or the top bar to move the window. A double-click on the top bar makes it large again.')} {...hold('se')} onDoubleClick={full} onKeyDown={(e) => { if (e.key === 'Home') { e.preventDefault(); full(); } else press(e); }} />
  </dialog>, document.body);
}
