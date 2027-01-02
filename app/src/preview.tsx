import { useEffect, useRef, useState } from 'react';
import { call, like, type FileRow, type Fill, type Project, type SlicerState } from './api';
import { useApp } from './ctx';
import { Meter, Panel } from './parts';
import { Open, FilamentPicker, useFilaments, Plate, Print, PrintOn, Settings } from './print';
import { grams, span, stamp } from './format';
import { Bench } from './bench';
import { canLie } from './plate';
import { AddTo } from './projects';
import { fileMenu } from './menu';
import { t, tr } from './i18n';

export const keyOf = (f: FileRow) => `${f.folder}|${f.path}|${f.plate}`;
/** What the verdict on a file means in grams: what is left over, or what is missing and where the spool runs out. */
export function meaning(f: FileRow): string {
  if (f.after == null || !['fits', 'tight', 'change'].includes(f.level)) return '';
  const g = about(f, grams(Math.abs(f.after)));
  if (f.level === 'fits') return t('leaves {}', g);
  if (f.level === 'tight') return f.about ? t('only {} to spare; slice it for an exact number', g) : t('only {} to spare; weigh the spool to be sure', g);
  return f.out ? t('{} short; runs out near layer {} of {}', g, f.out, f.layers ?? '?') : t('{} short', g);
}
export const about = (f: FileRow, text: string) => (f.about ? `~${text}` : text);

const small = new Map<string, string>();
/** The small picture of a file. It is asked for when its line comes into view. */
export function Thumb({ f }: { f: FileRow }) {
  const key = `${f.path}|${f.plate}|${f.changed}`;
  const [src, setSrc] = useState(small.get(key));
  const at = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    setSrc(small.get(key));
    if (!f.picture || small.has(key) || !at.current) return;
    let on = true;
    const seen = new IntersectionObserver((all) => {
      if (!all.some((x) => x.isIntersecting)) return;
      seen.disconnect();
      call<string | null>('picture', { path: f.path, plate: f.plate }).then((v) => { if (v) { small.set(key, v); if (on) setSrc(v); } }, () => {});
    }, { rootMargin: '300px' });
    seen.observe(at.current);
    return () => { on = false; seen.disconnect(); };
  }, [key, f.picture]);
  return <span className="thumb" ref={at}>{src && <img src={src} alt="" />}</span>;
}

interface Picture { picture: string | null; turns: boolean; triangles: number }
const VIEW = { yaw: 0.6, pitch: 0.5 };
const BIG = 640, QUICK = 320;

const STATE = { yes: ['ok', t('sliced'), t('These are the slicer\'s numbers for the file as it is now.')], file: ['warn', t('file changed'), t('The file has changed since it was sliced. Slice it again for exact numbers.')], settings: ['warn', t('settings changed'), t('The settings in the slicer, or those for this file, have changed since it was sliced.')], failed: ['bad', t('failed'), t('The slicer could not slice this file.')] } as const;
/** How far the slicer is. */
const Slicing = ({ part, said }: { part: number; said: boolean }) => <span className="prog plan" role="progressbar" aria-label={t('slicing...')} aria-valuenow={Math.floor(part * 100)} title={said ? t('This is what the slicer tells.') : t('Estimated from how long the slicer took for other files.')}><Meter part={part} cls="plan" /><span>{said ? '' : '~'}{Math.floor(part * 100)}%</span></span>;
/** Whether a file is sliced, and whether that is still true. */
export function State({ f }: { f: FileRow }) {
  const { snap } = useApp();
  const now = f.slicing === 'now' && snap.work.now?.path === f.path ? snap.work.now : null;
  if (now) return <Slicing part={now.part} said={now.said} />;
  if (f.slicing) return <span className="dim">{f.slicing === 'now' ? t('slicing...') : t('waiting')}</span>;
  if (!f.sliced) return null;
  const [tone, text, title] = STATE[f.sliced];
  return <span className={tone} title={title}>{text}</span>;
}

const cost = (took: number, peak?: number | null) => { const s = took < 10 ? took.toFixed(1) : Math.round(took); return peak ? t('Took {} s and {} MB of memory on one processor core.', s, peak) : t('Took {} s on one processor core.', s); };

/** Where the numbers come from, and how to get better ones. */
export function Source({ f, slicer, asked }: { f: FileRow; slicer: SlicerState; asked: () => void }) {
  const { snap, act, printer: p } = useApp();
  const run = f.slicing === 'now' && snap.work.now?.path === f.path ? snap.work.now : null;
  const x = f.exact, good = !!x && !x.problem;
  if (!f.slices) return null;
  const ready = !!slicer.names, by = x?.by;
  const ask = (text: string, cls: string) => <button type="button" className={`${cls} gap`} disabled={!!f.slicing} onClick={() => act('slice', { printer: p?.id, path: f.path }, t('{} gets {}', slicer.name, f.name)).then(asked)}>{f.slicing === 'now' ? t('{} is working...', slicer.name) : f.slicing ? t('Waiting for its turn...') : text}</button>;
  return <>
    {good && <div className="dim">{!x.names ? t('From {}, with the settings in the file.', by) : f.tuned && !x.old ? t('From {}, with {} and {}, and your settings for this file.', by, x.names[0], x.names[1]) : t('From {}, with {} and {}.', by, x.names[0], x.names[1])} {cost(x.took, x.peak)}</div>}
    {good && x.old && <div className="warn gap">{t('The print settings have changed since then.')}</div>}
    {f.sliced === 'file' && <div className="warn gap">{t('This file has changed since it was sliced. The numbers above are an estimate again.')}</div>}
    {x?.problem && <div className="warn gap">{tr(x.problem)}</div>}
    {ready && (!good ? ask(x ? t('Try again') : f.sliced === 'file' ? t('Slice again') : t('Get exact numbers'), f.trouble ? 'btn' : 'go') : (x.old || !!f.slicing) && ask(t('Slice again'), 'btn'))}
    {run && <Slicing part={run.part} said={run.said} />}
    {!ready && <div className="warn gap">{t('No exact numbers yet. {}', slicer.exe ? (slicer.problem && tr(slicer.problem)) ?? t('Reading the settings of {}...', slicer.name) : t('No slicer was found that the app can use. Give its place under Settings, above the list.'))}</div>}
  </>;
}

/** The printers that are set up in the slicer. */
function useMachines(printer: number | undefined, make: string | null, now: string | undefined) {
  const [list, setList] = useState<string[]>([]);
  useEffect(() => {
    let on = true;
    if (printer != null && make) call<string[]>('machines', { printer }).then((l) => on && setList(l), () => {});
    return () => { on = false; };
  }, [printer, make, now]);
  return list;
}

export function SlicerPanel({ s, asked }: { s: SlicerState; asked: () => void }) {
  const { act, printer: p } = useApp();
  const machines = useMachines(p?.id, s.make, s.names?.[0]);
  const [path, setPath] = useState(''), [other, setOther] = useState(false);
  const test = s.test;
  const filaments = useFilaments(true, p?.id, s.names?.[0]);
  return <Panel title={t('Exact numbers from the slicer')}>
    {s.all.length > 0 && <div className="row all" role="group" aria-label={t('Which slicer to use')}><span>{t('Slicer')}</span>{s.all.map((x) => <button type="button" key={x.id} className={x.id === s.make ? 'btn on' : 'btn'} aria-pressed={x.id === s.make} onClick={() => act('set_slicer', { printer: p?.id, make: x.id }, t('{} is used now', x.name)).then(() => setTimeout(asked, 800))}>{x.name}</button>)}{s.all.length < 5 && <button type="button" className="btn" aria-expanded={other} onClick={() => setOther(!other)}>{t('Another slicer...')}</button>}</div>}
    {(!s.exe || (other && s.all.length < 5)) && <>
      <div className={s.exe ? 'gap' : ''}>{s.exe ? t('Choose the program of ELEGOO Slicer, Orca Slicer, Bambu Studio, PrusaSlicer or Cura.') : t('No slicer was found that the app can use. If ELEGOO Slicer, Orca Slicer, Bambu Studio, PrusaSlicer or Cura is installed, give the full path of its program.')}</div>
      <form className="row gap" onSubmit={(e) => { e.preventDefault(); act('set_slicer', { printer: p?.id, path }, t('Looking for the slicer there')).then(() => setTimeout(asked, 800)); }}>
        <input className="box" style={{ flex: '1 1 260px', width: 'auto' }} aria-label={t('Place of the slicer\'s program')} value={path} onChange={(e) => setPath(e.target.value)} placeholder={like('C:\\Program Files\\OrcaSlicer\\orca-slicer.exe', '/home/me/Applications/OrcaSlicer.AppImage')} />
        <button type="submit" className="btn" disabled={!path.trim()}>{t('Use it')}</button>
      </form></>}
    {s.exe && <>
      {s.problem ? <div className="warn gap">{tr(s.problem)}</div> : s.names && <div className="setup gap"><span className="dim">{t('Printer')}</span><span>{s.names[0]}</span><span className="dim">{t('Print settings')}</span><span>{s.names[1]}</span><span className="dim">{t('Filament')}</span><span>{s.names[2]}</span></div>}
      {p && s.names && !s.sure && <div className="warn gap">{t('The app is not sure that these settings are for {}. Choose the right ones below. If they are not in the list, add this printer in {} first.', p.name, s.name)}</div>}
      {p && (machines.length > 0 || s.machine) && <label className="row gap all"><span>{t('Settings for this printer')}</span><select className="box" aria-label={t('Settings for this printer')} value={s.machine ?? ''} onChange={(e) => act('set_machine', { printer: p.id, name: e.target.value }, e.target.value ? t('Files for {} are sliced with {}', p.name, e.target.value) : t('The app finds the settings for {} by itself', p.name)).then(() => setTimeout(asked, 800))}><option value="">{t('Found by the app')}</option>{[...new Set([...(s.machine ? [s.machine] : []), ...machines])].map((m) => <option key={m} value={m}>{m}</option>)}</select></label>}
      {s.names && <label className="row gap all"><span>{t('Filament for all files')}</span><FilamentPicker label={t('Filament for all files')} list={filaments} value={s.filament ?? ''} first={t('As chosen in {}', s.name)} onPick={(name) => act('set_filament', { printer: p?.id, name }, name ? t('Files are sliced for {}', name.split(' @')[0]) : t('The filament of {} is used', s.name)).then(() => setTimeout(asked, 800))} /></label>}
      {s.names && <div className="dim gap">{t('A filament that you choose for one file under Print settings, or that is saved in a project for your printer, comes before this one.')}</div>}
      <div className="row gap">
        <button type="button" className="btn" disabled={s.testing || !s.names} onClick={() => act('test_slicer', { printer: p?.id }, t('Slicing a test cube')).then(asked)}>{s.testing ? t('Slicing a test cube...') : t('Test it with a small cube')}</button>
        <button type="button" className={s.close ? 'btn on' : 'btn'} aria-pressed={s.close} onClick={() => act('set', { key: 'slice_close', value: s.close ? 'off' : 'on' }).then(asked)}>{s.close ? t('Auto-check files that barely fit: on') : t('Auto-check files that barely fit: off')}</button>
      </div>
      <div className="dim gap">{t('Auto-check: when an estimate is too close to what is left on the loaded spool, {} works out the exact number in the background. Nothing is printed or changed.', s.name)}</div>
      {test && (test.problem ? <div className="warn gap" role="status">{tr(test.problem)}</div> : <div className="ok gap" role="status">{t('It works: {} and {} for a 40 mm cube. {}', grams(test.grams, 1), span(test.time), cost(test.took ?? 0, test.peak))}</div>)}
    </>}
    {s.exe && <div className="dim gap">{t('The app uses the settings that are chosen in {}, and runs it without its window: one file at a time, on one processor core, behind your other programs. A 3MF project for your printer keeps its own settings.', s.name)}</div>}
  </Panel>;
}

/** A plate that was put together here. */
function Own({ f, lay }: { f: FileRow; lay: () => void }) {
  const { act } = useApp(), [sure, setSure] = useState(false);
  useEffect(() => setSure(false), [f.path]);
  return <div className="gap">
    <div>{t('Parts on this plate: {}', f.set!.parts)}</div>
    {f.set!.wrong && <div className="warn">{tr(f.set!.wrong)}</div>}
    <button type="button" className="btn gap" onClick={lay}>{t('Change the plate...')}</button>
    {sure ? <div className="confirm gap" role="group" aria-label={t('Remove the plate')}><div>{t('The plate goes away, with its sliced file. Your models stay.')}</div><div className="picks"><button type="button" className="go" onClick={() => act('plate_remove', { path: f.path }, t('{} is removed', f.name))}>{t('Remove it')}</button><button type="button" className="btn" onClick={() => setSure(false)}>{t('Keep it')}</button></div></div>
      : <button type="button" className="btn gap" onClick={() => setSure(true)}>{t('Remove the plate')}</button>}
  </div>;
}

export function Preview({ f, projects, slicer, asked, beat, lay }: { f: FileRow; projects: Project[]; slicer: SlicerState; asked: () => void; beat: number; /** Opens the window for plates. */ lay: () => void }) {
  const key = `${keyOf(f)}|${f.changed}`;
  const [seen, setSeen] = useState<{ key: string; got?: Picture; bad?: string }>({ key });
  const [edited, setEdited] = useState(false), [bench, setBench] = useState(false);
  const view = useRef(VIEW), busy = useRef(false), want = useRef<number | null>(null), now = useRef(key), drag = useRef<[number, number] | null>(null);
  now.current = key;
  // One picture at a time: while one is drawn, only the last wish is kept.
  const draw = async (size: number) => {
    if (busy.current) { want.current = size; return; }
    busy.current = true;
    const mine = now.current;
    const color = getComputedStyle(document.documentElement).getPropertyValue('--main').trim() || getComputedStyle(document.body).getPropertyValue('--main').trim();
    try {
      const got = await call<Picture>('preview', { path: f.path, plate: f.plate, size, color, ...view.current });
      if (now.current === mine) setSeen({ key: mine, got });
    } catch (e) { if (now.current === mine) setSeen({ key: mine, bad: tr(String(e)) }); }
    busy.current = false;
    if (want.current != null) { const s = want.current; want.current = null; latest.current(s); }
  };
  const latest = useRef(draw);
  latest.current = draw;
  const drawn = useRef('');
  useEffect(() => { if (drawn.current !== key) { drawn.current = key; view.current = VIEW; latest.current(BIG); } }, [key]);
  const turn = (dx: number, dy: number, size: number) => {
    if (!got?.turns) return;
    view.current = { yaw: view.current.yaw + dx * 0.01, pitch: Math.max(-1.5, Math.min(1.5, view.current.pitch + dy * 0.01)) };
    draw(size);
  };
  const { got, bad } = seen.key === key ? seen : { got: undefined, bad: undefined };
  return <aside className="view" aria-label={t('Preview')}>
    <div {...fileMenu(f)} className={got?.turns ? 'stage turns' : 'stage'} tabIndex={got?.turns ? 0 : undefined} role={got?.turns ? 'application' : undefined} aria-label={got?.turns ? t('Model. Turn it with the arrow keys.') : undefined}
      onPointerDown={(e) => { drag.current = [e.clientX, e.clientY]; e.currentTarget.setPointerCapture(e.pointerId); }}
      onPointerMove={(e) => { const d = drag.current; if (d) { drag.current = [e.clientX, e.clientY]; turn(e.clientX - d[0], e.clientY - d[1], QUICK); } }}
      onPointerUp={() => { drag.current = null; if (got?.turns) draw(BIG); }} onPointerCancel={() => { drag.current = null; }}
      onDoubleClick={() => { if (got?.turns) { view.current = VIEW; draw(BIG); } }}
      onKeyDown={(e) => { const d = { ArrowLeft: [-20, 0], ArrowRight: [20, 0], ArrowUp: [0, -20], ArrowDown: [0, 20] }[e.key]; if (d) { e.preventDefault(); turn(d[0], d[1], BIG); } }}>
      {got?.picture ? <img src={got.picture} alt={t('Preview of {}', f.name)} draggable={false} /> : <span className="dim">{bad ?? (got ? t('This file has no picture in it.') : t('Opening the file...'))}</span>}
    </div>
    <div className="dim hint">{got?.turns ? t('Drag to turn it. Double-click to reset.') : got?.picture ? t('Picture saved by the slicer.') : ' '}</div>
    <h3 className="any" {...fileMenu(f)}>{f.name}</h3>
    <dl>
      <dt>{t('Needs')}</dt><dd className="fil">{f.need == null ? t('not known') : about(f, grams(f.need, f.need < 10 ? 1 : 0))}</dd>
      <dt>{t('Time')}</dt><dd>{f.time ? about(f, span(f.time)) : t('not known')}</dd>
      {f.box && <><dt>{t('Size')}</dt><dd>{t('{} mm', f.box.map((v) => Math.round(v * 10) / 10).join(' x '))}</dd></>}
      {f.material && <><dt>{t('Material')}</dt><dd>{f.material}</dd></>}
      {f.slicer && <><dt>{t('Slicer')}</dt><dd className="any">{f.slicer}</dd></>}
      <dt>{t('Last modified')}</dt><dd>{stamp(f.changed)}</dd>
      {f.added != null && <><dt>{t('Added')}</dt><dd>{stamp(f.added)}</dd></>}
    </dl>
    {f.about && f.fill && <div className="dim">{t('Estimated from the shape with {} walls, {}% infill and {} mm layers{}{}.', f.fill.walls, f.fill.infill, f.fill.layer, f.fill.supports ? t(', with supports') : '', f.own ? t(', as set in the file') : '')}</div>}
    {f.problem && <div className="warn">{tr(f.problem)}</div>}
    <PrintOn f={f} beat={beat} />
    <Plate f={f} slicer={slicer} asked={asked} />
    <Source f={f} slicer={slicer} asked={asked} />
    <Settings f={f} slicer={slicer} asked={asked} edited={setEdited} />
    {(f.ready || (f.slices && !!slicer.names)) && <button type="button" className="btn gap" disabled={edited} title={edited ? t('Slice with the new settings first.') : undefined} onClick={() => setBench(true)}>{f.slices ? t('Layers and all settings...') : t('Look at the layers...')}</button>}
    {bench && <Bench f={f} slicer={slicer} asked={asked} close={() => setBench(false)} />}
    {f.set ? <Own f={f} lay={lay} /> : canLie(f) && <button type="button" className="btn gap" onClick={lay}>{t('Several on one plate...')}</button>}
    <Print f={f} slicer={slicer} asked={asked} edited={edited} />
    <Open f={f} slicer={slicer} asked={asked} edited={edited} />
    <AddTo f={f} all={projects} />
  </aside>;
}

/** What to assume for files that carry no slicer settings, such as STL. */
export function Usual({ fill, save }: { fill: Fill; save: (f: Fill) => void }) {
  const [v, setV] = useState({ walls: String(fill.walls), infill: String(fill.infill), layer: String(fill.layer) });
  const read = (s: string) => parseFloat(s.replace(',', '.'));
  const next = { ...fill, walls: read(v.walls), infill: read(v.infill), layer: read(v.layer) };
  const same = next.walls === fill.walls && next.infill === fill.infill && next.layer === fill.layer;
  return <form className="row gap usual" onSubmit={(e) => { e.preventDefault(); save(next); }}>
    <span className="dim">{t('Estimate files without settings, such as STL, with')}</span>
    {([['walls', 'walls'], ['infill', t('% infill')], ['layer', t('mm layers')]] as const).map(([k, text]) => <label key={k}><input className="box" inputMode="decimal" value={v[k]} onChange={(e) => setV({ ...v, [k]: e.target.value })} />{text}</label>)}
    {!same && <button type="submit" className="btn">{t('Use these')}</button>}
  </form>;
}
