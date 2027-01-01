import { Fragment, useEffect, useMemo, useState, type RefObject } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { call, inApp, type LogLine } from '../api';
import { useApp } from '../ctx';
import { dayName } from '../format';
import { Key, LogRows, Panel } from '../parts';
import { useKept } from './Files';
import { t } from '../i18n';

const FILTERS = [['main', t('Important')], ['', t('Everything')], ['print', t('Prints')], ['spool', t('Spools')], ['care', t('Maintenance')], ['files', t('Files')], ['status', t('Printer status')], ['link', t('Connection')], ['warn', t('Warnings')]];

export function Logs({ box, find, setFind }: { box: RefObject<HTMLInputElement | null>; find: string; setFind: (s: string) => void }) {
  const { snap, say, report } = useApp();
  const [kind, setKind] = useKept('logs.kind', 'main');
  const [only, setOnly] = useKept<number | null>('logs.printer', null);
  const several = snap.printers.length > 1, printer = several && snap.printers.some((p) => p.id === only) ? only : null;
  const [lines, setLines] = useState<LogLine[] | null>(null);
  const newest = snap.events[0]?.id;
  useEffect(() => { let on = true; call<LogLine[]>('events', { kind, find, printer }).then((v) => on && setLines(v), () => {}); return () => { on = false; }; }, [kind, find, printer, newest]);
  const today = new Date(snap.now).toDateString();
  // The lines come newest first, so each day is one run of them.
  const days = useMemo(() => {
    const out: { day: string; lines: LogLine[] }[] = [];
    for (const l of lines ?? []) {
      const day = new Date(l.t).toDateString();
      if (out[out.length - 1]?.day !== day) out.push({ day, lines: [] });
      out[out.length - 1].lines.push(l);
    }
    return out;
  }, [lines]);
  return <Panel title={t('Logs')} style={{ flex: 1 }}>
    <div className="row" style={{ marginBottom: 12 }}>
      {FILTERS.map(([k, n]) => <button type="button" key={k} className={k === kind ? 'btn on' : 'btn'} aria-pressed={k === kind} onClick={() => setKind(k)}>{n}</button>)}
      <label style={{ flex: '1 1 260px', display: 'flex', alignItems: 'center', gap: 8 }}><span className="dim" style={{ flex: 'none' }}>{t('find')}<Key k="/" /></span><input className="box" ref={box} value={find} onChange={(e) => setFind(e.target.value)} placeholder={t('a printer, spool or word')} /></label>
      {inApp && <button type="button" className="btn" onClick={() => invoke('open_logs').catch((e) => say(String(e), true))}>{t('Open the text files')}</button>}
      <button type="button" className="btn" onClick={report}>{t('Report a problem')}</button>
    </div>
    {several && <div className="row" role="group" aria-label={t('Lines of')} style={{ marginBottom: 12 }}><span className="dim">{t('Lines of')}</span>{[{ id: null, name: t('All printers') }, ...snap.printers].map((p) => <button type="button" key={p.id} className={p.id === printer ? 'btn on' : 'btn'} aria-pressed={p.id === printer} onClick={() => setOnly(p.id)}>{p.name}</button>)}</div>}
    {days.map((d) => <Fragment key={d.day}><h3 className="day">{dayName(d.lines[0].t, d.day === today)}</h3><LogRows lines={d.lines} /></Fragment>)}
    {lines && !lines.length && <div className="row dim">{find ? t('No lines match.') : t('Nothing here yet.')}{(kind !== '' || printer != null) && <button type="button" className="btn" onClick={() => { setKind(''); setOnly(null); }}>{find ? t('Search everything') : t('Show everything')}</button>}</div>}
  </Panel>;
}
