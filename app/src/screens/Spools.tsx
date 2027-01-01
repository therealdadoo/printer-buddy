import { Fragment, useEffect, useRef, useState } from 'react';
import { call, type LedgerLine, type Spool, type Stock } from '../api';
import { useApp } from '../ctx';
import { grams, signed, when } from '../format';
import { Key, Meter, Panel, Swatch, number } from '../parts';
import { MeasureForm, EditForm, SpoolForm, WeighForm } from '../spools';
import { spoolMenu } from '../menu';
import { useKept } from './Files';
import { t, tr } from '../i18n';

export function Spools() {
  const { snap, spool: s, pickSpool, setWeighing, ledger, setLedger } = useApp();
  const [open, setOpen] = useKept<string[]>('spools', []);
  const list = useRef<HTMLDivElement>(null), book = useRef<HTMLDivElement>(null);
  const [adding, setAdding] = useState(false);
  const [gone, setGone] = useState(false);
  const there = snap.stock.filter((g) => g.there), used = snap.spools.filter((x) => x.finished);
  const low = there.filter((g) => g.level === 'low'), total = there.reduce((a, g) => a + g.left, 0), unknown = there.reduce((a, g) => a + g.unknown, 0), count = there.reduce((a, g) => a + g.there, 0);
  const flip = (g: Stock) => setOpen(open.includes(g.key) ? open.filter((k) => k !== g.key) : [...open, g.key]);
  // The arrow keys can choose a spool in a closed group; then it opens.
  const seen = useRef(s?.id);
  useEffect(() => {
    if (!s || seen.current === s.id) return;
    seen.current = s.id;
    const g = there.find((x) => x.there > 1 && x.spools.includes(s.id));
    if (g && !s.finished && !open.includes(g.key)) setOpen([...open, g.key]);
    // Below a long list the ledger would open unseen.
    const b = book.current;
    if (b && b.getBoundingClientRect().top > window.innerHeight - 260) b.scrollIntoView({ block: 'start' });
  }, [s?.id]);
  const back = () => { setLedger(false); setWeighing(false); const b = list.current?.querySelector<HTMLElement>('tr.on button') ?? list.current; b?.focus({ preventScroll: true }); b?.scrollIntoView({ block: 'nearest' }); };
  const places = (g: Stock) => { const on = of(g).filter((x) => x.printer != null), n = g.there - on.length; return [...on.map((x) => t('on {}', snap.printers.find((p) => p.id === x.printer)?.name)), n && t('{} on the shelf', n)].filter(Boolean).join(', '); };
  const row = (x: Spool, g: Stock, inner: boolean) => {
    const b = x.balance, on = snap.printers.find((p) => p.id === x.printer);
    return <tr key={x.id} {...spoolMenu(x.id)} className={x.id === s?.id ? 'on' : ''}>
      <th scope="row"><button type="button" aria-pressed={x.id === s?.id} style={inner ? { paddingLeft: 46 } : undefined} onClick={() => pickSpool(x.id)}>{!inner && <Swatch color={x.color} />}{x.name}</button></th>
      <td className={g.level === 'low' && !x.finished ? 'warn' : 'fil'} aria-hidden="true">{b.left != null && <Meter part={b.left / x.nominal} cls="" />}</td>
      <td className="n">{b.left == null ? t('unknown') : `${b.left.toFixed(0)} ± ${b.err.toFixed(0)}`}</td>
      <td className={x.finished ? 'dim' : ''}>{x.finished ? t('Used up') : on ? t('On {}', on.name) : b.left == null ? t('On the shelf, amount not known') : t('On the shelf')}</td>
      <td>{!inner && !x.finished && <Level g={g} />}</td>
    </tr>;
  };
  const of = (g: Stock) => snap.spools.filter((x) => !x.finished && g.spools.includes(x.id));
  return <>
    <Panel title={t('Your spools')} tone="cfil">
      {snap.spools.length > 0 && <div className="stock">
        <div><strong className="fil">{count === 1 ? t('1 spool') : t('{} spools', count)}, {total >= 1000 ? t('{} kg', (total / 1000).toFixed(2)) : grams(total)}</strong> {unknown > 0 ? t('of filament, without {} whose amount is not known.', unknown) : t('of filament.')} {low.length ? <strong className="warn">{t('Low: {}.', low.map((g) => g.name).join(', '))}</strong> : t('Nothing is low.')}</div>
        <Usual />
      </div>}
      {snap.spools.length ? <div className="scroll gap" ref={list}><table className="t" style={{ minWidth: 860 }}>
        <thead><tr><th scope="col">{t('Spool')}</th><th scope="col" style={{ width: 200 }}>{t('Amount left')}</th><th scope="col" className="n">{t('Grams')}</th><th scope="col">{t('Where')}</th><th scope="col">{t('Stock')}</th></tr></thead>
        <tbody>{there.map((g) => g.there === 1 ? row(of(g)[0], g, false) : <Fragment key={g.key}>
          <tr className={`kind ${s && !open.includes(g.key) && g.spools.includes(s.id) && !s.finished ? 'on' : ''}`}><th scope="row"><button type="button" aria-expanded={open.includes(g.key)} onClick={() => flip(g)}><span className="fold" aria-hidden="true">{open.includes(g.key) ? '▾' : '▸'}</span><Swatch color={g.color} />{g.name}</button></th><td className="dim">{t('{} spools together', g.there)}</td><td className="n">{g.unknown === g.there ? t('unknown') : `${g.left.toFixed(0)} ± ${g.err.toFixed(0)}`}</td><td className="dim">{places(g)}{g.unknown > 0 && t(', {} not known', g.unknown)}</td><td><Level g={g} /></td></tr>
          {open.includes(g.key) && of(g).map((x) => row(x, g, true))}
        </Fragment>)}
          {(gone || used.length < 4 ? used : used.filter((x) => x.id === s?.id)).map((x) => row(x, snap.stock.find((g) => g.spools.includes(x.id))!, false))}</tbody></table></div> : <div>{t('No spools yet. Add the one that is on your printer first, then the others on your shelf.')}</div>}
      {adding ? <div className="gap"><SpoolForm onDone={(id, find) => { setAdding(false); if (id) { seen.current = id; pickSpool(id); if (find) setWeighing(true); } }} /></div>
        : <div className="row gap"><button type="button" className="go" onClick={() => setAdding(true)}>{t('Add a spool')}</button>{used.length > 3 && <button type="button" className="btn" onClick={() => setGone(!gone)}>{gone ? t('Hide {} used up', used.length) : t('Show {} used up', used.length)}</button>}</div>}
    </Panel>
    {s && ledger && <div className="book" ref={book}><Detail key={s.id} s={s} back={back} /></div>}
  </>;
}

const Level = ({ g }: { g: Stock }) => g.level === 'low' ? <strong className="warn">{t('Low, below {}', grams(g.low))}</strong> : g.low === 0 ? <span className="dim">{t('no warning')}</span> : <span className="dim">{g.own ? t('warns below {}', grams(g.low)) : g.unknown ? '' : t('enough')}</span>;

/** The line for every filament without one of its own. */
function Usual() {
  const { snap, act } = useApp();
  const [v, setV] = useState(String(snap.low));
  return <form className="row" onSubmit={(e) => { e.preventDefault(); act('set', { key: 'low', value: String(number(v) ?? '') }, number(v) === 0 ? t('No warnings for low filament') : t('You are warned below {} g of a filament', v)); }}>
    <label className="row" style={{ gap: 10 }}>{t('Warn me below, g')}<input className="box" style={{ width: 90 }} inputMode="decimal" value={v} onChange={(e) => setV(e.target.value)} /></label>
    {number(v) !== snap.low && <button type="submit" className="go">{t('Save')}</button>}
  </form>;
}

const TONE: Record<LedgerLine['kind'], string> = { open: 'ok', weigh: 'main', measure: 'main', empty: 'bad', use: 'fil', live: 'fil' };

function Detail({ s, back }: { s: Spool; back: () => void }) {
  const { snap, act, weighing, setWeighing } = useApp();
  const [led, setLed] = useState<{ lines: LedgerLine[]; factor: number; learned: boolean } | null>(null);
  const [mode, setMode] = useState<'' | 'reel' | 'edit' | 'finish' | 'measure' | 'low' | 'load'>('');
  const [reel, setReel] = useState('');
  const g = snap.stock.find((x) => x.spools.includes(s.id))!;
  const [low, setLow] = useState(String(g.low));
  useEffect(() => { let on = true; call<typeof led>('ledger', { spool: s.id }).then((v) => on && setLed(v), () => {}); return () => { on = false; }; }, [s.id, snap.now]);
  const done = (r: unknown) => { if (r !== undefined) setMode(''); };
  const off = led?.learned ? (led.factor - 1) * 100 : 0;
  const cancel = <button type="button" className="btn" onClick={() => setMode('')}>{t('Cancel')}</button>;
  const line = (v: number | null) => act('set_low', { spool: s.id, low: v }, v === 0 ? t('No warning for {}', g.name) : t('You are warned below {} of {}', grams(v ?? snap.low), g.name)).then(done);
  useEffect(() => { const f = (e: KeyboardEvent) => { if (e.key === 'Escape') setMode(''); }; window.addEventListener('keydown', f); return () => window.removeEventListener('keydown', f); }, []);
  const busy = weighing || mode !== '';
  return <Panel title={t('Ledger: {}', s.name)}>
    {busy && <button type="button" className="btn" style={{ marginBottom: 12 }} onClick={() => { setMode(''); setWeighing(false); }}>{'← '}{t('Back to the ledger')}</button>}
    {weighing ? <WeighForm spool={s} onDone={() => setWeighing(false)} onMeasure={() => { setWeighing(false); setMode('measure'); }} />
      : mode === 'measure' ? <MeasureForm spool={s} onDone={() => setMode('')} />
      : mode === 'reel' ? <form className="tile" onSubmit={(e) => { e.preventDefault(); act<number>('set_reel', { spool: s.id, reel: number(reel) }, (n) => n === 1 ? t('Reel weight saved; earlier weigh-ins follow it, also those of 1 other spool with this kind of reel') : n ? t('Reel weight saved; earlier weigh-ins follow it, also those of {} other spools with this kind of reel', n) : t('Reel weight saved; earlier weigh-ins follow it')).then(done); }}><div className="row"><label>{t('Empty reel, g')}<input className="box" inputMode="decimal" autoFocus value={reel} onChange={(e) => setReel(e.target.value)} /></label><button type="submit" className="go">{t('Save')}</button>{cancel}</div><div className="dim gap">{t('Enter what the empty reel weighs on your scale. {}', s.reel_kind != null && t('Your other spools with a reel of the kind "{}" follow it.', tr(snap.reels.find((r) => r.id === s.reel_kind)?.name ?? '')))}</div></form>
      : mode === 'load' ? <div className="tile" role="group" aria-label={t('Which printer is {} on?', s.name)}><div>{t('Which printer is {} on?', s.name)}</div><div className="row gap">{snap.printers.map((p) => { const other = snap.spools.find((x) => x.id === p.spool); return <button type="button" key={p.id} className={p.id === s.printer ? 'btn on' : 'btn'} aria-pressed={p.id === s.printer} disabled={p.id === s.printer} onClick={() => act('load', { printer: p.id, spool: s.id, from: 'now' }, t('{} is now on {}', s.name, p.name)).then(done)}>{p.name}<span className="dim" style={{ display: 'block' }}>{p.id === s.printer ? t('it is there now') : other ? t('instead of {}', other.name) : t('no spool')}</span></button>; })}{s.printer != null && <button type="button" className="btn" onClick={() => act('load', { printer: s.printer, spool: null, from: 'now' }, t('{} is on the shelf', s.name)).then(done)}>{t('On none, back to the shelf')}</button>}{cancel}</div><div className="dim gap">{t('From now on, what that printer uses is taken from this spool. If a print is running there, its filament so far stays with the spool before.')}</div></div>
      : mode === 'edit' ? <EditForm spool={s} group={g} onDone={() => setMode('')} />
      : mode === 'low' ? <form className="tile" onSubmit={(e) => { e.preventDefault(); line(number(low) ?? -1); }}><div className="row"><label>{t('Warn me below, g')}<input className="box" inputMode="decimal" autoFocus value={low} onChange={(e) => setLow(e.target.value)} /></label><button type="submit" className="go">{t('Save')}</button>{g.own && <button type="button" className="btn" onClick={() => line(null)}>{t('Use the usual {}', grams(snap.low))}</button>}{cancel}</div><div className="dim gap">{t('This counts for all spools of {} together, so a nearly empty spool is no reason to buy more while a full one is on the shelf. 0 means no warning.', g.name)}</div></form>
      : mode === 'finish' ? <div className="tile row" role="alertdialog" aria-label={t('Mark as empty')}><span>{t('Mark {} as used up? A later weigh-in brings it back.', s.name)}</span><button type="button" className="stop" onClick={() => act('finish_spool', { spool: s.id }, t('{} is used up', s.name)).then(done)}>{t('Mark as empty')}</button><button type="button" className="btn" autoFocus onClick={() => setMode('')}>{t('Cancel')}</button></div>
      : <div className="row"><button type="button" className="btn" onClick={back}>{'← '}{t('Back to all spools')}</button><button type="button" className="btn" onClick={() => setWeighing(true)}>{t('Weigh in')}<Key k="w" /></button>{!s.finished && snap.printers.length > 0 && <button type="button" className="btn" onClick={() => setMode('load')}>{s.printer != null ? t('On {}', snap.printers.find((p) => p.id === s.printer)?.name) : t('Put it on a printer')}</button>}<button type="button" className="btn" onClick={() => setMode('measure')}>{t('Measure with a caliper')}</button><button type="button" className="btn" onClick={() => setMode('reel')}>{t('Empty reel: {}', s.reel == null ? t('not known') : `${grams(s.reel)}${s.reel_err >= 1 ? ` ± ${s.reel_err.toFixed(0)}` : ''}`)}</button><button type="button" className="btn" onClick={() => setMode('low')}>{t('Warning: {}', g.low === 0 ? t('off') : t('below {}', grams(g.low)))}</button><button type="button" className="btn" onClick={() => setMode('edit')}>{t('Edit')}</button>{!s.finished && <button type="button" className="btn" onClick={() => setMode('finish')}>{t('Mark as empty')}</button>}</div>}
    {mode !== 'edit' && <dl className="label">{([[t('Type'), [s.brand, s.variant || s.material].filter(Boolean).join(' ')], [t('Manufacturer'), s.maker], [t('Diameter'), t('{} mm', s.diameter)], [t('Print temperature'), s.nozzle && `${s.nozzle} °C`], [t('Plate temperature'), s.bed && `${s.bed} °C`], [t('Batch number'), s.batch]] as const).filter(([, v]) => v).map(([k, v]) => <div key={k}><dt>{k}</dt><dd>{v}</dd></div>)}</dl>}
    <div className="dim gap">{led?.learned ? off >= 0 ? t('Learned from your scale: this spool uses {}% more than counted, and the app corrects for it.', off.toFixed(1)) : t('Learned from your scale: this spool uses {}% less than counted, and the app corrects for it.', (-off).toFixed(1)) : t('After two weigh-ins with at least 100 g printed between them, the app learns how far the count is off and corrects it.')}</div>
    <div className="scroll gap"><table className="t" style={{ minWidth: 620 }}>
      <thead><tr><th scope="col">{t('When')}</th><th scope="col">{t('What')}</th><th scope="col" className="n">{t('Difference')}</th><th scope="col" className="n">{t('Left')}</th></tr></thead>
      <tbody>{led?.lines.map((l, i) => <tr key={i}><td className="dim" style={{ whiteSpace: 'nowrap' }}>{l.kind === 'live' ? t('now') : when(l.t)}</td><td className="any">{tr(l.text)}</td><td className={`n ${TONE[l.kind]}`}>{l.change == null ? '' : signed(l.change)}</td><td className="n">{l.left == null ? t('unknown') : l.left.toFixed(1)}</td></tr>)}</tbody></table></div>
  </Panel>;
}
