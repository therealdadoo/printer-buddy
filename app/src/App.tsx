import { Activity, memo, useCallback, useEffect, useMemo, useRef, useState, type ComponentType, type ReactNode } from 'react';
import { flushSync } from 'react-dom';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { call, inApp, type Snapshot } from './api';
import { Context, SCREENS, shelf, type Ctx, type Screen } from './ctx';
import { Buddy } from './Buddy';
import { Key, Panel, number } from './parts';
import { PICK, THEMES, paint, parsePalette, readable, withColour, type Palette } from './themes';
import { grams } from './format';
import { checkFirmware } from './firmware';
import { Dashboard } from './screens/Dashboard';
import { Logs } from './screens/Logs';
import { Maintenance } from './screens/Maintenance';
import { Files, useKept } from './screens/Files';
import { Printers, stopAsking } from './screens/Printers';
import { Spools } from './screens/Spools';
import { Help } from './Help';
import { ReportWindow } from './Report';
import { UpdateWindow } from './Updates';
import { BackupWindow } from './Backup';
import { RightClick } from './menu';
import { WorkStrip } from './work';
import { LANGUAGES, language, reload, t, tr, type Language } from './i18n';

const PAGES = { Dashboard: memo(Dashboard), Printers: memo(Printers), Spools: memo(Spools), Files: memo(Files), Logs: memo(Logs), Maintenance: memo(Maintenance) };

/** A page stays as it was left while another one is shown: what was typed, opened or begun in it. Hidden, it does no work. */
function Page({ on, ctx, children }: { on: boolean; ctx: Ctx; children: ReactNode }) {
  const last = useRef<Ctx | null>(null);
  if (on) last.current = ctx;
  return last.current && <Activity mode={on ? 'visible' : 'hidden'}><Context.Provider value={last.current}>{children}</Context.Provider></Activity>;
}

export function App() {
  const [snap, setSnap] = useState<Snapshot | null>(null);
  const [broken, setBroken] = useState('');
  const [screen, setScreen] = useState<Screen>('Dashboard');
  // Every page begins at its top, wherever the one before was left.
  useEffect(() => { scrollTo(0, 0); }, [screen]);
  const [at, setAt] = useKept<number | null>('printer', null);
  const [spoolAt, setSpoolAt] = useState<number | null>(null);
  const [reply, setReply] = useState<[string, boolean]>(['', false]);
  const [cmd, setCmd] = useState('');
  const [themes, setThemes] = useState(false);
  const [talks, setTalks] = useState(false);
  const [help, setHelp] = useState(false);
  const [ledger, setLedger] = useState(true);
  const [weigh, setWeigh] = useState<Partial<Record<Screen, boolean>>>({});
  const [aim, setAim] = useState<Ctx['aim']>(null);
  const [adding, setAdding] = useState(false);
  const [find, setFind] = useState('');
  const [closing, setClosing] = useState(false);
  const [reporting, setReporting] = useState(false);
  const [updating, setUpdating] = useState(false);
  const [backing, setBacking] = useState(false);
  const cmdBox = useRef<HTMLInputElement>(null), findBox = useRef<HTMLInputElement>(null);

  useEffect(() => { if (!adding) stopAsking(); }, [adding]);

  const refresh = useCallback(() => call<Snapshot>('snapshot').then((s) => { setSnap(s); setBroken(''); }, (e) => setBroken(String(e))), []);
  useEffect(() => {
    let on = true, timer = 0;
    // One after another, so that a slow answer never piles up requests.
    // Nobody sees a minimised window, so it asks for nothing.
    const loop = () => (document.hidden ? Promise.resolve() : refresh()).finally(() => { if (on) timer = window.setTimeout(loop, 1000); });
    const seen = () => { if (!document.hidden) { clearTimeout(timer); loop(); } };
    document.addEventListener('visibilitychange', seen);
    loop();
    return () => { on = false; clearTimeout(timer); document.removeEventListener('visibilitychange', seen); };
  }, [refresh]);
  useEffect(() => {
    if (!inApp) return;
    const un = listen('close-asked', () => setClosing(true));
    return () => { un.then((f) => f()); };
  }, []);
  // What was chosen in the menu of the tray icon. The window may only have been opened for it.
  useEffect(() => {
    if (!inApp) return;
    const take = () => invoke<{ screen?: Screen; printer?: number; open?: 'update' | 'report' } | null>('wanted').then((w) => {
      if (w?.printer != null) { setAt(w.printer); setSpoolAt(null); setWeigh({}); }
      if (w?.screen) setScreen(w.screen);
      if (w?.open === 'update') setUpdating(true);
      if (w?.open === 'report') setReporting(true);
    }, () => {});
    const un = listen('wanted', take);
    un.then(take);
    return () => { un.then((f) => f()); };
  }, []);

  const own = useMemo(() => parsePalette(snap?.settings.custom ?? null), [snap?.settings.custom]);
  const theme = snap?.settings.theme === 'Custom' && own ? t('Custom') : THEMES[snap?.settings.theme ?? ''] ? snap!.settings.theme! : 'Midnight';
  const colours = theme === 'Custom' ? own! : THEMES[theme];
  const [draft, setDraft] = useState<Palette | null>(null);
  const shown = useMemo(() => readable(draft ?? colours), [draft, colours]);
  useEffect(() => paint(shown), [shown]);

  const say = useCallback((text: string, bad = false) => setReply([tr(text), bad]), []);
  const act = useCallback<Ctx['act']>(async (name, args, done) => {
    try {
      const v = (await call(name, args)) as never;
      say(typeof done === 'function' ? done(v) : done ?? '');
      await refresh();
      return v;
    } catch (e) { say(String(e), true); return undefined; }
  }, [refresh, say]);

  // Whoever brought a copy back sees what came of it, and a damaged file is nothing to overlook.
  const back = !!snap && !!(snap.backup.back || snap.backup.failed);
  useEffect(() => { if (back) setBacking(true); }, [back]);

  // Once a week. After a failure, only the next start or the user tries again.
  const checked = useRef(false);
  const stale = !!snap && snap.settings.fw_check !== 'off' && snap.now - (snap.firmware_checked ?? 0) > 7 * 86_400_000 && snap.printers.some((p) => p.model.includes('Centauri'));
  useEffect(() => { if (stale && !checked.current) { checked.current = true; checkFirmware().catch(() => {}); } }, [stale]);

  // Keys work wherever the focus is, so the handler sits on the window and always sees the latest state.
  const onKey = useRef<(e: KeyboardEvent) => void>(() => {});
  useEffect(() => {
    // A window in front of the page has the keys for itself.
    const f = (e: KeyboardEvent) => { if (!document.querySelector('dialog[open]')) onKey.current(e); };
    window.addEventListener('keydown', f);
    return () => window.removeEventListener('keydown', f);
  }, []);

  if (!snap) return <main><Panel title={'printer-buddy'} tone={broken ? 'cbad' : ''}>{broken ? <><div className="bad">{t('The app cannot start its counting part.')}</div><div className="any">{tr(broken)}</div></> : t('Starting...')}</Panel></main>;

  const printer = snap.printers.find((p) => p.id === at) ?? snap.printers[0];
  const spool = snap.spools.find((s) => s.id === spoolAt) ?? snap.spools.find((s) => s.id === printer?.spool) ?? snap.spools[0];
  const go = (s: Screen) => { setScreen(s); say(''); };
  const pick = (id: number) => { setAt(id); setSpoolAt(null); setWeigh({}); };
  const pickSpool = (id: number) => { setSpoolAt(id); setLedger(true); setWeigh({}); };
  const setTheme = (name: string) => act('set', { key: 'theme', value: name });
  // Every text is taken when the page is loaded, so another language loads it again.
  const talk = async (l: Language) => { if ((await act('set', { key: 'language', value: l })) !== undefined) reload(); };
  const focusRoot = () => (document.activeElement as HTMLElement | null)?.blur();
  const target = screen === 'Spools' ? spool : snap.spools.find((s) => s.id === printer?.spool);
  const startWeigh = () => {
    if (!target) return say(t('Choose a spool for this printer first'), true);
    const on = screen === 'Spools' ? screen : 'Dashboard';
    setScreen(on);
    setLedger(true);
    setWeigh({ [on]: true });
  };

  const run = async (text: string) => {
    const [w, ...rest] = text.trim().split(/\s+/);
    const word = w.toLowerCase(), arg = rest.join(' ').toLowerCase();
    const s = SCREENS.find((x) => x.toLowerCase() === word || t(x).toLowerCase() === word);
    const th = Object.keys(THEMES).find((x) => x.toLowerCase() === arg);
    if (!w) return;
    setCmd('');
    if (word !== 'help') setHelp(false);
    if (s) { go(s); focusRoot(); }
    else if (word === 'help' || word === '?') { setHelp(!help); say(''); }
    else if (word === 'theme' && th) await act('set', { key: 'theme', value: th }, t('Theme: {}', th));
    else if (word === 'language') { const l = (Object.keys(LANGUAGES) as Language[]).find((x) => x === arg || LANGUAGES[x].toLowerCase() === arg); if (l) await talk(l); else setTalks(true); }
    else if (word === 'theme') { setThemes(true); say(t('Themes: {}', Object.keys(THEMES).join(', ').toLowerCase())); }
    else if (word === 'weigh' || word === 'w') {
      if (!rest.length) startWeigh();
      else if (target) await act<{ left: number; odd: string | null }>('weigh', { spool: target.id, gross: number(rest[0]), reel: rest[1] ? number(rest[1]) : null }, (v) => t('{}: {} left. {}', target.name, grams(v.left), tr(v.odd ?? '')));
      else say(t('Choose a spool for this printer first'), true);
    } else if (word === 'load') {
      const hit = arg ? shelf(snap).filter((x) => x.name.toLowerCase().includes(arg)) : [];
      if (!printer) say(t('Add a printer first'), true);
      else if (hit.length === 1) await act('load', { printer: printer.id, spool: hit[0].id, from: 'now' }, t('{} is now on {}', hit[0].name, printer.name));
      else say(hit.length ? t('More than one: {}', hit.map((x) => x.name).join(', ')) : t('Name a spool, such as load white'), true);
    } else if (word === 'printer') {
      const names = snap.printers.map((x) => x.name).join(', '), same = snap.printers.filter((x) => x.name.toLowerCase() === arg), hit = same.length ? same : arg ? snap.printers.filter((x) => x.name.toLowerCase().includes(arg)) : [];
      if (!printer) say(t('Add a printer first'), true);
      else if (hit.length === 1) { pick(hit[0].id); say(t('{} is chosen', hit[0].name)); }
      else say(hit.length ? t('More than one: {}', hit.map((x) => x.name).join(', ')) : t('Name one of your printers: {}', names), true);
    } else if (word === 'add') { go('Printers'); setAdding(true); }
    else if (word === 'report') setReporting(true);
    else if (word === 'update') setUpdating(true);
    else if (word === 'backup') setBacking(true);
    else if (word === 'find') { go('Logs'); setFind(rest.join(' ')); }
    else { setHelp(true); say(t('There is no command {}. These are the commands.', w), true); };
  };

  const key = (e: KeyboardEvent) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const k = e.key, tag = (e.target as HTMLElement).tagName;
    if (k === 'Escape') { setHelp(false); setThemes(false); setTalks(false); setDraft(null); setWeigh((w) => ({ ...w, [screen]: false })); if (screen === 'Printers') setAdding(false); setClosing(false); say(''); focusRoot(); return; }
    if (tag === 'INPUT' || tag === 'SELECT') return;
    const step = (list: { id: number }[], now: number | undefined, d: number) => list[(list.findIndex((x) => x.id === now) + d + list.length) % list.length]?.id;
    if (k >= '1' && k <= '6') go(SCREENS[+k - 1]);
    else if ((k === 'ArrowRight' || k === 'ArrowLeft') && printer) pick(step(snap.printers, printer.id, k === 'ArrowRight' ? 1 : -1));
    else if ((k === 'ArrowDown' || k === 'ArrowUp') && screen === 'Spools' && spool) pickSpool(step(snap.spools, spool.id, k === 'ArrowDown' ? 1 : -1));
    else if (k === 'w') startWeigh();
    else if (k === 'a') { go('Printers'); setAdding(true); }
    else if (k === 'c') setThemes(!themes);
    else if (k === '?') setHelp(!help);
    else if (k === ':') cmdBox.current?.focus();
    else if (k === '/') { flushSync(() => go('Logs')); findBox.current?.focus(); }
    else return;
    e.preventDefault();
  };

  onKey.current = key;

  const live = snap.printers.filter((p) => p.on).length, due = snap.printers.reduce((n, p) => n + p.care, 0);
  const u = snap.update, news = u.new && !u.new.skipped ? t('{} is out', u.new.version) : u.from ? t('Updated') : u.problem && !updating ? t('Update failed') : '';
  const show: Ctx['show'] = (path, more) => { setAim({ path, ...more }); go('Files'); }, showProject = (project: number, fresh = false) => { setAim({ project, fresh }); go('Files'); };
  const ctx: Ctx = { said: reply, snap, printer, pick, spool, pickSpool, go, act, say, ledger, setLedger, weighing: !!weigh[screen], setWeighing: (on, where = screen) => setWeigh((w) => ({ ...w, [where]: on })), aim, show, showProject, adding, setAdding, report: () => setReporting(true), backup: () => setBacking(true) };
  return <Context.Provider value={ctx}>
    <div className="tm">
      <header className="top">
        <Buddy p={printer} on={snap.spools.find((s) => s.id === printer?.spool)} now={snap.now} colours={shown} />
        <nav aria-label={t('Screens')}>{SCREENS.map((s, i) => <button type="button" key={s} className={s === screen ? 'tab on' : 'tab'} aria-current={s === screen ? 'page' : undefined} onClick={() => go(s)}>{i + 1} {t(s)}{s === 'Maintenance' && !!due && <> <span className="count" title={t('{} due', due)}>{due}<span className="hush">{' '}{t('due')}</span></span></>}</button>)}</nav>
        <div className="push" style={{ display: 'flex', flexWrap: 'wrap' }}>
          <span className={`tab ${!live ? 'dim' : live === snap.printers.length ? 'ok' : 'warn'} still`}>● {snap.printers.length ? t('{} of {} connected', live, snap.printers.length) : t('no printer yet')}</span>
          <button type="button" className={themes ? 'tab on' : 'tab'} aria-expanded={themes} onClick={() => setThemes(!themes)}><span className="word">{t('Colours:')}{' '}</span>{tr(theme)}<Key k="c" /></button>
          <button type="button" className={talks ? 'tab on' : 'tab'} aria-expanded={talks} aria-label={t('Language: {}', LANGUAGES[language])} title={t('Language: {}', LANGUAGES[language])} onClick={() => setTalks(!talks)}>{language.toUpperCase()}</button>
        </div>
      </header>
      <main>
        {broken && <Panel title={t('The counting part does not answer')} tone="cbad" loud><div className="any">{tr(broken)}</div></Panel>}
        {closing && <Panel title={t('Close the window?')} tone="cwarn" loud>
          <div>{t('The app counts filament only while it runs. It can go on without its window: start it again, or click its icon next to the clock, to see it.')}</div>
          <div className="row gap"><button type="button" className="go" autoFocus onClick={async () => { setClosing(false); await act('set', { key: 'on_close', value: 'hide' }); await invoke('hide'); }}>{t('Keep counting in the background')}</button><button type="button" className="btn" onClick={() => invoke('quit')}>{t('Quit')}</button><button type="button" className="btn" onClick={() => setClosing(false)}>{t('Cancel')}</button></div>
        </Panel>}
        {talks && <Panel title={t('Language')}>
          <div className="row" role="group" aria-label={t('Language of the app')}>{(Object.keys(LANGUAGES) as Language[]).map((l) => <button type="button" key={l} lang={l === 'zh' ? 'zh-Hans' : l} className={l === language ? 'btn on' : 'btn'} aria-pressed={l === language} onClick={() => talk(l)}>{LANGUAGES[l]}</button>)}</div>
          <div className="dim gap">{t('The translations were made by an AI and have not been checked by native speakers. Your suggestions are welcome.')}</div>
        </Panel>}
        {themes && <Panel title={t('Colours')}>
          <div className="grid">{[...Object.entries(THEMES), ...(own ? [['Custom', own] as [string, Palette]] : [])].map(([n, c]) => <button type="button" key={n} aria-pressed={n === theme} onClick={() => { setDraft(null); setTheme(n); }} style={{ padding: '10px 12px', minHeight: 76, background: c.panel, color: c.text, border: `2px solid ${n === theme ? c.main : c.line}` }}><strong style={{ display: 'block' }}>{n === theme ? '> ' : ''}{tr(n)}</strong><span aria-hidden="true" style={{ display: 'flex', gap: 3, marginTop: 6 }}>{(['main', 'fil', 'hot', 'plan', 'ok'] as const).map((k) => <span key={k} style={{ background: c[k], flex: '0 1 24px', height: 14 }} />)}</span></button>)}</div>
          <div className="dim" style={{ margin: '14px 0 8px' }}>{t('Change any colour to make your own theme. A colour that would be hard to read is shown lighter or darker.')}</div>
          <div className="grid" style={{ '--w': '170px' } as React.CSSProperties}>{PICK.map(([k, label]) => <label key={k} className="tile row" style={{ padding: '6px 12px', cursor: 'pointer', flexWrap: 'nowrap' }}><input type="color" value={(draft ?? colours)[k]} onChange={(e) => setDraft(withColour(draft ?? colours, k, e.target.value))} onBlur={async () => { if (draft) { await act('set', { key: 'custom', value: JSON.stringify(draft) }); await setTheme('Custom'); setDraft(null); } }} /><span>{t(label)}</span></label>)}</div>
        </Panel>}
        {SCREENS.map((s) => { const Body = PAGES[s] as ComponentType; return <Page key={s} on={s === screen} ctx={ctx}>{s === 'Logs' ? <PAGES.Logs box={findBox} find={find} setFind={setFind} /> : <Body />}</Page>; })}
      </main>
      <RightClick screen={screen} more={[
        [{ text: t('Weigh in'), run: startWeigh, k: 'w' }, { text: t('Add a printer'), run: () => { go('Printers'); setAdding(true); }, k: 'a' }],
        [{ text: t('Colours'), run: () => setThemes(true), k: 'c' }, { text: t('Copies of your data'), run: () => setBacking(true) }, { text: t('Versions of this app'), run: () => setUpdating(true) }],
        [{ text: t('Report a problem'), run: () => setReporting(true) }, { text: t('Help'), run: () => setHelp(true), k: '?' }],
      ]} />
      {backing && <BackupWindow leave={() => setBacking(false)} />}
      {updating && <UpdateWindow leave={() => setUpdating(false)} />}
      {reporting && <ReportWindow leave={() => setReporting(false)} />}
      <footer>
        {help && <Help close={() => setHelp(false)} write={(c) => { setCmd(c); cmdBox.current?.focus(); }} />}
        <WorkStrip />
        <form onSubmit={(e) => { e.preventDefault(); run(cmd); }}>
          <label htmlFor="cmd" className="main" style={{ fontWeight: 700 }}>&gt;</label>
          <input id="cmd" ref={cmdBox} autoComplete="off" aria-label={t('Command')} value={cmd} onChange={(e) => setCmd(e.target.value)} placeholder={t('Type a command, or help')} />
          <span role="status" className={`reply any ${reply[1] ? 'bad' : 'ok'}`}>{reply[0]}</span>
        </form>
        <div className="dim keys"><span><kbd>1-6</kbd>{t('screens')}</span><span><kbd>←→</kbd>{t('printer')}</span><span><kbd>↑↓</kbd>{t('spool')}</span><span><kbd>w</kbd>{t('weigh in')}</span><span><kbd>a</kbd>{t('add a printer')}</span><span><kbd>c</kbd>{t('colours')}</span><span><kbd>/</kbd>{t('find')}</span><span><kbd>:</kbd>{t('command')}</span><button type="button" aria-expanded={help} aria-controls="help" onClick={() => setHelp(!help)}><kbd>?</kbd>{t('help')}</button><button type="button" className="push" title={t('New versions, and what they bring')} onClick={() => setUpdating(true)}>{t('version {}', snap.version)}{' '}{t('beta')}{news && <span className={u.problem && !u.new ? 'count fault' : 'count'}>{news}</span>}</button></div>
      </footer>
    </div>
  </Context.Provider>;
}
