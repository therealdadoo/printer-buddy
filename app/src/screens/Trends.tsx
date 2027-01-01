import { useEffect, useRef, useState, type PointerEvent, type ReactNode } from 'react';
import { call, type History, type Printer, type Sample } from '../api';
import { useApp } from '../ctx';
import { countDays as days_, date, degrees, grams, hour, recent, span } from '../format';
import { Panel } from '../parts';
import { t, tr } from '../i18n';
import { useKept } from './Files';

/** The lower part of the Dashboard. */
export function Trends({ p }: { p: Printer }) {
  const { snap } = useApp();
  const [kept, setAll] = useKept('trends.all', false);
  const several = snap.printers.length > 1, all = several && kept;
  const h = usePoll<History>('history', all ? null : p.id, 15_000, all ? snap.printers.map((x) => `${x.job?.file} ${x.state}`).join() : `${p.job?.file} ${p.state}`);
  const v = usePoll<Sample[]>('temperatures', p.id, 10_000, p.on);
  return <>{several && <div className="row" role="group" aria-label={t('Filament and prints of')}><span className="dim">{t('Filament and prints of')}</span>{[false, true].map((x) => <button type="button" key={String(x)} className={x === all ? 'btn on' : 'btn'} aria-pressed={x === all} onClick={() => setAll(x)}>{x ? t('All printers') : p.name}</button>)}</div>}
    <div className="low"><Used h={h} /><Prints h={h} all={all} /><Warmth p={p} v={v ?? []} /></div></>;
}

/** Asks again after a while, and at once when `key` changes. */
function usePoll<T>(name: string, printer: number | null, ms: number, key: unknown): T | null {
  const [v, setV] = useState<T | null>(null);
  useEffect(() => {
    let on = true, timer = 0;
    const loop = () => call<T>(name, { printer }).then((x) => { if (on) setV(x); }, () => {}).finally(() => { if (on) timer = window.setTimeout(loop, ms); });
    loop();
    return () => { on = false; clearTimeout(timer); };
  }, [name, printer, ms, key]);
  return v;
}

const H = 190, TOP = 14, LOW = 164;
/** Draws at the true width, so that the text keeps its size. `at` gets the pointer's place and the width, or null when it leaves. */
function Chart({ label, at, children }: { label: string; at: (x: number | null, width: number) => void; children: (width: number) => ReactNode }) {
  const box = useRef<HTMLDivElement>(null);
  const [w, setW] = useState(0);
  useEffect(() => {
    const o = new ResizeObserver(([e]) => setW(Math.floor(e.contentRect.width)));
    o.observe(box.current!);
    return () => o.disconnect();
  }, []);
  const move = (e: PointerEvent) => at(e.clientX - box.current!.getBoundingClientRect().left, w);
  return <div ref={box} className="chart" onPointerMove={move} onPointerDown={move} onPointerLeave={() => at(null, w)}>{w > 0 && <svg width={w} height={H} role="img" aria-label={label}>{children(w)}</svg>}</div>;
}
const Rules = ({ marks, top, left, right, unit }: { marks: number[]; top: number; left: number; right: number; unit: string }) => <>{marks.map((v) => {
  const y = LOW - (LOW - TOP) * v / top;
  return <g key={v}><line x1={left} x2={right} y1={y} y2={y} stroke="var(--line)" strokeOpacity={v ? 0.45 : 1} /><text x={left - 8} y={y + 4} textAnchor="end">{v} {unit}</text></g>;
})}</>;

const weight = (g: number) => (g >= 1000 ? t('{} kg', (g / 1000).toFixed(2)) : grams(g));
const sum = (v: { g: number }[]) => v.reduce((a, d) => a + d.g, 0);

function Used({ h }: { h: History | null }) {
  const { snap } = useApp();
  const [on, setOn] = useState<number | null>(null);
  const days = h?.days ?? [], total = sum(days), most = Math.max(...days.map((d) => d.g), 0), last = days.length - 1;
  const step = [10, 25, 50, 100, 200, 250, 500, 1000, 2000, 5000].find((s) => s * 2 >= most) ?? most;
  const L = 62, name = (n: number) => (n === last ? t('today') : date(days[n].t));
  // Too short a time says nothing about a rate.
  const known = h?.first ? Math.min(14, (snap.now - h.first) / 86_400_000) : 0;
  const lasts = known >= 3 && total >= 50 ? Math.round(1000 / (total / known)) : 0;
  return <Panel title={t('Filament used, last 14 days')} tone="cfil">
    <div className="read"><span><span className="big fil">{h ? weight(total) : ''}</span> <span className="dim">{t('in 14 days')}</span></span>
      <span>{on != null && days[on] ? `${name(on)}: ${grams(days[on].g)}` : h ? t('{} in the last 7 days', weight(sum(days.slice(7)))) : ''}</span></div>
    <Chart label={t('Filament per day: {}', days.map((_, n) => `${name(n)} ${grams(days[n].g)}`).join(', '))} at={(x, w) => { const n = x == null ? -1 : Math.floor((x - L) / ((w - L) / 14)); setOn(n >= 0 && n <= last ? n : null); }}>{(w) => {
      const slot = (w - L) / 14, bar = Math.min(26, slot - 4), every = slot * 2 >= 52 ? 2 : 4;
      return <>
        <Rules marks={[0, step, step * 2]} top={step * 2} left={L} right={w} unit="g" />
        {days.map((d, n) => {
          const x = L + slot * n + (slot - bar) / 2, y = LOW - (LOW - TOP) * d.g / (step * 2), r = Math.min(3, LOW - y);
          return <g key={d.t}>
            {on === n && <rect x={L + slot * n} width={slot} y={TOP} height={LOW - TOP} fill="var(--raise)" />}
            {d.g > 0 && <path d={`M${x} ${LOW}V${y + r}q0-${r} ${r}-${r}H${x + bar - r}q${r} 0 ${r} ${r}V${LOW}z`} fill="var(--fil)" />}
            {(last - n) % every === 0 && <text x={n === last ? w : x + bar / 2} y={LOW + 19} textAnchor={n === last ? 'end' : 'middle'}>{name(n)}</text>}
          </g>;
        })}
      </>;
    }}</Chart>
    <div className="dim gap">{!h ? '' : [
      lasts ? (h.unknown ? t('At this rate a 1 kg spool lasts at most about {}.', days_(lasts)) : t('At this rate a 1 kg spool lasts about {}.', days_(lasts))) : !total && !h.unknown ? t('Nothing was printed in these days.') : '',
      h.unknown ? (h.unknown === 1 ? t('1 print with an unknown amount is not included.') : t('{} prints with unknown amounts are not included.', h.unknown)) : '',
    ].filter(Boolean).join(' ')}</div>
  </Panel>;
}

function Prints({ h, all: every }: { h: History | null; all: boolean }) {
  const { snap } = useApp();
  const all = h?.prints ?? [], done = all.filter((x) => x.result === 'completed').length;
  return <Panel title={t('Recent prints')} tone="cok">
    {all.length ? <>
      <table className="t last">
        <thead><tr><th scope="col">{t('File')}</th><th scope="col" className="ended">{t('Ended')}</th><th scope="col">{t('Result')}</th>{every ? <th scope="col">{t('Printer')}</th> : <th scope="col" className="n">{t('Time')}</th>}<th scope="col" className="n">{t('Filament')}</th></tr></thead>
        <tbody>{all.slice(0, 7).map((x) => <tr key={`${x.printer} ${x.ended} ${x.file}`}>
          <td className="one" title={t('{}, ended {}', x.file, recent(x.ended, snap.now))}>{x.file}</td>
          <td className="dim ended">{recent(x.ended, snap.now)}</td>
          <td className={x.result === 'completed' ? 'ok' : 'warn'}>{x.result === 'completed' ? t('done') : tr(x.result ?? 'ended')}</td>
          {every ? <td className="one">{snap.printers.find((p) => p.id === x.printer)?.name}</td> : <td className="n">{span(x.secs)}</td>}
          <td className={x.grams == null ? 'n dim' : 'n'}>{x.grams == null ? t('not known') : `${x.about ? '~' : ''}${grams(x.grams)}`}</td>
        </tr>)}</tbody>
      </table>
      <div className="dim gap">{all.length === 1 ? (done ? t('It finished.') : t('It did not finish.')) : done === all.length ? t('All of the last {} prints finished.', all.length) : t('{} of the last {} prints finished.', done, all.length)}</div>
    </> : <div>{h ? t('Finished prints appear here.') : ''}</div>}
  </Panel>;
}

/** How well the nozzle kept its present target, once it had reached it. */
function held(v: Sample[]): string {
  const goal = v.at(-1)?.[2] ?? 0;
  if (goal < 100) return '';
  let from = v.length;
  while (from && v[from - 1][1] != null && v[from - 1][2] === goal) from--;
  const run = v.slice(from), at = run.findIndex((s) => Math.abs(s[1]! - goal) <= 2);
  if (at < 0) return '';
  const kept = run.slice(at), mins = Math.round((kept.at(-1)![0] - kept[0][0]) / 60_000);
  if (mins < 2) return '';
  return t('Nozzle within {} °C of {} °C for the last {} min.', Math.max(1, Math.ceil(Math.max(...kept.map((s) => Math.abs(s[1]! - goal))))), goal, mins);
}

function Warmth({ p, v }: { p: Printer; v: Sample[] }) {
  const { snap } = useApp();
  /** Where the pointer is, from 0 at the left end of the hour to 1. */
  const [x, setX] = useState<number | null>(null);
  const L = 62, R = 62, HOUR = 3_600_000, end = v.length ? Math.max(snap.now, v.at(-1)![0]) : snap.now, start = end - HOUR;
  const most = Math.max(60, ...v.map((s) => Math.max(s[1] ?? 0, s[3] ?? 0))), step = most > 150 ? 100 : 50, top = Math.ceil(most / step) * step;
  const when = x == null ? null : start + HOUR * x;
  const near = when == null ? null : v.filter((s) => s[1] != null).reduce<Sample | null>((a, s) => (!a || Math.abs(s[0] - when) < Math.abs(a[0] - when) ? s : a), null);
  const shown = near && Math.abs(near[0] - when!) < 120_000 ? near : null;
  return <Panel title={t('Temperatures, last 60 minutes')} tone="chot">
    <div className="read"><span><span className="big hot">{degrees(shown ? shown[1] : p.nozzle[0])}</span> <span className="dim">{t('nozzle')}</span></span>{shown && <span>{hour(shown[0])}</span>}<span><span className="big bed">{degrees(shown ? shown[3] : p.bed[0])}</span> <span className="dim">{t('bed')}</span></span></div>
    <Chart label={t('Nozzle {}, bed {}. {}', degrees(p.nozzle[0]), degrees(p.bed[0]), held(v))} at={(x, w) => setX(x == null ? null : (x - L) / (w - L - R))}>{(w) => {
      const X = (t: number) => L + (w - L - R) * (t - start) / HOUR, Y = (d: number) => LOW - (LOW - TOP) * d / top;
      const line = (n: 1 | 3) => { let pen = false; return v.map((s) => { const d = s[n]; if (d == null || s[0] < start) { pen = false; return ''; } const c = `${pen ? 'L' : 'M'}${X(s[0]).toFixed(1)} ${Y(d).toFixed(1)}`; pen = true; return c; }).join(''); };
      const lastOf = v.at(-1), here = lastOf && lastOf[1] != null ? [Y(lastOf[1]), Y(lastOf[3] ?? 0)] : null;
      // The names keep apart when both are cold.
      if (here && here[1] - here[0] < 16) { const m = (here[0] + here[1]) / 2; here[0] = Math.min(m - 8, LOW - 16); here[1] = here[0] + 16; }
      return <>
        <Rules marks={Array.from({ length: top / step + 1 }, (_, n) => n * step)} top={top} left={L} right={w - R} unit="°C" />
        {shown && <line x1={X(shown[0])} x2={X(shown[0])} y1={TOP} y2={LOW} stroke="var(--dim)" />}
        <path d={line(3)} fill={t('none')} stroke="var(--bed)" strokeWidth="2" strokeLinejoin="round" strokeLinecap="round" />
        <path d={line(1)} fill={t('none')} stroke="var(--hot)" strokeWidth="2" strokeLinejoin="round" strokeLinecap="round" />
        {here && <><text x={w - R + 8} y={here[0] + 4} className="name">{t('Nozzle')}</text><text x={w - R + 8} y={here[1] + 4} className="name">{t('Bed')}</text></>}
        <text x={L} y={LOW + 19} textAnchor="middle">{hour(start)}</text><text x={(L + w - R) / 2} y={LOW + 19} textAnchor="middle">{hour(start + HOUR / 2)}</text><text x={w - R} y={LOW + 19} textAnchor="middle">{t('now')}</text>
      </>;
    }}</Chart>
    <div className="dim gap">{!v.length ? t('The lines begin when the printer is connected.') : held(v) || (end - v[0][0] < HOUR - 60_000 ? t('The app has recorded since {}.', hour(v[0][0])) : t('Point at the chart to see earlier values.'))}</div>
  </Panel>;
}
