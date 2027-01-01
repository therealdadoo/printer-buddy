import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { call, inApp } from './api';
import { useApp } from './ctx';
import { when } from './format';
import { t, tr } from './i18n';
import { Meter } from './parts';
import { Window } from './window';

/** A list of changes: lines with a dash become a list. Links and markup stay text. */
function Notes({ text }: { text: string }) {
  const lines = text.split('\n').map((l) => l.trim()).filter(Boolean);
  return <ul className="notes" lang="en">{lines.map((l, i) => <li key={i} className={/^[-*] /.test(l) ? '' : 'plain'}>{l.replace(/^([-*]|#+) /, '')}</li>)}</ul>;
}

/** New versions of the app: what is out, what it brings, and the button that installs it. */
export function UpdateWindow({ leave }: { leave: () => void }) {
  const { snap, act } = useApp();
  const u = snap.update, n = u.new, [own, setOwn] = useState('');
  useEffect(() => { let on = true; call<string>('update_notes').then((v) => on && setOwn(v), () => {}); return () => { on = false; }; }, []);
  const shut = () => { leave(); if (u.from || u.problem) act('update_seen', {}); };
  const open = () => (inApp ? invoke<void>('visit', { page: 'update' }) : call<string>('update_page').then((p) => void window.open(p, '_blank', 'noopener'))).catch(() => {});
  const works = u.step === 'looking' || u.step === 'loading' || u.step === 'installing', prints = snap.printers.some((p) => p.job);
  const site = u.page && <button type="button" className="btn" onClick={open}>{t('Open the download page')}</button>;
  return <Window name="update" label={t('Versions of this app')} cls="pick update" leave={shut} head={<><h2>{t('Versions of this app')}</h2><button type="button" className="btn" onClick={shut}>{t('Close')}<kbd className="after" aria-hidden="true">Esc</kbd></button></>}>
    <div className="told all">
      <div role="status">
        {u.from && <p className="ok">{t('The app was updated from version {} to {}. Your spools, printers and files are as before.', u.from, snap.version)}</p>}
        {u.problem && <p className="bad">{tr(u.problem)}</p>}
        {n ? <h3 className="warn">{t('Version {} is out', n.version)}</h3> : <h3>{t('This is version {}', snap.version)}</h3>}
        {!n && u.there && <p className="dim">{u.step === 'looking' ? t('Looking for a new version...') : u.checked ? t('No newer version was found. Last look: {}', when(u.checked)) : t('The app has not looked for a new version yet.')}</p>}
        {!u.there && !u.page && <p className="dim">{t('The app is not published yet, so there is no place to look for new versions. Until then it contacts nobody.')}</p>}
        {!u.there && u.page && <p className="dim">{t('This copy of the app cannot install new versions by itself. You find them on the download page.')}</p>}
      </div>
      {n && <>
        <Notes text={n.notes} />
        {u.step === 'loading' && <div className="work"><div className="note"><span className="one">{t('Loading version {}', n.version)}</span><Meter part={u.part} cls="main" /><span className="n">{Math.floor(u.part * 100)}%</span></div></div>}
        {u.step === 'installing' && <p>{t('Installing. The app closes now and opens again by itself.')}</p>}
        {!works && <p className="dim">{t('The app closes for some seconds and opens again by itself. Your spools, printers and settings stay.')}{prints && <>{' '}{t('A print is running. The printer goes on by itself, and the app counts the filament of that time afterwards.')}</>}</p>}
      </>}
      <div className="row gap">
        {n && <button type="button" className="go" disabled={works} onClick={() => act('update_install', {})}>{u.step === 'loaded' ? t('Install now') : t('Load and install version {}', n.version)}</button>}
        {u.there && <button type="button" className={n ? 'btn' : 'go'} disabled={works} onClick={() => act('update_look', {})}>{u.step === 'looking' ? t('Checking...') : t('Check now')}</button>}
        {n && !n.skipped && <button type="button" className="btn" disabled={works} onClick={() => act('update_skip', { version: n.version }, t('You are not reminded of version {}', n.version))}>{t('Do not remind me of this version')}</button>}
        {site}
      </div>
      {u.there && <div className="option gap"><div><strong>{t('Look for new versions every day')}</strong><div className="dim">{t('Reads one small file from this app\'s page on GitHub. Nothing about you or your printers is sent. Like every website, GitHub sees the internet address that asks.')}</div></div><button type="button" role="switch" aria-label={t('Look for new versions every day')} aria-checked={u.auto} className={u.auto ? 'btn on' : 'btn'} onClick={() => act('set', { key: 'updates', value: u.auto ? 'off' : 'on' }, u.auto ? t('The app only looks for new versions when you ask') : t('The app looks for new versions every day'))}>{u.auto ? t('On') : t('Off')}</button></div>}
      {!n && own && <><h3>{t('New in version {}', snap.version)}</h3><Notes text={own} /></>}
    </div>
  </Window>;
}
