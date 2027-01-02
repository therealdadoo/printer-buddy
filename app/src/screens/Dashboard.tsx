import { useEffect, useRef, useState } from 'react';
import { film, type FileRow, type Fitting, type Printer, type Question, type Shot } from '../api';
import { stateClass, useApp } from '../ctx';
import { degrees, grams, span, until } from '../format';
import { Fault, Key, LogRows, Meter, Panel, SpoolChoice, Swatch } from '../parts';
import { SpoolForm, WeighForm } from '../spools';
import { Sent } from '../print';
import { Trends } from './Trends';
import { useKept } from './Files';
import { about } from '../preview';
import { advised, Best, FitRow, partOf, sum } from '../projects';
import { useLatest } from '../rows';
import { lostMenu, printerMenu, projectMenu, spoolMenu } from '../menu';
import { t, tr } from '../i18n';

export function Dashboard() {
  const { snap, printer: p, pick, go, setAdding } = useApp();
  return <>
    {snap.questions.map((q) => <Ask key={q.id} q={q} />)}
    {p ? <>
      <div className="grid" style={{ '--w': '230px' } as React.CSSProperties}>
        {snap.printers.map((x) => {
          const s = snap.spools.find((y) => y.id === x.spool);
          const short = x.job?.forecast && x.job.forecast.fit !== 'fits';
          return <button type="button" key={x.id} {...printerMenu(x.id)} className={x.id === p.id ? 'pc on' : 'pc'} aria-pressed={x.id === p.id} onClick={() => pick(x.id)}>
            <span><strong className="one">{x.name}</strong><span className={stateClass(x)} style={{ whiteSpace: 'nowrap' }}>● {tr(x.state)}</span></span>
            <span className="dim"><span>{x.job ? `${Math.round(x.job.progress)}%, ${x.job.left_s == null ? t('time unknown') : t('{} left', span(x.job.left_s))}` : x.on ? t('no print running') : t('last known values')}</span><span className={short ? 'bad' : 'fil'}>{s ? (s.balance.left == null ? t('not weighed') : grams(s.balance.left)) : t('no spool')}</span></span>
          </button>;
        })}
        <button type="button" className="pc main" onClick={() => { go('Printers'); setAdding(true); }}>{t('Add a printer')}<Key k="a" /></button>
      </div>
    </> : <Panel title={t('Welcome')} tone="cok">
      <div>{t('Connect your printer to begin. The app follows its prints, counts the filament on each spool, and tells you which sliced files still fit.')}</div>
      <div className="dim">{t('It only reads from the printer, and shows its camera, until you start a print or use its controls. Your data stays on this computer; only a list of firmware versions is read from the internet.')}</div>
      <button type="button" className="go gap" onClick={() => { go('Printers'); setAdding(true); }}>{t('Add a printer')}<Key k="a" /></button>
    </Panel>}
    <div className={`dash ${p?.camera ? 'cam' : ''} ${snap.settings.camera === 'off' ? 'hid' : ''}`}><div className={`board ${p ? '' : 'alone'}`}>
      {p && <><Now p={p} /><Loaded key={p.id} p={p} /><Next p={p} /></>}
      <div className="stack">
        {p?.camera && <Camera key={p.id} p={p} />}
        <Panel title={t('Latest events')}>
          <div className="events" tabIndex={0} role="log" aria-live="off" aria-label={t('Latest events, newest first')}><LogRows lines={snap.events} />{!snap.events.length && <div className="dim">{t('Nothing has happened yet.')}</div>}</div>
        </Panel>
      </div>
    </div>{p && <Trends key={p.id} p={p} />}</div>
  </>;
}

const rates = ([shown, sent]: [number, number]) => shown > sent * 0.9 ? t('{} pictures a second, all that the printer sends.', Math.round(sent)) : t('{} of {} pictures a second are shown.', Math.round(shown), Math.round(sent));

/** Shows every picture that the camera sends, but only while it can be seen; the core lets go of the camera soon after. */
function Camera({ p }: { p: Printer }) {
  const { snap, act } = useApp();
  const canvas = useRef<HTMLCanvasElement>(null), lens = useRef(p.lens);
  lens.current = p.lens;
  const [live, setLive] = useState(false);
  const [rate, setRate] = useState<[number, number]>([0, 0]);
  const [problem, setProblem] = useState<string | null>(null);
  const [switching, setSwitching] = useState(false);
  const lamp = async () => { setSwitching(true); await act('light', { printer: p.id, on: !p.light }); setSwitching(false); };
  const off = snap.settings.camera === 'off', run = !off && p.on;
  useEffect(() => {
    if (!run) return;
    let on = true;
    // Shown and sent. The pictures are numbered as they arrive, so the numbers tell if any were left out.
    let shown = 0, last = 0, from: [number, number, number] | null = null;
    const timer = window.setInterval(() => {
      const now = performance.now();
      if (from && now > from[2]) { const s = (now - from[2]) / 1000; setRate([(shown - from[0]) / s, (last - from[1]) / s]); }
      from = [shown, last, now];
    }, 2000);
    const ask = (seen: number) => film(p.id, seen).catch((e): Shot => ({ n: seen, picture: null, problem: String(e) }));
    const loop = async () => {
      let next = ask(0);
      while (on) {
        const s = await next;
        if (!on) return;
        setProblem(s.problem);
        if (s.problem) { setLive(false); await new Promise((r) => setTimeout(r, 500)); }
        // Nothing is asked while the window is hidden.
        while (on && document.hidden) await new Promise((r) => setTimeout(r, 300));
        if (!on) return;
        // The next picture is on its way while this one is being drawn.
        next = ask(s.n);
        if (!s.picture) continue;
        const b = await createImageBitmap(s.picture).catch(() => null), c = canvas.current;
        if (b && c && on) {
          const turn = lens.current?.turn ?? 0, across = turn % 180 !== 0, w = across ? b.height : b.width, h = across ? b.width : b.height, g = c.getContext('2d');
          if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
          if (g) {
            // Around the middle, as the printer's own page shows it.
            g.setTransform(1, 0, 0, 1, w / 2, h / 2);
            g.rotate((turn * Math.PI) / 180);
            g.scale(lens.current?.flip_x ? -1 : 1, lens.current?.flip_y ? -1 : 1);
            g.drawImage(b, -b.width / 2, -b.height / 2);
          }
          shown++;
          last = s.n;
          setLive(true);
        }
        b?.close();
      }
    };
    loop();
    return () => { on = false; clearInterval(timer); setLive(false); setRate([0, 0]); setProblem(null); };
  }, [run, p.id]);
  return <Panel title={t('Camera, {}', p.name)} tone="cplan" menu={printerMenu(p.id)}>
    {!off && <div className="film"><canvas ref={canvas} role="img" aria-label={t('Camera view of {}', p.name)} hidden={!live} />{!live && <span className={problem ? 'warn' : 'dim'}>{(problem && tr(problem)) ?? (p.on ? t('Waiting for the camera...') : t('The picture appears when the printer is connected.'))}</span>}</div>}
    <div className={off ? 'apart' : 'apart gap'} style={{ alignItems: 'center' }}>
      <span className="dim" style={{ flex: '1 1 180px' }}>{off ? t('The camera view is off.') : live && rate[1] >= 0.5 ? rates(rate) : t('On only while you look at this page.')}</span>
      <div className="row"><button type="button" role="switch" aria-label={t('Light')} aria-checked={!!p.light} title={!p.obeys ? t('Switch the light on the printer') : p.light ? t('Turn the light off') : t('Turn the light on')} className={p.on && p.light ? 'btn lit' : 'btn'} style={{ minWidth: 160, whiteSpace: 'nowrap' }} disabled={!p.on || !p.obeys || p.light == null || switching} onClick={lamp}>{switching ? t('Light: ...') : p.light == null ? t('Light') : p.light ? t('Light: on') : t('Light: off')}</button>
      <button type="button" className="btn" onClick={() => act('set', { key: 'camera', value: off ? 'on' : 'off' })}>{off ? t('Show camera') : t('Hide camera')}</button></div>
    </div>
  </Panel>;
}

function Tile({ label, value, cls, note, noteCls = 'dim' }: { label: string; value: string; cls: string; note: string; noteCls?: string }) {
  return <div className="tile"><div className="dim">{label}</div><div className={`big ${cls}`}>{value}</div><div className={`one ${noteCls}`} title={note}>{note}</div></div>;
}

const warmth = ([now, set]: Printer['nozzle']) => (now == null ? t('no data') : !set ? (now > 35 ? t('off, cooling') : t('off')) : now < set - 3 ? t('heating to {} °C', set) : now > set + 3 ? t('cooling to {} °C', set) : t('holding {} °C', set));

function Now({ p }: { p: Printer }) {
  const { snap } = useApp();
  const j = p.job;
  return <Panel title={p.name} style={{ gridArea: 'now' }} menu={printerMenu(p.id)}>
    <div className="apart"><span className="any"><span className={stateClass(p)}>● {tr(p.state)}</span>  {j ? j.file : p.on ? t('Waiting for a print') : tr(p.note) || t('Last known values')}</span>{j && <span>{j.layers ? t('layer {} of {}', j.layer, j.layers) : t('layer {}', j.layer)}</span>}</div>
    {j && <div style={{ display: 'flex', gap: 16, marginTop: 10, fontSize: 18 }}><div style={{ flex: 1 }} role="progressbar" aria-label={t('Progress')} aria-valuenow={Math.round(j.progress)}><Meter part={j.progress / 100} cls="ok" /></div><strong className="ok">{Math.round(j.progress)}%</strong></div>}
    <div className="grid gap" style={{ '--w': '195px' } as React.CSSProperties}>
      <Tile label={t('Time left')} value={j ? (j.left_s == null ? t('unknown') : span(j.left_s)) : t('none')} cls="ok" note={j?.left_s != null ? (p.state === 'paused' ? t('paused') : t('done at {}', until(snap.now + j.left_s * 1000, snap.now))) : j ? t('not connected') : t('no print running')} />
      <Tile label={t('Nozzle')} value={degrees(p.nozzle[0])} cls="hot" note={warmth(p.nozzle)} noteCls={p.nozzle[1] ? 'hot' : 'dim'} />
      <Tile label={t('Bed')} value={degrees(p.bed[0])} cls="bed" note={warmth(p.bed)} noteCls={p.bed[1] ? 'bed' : 'dim'} />
      <Tile label={t('Used so far')} value={j ? grams(j.used, j.used < 100 ? 1 : 0) : '0 g'} cls="fil" note={j ? (j.planned == null ? t('planned amount not known') : t('of {} planned', grams(j.planned))) : t('no print running')} />
    </div>
    <Sent p={p} />
    {p.fault && <Fault p={p} />}
    {j && !p.on && p.note && <div className="bad gap any">{tr(p.note)}</div>}
    {!!p.alarms?.length && <div className="warn gap">{t('The printer reports alarm {}. Its own screen explains it.', p.alarms.join(', '))}</div>}
    {p.filament === false && <div className="bad gap">{t('The filament sensor sees no filament.')}</div>}
  </Panel>;
}

function Loaded({ p }: { p: Printer }) {
  const { snap, act, weighing, setWeighing } = useApp();
  const [mode, setMode] = useState<'' | 'change' | 'new'>('');
  const s = snap.spools.find((x) => x.id === p.spool);
  const f = p.job?.forecast;
  const b = s?.balance;
  const stock = s && snap.stock.find((x) => x.spools.includes(s.id));
  const load = (id: number | null, name: string, from: 'now' | 'start') => act('load', { printer: p.id, spool: id, from }, id ? t('{} is now on {}', name, p.name) : t('No spool on {}', p.name)).then((r) => r !== undefined && setMode(''));
  const running = !!p.job && !!s;
  return <Panel title={t('Loaded spool')} tone="cfil" style={{ gridArea: 'spool' }} menu={s && spoolMenu(s.id)}>
    {s && b ? <>
      <div className="any"><Swatch color={s.color} />{s.name}</div>
      {b.left == null
        ? <><div className="fil" style={{ fontSize: 25 }}>{t('Amount unknown')}</div><div>{t('Weigh the spool once to see what is left.')}</div></>
        : <>
          <div className="fil" style={{ fontSize: 42, lineHeight: 1.25, fontWeight: 700 }}>{grams(b.left)} <span className="dim" style={{ fontSize: 18, fontWeight: 400 }}>± {grams(b.err)}</span></div>
          <Meter part={b.left / s.nominal} cls="fil" />
          {f ? <Outlook f={f} /> : <div className="ok gap" style={{ fontWeight: 700 }}>{p.job ? t('Waiting for the planned amount of this print') : t('Ready for the next print')}</div>}
          <div className="dim">{t('About {} m. {}', Math.round(s.metres ?? 0), b.weighed ? t('Last weighed {}.', until(b.weighed, snap.now)) : t('Not weighed yet.'))}</div>
          {stock?.level === 'low' && <div className="warn">{stock.there > 1 ? t('Low: {} of {} on {} spools.', grams(stock.left), stock.name, stock.there) : t('Low: {} of {} and no other spool of it.', grams(stock.left), stock.name)}</div>}
        </>}
    </> : <><div>{t('No spool is chosen for this printer.')}</div><div className="dim">{t('Choose the one that is on it, so that the app can count its filament.')}</div></>}
    {weighing && s ? <WeighForm key={s.id} spool={s} onDone={() => setWeighing(false)} />
      : mode === 'new' ? <div className="gap"><SpoolForm onDone={() => setMode('')} printer={p.id} material={p.job?.material ?? 'PLA'} color={p.job?.color} /></div>
      : mode === 'change' || !s ? <div className="gap">
        {running && <div style={{ marginBottom: 8 }}>{t('Pick the spool that went on just now, at layer {}:', p.job!.layer)}</div>}
        <SpoolChoice except={s?.id} onPick={(x) => load(x.id, x.name, 'now')} />
        <div className="row" style={{ marginTop: 10 }}><button type="button" className={s ? 'btn' : 'go'} onClick={() => setMode('new')}>{t('Add a spool')}</button>{s && !p.job && <button type="button" className="btn" onClick={() => load(null, '', 'now')}>{t('Take it off')}</button>}{s && <button type="button" className="btn" onClick={() => setMode('')}>{t('Cancel')}</button>}</div>
        {running && <><div style={{ margin: '14px 0 8px' }}>{t('Or correct the choice for the whole print:')}</div><SpoolChoice except={s?.id} onPick={(x) => load(x.id, x.name, 'start')} /></>}
      </div>
      : <div className="row gap"><button type="button" className="btn" onClick={() => setWeighing(true)}>{t('Weigh in')}<Key k="w" /></button><button type="button" className="btn" onClick={() => setMode('change')}>{t('Change spool')}</button></div>}
  </Panel>;
}

function Outlook({ f }: { f: NonNullable<NonNullable<Printer['job']>['forecast']> }) {
  const { snap } = useApp();
  if (f.fit === 'fits') return <div className="gap"><div className="ok" style={{ fontWeight: 700 }}>{t('Enough for this print')}</div><div>{t('About {} left after it', grams(f.after))}</div></div>;
  const place = [f.layer && t('layer {}', f.layer), f.at && t('about {}', until(f.at, snap.now))].filter(Boolean).join(', ');
  return <div className="gap"><div className="bad" style={{ fontWeight: 700 }}>{place ? t('May run out at {}', place) : t('May run out')}</div><div>{f.fit === 'tight' ? t('Very close. Weigh the spool to be sure.') : t('About {} short. Have a new spool ready.', grams(-f.after))}</div></div>;
}

/** What still fits on the spool: all files, sliced or not, or those of the projects. */
function Next({ p }: { p: Printer }) {
  const { snap, go, show, showProject } = useApp();
  const [tab, setTab] = useKept<'all' | 'projects'>('next.tab', 'all'), [open, setOpen] = useKept<Record<number, boolean>>('next.projects', {});
  const on = snap.spools.find((s) => s.id === p.spool);
  const v = useLatest<Fitting>('fitting', p.id, [snap.files_state, on && [on.id, on.material, on.balance.factor.toFixed(3), on.balance.err.toFixed(0)], p.free?.toFixed(0), ...snap.printers.map((x) => x.job?.file)].join('|'));
  const why = !snap.folders.length ? t('Choose the folders that hold your print files, and the app shows what still fits on the spool.') : !on ? t('Choose the spool that is on the printer to see what fits.') : p.free == null ? t('Weigh the loaded spool to see what fits.') : '';
  const none = v && !why && !v.count && (v.reading ? t('Reading your files...') : v.least ? t('Nothing fits on the {} that will be left. The smallest of your files needs {}.', grams(v.free), about(v.least, grams(v.least.need))) : t('Nothing in your folders fits on what will be left.'));
  return <Panel title={p.job ? t('Fits after this print') : t('Fits on this spool')} tone="cplan" style={{ gridArea: 'next' }}>
    <div className="row" role="group" aria-label={t('What to show')}>
      <button type="button" className={tab === 'all' ? 'btn on' : 'btn'} aria-pressed={tab === 'all'} onClick={() => setTab('all')}>{t('All files')}{!!v?.count && ` (${v.count})`}</button>
      <button type="button" className={tab === 'projects' ? 'btn on' : 'btn'} aria-pressed={tab === 'projects'} onClick={() => setTab('projects')}>{t('Projects')}{!!v?.projects.length && ` (${v.projects.length})`}</button>
      <button type="button" className="btn push" onClick={() => (tab === 'projects' ? showProject(0) : go('Files'))}>{!snap.folders.length ? t('Choose folders') : tab === 'projects' ? t('Open projects') : t('Open files')}{tab === 'all' && <Key k="4" />}</button>
    </div>
    {why && <div className="gap">{why}</div>}
    {v && (tab === 'all' ? <>
      {none && <div className="gap">{none}</div>}
      {!why && !!v.count && <div className="fits" tabIndex={0} role="group" aria-label={t('Files that fit')}>{v.files.map((f) => <FitRow key={partOf(f)} f={f} />)}{v.count > v.files.length && <div className="dim">{t('{} more under Files, with "Best fit first".', v.count - v.files.length)}</div>}</div>}
    </> : !v.projects.length ? !!snap.folders.length && <div className="gap">{t('No project has anything left to print. Under Files > Projects you can put the files of a larger print together.')}</div>
      : <div className="fits" tabIndex={0} role="group" aria-label={t('Projects')}>{v.projects.map((x) => { const tip = why ? new Map<string, number>() : advised(x), isOpen = open[x.id] ?? v.projects.length === 1; return <section key={x.id} aria-label={x.name}>
        <div className="head" {...projectMenu(x.id, x.name)}><button type="button" className="title" aria-expanded={isOpen} onClick={() => setOpen({ ...open, [x.id]: !isOpen })}><span className="main" aria-hidden="true">{isOpen ? '▾' : '▸'}</span><strong className="any">{x.name}</strong><span className="dim">{sum(x)}</span></button><button type="button" className="btn" aria-label={t('Open {} under Files', x.name)} title={t('Open {} under Files', x.name)} onClick={() => showProject(x.id)}>{t('Open')}</button></div>
        <Meter part={x.done / x.count} cls="plan" />
        {isOpen && <>{!why && <Best p={x} go={(f) => show(f.path)} />}
        {/* What is printed is left out, and what fits comes first. */}
        {x.files.filter((f) => f.done < f.count).sort((a, b) => +!!tip.get(partOf(b)) - +!!tip.get(partOf(a)) || rank(a.row) - rank(b.row) || (b.row?.need ?? 0) - (a.row?.need ?? 0)).map((f) => f.row ? <FitRow key={partOf(f)} f={f.row} more={f.count - f.done} take={tip.get(partOf(f))} now={f.now} /> : <div key={partOf(f)} {...lostMenu(f)} className="fit"><span className="thumb" /><span><span className="one">{f.name}</span><span className="warn">{t('no longer in your folders')}</span></span></div>)}</>}
      </section>; })}</div>)}
  </Panel>;
}
const rank = (f?: FileRow | null) => (f?.level === 'fits' ? 0 : f?.level === 'tight' ? 1 : f ? 2 : 3);

function Ask({ q }: { q: Question }) {
  const { snap, act } = useApp();
  const [fresh, setFresh] = useState(false);
  const p = snap.printers.find((x) => x.id === q.printer);
  const old = snap.spools.find((s) => s.id === p?.spool);
  return <Panel title={tr(q.title)} tone="cwarn" loud>
    <div style={{ marginBottom: 10 }}>{tr(q.text)}</div>
    {fresh ? <SpoolForm onDone={() => setFresh(false)} question={q.id} material={old?.material} color={old?.color} /> : <>
      <div className="row" style={{ marginBottom: 10 }}>
        <button type="button" className="go" onClick={() => setFresh(true)}>{t('A new spool')}</button>
        {old && <button type="button" className="btn" onClick={() => act('answer', { question: q.id, spool: null }, t('Kept the same spool'))}>{t('Still {}', old.name)}</button>}
      </div>
      <SpoolChoice except={old?.id} onPick={(s) => act('answer', { question: q.id, spool: s.id }, t('{} counts from that moment', s.name))} />
    </>}
    <div className="dim gap">{t('You can answer later. The filament is then moved to the right spool.')}</div>
  </Panel>;
}
