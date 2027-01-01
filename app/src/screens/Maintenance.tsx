import { useEffect, useState, type FormEvent } from 'react';
import { call, listless, type Care, type CareTask, type Printer } from '../api';
import { useApp } from '../ctx';
import { checkFirmware, visit } from '../firmware';
import { countDays, date, degrees, when } from '../format';
import { Fault, Meter, Panel, PrinterTabs, number } from '../parts';
import { t, tr } from '../i18n';

export function Maintenance() {
  const { snap, printer: p, go, setAdding } = useApp();
  if (!p) return <Panel title={t('Maintenance')}><div>{t('Add a printer to keep its maintenance schedule here.')}</div><button type="button" className="go gap" onClick={() => { go('Printers'); setAdding(true); }}>{t('Add a printer')}</button></Panel>;
  return <><PrinterTabs label={t('Maintenance of')} more={(x) => x.care > 0 && <> <span className="count">{t('{} due', x.care)}</span></>} /><Care1 key={p.id} p={p} now={snap.now} /></>;
}

function Care1({ p, now }: { p: Printer; now: number }) {
  const { say } = useApp();
  const [care, setCare] = useState<Care | null>(null);
  // `now` changes with every new state of the app, once a second.
  useEffect(() => { let on = true; call<Care>('care', { printer: p.id }).then((v) => on && setCare(v), (e) => say(String(e), true)); return () => { on = false; }; }, [p.id, now, say]);
  if (!care) return <Panel title={t('Maintenance')}>{t('Reading...')}</Panel>;
  return <>
    <Hours p={p} care={care} />
    <Schedule p={p} care={care} now={now} />
    <div className={p.kind === 'cc2' ? 'desk even' : 'desk alone'}>{p.kind === 'cc2' ? <><Firmware p={p} care={care} /><Own care={care} /></> : <Software p={p} />}</div>
    <Diagnostics p={p} care={care} now={now} />
  </>;
}

const hrs = (h: number) => t('{} h', h < 100 ? h.toFixed(1) : Math.round(h));

/** What the printer itself has counted, beside what the app knows. */
function Hours({ p, care: { printed: h, first } }: { p: Printer; care: Care }) {
  const { act } = useApp();
  const [open, setOpen] = useState(false), [text, setText] = useState('');
  const r = h.record, value = Number(text.trim().replace(',', '.'));
  const save = (e: FormEvent) => { e.preventDefault(); act('care_hours', { printer: p.id, hours: value }, t('The app counts on from {} h', text.trim())).then((ok) => { if (ok !== undefined) { setOpen(false); setText(''); } }); };
  return <Panel title={t('Print hours of {}', p.name)} tone="cok">
    <dl className="pairs">
      {h.total && <div><dt>{t('Total')}</dt><dd><strong>{hrs(h.total.hours)}</strong> <span className="dim">{t('{} h read on {}, and what was printed since', h.total.read, date(h.total.t))}</span></dd></div>}
      <div><dt>{t('Recorded by the printer')}</dt><dd>{!r ? (listless(p) ? t('not sent by this printer') : t('not known yet')) : <><strong>{hrs(r.secs / 3600)}</strong> <span className="dim">{r.prints === 1 ? t('in 1 print') : t('in {} prints', r.prints)}{r.from ? t(', since {}', date(r.from)) : ''}</span></>}</dd></div>
      <div><dt>{t('Known to this app')}</dt><dd><strong>{hrs(h.known)}</strong> <span className="dim">{first ? t('since {}', date(first)) : ''}</span></dd></div>
    </dl>
    {listless(p) && <div className="dim gap">{t('Prusa and Bambu Lab printers keep no list that the app can read. A print that both starts and ends while the app is closed is missing.')}</div>}
    {r && !r.whole && <div className="dim gap">{p.kind === 'octoprint' ? t('OctoPrint keeps only the last print of each file, and no total. The app keeps every print that it has seen, so its own count goes on.') : r.full ? t('This printer sends only its last {} prints, and no total. The app keeps every print that it has seen, so its own count goes on.', r.prints) : t('This printer sends the prints on its list, and no total. The app adds them up.')}</div>}
    {!open ? <div className="row gap"><button type="button" className="btn" onClick={() => setOpen(true)}>{h.total ? t('Correct the total') : t('Enter the total from the printer\'s screen')}</button>{h.total && <button type="button" className="btn" onClick={() => act('care_hours', { printer: p.id, hours: null }, t('The total is forgotten'))}>{t('Forget the total')}</button>}</div>
      : <form className="row gap" onSubmit={save}><label className="row"><span>{t('Total print hours')}</span><input className="box" style={{ width: 110 }} inputMode="decimal" autoFocus value={text} onChange={(e) => setText(e.target.value)} /></label><button type="submit" className="go" disabled={!text.trim() || !(value >= 0)}>{t('Save')}</button><button type="button" className="btn" onClick={() => setOpen(false)}>{t('Cancel')}</button><span className="dim" style={{ flexBasis: '100%' }}>{t('If the printer shows how long it has printed in all, enter that number once. The app counts on from there.')}</span></form>}
  </Panel>;
}

const LEVEL: Record<CareTask['level'], [string, string]> = { due: ['bad', t('due')], soon: ['warn', t('soon')], ok: ['ok', t('fine')], unknown: ['dim', t('not counted yet')] };
const interval = (x: CareTask) => (x.hours && x.days ? t('{} h or {}', x.hours, countDays(x.days)) : x.hours ? t('{} h', x.hours) : x.days ? countDays(x.days) : '');
const sofar = (x: CareTask) => (x.ran == null ? '' : [x.hours && t('{} h', x.ran < 10 ? x.ran.toFixed(1) : Math.round(x.ran)), x.days && countDays(Math.floor(x.ago!))].filter(Boolean).join(', '));

function Schedule({ p, care, now }: { p: Printer; care: Care; now: number }) {
  const { act } = useApp();
  const [open, setOpen] = useState<number | 'new' | null>(null);
  const due = care.tasks.filter((x) => x.level === 'due').length, unknown = care.tasks.filter((x) => x.level === 'unknown').length;
  return <Panel title={t('Maintenance schedule for {}', p.name)} tone={due ? 'cwarn' : 'cok'}>
    {unknown > 0 && <div className="tile row" style={{ marginBottom: 12 }}><span style={{ flex: '1 1 300px' }}>{t('{} Open a task to give the day, or count from today.', unknown === care.tasks.length ? t('The app does not know when these tasks were last done.') : unknown === 1 ? t('The app does not know when 1 task was last done.') : t('The app does not know when {} tasks were last done.', unknown))}</span><button type="button" className="go" onClick={() => act('care_start', { printer: p.id }, t('Counting from today'))}>{t('Count from today')}</button></div>}
    <div className="scroll"><table className="t sched">
      <thead><tr><th scope="col">{t('Task')}</th><th scope="col">{t('Every')}</th><th scope="col">{t('So far')}</th><th scope="col">{t('Since')}</th><th scope="col">{t('Status')}</th><th scope="col"><span className="hush">{t('Done')}</span></th></tr></thead>
      <tbody>{care.tasks.map((x) => [
        <tr key={x.id} className={open === x.id ? 'on' : ''}>
          <th scope="row"><button type="button" aria-expanded={open === x.id} onClick={() => setOpen(open === x.id ? null : x.id)}><span className="fold" aria-hidden="true">{open === x.id ? '▾' : '▸'}</span>{tr(x.name)}</button></th>
          <td className="one">{interval(x)}</td><td className="one">{sofar(x)}</td><td className="one">{x.done ? date(x.done) : ''}</td>
          <td className={LEVEL[x.level][0]}><div className="state">{x.part != null && <Meter part={x.part} cls="" />}<span>{LEVEL[x.level][1]}</span></div></td>
          <td className="n"><button type="button" className="btn small" aria-label={t('Done now: {}', tr(x.name))} onClick={() => act('care_done', { task: x.id }, t('{}: done', tr(x.name)))}>{t('Done now')}</button></td>
        </tr>,
        open === x.id && <tr key="more" className="more"><td colSpan={6}><Task x={x} now={now} close={() => setOpen(null)} /></td></tr>,
      ])}</tbody>
    </table></div>
    {open === 'new' ? <div className="tile gap"><Edit p={p} close={() => setOpen(null)} /></div> : <button type="button" className="btn gap" onClick={() => setOpen('new')}>{t('Add a task of your own')}</button>}
    <div className="dim gap">{care.first ? t('Hours come from the prints that the app knows, since {}.', date(care.first)) : t('Hours are counted from the prints that the app follows.')}{' '}{p.kind === 'cc2' ? t('A task is due at whichever comes first. ELEGOO is quoted with 250 to 300 hours or three months for upkeep. The other intervals are starting points: change them to suit your printer.') : t('A task is due at whichever comes first. The intervals are starting points: follow the maker of your printer where they differ.')}</div>
  </Panel>;
}

function Task({ x, now, close }: { x: CareTask; now: number; close: () => void }) {
  const { act } = useApp();
  const [edit, setEdit] = useState(false), [gone, setGone] = useState(false), [day, setDay] = useState('');
  const local = (t: number) => { const d = new Date(t); return new Date(t - d.getTimezoneOffset() * 60000).toISOString().slice(0, 10); };
  if (edit) return <Edit x={x} close={() => setEdit(false)} />;
  return <>
    {x.how && <div style={{ maxWidth: '85ch' }}>{tr(x.how)}</div>}
    <div className="row gap">
      <label className="row">{t('Done on another day')}<input className="box" style={{ width: 170 }} type="date" max={local(now)} value={day} onChange={(e) => setDay(e.target.value)} /></label>
      {/* Noon of that day, but never later than now. */}
      <button type="button" className="btn" disabled={!day} onClick={() => act('care_done', { task: x.id, t: Math.min(now, new Date(`${day}T12:00`).getTime()) }, t('{}: saved', tr(x.name))).then((v) => v !== undefined && setDay(''))}>{t('Save this day')}</button>
      <button type="button" className="btn push" onClick={() => setEdit(true)}>{t('Change the task')}</button>
      {gone ? <><button type="button" className="stop" onClick={() => act('care_remove', { task: x.id }, t('{}: removed', tr(x.name))).then(close)}>{t('Remove it for good')}</button><button type="button" className="btn" autoFocus onClick={() => setGone(false)}>{t('Keep it')}</button></> : <button type="button" className="btn" onClick={() => setGone(true)}>{t('Remove')}</button>}
    </div>
  </>;
}

function Edit({ x, p, close }: { x?: CareTask; p?: Printer; close: () => void }) {
  const { act } = useApp();
  const [name, setName] = useState(tr(x?.name ?? '')), [how, setHow] = useState(tr(x?.how ?? '')), [hours, setHours] = useState(String(x?.hours ?? '')), [days, setDays] = useState(String(x?.days ?? ''));
  const save = async (e: FormEvent) => {
    e.preventDefault();
    // Text that is no number goes along as it is, so that the answer explains it.
    const n = (s: string) => (s.trim() ? number(s) ?? s : null);
    if ((await act('care_save', { task: x?.id, printer: p?.id, name: x && name === tr(x.name) ? x.name : name, how: x && how === tr(x.how) ? x.how : how, hours: n(hours), days: n(days) }, t('{}: saved', name))) !== undefined) close();
  };
  return <form className="grid" onSubmit={save} style={{ '--w': '180px' } as React.CSSProperties}>
    <label style={{ gridColumn: '1/-1' }}>{t('Task')}<input className="box" autoFocus value={name} maxLength={80} onChange={(e) => setName(e.target.value)} /></label>
    <label style={{ gridColumn: '1/-1' }}>{t('How to do it')}<input className="box" value={how} maxLength={500} onChange={(e) => setHow(e.target.value)} /></label>
    <label>{t('Hours of printing')}<input className="box" inputMode="decimal" value={hours} onChange={(e) => setHours(e.target.value)} placeholder={t('not counted')} /></label>
    <label>{t('Days')}<input className="box" inputMode="decimal" value={days} onChange={(e) => setDays(e.target.value)} placeholder={t('not counted')} /></label>
    <div className="row" style={{ gridColumn: '1/-1' }}><button type="submit" className="go">{t('Save')}</button><button type="button" className="btn" onClick={close}>{t('Cancel')}</button></div>
  </form>;
}

function Firmware({ p, care: { firmware: f, usb } }: { p: Printer; care: Care }) {
  const { snap, act, say } = useApp();
  const [busy, setBusy] = useState(false), [how, setHow] = useState(false);
  const auto = snap.settings.fw_check !== 'off';
  const check = () => { setBusy(true); checkFirmware().then(() => say(t('Firmware list read')), (e) => say(String(e), true)).finally(() => setBusy(false)); };
  const open = (page: 'elegoo' | 'notes') => visit(page).catch((e) => say(String(e), true));
  return <Panel title={t('Firmware')} tone={f.newer ? 'cwarn' : 'cok'}>
    <dl className="pairs">
      <div><dt>{t('Installed')}</dt><dd>{f.have ?? t('not known yet')}</dd></div>
      <div><dt>{t('Newest known')}</dt><dd>{!f.known ? t('no list for this model') : f.latest ?? t('not checked yet')}</dd></div>
      <div><dt>{t('Checked')}</dt><dd>{f.checked ? when(f.checked) : t('never')}</dd></div>
    </dl>
    {f.known && f.latest && f.have && <div className={f.newer ? 'warn gap' : 'ok gap'}>{f.newer ? t('Version {} is out.', f.latest) : t('Your printer has the newest version on the list.')}</div>}
    <div className="row gap">
      {f.known && <button type="button" className="go" disabled={busy} onClick={check}>{busy ? t('Checking...') : t('Check now')}</button>}
      <button type="button" className="btn" aria-expanded={how} onClick={() => setHow(!how)}>{t('How to update')}</button>
    </div>
    {how && <div className="tile gap">
      <div>{t('The printer has to start the update itself. ELEGOO publishes no command for it, so the app does not try.')}</div>
      <ol>
        <li>{t('Wait until no print is running')}{p.job ? <span className="warn">{' '}{t('(one is running now)')}</span> : ''}.</li>
        <li>{t('On the printer\'s screen: Settings, Check for Updates. This needs the internet and may not work in LAN Only mode.')}</li>
        <li>{t('Without the internet: download the file for the {} from ELEGOO, and put it on a USB drive, not in a folder. Plug the drive in{}, then choose Offline Update.', p.model || t('printer'), usb ? ' ' + t('(one is plugged in now)') : '')}</li>
        <li>{t('Do not switch the printer off until it has restarted. The app then writes the new version to the log.')}</li>
      </ol>
      <div className="warn">{t('From version 02.00.02.00 on, the printer does not go back to an older version.')}</div>
      <div className="row gap"><button type="button" className="btn" onClick={() => open('elegoo')}>{t('ELEGOO\'s download page')}</button><button type="button" className="btn" onClick={() => open('notes')}>{t('What changed in each version')}</button></div>
    </div>}
    <div className="option gap"><div><strong>{t('Check every week')}</strong><div className="dim">{t('Reads a list of versions on GitHub, kept by the community and not by ELEGOO. Nothing about you or your printer is sent.')}</div></div><button type="button" role="switch" aria-label={t('Check every week')} aria-checked={auto} className={auto ? 'btn on' : 'btn'} onClick={() => act('set', { key: 'fw_check', value: auto ? 'off' : 'on' }, auto ? t('Firmware is only checked when you ask') : t('Firmware is checked every week'))}>{auto ? t('On') : t('Off')}</button></div>
  </Panel>;
}

/** These are updated from the printer's own web page. */
function Software({ p }: { p: Printer }) {
  const [name, text] = {
    cc2: ['', ''],
    klipper: ['Klipper', t('Update it on the printer\'s own web page, for example in Mainsail under Machine. Levelling, input shaping and PID tuning are started there as well.')],
    octoprint: ['OctoPrint', t('Update it on its own web page, in the settings under Software Update. OctoPrint does not tell which firmware the printer itself has: the printer\'s screen or its maker does.')],
    prusa: [t('Firmware'), t('Prusa offers new firmware on its download page. The app does not check for it.')],
    bambu: [t('Firmware'), t('Update it on the printer\'s screen. The app does not check for it. Newer firmware may give files and camera to other programs only in LAN Only mode with Developer Mode on. Without the file, the app looks for it in your print folders.')],
  }[p.kind];
  return <Panel title={t('Software of the printer')} tone="cok">
    <dl className="pairs"><div><dt>{name}</dt><dd className="any">{p.firmware || t('not known yet')}</dd></div></dl>
    <div className="gap">{text}</div>
  </Panel>;
}

function Own({ care }: { care: Care }) {
  return <Panel title={t('The printer\'s own checks')} tone="cok">
    <dl className="pairs">{care.own.map((o) => <div key={o.name}><dt>{tr(o.name)}</dt><dd className={o.now ? 'ok' : ''}>{o.now ? t('running now') : o.t ? t('last seen {}', when(o.t)) : t('not seen yet')}</dd></div>)}</dl>
    <div className="gap">{t('Start them on the printer\'s screen: Settings, Calibration. ELEGOO publishes no command to start them from a computer.')}</div>
    <div className="dim gap">{t('The app sees them only while it is connected. Clear the plate first, and repeat them after you moved the printer or changed the nozzle.')}</div>
  </Panel>;
}

const AXES = [['x', 'X', t('left'), t('right')], ['y', 'Y', t('forwards'), t('back')], ['z', 'Z', t('closer'), t('apart')]] as const;
const FANS = [['fan', t('Part fan')], ['aux_fan', t('Side fan')], ['box_fan', t('Exhaust fan')]] as const;
const share = (v: number | null) => (v == null ? t('no data') : `${v}%`);
const gb = (b: number) => t('{} GB', (b / 1e9).toFixed(1));

function Diagnostics({ p, care, now }: { p: Printer; care: Care; now: number }) {
  const { act } = useApp();
  const [safe, setSafe] = useState(false), [busy, setBusy] = useState(false), [step, setStep] = useState(10);
  const [nozzle, setNozzle] = useState(''), [bed, setBed] = useState('');
  // A print or a lost connection ends the permission.
  useEffect(() => { if (!p.on || p.job) setSafe(false); }, [p.on, p.job]);
  const off = !safe || busy || !!care.blocked;
  const order = async (o: object, done: string) => { setBusy(true); try { await act('order', { printer: p.id, ...o }, done); } finally { setBusy(false); } };
  const heat = (e: FormEvent) => { e.preventDefault(); order({ order: 'heat', nozzle: number(nozzle), bed: number(bed) }, t('Heating. The app turns it off after 15 minutes')); };
  const homed = ['x', 'y', 'z'].every((a) => care.homed.includes(a));
  // A Klipper printer has the parts that its owner gave it. OctoPrint does not tell which parts there are.
  const cc2 = p.kind === 'cc2', octo = p.kind === 'octoprint', fans = FANS.map(([k, n], i) => [k, n, p.fans[i]] as const).filter((f, i) => cc2 || f[2] != null || (octo && !i));
  const facts: [string, string, string][] = [
    [t('Connection'), p.on ? t('connected') : tr(p.state), p.on ? 'ok' : 'bad'],
    [t('Alarms'), !p.on ? t('no data') : p.alarms?.length ? p.alarms.join(', ') : t('none'), p.alarms?.length ? 'bad' : ''],
    [t('Nozzle'), p.nozzle[1] ? t('{} of {} °C', degrees(p.nozzle[0]), Math.round(p.nozzle[1])) : degrees(p.nozzle[0]), 'hot'],
    [t('Bed'), p.bed[1] ? t('{} of {} °C', degrees(p.bed[0]), Math.round(p.bed[1])) : degrees(p.bed[0]), 'bed'],
    [t('Chamber'), degrees(p.chamber), ''],
    [t('Filament sensor'), p.filament == null ? t('no data') : p.filament ? t('filament present') : t('no filament'), p.filament === false ? 'warn' : ''],
    ...(octo || p.kind === 'bambu' ? [] : [[t('Position'), care.at.every((v) => v != null) ? care.at.map((v, i) => `${'XYZ'[i]} ${v!.toFixed(1)}`).join('  ') : t('no data'), ''] as [string, string, string],
    ...(p.obeys ? [[t('Axes homed'), homed ? t('yes') : care.homed ? t('only {}', care.homed.toUpperCase()) : t('no'), homed ? '' : 'dim'] as [string, string, string]] : [])]),
    ...[...fans.map(([, n, v]) => [n, v] as const), [t('Nozzle cooler'), care.fans[0]] as const, [t('Board fan'), care.fans[1]] as const].filter((f) => cc2 || f[1] != null).map(([n, v]): [string, string, string] => [n, share(v), '']),
    [t('Storage'), care.disk ? t('{} of {} free', gb(care.disk[0]), gb(care.disk[1])) : t('no data'), care.disk && care.disk[0] < 5e8 ? 'warn' : ''],
    ...(cc2 ? [[t('USB drive'), care.usb == null ? t('no data') : care.usb ? t('plugged in') : t('none'), ''] as [string, string, string]] : []),
    [t('Camera'), p.camera ? t('present') : t('none'), ''],
  ];
  return <Panel title={t('Diagnostics')}>
    {p.fault && <Fault p={p} />}
    <dl className="pairs many">{facts.map(([k, v, c]) => <div key={k}><dt>{k}</dt><dd className={c}>{v}</dd></div>)}</dl>
    <h3 className="day">{t('Controls')}</h3>
    <div className={care.blocked && p.obeys ? 'warn' : 'dim'} role="status">{(care.blocked && tr(care.blocked)) ?? t('These move and heat the real printer. Keep it in sight. They were tested against a simulated printer, so begin with a fan.')}</div>
    {p.obeys && <><label className="tick gap"><input type="checkbox" checked={safe} disabled={!!care.blocked} onChange={(e) => setSafe(e.target.checked)} />{t('I can see the printer, and its bed is empty')}</label>
    <fieldset disabled={off} className="ctl">
      <legend className="hush">{t('Printer controls')}</legend>
      <section><h4>{t('Fans')}</h4>{fans.map(([k, n, now]) => <div className="set" key={k} role="group" aria-label={n}><span>{n}</span>{[0, 50, 100].map((v) => <button type="button" key={v} className={now === v ? 'btn on' : 'btn'} aria-pressed={now === v} onClick={() => order({ order: 'fan', fan: k, part: v }, `${n}: ${v}%`)}>{v ? `${v}%` : t('Off')}</button>)}</div>)}
        <div className="dim">{octo ? t('OctoPrint does not report how fast the fan turns. Listen for it.') : t('Listen for each fan. The printer reports the speed that was set, not whether the fan turns.')}</div></section>
      <section><h4>{t('Movement')}</h4>
        <div className="set"><button type="button" className="btn wide" onClick={() => order({ order: 'home' }, t('Homing'))}>{t('Home all axes')}</button></div>
        {octo ? <div className="dim">{t('OctoPrint does not report where the nozzle is, so the app cannot keep it away from the plate. Move the axes in OctoPrint itself.')}</div> : <>
        <div className="set" role="group" aria-label={t('Distance')}><span>{t('Distance')}</span>{[1, 10, 50].map((v) => <button type="button" key={v} className={step === v ? 'btn on' : 'btn'} aria-pressed={step === v} onClick={() => setStep(v)}>{t('{} mm', v)}</button>)}</div>
        {AXES.map(([a, n, less, more]) => <div className="set two" key={a} role="group" aria-label={t('{} axis', n)}><span>{n}</span>{([[-1, less], [1, more]] as const).map(([d, w]) => <button type="button" key={d} className="btn" disabled={!homed} onClick={() => order({ order: 'move', axis: a, by: d * step }, t('{}: {} mm {}', n, step, w))}>{d < 0 ? '−' : '+'} {w}</button>)}</div>)}
        <div className="dim">{homed ? t('The nozzle always stays at least 5 mm above the plate.') : t('Home the axes first. The printer then knows where they are.')}</div></>}</section>
      <section><h4>{t('Heat')}</h4><form onSubmit={heat}>
        <label className="set two"><span>{t('Nozzle, °C')}</span><input className="box" inputMode="numeric" value={nozzle} onChange={(e) => setNozzle(e.target.value)} placeholder={care.limits ? t('up to {}', care.limits.nozzle) : ''} /></label>
        <label className="set two"><span>{t('Bed, °C')}</span><input className="box" inputMode="numeric" value={bed} onChange={(e) => setBed(e.target.value)} placeholder={care.limits ? t('up to {}', care.limits.bed) : ''} /></label>
        <div className="row"><button type="submit" className="btn" disabled={number(nozzle) == null && number(bed) == null}>{t('Heat up')}</button><button type="button" className="stop" onClick={() => order({ order: 'heat', nozzle: 0, bed: 0 }, t('All heat is off'))}>{t('Turn all heat off')}</button></div>
      </form><div className={care.heat ? 'hot' : 'dim'}>{care.heat ? t('The app turns the heat off in {} min.', Math.max(1, Math.ceil((care.heat - now) / 60000))) : t('The app turns the heat off after 15 minutes, as long as it runs and is connected.')}</div></section>
    </fieldset></>}
  </Panel>;
}
