import { Fragment } from 'react';
import type { Folder, Printer, Snapshot } from '../api';
import { useApp } from '../ctx';
import { span, time } from '../format';
import { Panel } from '../parts';
import { t, tr } from '../i18n';

/** flow: data is moving now. idle: there, nothing to move. wait: trying. rest: switched off by the user. off: cannot be reached. */
type State = 'flow' | 'idle' | 'wait' | 'rest' | 'off';
interface Stage { key: string; name: string; state: State; status: string; note: string; /** On the line, and under it. */ on: string; under?: string; /** The data goes to this place instead of coming from it. */ to?: boolean; tone: string; open: () => void }

const files = (n: number) => (n === 1 ? t('1 print file') : t('{} print files', n));

function folder(f: Folder): Omit<Stage, 'open'> {
  const base = { key: `f${f.id}`, name: f.path, tone: 'cplan', on: t('files') };
  if (f.problem) return { ...base, state: 'off', status: t('not available'), note: tr(f.problem), on: t('no files'), under: t('looks again by itself') };
  if (f.reading) return { ...base, state: 'flow', status: t('being read'), note: files(f.files), on: t('reading shapes') };
  return { ...base, state: f.checked ? 'idle' : 'wait', status: f.checked ? t('available') : t('opening'), note: files(f.files), under: f.checked ? t('checked {}', time(f.checked)) : '' };
}

function slicer(s: Snapshot['slicers'][number] | undefined, several: boolean): Omit<Stage, 'open'> {
  const base = { key: `s${s?.id}`, name: s?.name ?? t('Slicer'), tone: 'cfil', on: t('exact numbers') };
  if (!s) return { ...base, state: 'rest', status: t('not found'), note: t('Only needed for exact numbers'), on: t('not in use') };
  if (s.problem) return { ...base, state: 'off', status: t('needs attention'), note: tr(s.problem), on: t('no numbers') };
  if (s.now) return { ...base, state: 'flow', status: t('slicing'), note: s.now, under: s.waiting ? t('{} more waiting', s.waiting) : '' };
  return { ...base, state: 'idle', status: t('available'), note: several ? t('for {}', s.for.join(', ')) : t('Nothing to slice') };
}

function printer(p: Printer, now: number): Omit<Stage, 'open'> {
  const base = { key: `p${p.id}`, name: p.name, tone: 'cok', note: p.host };
  if (p.sending && !p.sending.problem) return { ...base, tone: 'cok', state: 'flow', to: true, status: tr(p.state), on: p.sending.step === 'sending' ? t('sending {}%', Math.round(p.sending.part * 100)) : t('starting the print'), under: p.sending.name };
  if (p.on) {
    const quiet = Math.max(0, now - p.heard) / 1000;
    return { ...base, state: p.rate ? 'flow' : 'idle', status: tr(p.state), on: p.rate ? t('live data') : t('connected'), under: p.rate ? t('{} messages/s', p.rate.toFixed(1)) : t('quiet for {}', quiet < 60 ? `${Math.round(quiet)} s` : span(quiet)) };
  }
  if (p.state === 'connecting') return { ...base, state: 'wait', status: t('connecting'), on: t('connecting') };
  if (!p.link) return { ...base, state: 'rest', status: t('disconnected'), on: t('switched off') };
  return { ...base, state: 'off', status: tr(p.state), on: t('offline'), under: p.state === 'wrong access code' ? t('enter the code again') : p.heard ? t('last heard {}', time(p.heard)) : t('tries again by itself') };
}

/** What the app reads from and sends to, and whether data is moving there right now. */
export function Pipeline() {
  const { snap, go, pick } = useApp();
  if (!snap.printers.length && !snap.folders.length) return null;
  const left: Stage[] = [...snap.folders.map(folder), ...(snap.slicers.length ? snap.slicers : [undefined]).map((s) => slicer(s, snap.printers.length > 1))].map((s) => ({ ...s, open: () => go('Files') }));
  const right: Stage[] = snap.printers.map((p) => ({ ...printer(p, snap.now), open: () => pick(p.id) }));
  // What the user switched off, or does not have, is not missed.
  const all = [...left, ...right].filter((s) => s.state !== 'rest'), lost = all.some((s) => s.state === 'off'), there = all.filter((s) => s.state === 'flow' || s.state === 'idle').length, moving = all.filter((s) => s.state === 'flow').length;
  return <Panel title={t('How everything connects')}>
    <div className="pipe">
      <div className="ends">
        {left.map((s) => <div className={`leg ${s.tone} ${s.state}`} key={s.key}><Place s={s} /><Line s={s} right /></div>)}
        {!snap.folders.length && <div className="dim">{t('No print folders yet. Add them on the Files screen.')}</div>}
      </div>
      <div className="hub"><strong className="main">{'printer-buddy'}</strong><span className="dim">{t('this computer')}</span><span className={lost ? 'bad' : there < all.length ? 'warn' : 'ok'}>{there < all.length ? t('{} of {} available', there, all.length) : t('all available')}</span><span className="dim">{moving === 1 ? t('data on 1 line') : moving ? t('data on {} lines', moving) : t('waiting for data')}</span></div>
      <div className="ends">
        {right.map((s) => <div className={`leg ${s.tone} ${s.state}`} key={s.key}><Line s={s} right={!!s.to} /><Place s={s} /></div>)}
        {!right.length && <div className="dim">{t('No printer yet.')}</div>}
      </div>
    </div>
  </Panel>;
}

function Place({ s }: { s: Stage }) {
  return <button type="button" className="place" onClick={s.open} title={`${s.name}: ${s.status}. ${s.note}`}>
    <strong className="any">{s.name.split(/(?<=[\\/])/).map((x, i) => <Fragment key={i}>{x}<wbr /></Fragment>)}</strong>
    <span className="lamp"><i aria-hidden="true">{s.state === 'off' ? '✕' : s.state === 'rest' ? '○' : '●'}</i> {s.status}</span>
    <span className={s.state === 'off' ? 'dim any' : 'dim one'}>{s.note}</span>
  </button>;
}

function Line({ s, right }: { s: Stage; right: boolean }) {
  return <div className="line"><span className="one">{s.on}</span><span className={right ? 'lane' : 'lane back'} aria-hidden="true"><i /></span><span className="dim one">{s.under || '\u00a0'}</span></div>;
}
