import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from 'react';
import { useLatest } from '../rows';
import { partOf, Projects } from '../projects';
import { invoke } from '@tauri-apps/api/core';
import { inApp, like, type FileRow, type Fill, type Project, type SlicerState } from '../api';
import { useApp } from '../ctx';
import { grams, span, stamp } from '../format';
import { Panel, PrinterTabs } from '../parts';
import { PLATES, PlateWindow } from '../plate';
import { fileMenu } from '../menu';
import { toneOf } from '../print';
import { about, keyOf, meaning, Preview, SlicerPanel, State, Thumb, Usual } from '../preview';
import { branches, flatten, tree } from '../tree';
import { t, tr } from '../i18n';

const SHOWN = 500;

/** When a file came or was changed, whichever is later. */
const news = (f: FileRow) => Math.max(f.changed, f.added ?? 0);

/** A choice that is still there after another screen or a restart. */
export function useKept<T>(key: string, first: T): [T, (v: T) => void] {
  const [v, set] = useState<T>(() => { try { return JSON.parse(localStorage.getItem(key) ?? '') as T; } catch { return first; } });
  return [v, (n) => { set(n); try { localStorage.setItem(key, JSON.stringify(n)); } catch { /* it then lasts until the app closes */ } }];
}

function Row({ f, guides, on, pick, fit }: { f: FileRow; guides?: ReactNode; on: boolean; pick: () => void; fit: boolean }) {
  return <tr {...fileMenu(f)} className={on ? 'file on' : 'file'} onClick={pick}><th scope="row" title={[f.path, f.slicer, f.printer].filter(Boolean).join('\n')}><div>{guides}<Thumb f={f} /><button type="button" className="any" data-file={keyOf(f)} aria-pressed={on} onFocus={pick}>{f.name}</button>{!fit && f.trouble && <span className={`tag ${toneOf(f)}`}>{tr(f.label)}</span>}</div></th><td className="n">{f.need == null ? '-' : about(f, grams(f.need, f.need < 10 ? 1 : 0))}</td><td className="n">{f.time ? about(f, span(f.time)) : '-'}</td><td><State f={f} /></td><td className="stamp" title={[t('Last modified: {}', stamp(f.changed)), f.added != null && t('Added: {}', stamp(f.added))].filter(Boolean).join('\n')}>{stamp(f.changed)}{f.added != null && Math.abs(f.added - f.changed) > 60_000 && <span className="dim">{t('added {}', stamp(f.added))}</span>}</td>{fit && <td className={`verdict ${toneOf(f)}`}>{tr(f.label)}{meaning(f) && <span className="dim leaves">{meaning(f)}</span>}</td>}</tr>;
}

export function Files() {
  const { snap, printer: p, act, go, aim } = useApp();
  const [find, setFind] = useState('');
  // The list is asked for again whenever the app says that something in it changed: a new file, new
  // numbers from the slicer, or another amount on the spool.
  const [poke, setPoke] = useState(0);
  const asked = () => setPoke((n) => n + 1);
  const on = snap.spools.find((s) => s.id === p?.spool);
  const state = [snap.files_state, p?.id, on && [on.id, on.material, on.balance.factor.toFixed(3), on.balance.err.toFixed(0)], p?.free?.toFixed(0), poke, ...snap.printers.map((x) => x.job?.file)].join('|');
  const data = useLatest<{ files: FileRow[]; projects: Project[]; free: number | null; err: number; usual: Fill; slicer: SlicerState }>('files', p?.id, state);
  const spool = snap.spools.find((s) => s.id === p?.spool);
  const [setup, setSetup] = useState(false);
  const [kept, setView] = useKept<'folders' | 'fit' | 'new' | 'projects'>('plan.view', 'folders');
  // Without a spool there is nothing to fit on, so those columns and that order are left out.
  const fit = !!spool, view = kept === 'fit' && !fit ? 'folders' : kept;
  const [sliced, setSliced] = useKept('plan.sliced', false);
  const [open, setOpen] = useKept<string[] | null>('plan.open', null);
  const rows = useMemo(() => (data?.files ?? []).filter((f) => (!sliced || (f.need != null && !f.about)) && f.name.toLowerCase().includes(find.trim().toLowerCase())), [data, sliced, find]);
  const flat = useMemo(() => (view === 'new' ? [...rows].sort((a, b) => news(b) - news(a)) : rows), [rows, view]);
  // The snapshot is new every second, the folders are not; with thousands of files that matters.
  const where = JSON.stringify(snap.folders.map((f) => [f.id, f.path])), folders = useMemo(() => snap.folders, [where]);
  const roots = useMemo(() => tree([{ id: PLATES, path: t('Plates') }, ...folders], rows), [folders, rows]);
  const [laying, setLaying] = useState<{ path?: string; first?: string } | null>(null);
  // Until something is opened or closed, only the chosen folders themselves are open.
  const opened = useMemo(() => new Set(open ?? [t('Plates'), ...folders.map((f) => f.path)]), [open, folders]);
  const lines = useMemo(() => flatten(roots, find.trim() ? null : opened), [roots, opened, find]);
  const toggle = (path: string) => setOpen(opened.has(path) ? [...opened].filter((x) => x !== path) : [...opened, path]);
  const [chosen, setChosen] = useState('');
  const inProjects = useMemo(() => {
    const by = new Map((data?.files ?? []).map((f) => [partOf(f), f]));
    return (data?.projects ?? []).flatMap((x) => x.files.flatMap((y) => by.get(partOf(y)) ?? []));
  }, [data]);
  const shown = view === 'projects' ? inProjects : view !== 'folders' ? flat.slice(0, SHOWN) : lines.slice(0, SHOWN).flatMap((l) => l.file ?? []);
  const current = shown.find((f) => keyOf(f) === chosen) ?? rows.find((f) => keyOf(f) === chosen) ?? shown[0];
  // Another page asked for a file, such as the one that is being sliced.
  const wish = useRef<typeof aim>(null), [project, setProject] = useState<number | null>(null), [fresh, setFresh] = useState(false);
  useEffect(() => {
    if (!aim || wish.current === aim) return;
    if (aim.project != null) { wish.current = aim; setView('projects'); setFind(''); setSetup(false); setProject(aim.project || null); setFresh(!!aim.fresh); return; }
    const f = data?.files.find((x) => x.path === aim.path && (aim.plate == null || x.plate === aim.plate));
    if (!f) return;
    wish.current = aim; if (view === 'projects') setView('folders');
    if (!rows.includes(f)) { setFind(''); setSliced(false); }
    setChosen(keyOf(f)); setSetup(false);
  }, [aim, data]);
  const [reading, old] = useMemo(() => [data?.files.filter((f) => f.label === 'Reading...').length ?? 0, data?.files.filter((f) => !f.slicing && (f.sliced === 'file' || f.sliced === 'settings')).length ?? 0], [data]);
  const list = useRef<HTMLTableElement>(null);
  const step = (e: KeyboardEvent) => {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    const all = [...(list.current?.querySelectorAll<HTMLElement>('tbody button') ?? [])];
    const next = all[all.indexOf(document.activeElement as HTMLElement) + (e.key === 'ArrowDown' ? 1 : -1)];
    if (next) { e.preventDefault(); next.focus(); }
  };
  const gear = <button type="button" className="btn" onClick={() => setSetup(true)}>{t('Settings')}</button>;
  const unsure = !!p && !!data?.slicer.names && !data.slicer.sure;
  if (setup) return <>
    <div className="row"><button type="button" className="btn" autoFocus onClick={() => setSetup(false)}>{'← '}{t('Back to your files')}</button></div>
    <Folders />
    <PrinterTabs label={t('Slicer settings for')} />
    {data && <SlicerPanel key={p?.id} s={data.slicer} asked={asked} />}
    {data?.usual && <Panel title={t('Estimates')}>
      <Usual key={JSON.stringify(data.usual)} fill={data.usual} save={(f) => act('set_fill', f, t('Estimating the files again with these settings.'))} />
      <div className="dim gap">{t('A "~" marks an estimate from the shape of a file that is not sliced yet. Grams are usually within 10%; the time is rougher, and can be several times too low for finely detailed models. "Likely fits" keeps extra room for that. For sliced files the slicer\'s own numbers are used, with 3% and 5 g to spare.')}</div>
    </Panel>}
  </>;
  return <>
    <PrinterTabs label={t('Files for')} />
    <Panel title={!spool ? t('Print files') : data?.free == null ? t('Print files for {}', spool.name) : p?.job ? t('Print files for {}: {} left after this print', spool.name, grams(data.free)) : t('Print files for {}: {} left', spool.name, grams(data.free))} tone="cplan">
      {!snap.folders.length ? <div>{t('Add the folders where you keep your models and sliced files. The app then shows what each one looks like, what it needs, and what fits on the loaded spool.')}</div>
        : !data?.files.length ? <div className="row">{t('No print files in your folders yet. Save a model (STL, 3MF, OBJ) or a sliced file (G-code) in one of them.')}<span>{gear}</span></div> : <>
          <div className="row" style={{ marginBottom: 12 }}>
            <button type="button" className={view === 'folders' ? 'btn on' : 'btn'} aria-pressed={view === 'folders'} onClick={() => setView('folders')}>{t('Folders')}</button>
            {fit && <button type="button" className={view === 'fit' ? 'btn on' : 'btn'} aria-pressed={view === 'fit'} onClick={() => setView('fit')}>{t('Best fit first')}</button>}
            <button type="button" className={view === 'new' ? 'btn on' : 'btn'} aria-pressed={view === 'new'} onClick={() => setView('new')}>{t('Newest first')}</button>
            <button type="button" className={view === 'projects' ? 'btn on' : 'btn'} aria-pressed={view === 'projects'} onClick={() => { setProject(null); setView('projects'); }}>{t('Projects')}{!!data.projects.length && ` (${data.projects.length})`}</button>
            {view !== 'projects' && <button type="button" className={sliced ? 'btn on' : 'btn'} aria-pressed={sliced} onClick={() => setSliced(!sliced)}>{t('Only sliced files')}</button>}
            <label style={{ flex: '1 1 240px', display: 'flex', alignItems: 'center', gap: 8 }}><span className="dim" style={{ flex: 'none' }}>{t('find')}</span><input className="box" value={find} onChange={(e) => setFind(e.target.value)} placeholder={t('part of a file name')} /></label>
            {view === 'folders' && !find.trim() && <><button type="button" className="btn" onClick={() => setOpen(branches(roots))}>{t('Open all')}</button><button type="button" className="btn" onClick={() => setOpen([])}>{t('Close all')}</button></>}
            <button type="button" className="btn" onClick={() => setLaying({})}>{t('New plate...')}</button>
            {gear}
          </div>
          {p && !fit && <div className="row warn" style={{ marginBottom: 10 }}>{t('Choose the spool that is on {} to see which files fit on it.', p.name)}{' '}<button type="button" className="btn" onClick={() => go('Dashboard')}>{t('Choose the spool')}</button></div>}
          {unsure && <div className="row warn" role="status" style={{ marginBottom: 10 }}>{t('{} may have no settings for {}. Files are sliced with those for {}.', data.slicer.name, p.name, data.slicer.names![0])}{' '}<button type="button" className="btn" onClick={() => setSetup(true)}>{t('Choose the settings')}</button></div>}
          {snap.folders.filter((d) => d.problem).map((d) => <div key={d.id} className="bad any" role="status" style={{ marginBottom: 10 }}>{d.path}: {tr(d.problem!)}</div>)}
          {snap.folders.filter((d) => d.full).map((d) => <div key={d.id} className="warn any" role="status" style={{ marginBottom: 10 }}>{d.path}: {t('This folder holds more than 20,000 print files. The rest is not shown. Choose some of its subfolders instead.')}</div>)}
          {!!reading && <div className="dim" role="status" style={{ marginBottom: 10 }}>{t('Reading the shapes in your files: {} of {} done. Each file is read once, and again only when it changes.', data.files.length - reading, data.files.length)}</div>}
          {old > 0 && <div className="row warn" role="status" style={{ marginBottom: 10 }}>{old === 1 ? t('1 sliced file is out of date, because the file or the slicer\'s settings changed.') : t('{} sliced files are out of date, because the file or the slicer\'s settings changed.', old)} {data.slicer.names && <button type="button" className="btn" onClick={() => act('slice_old', { printer: p?.id }, t('{} gets the changed files', data.slicer.name)).then(asked)}>{old === 1 ? t('Slice it again') : t('Slice them again')}</button>}</div>}
          <div className="split"><div>{view === 'projects' ? <Projects all={data.projects} files={data.files} slicer={data.slicer} fit={fit} find={find} chosen={current ? keyOf(current) : ''} pick={(f) => setChosen(keyOf(f))} wish={project} fresh={fresh} asked={asked} /> : <><div className="scroll"><table className="t tree" ref={list} onKeyDown={step} style={{ minWidth: fit ? 810 : 660 }}>
            <thead><tr><th scope="col">{t('File')}</th><th scope="col" className="n">{t('Needs')}</th><th scope="col" className="n">{t('Time')}</th><th scope="col">{t('Sliced')}</th><th scope="col">{t('Last modified')}</th>{fit && <th scope="col">{t('On this spool')}</th>}</tr></thead>
            <tbody>{view !== 'folders' ? flat.slice(0, SHOWN).map((f) => <Row key={keyOf(f)} fit={fit} f={f} on={f === current} pick={() => setChosen(keyOf(f))} />) : lines.slice(0, SHOWN).map((l) => {
              const guides = l.guides.map((g, i) => <span key={i} className={`guide ${g}`} aria-hidden="true" />);
              if (l.file) { const f = l.file; return <Row key={keyOf(f)} fit={fit} f={f} guides={guides} on={f === current} pick={() => setChosen(keyOf(f))} />; }
              const n = l.branch!, isOpen = !!find.trim() || opened.has(n.path);
              return <tr key={l.guides.length + n.path}><th scope="row"><div>{guides}<button type="button" aria-expanded={isOpen} title={n.path} onClick={() => toggle(n.path)}><span className="main" aria-hidden="true">{isOpen ? '▾ ' : '▸ '}</span><strong className="any">{n.name}</strong><span className="dim">{'  '}{n.count === 1 ? t('1 file') : t('{} files', n.count)}</span></button></div></th><td /><td /><td /><td />{fit && <td className={n.fits ? 'ok' : 'dim'}>{n.known ? t('{} of {} fit', n.fits, n.known) : ''}</td>}</tr>;
            })}</tbody></table></div>
          {(view !== 'folders' ? rows : lines).length > SHOWN && <div className="dim gap">{t('{} more lines. Close a folder, or type part of a name to find a file.', (view !== 'folders' ? rows : lines).length - SHOWN)}</div>}
          {!rows.length && <div className="dim gap">{t('No file matches.')}</div>}
          </>}
          </div>{current && <Preview f={current} projects={data.projects} slicer={data.slicer} asked={asked} beat={poke} lay={() => setLaying(current.set ? { path: current.path } : { first: current.path })} />}</div>
          {laying && <PlateWindow {...laying} files={data.files} close={(saved) => { setLaying(null); if (saved) { setFind(''); setSliced(false); setChosen(`${PLATES}|${saved}|`); if (view === 'folders' && !opened.has(t('Plates'))) toggle(t('Plates')); asked(); } }} />}
          <div className="dim gap">{t('"~" marks an estimate. "Get exact numbers" asks {}.', data.slicer.exe ? data.slicer.name : t('your slicer'))}</div>
        </>}
    </Panel>
    {!snap.folders.length && <Folders />}
  </>;
}

function Folders() {
  const { snap, act } = useApp();
  const [path, setPath] = useState(''), [deep, setDeep] = useState(true);
  const add = async (p: string) => { if ((await act('add_folder', { path: p, deep }, t('Folder added. Reading its files now.'))) !== undefined) setPath(''); };
  const browse = async () => { const p = await invoke<string | null>('pick_folder'); if (p) await add(p); };
  return <Panel title={t('Print folders')}>
    {snap.folders.map((f) => <div key={f.id} className="row" style={{ justifyContent: 'space-between', padding: '4px 0' }}><span className="any" style={{ flex: '1 1 300px' }}>{f.path}<span className={f.problem ? 'bad' : 'dim'} style={{ display: 'block' }}>{f.problem ? tr(f.problem) : f.deep ? t('{} print files, with subfolders', f.files) : t('{} print files', f.files)}</span></span><button type="button" className="btn" onClick={() => act('remove_folder', { folder: f.id }, t('Folder removed from the app. Its files were not touched.'))} aria-label={t('Remove {}', f.path)}>{t('Remove')}</button></div>)}
    <form className="row gap" onSubmit={(e) => { e.preventDefault(); add(path); }}>
      {inApp && <button type="button" className="go" onClick={browse}>{t('Choose a folder')}</button>}
      <input className="box" style={{ flex: '1 1 260px', width: 'auto' }} aria-label={t('Folder path')} value={path} onChange={(e) => setPath(e.target.value)} placeholder={inApp ? t('or type a path, such as {}', like('D:\\Prints', '/home/me/Prints')) : like('D:\\Prints', '/home/me/Prints')} />
      <button type="submit" className="btn" disabled={!path.trim()}>{t('Add')}</button>
      <button type="button" className={deep ? 'btn on' : 'btn'} aria-pressed={deep} onClick={() => setDeep(!deep)}>{deep ? t('With subfolders') : t('Without subfolders')}</button>
      {!!snap.folders.length && <button type="button" className="btn" onClick={() => act('rescan', {}, t('Reading the folders again'))}>{t('Read again')}</button>}
    </form>
    <div className="dim gap">{t('The app only reads these folders. It never moves, renames or deletes a file.')}</div>
  </Panel>;
}
