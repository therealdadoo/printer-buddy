import { useEffect, useRef, useState, type FormEvent } from 'react';
import { call, type Filament, type FileRow, type Opt, type Options, type Preset, type PrintCheck, type Printer, type SlicerState, type Target, type Tune, type TuneState } from './api';
import { stateClass, useApp } from './ctx';
import { grams, span } from './format';
import { Meter, Swatch, number, useChanged } from './parts';
import { t, tr } from './i18n';
import { Untested } from './beta';

const BRIMS: [string, string][] = [['auto_brim', t('Auto')], ['outer_only', t('On')], ['no_brim', t('Off')]];
const FIELDS = [['nozzle', t('Nozzle, °C')], ['bed', t('Bed, °C')], ['layer', t('Layer height, mm')], ['walls', t('Walls')], ['infill', t('Infill, %')], ['scale', t('Size, %')], ['turn', t('Turned on the plate, °')]] as const;
type Key = (typeof FIELDS)[number][0];

const COMMON = ['PLA', 'PETG', 'ABS', 'ASA', 'TPU', 'PC', 'PA'];
/** All filaments that the slicer has for this printer. */
export function useFilaments(on: boolean, printer: number | undefined, machine?: string) {
  const [list, setList] = useState<Filament[]>([]);
  useEffect(() => {
    if (!on || !machine) return;
    let live = true;
    call<Filament[]>('filaments', { printer }).then((l) => live && setList(l), () => {});
    return () => { live = false; };
  }, [on, printer, machine]);
  return list;
}

/** The filaments by material. `first` is what an empty choice means, where there is one. */
export function FilamentPicker({ list, value, first, label, onPick }: { list: Filament[]; value: string; first?: string; label: string; onPick: (name: string) => void }) {
  const rank = (m: string) => { const n = COMMON.indexOf(m); return n < 0 ? COMMON.length : n; };
  const kinds = [...new Set(list.filter((x) => !x.own).map((x) => x.material))].sort((a, b) => rank(a) - rank(b) || a.localeCompare(b));
  const own = list.filter((x) => x.own);
  const option = (x: Filament, more = '') => <option key={x.name} value={x.name}>{x.short}{more}</option>;
  return <select className="box" aria-label={label} value={value} onChange={(e) => onPick(e.target.value)}>
    {first != null && <option value="">{first}</option>}
    {value && !list.some((x) => x.name === value) && <option value={value}>{value.split(' @')[0]}</option>}
    {own.length > 0 && <optgroup label={t('Your own')}>{own.map((x) => option(x, `, ${x.material}`))}</optgroup>}
    {kinds.map((m) => <optgroup key={m} label={m}>{list.filter((x) => !x.own && x.material === m).map((x) => option(x))}</optgroup>)}
  </select>;
}

/** Settings that are kept for a file, over what the slicer uses. */
export const inUse = (s?: TuneState): Tune => ({ ...s?.usual.tune, ...Object.fromEntries(Object.entries(s?.set ?? {}).filter(([, v]) => v != null)) });

const sorted = (m: Record<string, string>) => Object.fromEntries(Object.entries(m).sort(([a], [b]) => (a < b ? -1 : 1)));
/** The same for the same settings, whatever their order. */
const flat = (x: Tune) => JSON.stringify(Object.entries({ ...x, more: sorted(x.more ?? {}) }).filter(([, v]) => v != null).sort(([a], [b]) => (a < b ? -1 : 1)));
const OF_FILAMENT = ['Filament', 'Cooling'];

/** Print settings for one file, without opening the slicer. `whole`: with every setting that the chosen slicer has. */
export function Settings({ f, slicer, asked, edited, whole = false }: { f: FileRow; slicer: SlicerState; asked: () => void; edited: (on: boolean) => void; whole?: boolean }) {
  const { act, printer: p } = useApp();
  const [open, setOpen] = useState(whole);
  const [got, setGot] = useState<{ path: string; state?: TuneState; saved?: string; bad?: string }>({ path: '' });
  const [text, setText] = useState<Partial<Record<Key, string>>>({});
  const [pick, setPick] = useState<Tune>({});
  // Changes to the other settings; nothing means back to the slicer's own.
  const [more, setMore] = useState<Record<string, string | null>>({});
  const [bad, setBad] = useState<string[]>([]);
  const names = slicer.names?.join('|');
  const filaments = useFilaments(open, p?.id, slicer.names?.[0]);
  // Only a shape without settings of its own can be made larger or smaller, or turned.
  const fields = FIELDS.filter(([k]) => (k !== 'scale' && k !== 'turn') || got.state?.usual.tune[k] != null);
  const was = useRef('');
  const fresh = (state: TuneState) => setGot({ path: f.path, state, saved: flat(inUse(state)) });
  useEffect(() => {
    if (!open || !f.slices || !names) { was.current = ''; return; }
    let on = true;
    // What was typed is still there when the page is shown again.
    const key = [p?.id, f.path, f.changed, f.tuned, names].join('|');
    if (was.current !== key) { setText({}); setPick({}); setMore({}); }
    was.current = key;
    call<TuneState>('tune', { printer: p?.id, path: f.path }).then((state) => { if (on) fresh(state); }, (e) => on && setGot({ path: f.path, bad: tr(String(e)) }));
    return () => { on = false; };
  }, [open, p?.id, f.path, f.changed, f.slices, f.tuned, names]);
  const s = got.path === f.path ? got.state : undefined;
  const now: Tune = { ...inUse(s), ...pick };
  const others = sorted(Object.fromEntries(Object.entries({ ...now.more, ...more }).filter((e): e is [string, string] => e[1] != null)));
  const next: Tune = { ...now, ...Object.fromEntries(FIELDS.filter(([k]) => text[k] != null).map(([k]) => [k, number(text[k]!)])), more: others };
  const missing = bad.length > 0 || FIELDS.some(([k]) => text[k] != null && next[k] == null);
  const changed = !!s && flat(next) !== got.saved;
  const waiting = open && (changed || missing);
  useEffect(() => { edited(waiting); return () => edited(false); }, [waiting, f.path]);
  const [options, setOptions] = useState<Options>();
  const filament = next.filament;
  useEffect(() => {
    if (!whole || !names || !s) return;
    let on = true;
    call<Options>('options', { printer: p?.id, path: f.path, filament }).then((o) => on && setOptions(o), (e) => on && setGot((g) => ({ ...g, bad: tr(String(e)) })));
    return () => { on = false; };
  }, [whole, p?.id, f.path, f.changed, got.saved, filament, names]);
  if (!f.slices || !names) return null;
  const save = async (tune: Tune, done: string) => {
    if ((await act('set_tune', { printer: p?.id, path: f.path, tune }, done)) === undefined) return;
    setText({}); setPick({}); setMore({}); asked();
    call<TuneState>('tune', { printer: p?.id, path: f.path }).then(fresh, () => {});
  };
  // Another filament brings its own temperatures. The other changes stay.
  const change = async (filament: string) => {
    const state = await act('tune', { printer: p?.id, path: f.path, filament }) as TuneState | undefined;
    if (!state) return;
    setText(({ nozzle: _, bed: __, ...rest }) => rest);
    // The user's other choices stay, but not what belonged to the old filament.
    setPick(({ nozzle: _, bed: __, ...rest }) => rest);
    setGot((g) => (g.path === f.path ? { ...g, state } : g));
    setMore((m) => Object.fromEntries(Object.entries(m).filter(([k]) => !OF_FILAMENT.includes(options?.list.find((o) => o.key === k)?.group ?? ''))));
  };
  const mark = (k: keyof Tune) => (s && next[k] !== s.usual.tune[k] ? 'fil' : '');
  // A preset holds what differs from the slicer; everything else goes back to it.
  const apply = async (x: Preset) => {
    const state = await act('tune', { printer: p?.id, path: f.path, filament: x.tune.filament ?? s?.filament }) as TuneState | undefined;
    if (!state) return;
    const { more: m, ...main } = x.tune;
    const size = { scale: now.scale, turn: now.turn };
    setGot((g) => (g.path === f.path ? { ...g, state } : g));
    setText({}); setPick({ ...state.usual.tune, ...size, ...Object.fromEntries(Object.entries(main).filter(([, v]) => v != null)) });
    setMore({ ...Object.fromEntries(Object.keys(state.set.more ?? {}).map((k) => [k, null])), ...m });
  };
  const count = Object.keys(now.more ?? {}).length;
  return <div className="gap">
    {!whole && <button type="button" className="btn" aria-expanded={open} onClick={() => setOpen(!open)}><span className="main" aria-hidden="true">{open ? '▾ ' : '▸ '}</span>{f.tuned ? t('Print settings: changed for this file') : t('Print settings')}</button>}
    {whole && s && <Presets key={f.path} f={f} slicer={slicer} edited={waiting} apply={apply} />}
    {open && got.path === f.path && got.bad && <div className="warn gap">{got.bad}</div>}
    {open && s && <form className="settings" onSubmit={(e: FormEvent) => { e.preventDefault(); save(next, t('{} gets {} with these settings', slicer.name, f.name)); }}>
      <label className={next.filament !== s.filament ? 'wide fil' : 'wide'}><span>{t('Filament')}</span><FilamentPicker label={t('Filament')} list={filaments} value={next.filament ?? ''} onPick={change} /></label>
      {fields.map(([k, label]) => <label key={k} className={mark(k)}><span>{label}</span><input className="box" inputMode="decimal" value={text[k] ?? String(now[k] ?? '')} onChange={(e) => setText({ ...text, [k]: e.target.value })} /></label>)}
      <div role="group" aria-label={t('Supports')}><span className={mark('supports')}>{t('Supports')}</span><span className="picks">{([[true, t('On')], [false, t('Off')]] as const).map(([v, name]) => <button type="button" key={name} className={next.supports === v ? 'btn on' : 'btn'} aria-pressed={next.supports === v} onClick={() => setPick({ ...pick, supports: v })}>{name}</button>)}</span></div>
      <div role="group" aria-label={t('Brim')}><span className={mark('brim')}>{t('Brim')}</span><span className="picks">{BRIMS.filter(([v]) => s.usual.brims.includes(v)).map(([v, name]) => <button type="button" key={name} className={next.brim === v ? 'btn on' : 'btn'} aria-pressed={next.brim === v} onClick={() => setPick({ ...pick, brim: v })}>{name}</button>)}</span></div>
      {whole ? <All list={options?.list} saved={now.more ?? {}} draft={more} change={setMore} wrong={setBad} /> : count > 0 && <div className="fil">{t('Other settings changed for this file: {}', count)}</div>}
      {whole && !!options?.idle && <div className="warn">{t('Settings made for another slicer: {}. {} does not know them, so they have no effect now.', options.idle, slicer.name)}</div>}
      {whole && options && !options.whole && <div className="dim">{t('{} did not list all of its settings, so only those of its profile are shown.', slicer.name)}</div>}
      <button type="submit" className="go" disabled={!changed || missing || !!f.slicing}>{t('Slice with these settings')}</button>
      {f.tuned && <button type="button" className="btn" disabled={!!f.slicing} onClick={() => save({}, t('{} uses the slicer\'s settings again', f.name))}>{t('Back to the slicer\'s settings')}</button>}
      <div className="dim">{t('For {} on the {}, nozzle from {} to {} °C. A filament also brings its flow, cooling and speed limits. These settings count for this file only. Your file and the settings in {} stay as they are.', s.usual.material ?? t('the filament'), s.usual.plate ?? t('plate'), s.usual.nozzle[0], s.usual.nozzle[1], slicer.name)}</div>
    </form>}
  </div>;
}

const shown = (o: Opt, v?: string | null) => (v == null ? '' : o.unit === '%' ? v.replace('%', '') : v);
/** Whether the slicer could take this. It has the last word. */
const good = (o: Opt, v: string) => o.switch || o.choices.length > 0 || (new RegExp(`^${o.signed ? '-?' : ''}\\d+${o.whole ? '' : '([.,]\\d+)?'}${o.percent || o.unit === '%' ? ' ?%?' : ''}$`).test(v.trim()));

/** Every setting of the chosen slicer, by what it is for. */
function All({ list, saved, draft, change, wrong }: { list?: Opt[]; saved: Record<string, string>; draft: Record<string, string | null>; change: (m: Record<string, string | null>) => void; wrong: (keys: string[]) => void }) {
  const [find, setFind] = useState(''), [open, setOpen] = useState<string[]>([]), [only, setOnly] = useState(false);
  const mine = (o: Opt) => (o.key in draft ? draft[o.key] : saved[o.key]);
  const off = (list ?? []).filter((o) => { const v = mine(o); return v != null && !good(o, v); }).map((o) => o.key).join('|');
  useEffect(() => { wrong(off ? off.split('|') : []); }, [off]);
  if (!list) return <div className="dim">{t('Reading the settings of the slicer...')}</div>;
  const words = find.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const hit = (o: Opt) => { const all = `${tr(o.group)} ${tr(o.label)} ${o.label} ${o.key}`.toLowerCase(); return words.every((w) => all.includes(w)) && (!only || mine(o) != null); };
  const groups = [...new Set(list.map((o) => o.group))], seen = list.filter(hit), changed = list.filter((o) => mine(o) != null).length;
  const set = (o: Opt, v: string | null) => {
    const { [o.key]: _, ...rest } = draft;
    // Back to what the slicer has: only worth a note if it was saved before.
    if (v != null && v === shown(o, o.value) && saved[o.key] == null) change(rest); else change(v == null && saved[o.key] == null ? rest : { ...rest, [o.key]: v });
  };
  return <div className="all-set" role="group" aria-label={t('All settings')}>
    <div className="row"><input className="box" type="search" value={find} aria-label={t('Search the settings')} placeholder={t('Search {} settings', list.length)} onChange={(e) => setFind(e.target.value)} />
      <button type="button" className={only ? 'btn on' : 'btn'} aria-pressed={only} disabled={!changed && !only} onClick={() => setOnly(!only)}>{t('Changed: {}', changed)}</button></div>
    {!seen.length && <div className="dim">{only ? t('Nothing is changed.') : t('No setting has this name.')}</div>}
    {groups.map((g) => {
      const some = seen.filter((o) => o.group === g), on = open.includes(g) || words.length > 0 || only;
      if (!some.length) return null;
      const n = some.filter((o) => mine(o) != null).length;
      return <section key={g}>
        <button type="button" className="head" aria-expanded={on} onClick={() => setOpen(open.includes(g) ? open.filter((x) => x !== g) : [...open, g])}><span><span className="main" aria-hidden="true">{on ? '▾ ' : '▸ '}</span>{tr(g)}</span><span className={n ? 'fil' : 'dim'}>{n ? t('{} of {} changed', n, list.filter((o) => o.group === g).length) : some.length}</span></button>
        {on && some.map((o) => {
          const v = mine(o), label = tr(o.label), now = v ?? o.value;
          return <div className={v != null ? 'opt fil' : 'opt'} key={o.key} title={o.key}>
            <label htmlFor={`o-${o.key}`}>{label}</label>
            {o.switch ? <select id={`o-${o.key}`} className="box" value={now ?? ''} onChange={(e) => set(o, e.target.value)}>{o.value == null && <option value="" disabled>{t('as the printer')}</option>}<option value="1">{t('On')}</option><option value="0">{t('Off')}</option></select>
              : o.choices.length ? <select id={`o-${o.key}`} className="box" value={now ?? ''} onChange={(e) => set(o, e.target.value)}>{now != null && !o.choices.some((c) => c[0] === now) && <option value={now}>{now}</option>}{o.choices.map(([k, name]) => <option key={k} value={k}>{tr(name)}</option>)}</select>
              : <span className="num"><input id={`o-${o.key}`} className="box" inputMode="decimal" aria-invalid={v != null && !good(o, v)} value={shown(o, now)} placeholder={o.value == null ? t('as the printer') : undefined} onChange={(e) => set(o, e.target.value)} /><span className="dim">{unit(o)}</span></span>}
            {v != null ? <button type="button" className="back" aria-label={t('{}: back to {}', label, o.value == null ? t('the printer\'s value') : named(o, o.value))} title={t('Back to {}', o.value == null ? t('the printer\'s value') : named(o, o.value))} onClick={() => set(o, null)}>↺</button> : <span />}
            {v != null && !good(o, v) && <div className="bad">{o.whole ? t('Give a whole number here.') : t('Give a number here.')}</div>}
          </div>;
        })}
      </section>;
    })}
  </div>;
}
const unit = (o: Opt) => { const u = o.unit === 'layers' ? t('layers') : o.unit; return o.percent ? t('{} or %', u) : u; };
const named = (o: Opt, v: string) => (o.switch ? (v === '1' ? t('On') : t('Off')) : tr(o.choices.find((c) => c[0] === v)?.[1] ?? v));

/** Settings under a name, for other files. */
function Presets({ f, slicer, edited, apply }: { f: FileRow; slicer: SlicerState; edited: boolean; apply: (x: Preset) => void }) {
  const { act, printer: p } = useApp();
  const [list, setList] = useState<Preset[]>([]), [pick, setPick] = useState(''), [name, setName] = useState<string | null>(null);
  const load = () => { call<Preset[]>('presets', { printer: p?.id }).then(setList, () => {}); };
  useEffect(load, [p?.id, slicer.make]);
  const one = list.find((x) => x.name === pick);
  const run = async (what: string, n: string, done: string) => { if ((await act(what, { printer: p?.id, path: f.path, name: n }, done)) === undefined) return; setName(null); setPick(what === 'save_preset' ? n : ''); load(); };
  return <div className="presets">
    {list.length > 0 && <div className="row"><select className="box" aria-label={t('Preset')} value={pick} onChange={(e) => { setPick(e.target.value); const x = list.find((y) => y.name === e.target.value); if (x) apply(x); }}><option value="">{t('Choose a preset...')}</option>{list.map((x) => <option key={x.name}>{x.name}</option>)}</select>
      {one && <button type="button" className="btn" onClick={() => run('remove_preset', one.name, t('The preset {} is removed', one.name))}>{t('Remove this preset')}</button>}</div>}
    {name == null ? <button type="button" className="btn" disabled={edited || !f.tuned} title={edited || !f.tuned ? t('Change settings and slice first. Then they can be saved under a name.') : undefined} onClick={() => setName('')}>{t('Save as a preset...')}</button>
      : <form className="row" onSubmit={(e) => { e.preventDefault(); if (name.trim()) run('save_preset', name.trim(), t('Saved as the preset {}', name.trim())); }}><input className="box" autoFocus maxLength={60} aria-label={t('Name of the preset')} placeholder={t('Name of the preset')} value={name} onChange={(e) => setName(e.target.value)} /><button type="submit" className="btn" disabled={!name.trim()}>{t('Save')}</button><button type="button" className="btn" onClick={() => setName(null)}>{t('Cancel')}</button></form>}
  </div>;
}

/** Opens the slicer's own window. What is saved there comes back by itself. */
export function Open({ f, slicer, asked, edited }: { f: FileRow; slicer: SlicerState; asked: () => void; edited: boolean }) {
  const { act, printer: p } = useApp();
  const [busy, setBusy] = useState(false), [note, setNote] = useState(''), [sure, setSure] = useState(false);
  useChanged(`${f.path}|${p?.id}`, () => { setNote(''); setSure(false); });
  if (!slicer.exe || edited) return null;
  const go = async () => {
    setBusy(true); setNote('');
    const r = await act<string | null>('open_slicer', { printer: p?.id, path: f.path }, t('{} opens {}', slicer.name, f.name));
    if (r) setNote(tr(r));
    setBusy(false); asked();
  };
  const l = f.linked;
  return <div className="gap">
    <button type="button" className="btn" disabled={busy} onClick={go}>{busy ? t('Opening {}...', slicer.name) : t('Open in {}', slicer.name)}</button>
    {note && <div className="warn gap">{note}</div>}
    {f.slices && (!l ? <div className="dim gap">{t('It opens with the settings above. When you save there with Ctrl+S, this file is sliced again here.')}</div>
      : <div className="dim gap"><span className="ok">{t('In step with {}.', slicer.name)}</span>{' '}{t('Save there with Ctrl+S, and the settings and numbers here follow. Changes that you make here go along when you open it again.{}', l.project ? ' ' + t('The slicer works on a project that Printer Buddy keeps, so your own file stays as it is.') : '')}</div>)}
    {l?.project && <>
      {l.moved && <div className="warn gap">{t('Your own file has changed since the project was made. The project still has the old shape.')}</div>}
      {!sure ? <button type="button" className="btn gap" onClick={() => setSure(true)}>{t('Go back to my own file...')}</button>
        : <div className="confirm gap" role="group" aria-label={t('Go back to my own file')}><div>{t('What you saved in the slicer for this file, and your settings for it, no longer count here.')}</div>
          <div className="row gap"><button type="button" className="btn" onClick={() => { setSure(false); act('use_original', { printer: p?.id, path: f.path }, t('{} is used as it is again', f.name)).then(() => setTimeout(asked, 500)); }}>{t('Go back')}</button><button type="button" className="btn" onClick={() => setSure(false)}>{t('Cancel')}</button></div></div>}
    </>}
  </div>;
}

const TONE: Record<string, string> = { fits: 'ok', tight: 'warn', change: 'bad', unknown: 'warn', none: 'dim' };
export const toneOf = (f: FileRow) => (f.label.startsWith('Sliced for') ? 'warn' : f.trouble ? (f.trouble.turn != null ? 'warn' : 'bad') : TONE[f.level]);

const mm = (v: number[]) => v.map((x) => Math.round(x * 10) / 10).join(' x ');
/** A print that does not fit on the plate, and what helps. */
export function Plate({ f, slicer, asked }: { f: FileRow; slicer: SlicerState; asked: () => void }) {
  const { act, snap, printer: p, pick } = useApp();
  const [busy, setBusy] = useState(false);
  const x = f.trouble;
  if (!x || !p) return null;
  const can = f.resizes && !!slicer.names, off = busy || !!f.slicing;
  // Over what is already set for this file.
  const change = async (by: (now: Tune) => Tune, done: string) => {
    setBusy(true);
    const s = await act<TuneState>('tune', { printer: p.id, path: f.path });
    if (s) { const now = inUse(s); await act('set_tune', { printer: p.id, path: f.path, tune: { ...now, ...by(now) } }, done); asked(); }
    setBusy(false);
  };
  const others = snap.printers.filter((y) => x.others.includes(y.id));
  return <div className="confirm gap" role="group" aria-label={t('Room on the plate')}>
    <strong className={toneOf(f)}>{x.beside ? t('Prints beside the plate of {}', p.name) : x.turn != null ? t('Fits on {} only when turned', p.name) : t('Too large for {}', p.name)}</strong>
    <div>{t('It is {} mm. There is room for {} mm.', mm(x.size), mm(x.room))}</div>
    {x.beside && <div>{t('It was sliced for a printer with another plate. Slice the model for this printer.')}</div>}
    {x.turn != null && (can ? <button type="button" className="go" disabled={off} onClick={() => change((n) => ({ turn: ((n.turn ?? 0) + x.turn!) % 360 }), t('{} is turned by {}° and sliced', f.name, x.turn))}>{t('Turn it by {}° and slice', x.turn)}</button>
      : <div>{t('Turned by {}° on the plate it fits as it is. Turn it in the slicer.', x.turn)}</div>)}
    {x.lay && <div>{t('Only its height is too much: laid on its side it fits. Lay it down in the slicer.')}</div>}
    {others.map((y) => <button type="button" key={y.id} className={x.turn == null ? 'go' : 'btn'} onClick={() => pick(y.id)}>{t('Print it on {}, where it fits', y.name)}</button>)}
    {!x.beside && x.scale < 100 && (can ? <button type="button" className="btn" disabled={off} onClick={() => change((n) => ({ scale: Math.floor((n.scale ?? 100) * x.scale) / 100 }), t('{} is made smaller and sliced', f.name))}>{t('Make it smaller, {}% of this size, and slice', x.scale)}</button>
      : <div>{t('At {}% of this size it fits. Make it smaller in the slicer.', x.scale)}</div>)}
    {!others.length && snap.printers.length > 1 && !x.beside && <div className="dim">{t('The app knows of no other printer of yours with room for it at this size.')}</div>}
  </div>;
}
/** Which printer the file is sliced for and sent to, with what speaks for and against each one. */
export function PrintOn({ f, beat }: { f: FileRow; beat: number }) {
  const { snap, printer: p, pick } = useApp();
  const [rows, setRows] = useState<Target[]>([]);
  const several = snap.printers.length > 1;
  // Asked again when the files, a spool or the state of a printer changes.
  const state = several ? [snap.files_state, beat, f.path, f.plate, ...snap.printers.map((x) => [x.id, x.state, x.spool, x.free?.toFixed(0), x.sending?.step, x.sending?.problem])].join('|') : '';
  useEffect(() => {
    if (!state) return;
    let on = true;
    call<Target[]>('targets', { path: f.path, plate: f.plate }).then((v) => on && setRows(v), () => {});
    return () => { on = false; };
  }, [state]);
  if (!several) return null;
  return <div className="gap printon" role="radiogroup" aria-label={t('Print on')}>
    <h4>{t('Print on')}</h4>
    {snap.printers.map((x) => {
      const s = snap.spools.find((y) => y.id === x.spool), r = rows.find((y) => y.id === x.id && y.path === f.path && y.plate === f.plate), me = x.id === p?.id;
      return <button type="button" role="radio" key={x.id} className={me ? 'choice on' : 'choice'} aria-checked={me} title={r?.busy ? tr(r.busy) : undefined} onClick={() => pick(x.id)}>
        <span><strong className="any"><span aria-hidden="true">{me ? '◉ ' : '○ '}</span>{x.name}</strong><span className={stateClass(x)}>{x.sending && !x.sending.problem ? t('getting a file') : tr(x.state)}{x.job ? ` ${Math.round(x.job.progress)}%` : ''}</span></span>
        <span><span className="any">{s ? <><Swatch color={s.color} />{s.name}{x.free != null ? `, ${grams(x.free)}` : ''}</> : <span className="dim">{t('no spool')}</span>}</span>{r && (s || r.level !== 'none' || r.trouble || r.label.startsWith('Sliced for')) && <span className={toneOf(r)}>{tr(r.label)}</span>}</span>
      </button>;
    })}
  </div>;
}

let answered: object | null = null;
/** The last look before a print, and the button that starts it. */
export function Print({ f, slicer, asked, edited }: { f: FileRow; slicer: SlicerState; asked: () => void; edited: boolean }) {
  const { act, printer: p, aim } = useApp();
  const [open, setOpen] = useState('');
  const key = `${f.path}|${f.plate}|${p?.id}`;
  // Asked for in the menu of a file. Once only: this preview is made anew when another page was shown in between.
  useEffect(() => { if (aim?.print && answered !== aim && aim.path === f.path && aim.plate === f.plate) { answered = aim; setOpen(key); setTimeout(() => document.querySelector('.view .confirm')?.scrollIntoView({ block: 'center' }), 400); } }, [aim, key]);
  if (!p) return null;
  if (p.sending) return <Sent p={p} />;
  // What is on the screen must be what is printed.
  if (edited) return <div className="dim gap">{t('Slice with the new settings before you print.')}</div>;
  if (!f.ready) {
    if (!f.slices || f.slicing || !slicer.names || f.sliced !== 'yes') return null;
    if ((f.exact?.plates ?? 0) > 1) return <div className="dim gap">{t('This project has {} plates. Print it from the slicer.', f.exact!.plates)}</div>;
    return <button type="button" className="go gap" onClick={() => act('slice', { printer: p.id, path: f.path }, t('{} gets {}', slicer.name, f.name)).then(asked)}>{t('Slice again to print')}</button>;
  }
  if (open !== key) return <button type="button" className="go gap" onClick={() => setOpen(key)}>{t('Print on {}...', p.name)}</button>;
  return <Confirm key={key} f={f} p={p} close={() => setOpen('')} />;
}

function Confirm({ f, p, close }: { f: FileRow; p: Printer; close: () => void }) {
  const { act, snap } = useApp();
  const [got, setGot] = useState<{ c?: PrintCheck; bad?: string }>({});
  const [clear, setClear] = useState(false), [level, setLevel] = useState(true), [video, setVideo] = useState(false), [side, setSide] = useState<boolean | null>(null);
  const [busy, setBusy] = useState(false);
  // Looked at again while it is open: the printer or the spool may change.
  const beat = Math.floor(snap.now / 3000);
  useEffect(() => { let on = true; call<PrintCheck>('print_check', { printer: p.id, path: f.path, plate: f.plate }).then((c) => on && setGot({ c }), (e) => on && setGot({ bad: tr(String(e)) })); return () => { on = false; }; }, [p.id, f.path, f.plate, beat, f.slicing]);
  const { c, bad } = got;
  const smooth = side ?? c?.smooth ?? false;
  const start = async () => {
    setBusy(true);
    await act('print', { printer: p.id, path: f.path, plate: f.plate, ticket: c!.ticket, clear, level, timelapse: video, smooth, short: c!.short }, t('{} is on its way to {}', f.name, p.name));
    setBusy(false);
  };
  const l = c?.label;
  return <div className="confirm gap" role="group" aria-label={t('Print on {}', p.name)}>
    <strong>{t('Print on {}', p.name)}</strong>
    <Untested p={p} />
    {bad && <div className="warn">{bad}</div>}
    {!c && !bad && <div className="dim">{t('Checking the file and the printer...')}</div>}
    {c && l && <>
      <dl>
        <dt>{t('Needs')}</dt><dd className="fil">{c.need == null ? t('not known') : grams(c.need, c.need < 10 ? 1 : 0)}{c.after != null && c.after >= 0 ? t(', leaves {}', grams(c.after)) : ''}</dd>
        <dt>{t('Time')}</dt><dd>{span(c.time)}</dd>
        <dt>{t('Heat')}</dt><dd>{t('{} °C nozzle, {} °C bed', l.nozzle ?? '?', l.bed ?? '?')}</dd>
        <dt>{t('Set for')}</dt><dd>{[c.material, l.plate, l.diameter && t('{} mm nozzle', l.diameter)].filter(Boolean).join(', ')}</dd>
        {l.supports != null && <><dt>{t('Supports')}</dt><dd>{l.supports ? t('on') : t('off')}</dd></>}
      </dl>
      {c.problems.map((x) => <div key={x} className="bad">{tr(x)}</div>)}
      {c.warnings.map((x) => <div key={x} className="warn">{tr(x)}</div>)}
      {!c.problems.length && <>
        {/* On other printers the file's own start code decides this. */}
        {p.kind === 'cc2' && <><div role="group" aria-label={t('Side of the plate')} className="picks"><button type="button" className={!smooth ? 'btn on' : 'btn'} aria-pressed={!smooth} onClick={() => setSide(false)}>{t('Side A, textured')}</button><button type="button" className={smooth ? 'btn on' : 'btn'} aria-pressed={smooth} onClick={() => setSide(true)}>{t('Side B, smooth')}</button></div>
        <label className="tick"><input type="checkbox" checked={level} onChange={(e) => setLevel(e.target.checked)} />{t('Level the bed first (about 3 min)')}</label>
        <label className="tick"><input type="checkbox" checked={video} onChange={(e) => setVideo(e.target.checked)} />{t('Record a time-lapse')}</label></>}
        <label className="tick"><input type="checkbox" checked={clear} onChange={(e) => setClear(e.target.checked)} />{p.kind === 'cc2' ? t('The bed is empty and clean, and this side of the plate is up') : t('The bed is empty and clean, and the right plate is on it')}</label>
        <button type="button" className="go" disabled={!clear || busy} onClick={start}>{c.short ? t('Print anyway') : t('Start printing')}</button>
      </>}
    </>}
    <button type="button" className="btn" onClick={close}>{t('Cancel')}</button>
  </div>;
}

export const STEP = { sending: t('Sending'), checking: t('The printer checks'), starting: t('Starting') };
/** A file on its way to the printer, or why it did not get there. */
export function Sent({ p }: { p: Printer }) {
  const { act } = useApp();
  const s = p.sending;
  if (!s) return null;
  return <div className="confirm gap" role="status">
    {s.problem ? <><strong className="bad">{t('{} was not started', s.name)}</strong><div className="warn">{tr(s.problem)}</div><button type="button" className="btn" onClick={() => act('print_cancel', { printer: p.id })}>{t('Close this message')}</button></>
      : <><strong>{STEP[s.step]} {s.name}</strong><Meter part={s.part} cls="main" /><div className="dim">{t('{}% on {}', Math.round(s.part * 100), p.name)}</div>
        {s.step !== 'starting' && <button type="button" className="btn" onClick={() => act('print_cancel', { printer: p.id }, t('Sending is being cancelled'))}>{t('Cancel')}</button>}</>}
  </div>;
}
