import { Fragment, useEffect, useMemo, useRef, useState, type FocusEvent } from 'react';
import { type FileRow, type Project, type ProjectFile, type SlicerState } from './api';
import { useApp } from './ctx';
import { grams, span } from './format';
import { Meter, number } from './parts';
import { toneOf } from './print';
import { about, keyOf, meaning, State, Thumb } from './preview';
import { Browse, inside } from './browse';
import { fileMenu, lostMenu } from './menu';
import { useKept } from './screens/Files';
import { t, tr } from './i18n';
import { Window } from './window';

/** A project can hold thousands of files. So many of them are drawn at once; the search finds the others. */
const SHOWN = 200;

export const partOf = (f: { path: string; plate: string }) => `${f.path}|${f.plate}`;
const left = (f: ProjectFile) => Math.max(0, f.count - f.done);
/** One file of one project. The same file can be in several. */
const rowOf = (p: Project, f: ProjectFile) => `${p.id}|${partOf(f)}`;
/** "tray_x4.3mf" is a file that is needed four times. */
export const copiesIn = (name: string) => +(/[_ (-]x([1-9]\d?)(?=[_ .)-]|$)/i.exec(name)?.[1] ?? 1);
export const asPart = (f: Pick<FileRow, 'path' | 'plate' | 'name'>) => ({ path: f.path, plate: f.plate, count: copiesIn(f.name) });

/** What is done and what is still to do, in one line. */
export function sum(p: Project): string {
  const more = [p.need > 0 && t('{} to go', (p.about ? '~' : '') + grams(p.need)), p.time > 0 && (p.about ? '~' : '') + span(p.time), p.unknown > 0 && t('{} without a number yet', p.unknown)].filter(Boolean);
  return [t('{} of {} printed', p.done, p.count), ...(p.done < p.count ? more : [])].join(', ');
}

/** Which files of a project use the spool best. `go` leads to one of them. */
export function Best({ p, go }: { p: Project; go: (f: ProjectFile) => void }) {
  if (!p.set.length || p.after == null) return null;
  return <div className="best"><span className="ok">{t('Best use of this spool:')}</span> {p.set.map((x, n) => <span key={x.file}>{n > 0 && ', '}<button type="button" onClick={() => go(p.files[x.file])}>{x.copies} × {p.files[x.file].name}</button></span>)}. <span className="dim">{t('Leaves {}.', (p.about ? '~' : '') + grams(p.after))}</span></div>;
}
/** How many copies of each file belong to the best use of the spool. */
export const advised = (p: Project) => new Map(p.set.map((x) => [partOf(p.files[x.file]), x.copies]));

/** A number in a list. It is saved when the user leaves it. */
function Count({ label, value, min, save }: { label: string; value: number; min: number; save: (n: number) => void }) {
  const [text, setText] = useState(String(value)), n = number(text), good = n != null && Number.isInteger(n) && n >= min && n <= 999;
  useEffect(() => setText(String(value)), [value]);
  const done = () => { if (!good) setText(String(value)); else if (n !== value) save(n); };
  return <span className="numb"><button type="button" aria-label={t('{}: one less', label)} disabled={value <= min} onClick={() => save(value - 1)}>−</button><input className="box" inputMode="numeric" aria-label={label} aria-invalid={!good} value={text} onChange={(e) => setText(e.target.value)} onBlur={done} onKeyDown={(e) => { if (e.key === 'Enter') { e.preventDefault(); done(); } }} /><button type="button" aria-label={t('{}: one more', label)} disabled={value >= 999} onClick={() => save(value + 1)}>+</button></span>;
}

function NameForm({ first = '', button, save, leave }: { first?: string; button: string; save: (name: string) => Promise<unknown>; leave?: () => void }) {
  const [name, setName] = useState(first);
  return <form className="row" onSubmit={(e) => { e.preventDefault(); save(name.trim()).then((v) => { if (v !== undefined) setName(''); }); }}>
    <input className="box" style={{ flex: '1 1 200px', width: 'auto' }} autoFocus={!!leave} onFocus={(e) => leave && e.target.select()} maxLength={60} aria-label={t('Name of the project')} placeholder={t('Name of the project')} value={name} onChange={(e) => setName(e.target.value)} />
    <button type="submit" className={leave ? 'go' : 'btn'} disabled={!name.trim()}>{button}</button>
    {leave && <button type="button" className="btn" onClick={leave}>{t('Cancel')}</button>}
  </form>;
}

/** Chooses files, or whole folders, for a project. */
function Pick({ p, files, close }: { p: Project; files: FileRow[]; close: () => void }) {
  const { act, said } = useApp(), [old] = useState(said);
  const [find, setFind] = useState(''), [on, setOn] = useState<Set<string>>(new Set()), [busy, setBusy] = useState(false);
  const has = useMemo(() => new Set(p.files.map(partOf)), [p]);
  const set = (list: FileRow[], yes: boolean) => setOn((was) => { const n = new Set(was); for (const f of list) if (!has.has(partOf(f))) { if (yes) n.add(partOf(f)); else n.delete(partOf(f)); } return n; });
  const chosen = files.filter((f) => on.has(partOf(f))), many = [...new Map(chosen.map((f) => [partOf(f), f])).values()];
  const add = async () => { setBusy(true); const n = await act('project_files', { project: p.id, files: many.map(asPart) }, t('Added to {}: {}', p.name, many.length)); setBusy(false); if (n !== undefined) close(); };
  return <Window name="pick" cls="pick" label={t('Add files to {}', p.name)} leave={close} head={<><h2>{t('Add files to {}', p.name)}</h2><button type="button" className="btn" onClick={close}>{t('Cancel')}<kbd className="after" aria-hidden="true">Esc</kbd></button></>}>
    <label className="told row" style={{ flexWrap: 'nowrap' }}><span className="dim" style={{ flex: 'none' }}>{t('find')}</span><input className="box" autoFocus value={find} onChange={(e) => setFind(e.target.value)} placeholder={t('part of a file name')} /></label>
    <div className="list"><Browse name="pick.open" files={files} find={find} before={(b) => { const all = inside(b).filter((f) => !has.has(partOf(f))), n = all.filter((f) => on.has(partOf(f))).length; return <input type="checkbox" aria-label={t('All files in {}', b.name)} checked={!!all.length && n === all.length} disabled={!all.length} ref={(e) => { if (e) e.indeterminate = n > 0 && n < all.length; }} onChange={(e) => set(all, e.target.checked)} />; }}>
      {(f) => { const k = partOf(f), here = has.has(k); return <label className="one"><input type="checkbox" checked={here || on.has(k)} disabled={here} onChange={(e) => set([f], e.target.checked)} /><Thumb f={f} /><span className="any">{f.name}{here && <span className="dim"> {t('(already in it)')}</span>}</span><span className="dim n">{f.need == null ? '' : about(f, grams(f.need))}</span></label>; }}
    </Browse></div>
    {said !== old && said[1] && <div className="told bad" role="alert">{said[0]}</div>}
    <div className="told row"><button type="button" className="go" disabled={busy || !many.length} onClick={add}>{many.length === 1 ? t('Add 1 file') : t('Add {} files', many.length)}</button><span className="dim">{t('A name such as "tray_x4" is added with 4 copies. You can change that afterwards.')}</span></div>
  </Window>;
}

/** What each copy of a file needs of the others, so that their numbers follow. */
function Needs({ p, f, close }: { p: Project; f: ProjectFile; close: () => void }) {
  const { act } = useApp();
  const [n, setN] = useState<Record<string, string>>(() => Object.fromEntries(f.needs.map((x) => [partOf(p.files[x.file]), String(x.each)])));
  const others = p.files.filter((x) => x !== f && partOf(x) !== partOf(f)), of = (x: ProjectFile) => (n[partOf(x)]?.trim() ? number(n[partOf(x)]) : 0);
  const good = others.every((x) => { const v = of(x); return v != null && Number.isInteger(v) && v >= 0 && v <= 999; });
  const save = async () => { const r = await act('project_needs', { project: p.id, path: f.path, plate: f.plate, needs: others.filter((x) => of(x)).map((x) => ({ path: x.path, plate: x.plate, each: of(x) })) }, t('Saved. These numbers follow when you change the copies of {}.', f.name)); if (r !== undefined) close(); };
  return <form className="needs" aria-label={t('What each {} needs', f.name)} onSubmit={(e) => { e.preventDefault(); if (good) save(); }}>
    <div><strong className="any">{t('What each {} needs', f.name)}</strong></div>
    <div className="dim">{t('When you change its copies, the copies of these files change along with it. The numbers of copies stay as they are until then.')}</div>
    <div className="each">{others.map((x, k) => <label key={partOf(x)}><input className="box" inputMode="numeric" autoFocus={!k} placeholder="0" aria-label={t('{} for each copy', x.name)} value={n[partOf(x)] ?? ''} onChange={(e) => setN({ ...n, [partOf(x)]: e.target.value })} /><span className="any">× {x.name}</span></label>)}</div>
    <div className="row"><button type="submit" className="go" disabled={!good}>{t('Save')}</button><button type="button" className="btn" onClick={close}>{t('Cancel')}</button></div>
  </form>;
}

const rowAt = (e: unknown) => (e instanceof Element ? e.closest<HTMLElement>('[data-row]')?.dataset.row ?? '' : '');
/** The row that the keyboard is in. A button that was clicked keeps the focus too, but nobody is at work there. */
const typedIn = () => (document.activeElement?.matches(':focus-visible') ? rowAt(document.activeElement) : '');

/** Which files are listed as completed. That follows from their numbers, but while the pointer or the keyboard is in a
 * row, every row stays where it is: otherwise it would leave, or another would take its place, between two clicks. */
function usePlaces(all: Project[]) {
  const [held, setHeld] = useState<Set<string> | null>(null), over = useRef('');
  const settle = (typed: string) => setHeld((was) => {
    const touched = [over.current, typed].filter(Boolean);
    if (!touched.length) return null;
    const now = new Set(all.flatMap((p) => p.files.filter((f) => !left(f)).map((f) => rowOf(p, f))));
    if (was) for (const k of touched) if (was.has(k)) now.add(k); else now.delete(k);
    return was && was.size === now.size && [...now].every((k) => was.has(k)) ? was : now;
  });
  const point = (row: string) => { if (row !== over.current) { over.current = row; settle(typedIn()); } };
  return {
    completed: (p: Project, f: ProjectFile) => (held ? held.has(rowOf(p, f)) : !left(f)),
    on: {
      onMouseOver: (e: { target: EventTarget }) => point(rowAt(e.target)), onMouseLeave: () => point(''), onFocus: () => settle(typedIn()),
      // Inside of the list, the next field tells where the focus is now.
      onBlur: (e: FocusEvent) => { if (!e.currentTarget.contains(e.relatedTarget)) settle(''); },
    },
  };
}

/** The projects on the Files page. */
export function Projects({ all, files, slicer, fit, find, chosen, pick, wish, fresh, asked }: { all: Project[]; files: FileRow[]; slicer: SlicerState; fit: boolean; find: string; chosen: string; pick: (f: FileRow) => void; /** Opened by another page. */ wish: number | null; /** It was just made, with a name that the user may want to change. */ fresh: boolean; asked: () => void }) {
  const { act, printer: printerNow } = useApp();
  const [open, setOpen] = useKept<Record<number, boolean>>('plan.projects', {}), [adding, setAdding] = useState<number | null>(null), [naming, setNaming] = useState<number | null>(null), [sure, setSure] = useState<number | null>(null), [linking, setLinking] = useState('');
  const rows = useMemo(() => new Map(files.map((f) => [partOf(f), f])), [files]);
  const [unfolded, setUnfolded] = useKept<Record<number, boolean>>('plan.completed', {}), { completed, on: touch } = usePlaces(all);
  const at = useRef<HTMLDivElement>(null);
  // Unless the user chose otherwise, those that are not done are open.
  const isDone = (p: Project) => !!p.files.length && p.files.every((f) => completed(p, f)), isShown = (p: Project) => open[p.id] ?? !isDone(p);
  const show = (id: number, on: boolean) => setOpen({ ...open, [id]: on });
  // One that was just made comes with the next list.
  const isHere = all.some((p) => p.id === wish);
  useEffect(() => { if (wish && isHere) { show(wish, true); if (fresh) setNaming(wish); requestAnimationFrame(() => at.current?.querySelector(`[data-project="${wish}"]`)?.scrollIntoView({ block: 'nearest' })); } }, [wish, isHere]);
  const change = (p: Project, f: ProjectFile, what: object) => act('project_set', { project: p.id, path: f.path, plate: f.plate, ...what }, (also: { file: number; from: number; to: number }[]) => (also.length ? t('Changed along with it: {}', also.map((x) => `${p.files[x.file].name} ${x.from} → ${x.to}`).join(', ')) : ''));
  const goal = all.find((p) => p.id === adding), word = find.trim().toLowerCase();
  return <div className="projects" ref={at} {...touch}>
    <NameForm button={t('Create a project')} save={async (name) => { const id = await act<number>('project_add', { name }, t('{} is created. Add its files now.', name)); if (id !== undefined) { show(id, true); setAdding(id); } return id; }} />
    {!all.length && <div className="dim gap">{t('A project holds the files of one larger print, such as all parts of a shelf. It keeps the number of copies, counts what is printed, and says which of its files use the loaded spool best.')}</div>}
    {all.map((p) => { const isOpen = !!word || isShown(p), old = p.files.some((f) => { const r = rows.get(partOf(f)); return left(f) > 0 && r?.slices && r.sliced !== 'yes' && !r.slicing; });
      const best = fit ? advised(p) : new Map<string, number>(), list = p.files.filter((f) => f.name.toLowerCase().includes(word));
      if (word && !list.length && !p.name.toLowerCase().includes(word)) return null;
      const todo = list.filter((f) => !completed(p, f)), ready = list.filter((f) => completed(p, f)), isUnfolded = !!word || (unfolded[p.id] ?? isDone(p)), wide = fit ? 7 : 6;
      const more = (n: number) => n > SHOWN && <tr><td colSpan={wide} className="dim">{t('{} more. Type part of a name.', n - SHOWN)}</td></tr>;
      const line = (f: ProjectFile) => { const r = rows.get(partOf(f)), k = partOf(f), on = !!r && chosen === keyOf(r), take = best.get(k); return <Fragment key={k}><tr {...(r ? fileMenu(r) : lostMenu(f))} data-part={rowOf(p, f)} data-row={rowOf(p, f)} className={`file${left(f) ? '' : ' complete'}${on ? ' on' : ''}${take ? ' best-row' : ''}`} onClick={() => r && pick(r)}>
              <th scope="row" title={f.path}><div>{!left(f) && <span className="ok mark" role="img" aria-label={t('Completed')} title={t('Completed')}>✓</span>}{r ? <Thumb f={r} /> : <span className="thumb" />}{r ? <button type="button" className="any" aria-pressed={on} onClick={() => pick(r)}>{f.name}</button> : <span className="any">{f.name}<span className="warn part-gone">{t('no longer in your folders')}</span></span>}</div></th>
              <td onClick={(e) => e.stopPropagation()}><Count label={t('Copies of {}', f.name)} value={f.count} min={1} save={(count) => change(p, f, { count })} />{p.files.length > 1 && <button type="button" className="link" aria-expanded={linking === `${p.id}|${k}`} aria-label={t('What each {} needs', f.name)} title={t('Files whose copies follow this one')} onClick={() => setLinking(linking === `${p.id}|${k}` ? '' : `${p.id}|${k}`)}>{f.needs.length ? f.needs.map((x) => <span key={x.file}>{t('each needs {} × {}', x.each, p.files[x.file].name)}</span>) : t('link files...')}</button>}</td>
              <td onClick={(e) => e.stopPropagation()}><Count label={t('Printed of {}', f.name)} value={f.done} min={0} save={(done) => change(p, f, { done })} />{f.now > 0 && <span className="main leaves">{f.now > 1 ? t('{} printing now', f.now) : t('printing now')}</span>}</td>
              <td className="n">{r?.need == null ? '-' : about(r, grams(r.need, r.need < 10 ? 1 : 0))}{!!r?.time && <span className="dim leaves">{about(r, span(r.time))}</span>}</td><td>{r && <State f={r} />}</td>
              {fit && <td className={`verdict ${!left(f) ? 'ok' : r ? toneOf(r) : 'dim'}`}>{!!take && <span className="advice">{t('Print {} now', take)}</span>}{!left(f) ? t('Done') : r ? <>{tr(r.label)}{meaning(r) && <span className="dim leaves">{meaning(r)}</span>}</> : ''}</td>}
              <td onClick={(e) => e.stopPropagation()}><button type="button" className="shut" aria-label={t('Take {} out of the project', f.name)} title={t('Take {} out of the project', f.name)} onClick={() => act('project_drop', { project: p.id, path: f.path, plate: f.plate }, t('{} is no longer in {}', f.name, p.name))}>✕</button></td></tr>{linking === `${p.id}|${k}` && <tr data-row={rowOf(p, f)}><td colSpan={wide}><Needs p={p} f={f} close={() => setLinking('')} /></td></tr>}</Fragment>; };
      return <section key={p.id} data-project={p.id} className="project" aria-label={p.name}>
        <button type="button" className="title" aria-expanded={isOpen} onClick={() => show(p.id, !isShown(p))}><span className="main" aria-hidden="true">{isOpen ? '▾ ' : '▸ '}</span><strong className="any">{p.name}</strong><span className={p.count && p.done >= p.count ? 'ok' : 'dim'}>{p.files.length ? sum(p) : t('no files yet')}</span></button>
        {!!p.count && <Meter part={p.done / p.count} cls={p.done >= p.count ? 'ok' : 'plan'} />}
        {isOpen && <>
          {fit && <Best p={p} go={(f) => { const row = rows.get(partOf(f)); if (row) pick(row); at.current?.querySelector(`[data-part="${CSS.escape(`${p.id}|${partOf(f)}`)}"]`)?.scrollIntoView({ block: 'center' }); }} />}
          {!!list.length && <div className="scroll"><table className="t"><thead><tr><th scope="col">{t('File')}</th><th scope="col">{t('Copies')}</th><th scope="col">{t('Printed')}</th><th scope="col" className="n">{t('Each')}</th><th scope="col">{t('Sliced')}</th>{fit && <th scope="col">{t('On this spool')}</th>}<th /></tr></thead>
            <tbody>{todo.filter((f, n) => n < SHOWN || best.has(partOf(f))).map(line)}{more(todo.length)}</tbody>
            {!!ready.length && <tbody className="completed"><tr><th scope="rowgroup" colSpan={wide}><button type="button" aria-expanded={isUnfolded} onClick={() => setUnfolded({ ...unfolded, [p.id]: !isUnfolded })}><span className="main" aria-hidden="true">{isUnfolded ? '▾ ' : '▸ '}</span><span className="ok">{t('Completed ({})', ready.length)}</span></button></th></tr>{isUnfolded && ready.slice(0, SHOWN).map(line)}{isUnfolded && more(ready.length)}</tbody>}</table></div>}
          {naming === p.id ? <div className="gap"><NameForm first={p.name} button={t('Save the name')} leave={() => setNaming(null)} save={async (name) => { const r = await act('project_name', { project: p.id, name }, t('The project is called {} now', name)); if (r !== undefined) setNaming(null); return r; }} /></div>
            : sure === p.id ? <div className="confirm gap" role="group" aria-label={t('Delete the project')}><div>{t('Delete {}? Its files stay where they are; only the list and its counts are lost.', p.name)}</div><div className="picks"><button type="button" className="go" onClick={() => { setSure(null); act('project_remove', { project: p.id }, t('{} is deleted', p.name)); }}>{t('Delete it')}</button><button type="button" className="btn" autoFocus onClick={() => setSure(null)}>{t('Keep it')}</button></div></div>
              : <div className="row gap"><button type="button" className={p.files.length ? 'btn' : 'go'} onClick={() => setAdding(p.id)}>{t('Add files...')}</button>
                {old && slicer.names && <button type="button" className="btn" onClick={() => act<number>('project_slice', { project: p.id, printer: printerNow?.id }, (n) => t('{} gets {} files', slicer.name, n)).then(asked)}>{t('Get exact numbers')}</button>}
                <button type="button" className="btn" onClick={() => setNaming(p.id)}>{t('Rename')}</button><button type="button" className="btn" onClick={() => setSure(p.id)}>{t('Delete')}</button></div>}
        </>}
      </section>; })}
    {!!all.length && <div className="dim gap">{t('Finished prints count by themselves. The app knows them by the name of the file, and several copies in one print by their weight. You can correct the number under "Printed".')}</div>}
    {goal && <Pick p={goal} files={files} close={() => setAdding(null)} />}
  </div>;
}

/** Puts one file into a project, from its preview. */
export function AddTo({ f, all }: { f: FileRow; all: Project[] }) {
  const { act } = useApp(), [fresh, setFresh] = useState(false);
  useEffect(() => setFresh(false), [keyOf(f)]);
  const has = (p: Project) => p.files.some((x) => partOf(x) === partOf(f)), mine = all.filter(has), others = all.filter((p) => !has(p));
  const add = (p: Project) => act('project_files', { project: p.id, files: [asPart(f)] }, t('{} is in {} now', f.name, p.name));
  return <div className="gap">
    {!!mine.length && <div className="dim any">{t('In the project: {}', mine.map((p) => p.name).join(', '))}</div>}
    {fresh ? <NameForm button={t('Create it with this file')} leave={() => setFresh(false)} save={async (name) => { const r = await act('project_add', { name, files: [asPart(f)] }, t('{} is in {} now', f.name, name)); if (r !== undefined) setFresh(false); return r; }} />
      : <select className="box" aria-label={t('Add to a project')} value="" onChange={(e) => { if (e.target.value === 'new') setFresh(true); else { const p = all.find((x) => x.id === +e.target.value); if (p) add(p); } }}>
        <option value="">{t('Add to a project...')}</option>{others.map((p) => <option key={p.id} value={p.id}>{p.name}</option>)}<option value="new">{t('A new project...')}</option></select>}
  </div>;
}

/** One file on the Dashboard. `more`: how many are still to print. */
export function FitRow({ f, more, take, now }: { f: FileRow; more?: number; /** So many belong to the best use of the spool. */ take?: number; now?: number }) {
  const { show } = useApp();
  const each = f.need != null && about(f, grams(f.need, f.need < 10 ? 1 : 0));
  const facts = [each && more != null && more > 1 ? t('{} each', each) : each, !!f.time && about(f, span(f.time)), f.after != null && (f.level === 'fits' || f.level === 'tight' ? t('leaves {}', about(f, grams(f.after))) : f.level === 'change' && t('{} short', about(f, grams(-f.after))))].filter(Boolean).join(', ');
  return <button type="button" {...fileMenu(f)} className={take ? 'fit best-row' : 'fit'} title={[f.path, meaning(f)].filter(Boolean).join('\n')} onClick={() => show(f.path)}><Thumb f={f} /><span><span className="one">{more != null && more > 1 && <strong>{more} × </strong>}{f.name}</span><span className="one dim">{facts}</span></span>
    <span className="side"><span className={f.level === 'fits' ? 'ok' : toneOf(f)}>{take ? t('Print {} now', take) : tr(f.label)}</span><span className={now ? 'main' : 'dim'}>{now ? t('printing now') : f.slicing ? t('being sliced') : f.about ? t('not sliced yet') : t('sliced')}</span></span></button>;
}
