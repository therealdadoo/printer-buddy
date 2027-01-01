import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { call, inApp, type Copy } from './api';
import { useApp } from './ctx';
import { stamp as when } from './format';
import { t, tr } from './i18n';
import { Window } from './window';

const WHY: Record<string, string> = { day: t('daily'), version: t('before a new version'), restore: t('before a copy was brought back'), asked: t('made by you') };
const size = (bytes: number) => (bytes < 1e6 ? t('{} kB', Math.max(1, Math.round(bytes / 1e3))) : t('{} MB', (bytes / 1e6).toFixed(1)));

/** Copies of the spools, prints and settings: when they were made, what is in them, and the way back to one. */
export function BackupWindow({ leave }: { leave: () => void }) {
  const { snap, act } = useApp();
  const b = snap.backup, [all, setAll] = useState<Copy[] | null>(null), [ask, setAsk] = useState<Copy | null>(null), [bad, setBad] = useState(''), [busy, setBusy] = useState(false), [again, setAgain] = useState(false);
  useEffect(() => { let on = true; call<Copy[]>('backup_list').then((v) => on && setAll(v), (e) => on && setBad(tr(String(e)))); return () => { on = false; }; }, [b.last]);
  const shut = () => { leave(); if (b.back || b.failed) act('backup_seen', {}); };
  const make = async () => { setBusy(true); setBad(''); await call('backup_now').catch((e) => setBad(tr(String(e)))); await act('snapshot', {}); setBusy(false); };
  const bring = async (c: Copy) => {
    setBusy(true); setBad('');
    try { await (inApp ? invoke('bring_back', { file: c.file }) : call('backup_restore', { file: c.file })); setAgain(true); } catch (e) { setBad(tr(String(e))); setBusy(false); }
    setAsk(null);
  };
  return <Window name="backup" label={t('Copies of your data')} cls="pick update" leave={shut} head={<><h2>{t('Copies of your data')}</h2><button type="button" className="btn" onClick={shut}>{t('Close')}<kbd className="after" aria-hidden="true">Esc</kbd></button></>}>
    <div className="told all">
      <div role="status">
        {b.back && (b.back.damaged
          ? <p className="warn">{t('The file with your data was damaged and could not be read. The app went back to the copy of {}. Weigh your spools if you printed after that.', when(b.back.made))}</p>
          : <p className="ok">{t('The copy of {} is back. What was there before is in the list as a copy, too.', when(b.back.made))}</p>)}
        {(b.failed || b.problem) && <p className="bad">{tr(b.failed ?? b.problem!)}</p>}
        {bad && <p className="bad">{bad}</p>}
        {again && <p>{t('The app starts again now with this copy.')}</p>}
      </div>
      <p>{t('The app copies its spools, prints, projects, printers and settings once a day, and before a new version starts for the first time. Access codes and your print files are not part of it.')}</p>
      {ask && !again && <div className="tile gap" role="alertdialog" aria-label={t('Bring this copy back')}>
        <div><strong>{t('Go back to {}?', when(ask.made))}</strong></div>
        <div>{t('Weigh-ins, spools and settings from after that time are gone from the app. A copy of today\'s data is made first, so you can undo this.')}{snap.printers.some((p) => p.job) && <>{' '}<span className="warn">{t('A print is running. It goes on, but its filament may be counted less exactly.')}</span></>}</div>
        <div className="row gap"><button type="button" className="go" disabled={busy} onClick={() => bring(ask)}>{t('Bring it back and start the app again')}</button><button type="button" className="btn" disabled={busy} onClick={() => setAsk(null)}>{t('Cancel')}</button></div>
      </div>}
      <div className="row gap">
        <button type="button" className="go" disabled={busy} onClick={make}>{t('Make a copy now')}</button>
        {inApp && <button type="button" className="btn" onClick={() => invoke('open_backups').catch((e) => setBad(tr(String(e))))}>{t('Open the folder')}</button>}
      </div>
      {all && !all.length && <p className="dim">{t('No copy yet. The first one is made as soon as you have a spool or a printer.')}</p>}
      {!!all?.length && <div className="scroll gap"><table className="t"><thead><tr><th scope="col">{t('Made')}</th><th scope="col">{t('Why')}</th><th scope="col" className="n">{t('Spools')}</th><th scope="col" className="n">{t('Prints')}</th><th scope="col" className="n">{t('Size')}</th><th scope="col"><span className="hush">{t('Bring back')}</span></th></tr></thead>
        <tbody>{all.map((c) => <tr key={c.file}><td>{when(c.made)}{!c.why && <span className="dim leaves">{c.file}</span>}</td><td>{c.why ? WHY[c.why] : t('put there by you')}</td>
          {c.problem ? <td colSpan={4} className="warn">{tr(c.problem)}</td> : <><td className="n">{c.spools}</td><td className="n">{c.prints}</td><td className="n">{size(c.size)}</td><td><button type="button" className="btn" disabled={busy} aria-label={t('Bring back the copy of {}', when(c.made))} onClick={() => setAsk(c)}>{t('Bring back')}</button></td></>}</tr>)}</tbody></table></div>}
      <p className="dim gap">{t('These copies are on this computer. To be safe from a broken disk, copy the folder to another place now and then.')}</p>
    </div>
  </Window>;
}
