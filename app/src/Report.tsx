import { Component, useEffect, useState, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { call, inApp } from './api';
import { language, reload, t, tr } from './i18n';
import { Window } from './window';

/** Writes down what went wrong in the window, so that it is in the next report. */
export const trace = (what: unknown) => { const e = what as { message?: string; stack?: string } | null, text = String(e?.stack || e?.message || what); call('trace', { text: text.slice(0, 2000) }).catch(() => {}); };

const graphics = () => {
  try {
    const gl = document.createElement('canvas').getContext('webgl2');
    if (!gl) return 'no WebGL 2';
    const about = gl.getExtension('WEBGL_debug_renderer_info'), name = String(gl.getParameter(about ? about.UNMASKED_RENDERER_WEBGL : gl.RENDERER));
    gl.getExtension('WEBGL_lose_context')?.loseContext();
    return name;
  } catch { return 'unknown'; }
};

/** One text file for whoever looks for a fault. The user sees and can change all of it, and nothing is sent. */
export function ReportWindow({ leave }: { leave: () => void }) {
  const [text, setText] = useState<string | null>(null), [name, setName] = useState('printer-buddy-report.txt'), [page, setPage] = useState<string | null>(null);
  const [said, setSaid] = useState<[string, boolean] | null>(null);
  useEffect(() => {
    let on = true;
    const view = { language, size: `${innerWidth} x ${innerHeight}, scale ${devicePixelRatio}`, graphics: graphics(), agent: navigator.userAgent };
    call<{ text: string; name: string; page: string | null }>('report', { view }).then((r) => { if (on) { setText(r.text); setName(r.name); setPage(r.page); } }, (e) => on && setSaid([tr(String(e)), true]));
    return () => { on = false; };
  }, []);
  const save = async () => {
    try {
      if (inApp) { const at = await invoke<string | null>('save_report', { name, text }); if (at) setSaid([t('Saved as {}', at), false]); return; }
      const a = document.createElement('a'); a.href = URL.createObjectURL(new Blob([text ?? ''], { type: 'text/plain' })); a.download = name; a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 10_000); setSaid([t('Saved as {}', name), false]);
    } catch (e) { setSaid([tr(String(e)), true]); }
  };
  const copy = () => navigator.clipboard.writeText(text ?? '').then(() => setSaid([t('Copied'), false]), () => setSaid([t('This could not be copied. Save the file instead.'), true]));
  const open = () => { if (!inApp) window.open(page!, '_blank', 'noopener'); else invoke('visit', { page: 'report' }).catch((e) => setSaid([tr(String(e)), true])); };
  return <Window name="report" label={t('Report a problem')} cls="report" leave={leave} head={<><h2>{t('Report a problem')}</h2><button type="button" className="btn" onClick={leave}>{t('Close')}<kbd className="after" aria-hidden="true">Esc</kbd></button></>}>
    <div className="told">
      <p>{t('This file helps to find out what went wrong. The app does not send it anywhere: you save it, and you decide who gets it.')}</p>
      <p>{t('Names of printers, files and spools, folders, addresses, serial numbers and access codes are replaced. Please read it all the same. You can change or delete anything in it.')}</p>
    </div>
    {text == null ? !said && <p className="told dim">{t('Collecting...')}</p> : <textarea className="box" aria-label={t('Text of the report')} spellCheck={false} wrap="off" value={text} onChange={(e) => setText(e.target.value)} />}
    <div className="told row">
      <button type="button" className="go" disabled={!text} onClick={save}>{t('Save the report...')}</button>
      <button type="button" className="btn" disabled={!text} onClick={copy}>{t('Copy the text')}</button>
      {page && <button type="button" className="btn" onClick={open}>{t('Open the report form on GitHub')}</button>}
      <span role="status" className={`any ${said?.[1] ? 'bad' : 'ok'}`}>{said?.[0]}</span>
    </div>
    {page && <p className="told dim">{t('On GitHub, describe what happened and drop the saved file into the form. Everybody can read what is written there.')}</p>}
  </Window>;
}

/** If a page fails, this stands in its place instead of an empty window. */
export class Guard extends Component<{ children: ReactNode }, { bad: string; report: boolean }> {
  state = { bad: '', report: false };
  static getDerivedStateFromError(e: unknown) { return { bad: String((e as Error)?.message ?? e) || '?' }; }
  componentDidCatch(e: unknown) { trace(e); }
  render() {
    if (!this.state.bad) return this.props.children;
    return <main><section className="p cbad" aria-label={t('Something went wrong')}><h2>{t('Something went wrong')}</h2><div className="in">
      <p>{t('This window has a fault. The counting goes on in the background, and nothing is lost.')}</p><p className="any dim">{this.state.bad}</p>
      <div className="row"><button type="button" className="go" onClick={reload}>{t('Load the window again')}</button><button type="button" className="btn" onClick={() => this.setState({ report: true })}>{t('Report a problem')}</button></div>
    </div></section>{this.state.report && <ReportWindow leave={() => this.setState({ report: false })} />}</main>;
  }
}
