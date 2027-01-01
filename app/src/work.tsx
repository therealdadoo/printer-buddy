import { useApp } from './ctx';
import { Meter } from './parts';
import { STEP } from './print';
import { t } from './i18n';

const percent = (part: number) => `${Math.floor(part * 100)}%`;

/** What goes on in the background, on every page: files being sliced, and those on their way to a printer. */
export function WorkStrip() {
  const { snap, go, show, pick, act } = useApp();
  const { now, waiting, done } = snap.work;
  const sending = snap.printers.filter((p) => p.sending);
  if (!now && !waiting.length && !done && !sending.length) return null;
  return <div className="work" role="group" aria-label={t('In the background')}>
    {now ? <button type="button" key={now.path} title={now.name} onClick={() => show(now.path)}><span className="one">{t('{} slices {}', now.by, now.name)}</span><Meter part={now.part} cls="plan" /><span className="n">{now.said ? '' : '~'}{percent(now.part)}</span>{!!waiting.length && <span className="dim n">{t('{} waiting', waiting.length)}</span>}</button>
      : waiting.length ? <button type="button" title={waiting.join('\n')} onClick={() => go('Files')}><span className="one dim">{t('{} waiting for the slicer', waiting.length)}</span></button>
        : done && <div className="note" title={done.name}><span className={done.good ? 'one ok' : 'one bad'}>{done.good ? t('Sliced: {}', done.name) : t('Could not be sliced: {}', done.name)}</span></div>}
    {sending.map((p) => { const s = p.sending!; return s.problem ? <div className="note" key={p.id}><button type="button" className="one bad" title={s.name} onClick={() => { pick(p.id); go('Files'); }}>{t('{} was not started', s.name)}</button><button type="button" className="shut" aria-label={t('Close this message')} title={t('Close this message')} onClick={() => act('print_cancel', { printer: p.id })}>✕</button></div>
      : <button type="button" key={p.id} title={s.name} onClick={() => { pick(p.id); go('Files'); }}><span className="one">{p.name}: {STEP[s.step]} {s.name}</span><Meter part={s.part} cls="main" /><span className="n">{percent(s.part)}</span></button>; })}
  </div>;
}
