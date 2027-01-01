import { useEffect, useRef, useState, type FormEvent } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { call, inApp, listless, type Found, type Printer, type Spool } from '../api';
import { stateClass, useApp } from '../ctx';
import { degrees, time, when } from '../format';
import { Fault, Key, Meter, Panel } from '../parts';
import { Pipeline } from './Pipeline';
import { t, tr } from '../i18n';
import { Untested } from '../beta';
import { printerMenu } from '../menu';

export function Printers() {
  const { snap, printer: p, pick, adding, setAdding } = useApp();
  return <>
    <Pipeline />
    {adding && <Add />}
    <div className={p ? 'desk' : 'desk alone'}>
      <div className="pile">
        {(!!snap.printers.length || !adding) && <Panel title={t('Your printers')}>
          {!!snap.printers.length && <div className="scroll"><table className="t">
            <thead><tr><th scope="col">{t('Printer')}</th><th scope="col">{t('Status')}</th><th scope="col">{t('Spool')}</th></tr></thead>
            <tbody>{snap.printers.map((x) => <tr key={x.id} {...printerMenu(x.id)} className={x.id === p?.id ? 'on' : ''}>
              <th scope="row"><button type="button" aria-pressed={x.id === p?.id} onClick={() => pick(x.id)}>{x.name}</button></th>
              <td className={stateClass(x)}>● {tr(x.state)}</td><td>{spoolOf(snap.spools, x)}</td>
            </tr>)}</tbody></table></div>}
          {!adding && <button type="button" className="go gap" onClick={() => setAdding(true)}>{t('Add a printer')}<Key k="a" /></button>}
        </Panel>}
        {inApp && <ThisPc />}
      </div>
      {p && <Details key={p.id} p={p} />}
    </div>
  </>;
}

const spoolOf = (all: Spool[], p: Printer) => all.find((s) => s.id === p.spool)?.name ?? t('none');

const MAKES = [
  ['Centauri Carbon 2', t('Its network settings show both. It needs its LAN Only mode.')],
  ['Bambu Lab', t('Its network settings show both, on some models under LAN Only. The app only reads from it.')],
  ['Prusa', t('Settings, Network, PrusaLink on its screen shows both. The user name is not needed.')],
  ['Klipper', t('The address of its web page, such as Mainsail or Fluidd. Most need no key.')],
  ['OctoPrint', t('The address of its web page. It asks you there before it lets the app in.')],
] as const;

let asking = 0;
/** Whoever asks OctoPrint for a key gives up. */
export const stopAsking = () => { asking++; };

function Add() {
  const { act, setAdding, pick } = useApp();
  const [found, setFound] = useState<Found[] | null>(null);
  const [address, setAddress] = useState('');
  const [code, setCode] = useState('');
  const [name, setName] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  // An OctoPrint is there, and it can be asked for a key; then the question is open in it.
  const [octo, setOcto] = useState(false), [sign, setSign] = useState<{ address: string; sign: string } | null>(null);
  const codeBox = useRef<HTMLInputElement>(null), nameBox = useRef<HTMLInputElement>(null);
  const search = () => { setFound(null); call<Found[]>('search').then(setFound, () => setFound([])); };
  const seen = useRef(false);
  useEffect(() => { seen.current = true; if (!found) search(); return () => { seen.current = false; }; }, []);
  const connect = async (e?: FormEvent, address1 = address, code1 = code) => {
    e?.preventDefault();
    setBusy(true); setError('');
    try {
      const id = await call<number>('add_printer', { address: address1, code: code1, name });
      setAdding(false);
      // Who is on another page by now keeps the printer that is chosen there.
      if (seen.current) pick(id);
      await act('snapshot', {}, t('Printer added. Connecting now.'));
    } catch (x) { setError(tr(String(x))); if (String(x).startsWith('OctoPrint asks for a key')) setOcto(true); }
    setBusy(false);
  };
  const latest = useRef(connect);
  latest.current = connect;
  const ask = async () => {
    setError('');
    const mine = ++asking;
    try {
      const s = await call<{ address: string; sign: string }>('ask_access', { address });
      setSign(s);
      // OctoPrint drops the question when nobody asks for the answer for some seconds, so this goes on
      // while another page is shown.
      while (mine === asking) {
        const key = await call<string | null>('access', s);
        if (key && mine === asking) { setSign(null); setCode(key); await latest.current(undefined, s.address, key); return; }
        await new Promise((r) => setTimeout(r, 1000));
      }
    } catch (x) { if (mine === asking) { setSign(null); setError(tr(String(x))); } }
  };
  return <Panel title={t('Add a printer')} tone="chot">
    <div style={{ display: 'flex', flexWrap: 'wrap', gap: '16px 28px' }}>
      <div style={{ flex: '1 1 320px' }}>
        <div className="row" style={{ marginBottom: 8, justifyContent: 'space-between' }}><span role="status">{found === null ? t('Searching your network...') : found.length ? t('Found on your network') : t('No new printers found')}</span><button type="button" className="btn" disabled={found === null} onClick={search}>{t('Search again')}</button></div>
        <div style={{ display: 'grid', gap: 8 }}>{found?.map((f) => <button type="button" key={f.host} className="btn" onClick={() => { setAddress(f.host); setName(f.name); setOcto(f.kind === 'octoprint'); (f.needs_code || f.kind === 'cc2' ? codeBox : nameBox).current?.focus(); }}><strong>{f.name}</strong><span className="dim" style={{ display: 'block' }}>{f.model}, {f.host}{f.lan_only ? '' : t(', LAN Only mode is off')}</span></button>)}</div>
        {found?.length === 0 && <div className="dim">{t('Turn on the printer, and allow Printer Buddy if the firewall of this computer asks. Many do not announce themselves: enter their address yourself.')}</div>}
      </div>
      <form onSubmit={connect} className="grid" style={{ flex: '2 1 420px', '--w': '200px', alignItems: 'start' } as React.CSSProperties}>
        <div style={{ gridColumn: '1 / -1' }}>{t('Where to find the address and the code:')}</div>
        <dl className="pairs" style={{ gridColumn: '1 / -1', margin: 0 }}>{MAKES.map(([k, v], n) => <div key={k}><dt>{k}{n > 0 && <span className="warn leaves">{t('Beta')}</span>}</dt><dd className="any dim">{v}</dd></div>)}</dl>
        <div className="dim" style={{ gridColumn: '1 / -1' }}>{t('Beta: tested with a simulated printer only, not with a real one yet.')}</div>
        <label>{t('Address')}<input className="box" value={address} onChange={(e) => setAddress(e.target.value)} placeholder={t('192.168.1.50 or a name')} autoComplete="off" /></label>
        <label>{t('Access code, password or key')}<input className="box" type="password" ref={codeBox} value={code} onChange={(e) => setCode(e.target.value)} autoComplete="off" /></label>
        <label>{t('Name')}<input className="box" ref={nameBox} value={name} onChange={(e) => setName(e.target.value)} placeholder={t('its own name if left empty')} /></label>
        <div className="dim" style={{ gridColumn: '1 / -1' }}>{t('A code, password or key is kept where this computer keeps its passwords. Most printers send their data unencrypted, so use this only on a home network that you trust.')}</div>
        {error && <div className="bad" role="alert" style={{ gridColumn: '1 / -1' }}>{error}</div>}
        {octo && (sign ? <div className="warn" role="status" style={{ gridColumn: '1 / -1' }}>{t('Open OctoPrint in your browser and allow "Printer Buddy" there. The app waits, and then connects by itself.')}</div>
          : <div style={{ gridColumn: '1 / -1' }}><button type="button" className="go" disabled={busy || !address.trim()} onClick={ask}>{t('Ask OctoPrint for access')}</button></div>)}
        <div className="row" style={{ gridColumn: '1 / -1' }}><button type="submit" className="go" disabled={busy}>{busy ? t('Connecting...') : t('Connect')}</button><button type="button" className="btn" onClick={() => setAdding(false)}>{t('Cancel')}</button></div>
      </form>
    </div>
  </Panel>;
}

const FANS = [t('Part fan'), t('Side fan'), t('Exhaust fan')];

function Details({ p }: { p: Printer }) {
  const { act } = useApp();
  const [edit, setEdit] = useState(p.state === 'wrong access code');
  const [removing, setRemoving] = useState(false);
  const [name, setName] = useState(p.name), [host, setHost] = useState(p.host), [code, setCode] = useState('');
  const save = async (e: FormEvent) => {
    e.preventDefault();
    const change = { printer: p.id, name, ...(host !== p.host ? { host } : {}), ...(code ? { code } : {}) };
    if ((await act('edit_printer', change, t('Saved'))) !== undefined) { setEdit(false); setCode(''); }
  };
  const { snap } = useApp();
  const facts: [string, string][] = [[t('Model'), p.model], [t('Address'), p.host], [t('Network'), t('your home network, no cloud')], [t('Firmware'), p.firmware || t('not known yet')], [t('Last message'), p.heard ? time(p.heard) : t('none yet')]];
  const inside: [string, string, string][] = [[t('Spool'), spoolOf(snap.spools, p), ''], [t('Filament sensor'), p.filament == null ? t('no data') : p.filament ? t('filament present') : t('no filament'), p.filament === false ? 'warn' : ''], [t('Light'), p.light == null ? t('no data') : p.light ? t('on') : t('off'), p.light ? 'fil' : '']];
  const levels: [string, string, number | null, string][] = [[t('Chamber'), degrees(p.chamber), p.chamber == null ? null : p.chamber / 80, 'hot'], ...FANS.map((f, i) => [f, i] as const).filter(([, i]) => p.kind === 'cc2' || p.fans[i] != null).map(([f, i]): [string, string, number | null, string] => [f, p.fans[i] == null ? t('no data') : `${p.fans[i]}%`, p.fans[i] == null ? null : p.fans[i]! / 100, 'main'])];
  return <Panel title={p.name} tone={p.fault ? 'cwarn' : 'cok'} menu={printerMenu(p.id)}>
    {p.fault && <Fault p={p} />}
    <Untested p={p} ask />
    {p.note && <div className="bad" style={{ marginBottom: 10 }}>{tr(p.note)}</div>}
    <div className="facts">
      <section><h3>{t('Connection')}</h3><dl>{facts.map(([k, v]) => <div key={k}><dt>{k}</dt><dd>{v}</dd></div>)}</dl></section>
      <section><h3>{t('Filament and light')}</h3><dl>{inside.map(([k, v, c]) => <div key={k}><dt>{k}</dt><dd className={c}>{v}</dd></div>)}</dl></section>
      <section><h3>{t('Chamber and fans')}</h3><dl>{levels.map(([k, v, part, c]) => <div key={k}><dt>{k}</dt><dd className={`level ${c}`}><span>{v}</span>{part != null && <Meter part={part} cls="" />}</dd></div>)}</dl></section>
    </div>
    {edit ? <form className="grid gap" onSubmit={save} style={{ '--w': '200px' } as React.CSSProperties}>
      <label>{t('Name')}<input className="box" value={name} onChange={(e) => setName(e.target.value)} /></label>
      <label>{t('Address')}<input className="box" value={host} onChange={(e) => setHost(e.target.value)} /></label>
      <label>{p.kind === 'cc2' || p.kind === 'bambu' ? t('New access code') : p.kind === 'prusa' ? t('New password or API key') : t('New API key')}<input className="box" type="password" value={code} onChange={(e) => setCode(e.target.value)} placeholder={t('leave empty to keep it')} autoComplete="off" /></label>
      <div className="row" style={{ gridColumn: '1 / -1' }}><button type="submit" className="go">{t('Save')}</button><button type="button" className="btn" onClick={() => setEdit(false)}>{t('Cancel')}</button></div>
    </form> : removing ? <div className="tile gap" role="alertdialog" aria-label={t('Remove printer')}><div>{t('Remove {}? Its prints stay in the spools\' history. The access code is deleted from this computer.', p.name)}</div><div className="row" style={{ marginTop: 10 }}><button type="button" className="stop" onClick={() => act('remove_printer', { printer: p.id }, t('{} removed', p.name))}>{t('Remove')}</button><button type="button" className="btn" autoFocus onClick={() => setRemoving(false)}>{t('Keep it')}</button></div></div>
      : <div className="row gap"><button type="button" className="btn" onClick={() => setEdit(true)}>{t('Edit')}</button><button type="button" className="btn" onClick={() => act('edit_printer', { printer: p.id, link: !p.link }, p.link ? t('{} disconnected', p.name) : t('Connecting to {}', p.name))}>{p.link ? t('Disconnect') : t('Connect')}</button><button type="button" className="btn push" onClick={() => setRemoving(true)}>{t('Remove')}</button></div>}
  </Panel>;
}

function ThisPc() {
  const { snap, act, say, backup } = useApp();
  const [auto, setAuto] = useState<boolean | null>(null);
  useEffect(() => { invoke<boolean>('autostart').then(setAuto, () => setAuto(null)); }, []);
  const quits = snap.settings.on_close === 'quit';
  const tells = snap.settings.notify !== 'off';
  const flip = (name: string, text: string, on: boolean, change: () => void) => <div className="option"><div><strong>{name}</strong><div className="dim">{text}</div></div><button type="button" role="switch" aria-label={name} aria-checked={on} className={on ? 'btn on' : 'btn'} onClick={change}>{on ? t('On') : t('Off')}</button></div>;
  return <Panel title={t('This app on your computer')}>
    {auto !== null && flip(t('Start with the computer'), t('Begins to count as soon as you sign in.'), auto, () => invoke<boolean>('set_autostart', { on: !auto }).then(setAuto, (e) => say(String(e), true)))}
    {flip(t('Keep counting when the window is closed'), t('Off: closing the window ends the app.'), !quits, () => act('set', { key: 'on_close', value: quits ? 'hide' : 'quit' }, quits ? t('Closing the window keeps the app counting') : t('Closing the window ends the app')))}
    {flip(t('Notifications'), t('A notification tells you when a filament runs low, maintenance is due or new firmware is out, also while the window is closed.'), tells, () => act('set', { key: 'notify', value: tells ? 'off' : 'on' }, tells ? t('Warnings are only shown in the app') : t('Show the warnings outside the window, too')))}
    <div className="option"><div><strong>{t('Copies of your data')}</strong><div className={snap.backup.problem ? 'bad' : 'dim'}>{snap.backup.problem ? tr(snap.backup.problem) : snap.backup.last ? t('Made once a day. The last one: {}', when(snap.backup.last)) : t('Made once a day, as soon as there is a spool or a printer.')}</div></div><button type="button" className="btn" onClick={backup}>{t('Show')}</button></div>
    <div className="dim gap">{t('The app counts filament only while it runs. Prints made while it is closed are added later from the printer\'s history, but a print that was stopped then can only be estimated.')}{snap.printers.some(listless) && <>{' '}{t('Prusa and Bambu Lab printers keep no list that the app can read. A print that both starts and ends while the app is closed is missing.')}</>}</div>
  </Panel>;
}
