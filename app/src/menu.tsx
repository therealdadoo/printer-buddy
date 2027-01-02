import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react';
import { createPortal } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { call, inApp, type FileRow, type ProjectFile } from './api';
import { useApp, type Screen } from './ctx';
import { t, tr } from './i18n';
import { asPart } from './projects';

/** What was clicked. It hangs on the element as text, so that one listener can serve every list. */
type About = { file: Pick<FileRow, 'path' | 'plate' | 'name' | 'slices' | 'sliced' | 'slicing' | 'ready'> & { own: boolean; /** Only a project still knows it. */ lost?: boolean } } | { spool: number } | { printer: number } | { project: number; name: string };
const mark = (a: About) => ({ 'data-menu': JSON.stringify(a) });
export const fileMenu = ({ path, plate, name, slices, sliced, slicing, ready, set }: FileRow) => mark({ file: { path, plate, name, slices, sliced, slicing, ready, own: !!set } });
export const lostMenu = ({ path, plate, name }: ProjectFile) => mark({ file: { path, plate, name, slices: false, sliced: '', slicing: '', ready: false, own: false, lost: true } });
export const spoolMenu = (spool: number) => mark({ spool });
export const printerMenu = (printer: number) => mark({ printer });
export const projectMenu = (project: number, name: string) => mark({ project, name });

interface Item { text: string; run: () => void; k?: string; /** Can be on or off. */ on?: boolean; /** Shows other entries in place of these; none if `run` has done it all. */ next?: () => Promise<Item[][] | null> }
/** Groups of entries, with a line between them. */
type Groups = (Item | false | undefined | '' | null)[][];

/** Fields keep the menu of Windows, with cut, copy, paste and the spelling. */
const isField = (e: Element) => !!e.closest('textarea, [contenteditable], input:not([type=checkbox]):not([type=radio]):not([type=color]):not([type=range])');

/** The app's own menu for the right mouse button and the menu key, in place of the browser's. */
export function RightClick({ screen, more }: { screen: Screen; /** What fits everywhere. */ more: Item[][] }) {
  const app = useApp(), [open, setOpen] = useState<{ x: number; y: number; groups: Item[][]; title: string; into: Element; from: HTMLElement | null } | null>(null);
  const box = useRef<HTMLDivElement>(null);

  const groupsFor = (a: About | null): [string, Groups] => {
    const { snap, printer: p, act, go, pick, pickSpool, setWeighing, show, showProject, say } = app;
    const copy = (text: string): Item => ({ text: t('Copy the name'), run: () => { navigator.clipboard.writeText(text).then(() => say(t('Copied: {}', text)), (e) => say(String(e), true)); } });
    if (a && 'file' in a) {
      const projects: Item = { text: t('Add to or remove from a project...'), run: () => {}, next: async () => {
        const f = a.file, all = await call<{ id: number; name: string; has: boolean }[]>('project_list', { path: f.path, plate: f.plate });
        // It is named after the file, and the projects page asks for a better name.
        const create = async () => {
          const stem = [...f.name.replace(/(\.gcode)?\.[a-z0-9]+$/i, '').trim()].slice(0, 56).join('').trim() || f.name.slice(0, 56), taken = new Set(all.map((p) => p.name.toLowerCase()));
          let name = stem; for (let n = 2; taken.has(name.toLowerCase()); n++) name = `${stem} ${n}`;
          const id = await act<number>('project_add', { name, files: [asPart(f)] }, t('{} is in {} now', f.name, name));
          if (id !== undefined) showProject(id, true);
        };
        if (!all.length && !f.lost) { create(); return null; }
        return [all.filter((p) => p.has || !f.lost).map((p) => ({ text: p.name, on: p.has, run: () => p.has
          ? act('project_drop', { project: p.id, path: f.path, plate: f.plate }, t('{} is no longer in {}', f.name, p.name))
          : act('project_files', { project: p.id, files: [asPart(f)] }, t('{} is in {} now', f.name, p.name)) })), f.lost ? [] : [{ text: t('A new project...'), run: create }]];
      } };
      if (a.file.lost) return [a.file.name, [[projects], [copy(a.file.name)]]];
      const f = a.file, s = snap.slicers.find((x) => !x.problem && (!p || x.for.includes(p.name)));
      return [f.name, [
        [f.ready && p && !p.sending && { text: t('Print on {}...', p.name), run: () => show(f.path, { plate: f.plate, print: true }) },
          f.slices && !f.slicing && f.sliced !== 'yes' && s && { text: t('Get exact numbers'), run: () => act('slice', { printer: p?.id, path: f.path }, t('{} gets {}', s.name, f.name)) },
          s && { text: t('Open in {}', s.name), run: () => act<string | null>('open_slicer', { printer: p?.id, path: f.path }, (note) => (note ? tr(note) : t('{} opens {}', s.name, f.name))) }],
        [projects],
        [screen !== 'Files' && { text: t('Show under Files'), run: () => show(f.path, { plate: f.plate }) },
          inApp && !f.own && { text: t('Show in its folder'), run: () => { invoke('reveal', { path: f.path }).catch((e) => say(String(e), true)); } },
          copy(f.name)]]];
    }
    if (a && 'spool' in a) {
      const s = snap.spools.find((x) => x.id === a.spool), on = snap.printers.find((x) => x.id === s?.printer);
      if (s) return [s.name, [
        [{ text: t('Weigh in'), run: () => { go('Spools'); pickSpool(s.id); setWeighing(true, 'Spools'); } }, { text: t('Open the ledger'), run: () => { go('Spools'); pickSpool(s.id); } }],
        s.finished ? [] : [...snap.printers.filter((x) => x !== on).slice(0, 6).map((x) => ({ text: t('Put it on {}', x.name), run: () => act('load', { printer: x.id, spool: s.id, from: 'now' }, t('{} is now on {}', s.name, x.name)) })),
          on && !on.job && { text: t('Take it off {}', on.name), run: () => act('load', { printer: on.id, spool: null, from: 'now' }, t('{} is on the shelf', s.name)) }]]];
    }
    if (a && 'printer' in a) {
      const x = snap.printers.find((y) => y.id === a.printer), to = (s: Screen) => screen !== s && { text: t(s), run: () => { pick(x!.id); go(s); } };
      if (x) return [x.name, [
        [x.on && x.obeys && x.light != null && { text: x.light ? t('Turn the light off') : t('Turn the light on'), run: () => act('light', { printer: x.id, on: !x.light }) },
          x.spool != null && { text: t('Weigh in'), run: () => { pick(x.id); go('Dashboard'); setWeighing(true, 'Dashboard'); } }],
        [to('Dashboard'), to('Printers'), to('Files'), to('Maintenance')]]];
    }
    if (a && 'project' in a) return [a.name, [[{ text: t('Show under Files'), run: () => showProject(a.project) }, copy(a.name)]]];
    return ['', more];
  };

  const ask = useRef<(e: MouseEvent) => void>(() => {});
  ask.current = (e) => {
    const at = e.target instanceof Element ? e.target : document.body;
    // The 3D view turns with the right button, and has said so.
    if (e.defaultPrevented || isField(at)) return;
    e.preventDefault();
    if (box.current?.contains(at)) return;
    const on = at.closest('[data-menu]'), into = at.closest('dialog') ?? document.body;
    const marked = getSelection(), words = marked && !marked.isCollapsed && marked.containsNode(at, true) ? marked.toString().trim() : '';
    // A window in front of the page has the buttons that it needs; what the page offers would happen behind it.
    const [title, list] = into.tagName === 'DIALOG' && !on ? ['', []] : groupsFor(on ? JSON.parse(on.getAttribute('data-menu')!) as About : null);
    const groups = [[words && { text: t('Copy'), run: () => { navigator.clipboard.writeText(words).catch((x) => app.say(String(x), true)); } }], ...list].map((g) => g.filter((x): x is Item => !!x)).filter((g) => g.length);
    // The menu key has no place of its own.
    const r = at.getBoundingClientRect(), key = !e.clientX && !e.clientY;
    setOpen(groups.length ? { x: key ? r.left + 12 : e.clientX, y: key ? r.bottom : e.clientY, groups, title, into, from: document.activeElement as HTMLElement | null } : null);
  };
  useEffect(() => { const f = (e: MouseEvent) => ask.current(e); addEventListener('contextmenu', f); return () => removeEventListener('contextmenu', f); }, []);

  useLayoutEffect(() => {
    const b = box.current;
    if (!open || !b) return;
    b.style.left = `${Math.max(4, Math.min(open.x, innerWidth - b.offsetWidth - 4))}px`;
    b.style.top = `${Math.max(4, open.y + b.offsetHeight + 4 > innerHeight ? Math.min(open.y, innerHeight - 4) - b.offsetHeight : open.y)}px`;
    b.focus({ preventScroll: true });
    const away = (e: Event) => { if (!(e.target instanceof Node && b.contains(e.target))) setOpen(null); };
    addEventListener('pointerdown', away, true); addEventListener('wheel', away, true); addEventListener('resize', away); addEventListener('blur', away);
    return () => { removeEventListener('pointerdown', away, true); removeEventListener('wheel', away, true); removeEventListener('resize', away); removeEventListener('blur', away); };
  }, [open]);
  if (!open) return null;

  const shut = () => { setOpen(null); open.from?.focus({ preventScroll: true }); };
  const choose = (x: Item) => {
    if (!x.next) { shut(); x.run(); return; }
    const fail = (e: unknown) => { setOpen(null); app.say(String(e), true); };
    // Whoever has closed the menu meanwhile does not get it back.
    x.next().then((groups) => { const left = groups?.filter((g) => g.length); setOpen((now) => (now !== open ? now : left?.length ? { ...open, groups: left } : null)); }, fail);
  };
  const key = (e: KeyboardEvent) => {
    // The keys of the page rest while the menu is open.
    e.stopPropagation();
    const all = [...box.current!.querySelectorAll<HTMLElement>('button')], now = all.indexOf(document.activeElement as HTMLElement);
    const to = { ArrowDown: (now + 1) % all.length, ArrowUp: now < 1 ? all.length - 1 : now - 1, Home: 0, End: all.length - 1 }[e.key];
    if (to != null) { e.preventDefault(); all[to].focus(); }
    else if (e.key === 'Escape' || e.key === 'Tab') { e.preventDefault(); shut(); }
  };
  return createPortal(<div className="menu" role="menu" aria-label={open.title || t('Menu')} tabIndex={-1} ref={box} onKeyDown={key}>
    {open.title && <div className="of one" aria-hidden="true">{open.title}</div>}
    {open.groups.map((g, n) => <div key={n} role="group">{g.map((x) => <button type="button" role={x.on == null ? 'menuitem' : 'menuitemcheckbox'} aria-checked={x.on} aria-haspopup={x.next && 'menu'} key={`${x.on == null} ${x.text}`} tabIndex={-1} onPointerMove={(e) => e.currentTarget.focus({ preventScroll: true })} onClick={() => choose(x)}><span>{x.text}</span>{x.on && <span aria-hidden="true">✓</span>}{x.k && <kbd aria-hidden="true">{x.k}</kbd>}</button>)}</div>)}
  </div>, open.into);
}
