import type { ReactNode } from 'react';
import { LANGUAGES, t } from './i18n';
import { THEMES } from './themes';

/** What can be typed in the command line. A new command in App.tsx needs a line here. */
export const COMMANDS: [string, string][] = [
  ['help', t('Show or hide this list')],
  ['weigh', t('Open the weigh-in for the spool on the printer')],
  ['weigh 1180', t('Save that the spool with its reel weighs 1180 g')],
  ['weigh 1180 200', t('The same, with an empty reel of 200 g')],
  ['load white', t('Tell the app that the spool with "white" in its name is on the printer')],
  ['printer voron', t('Choose the printer with "voron" in its name')],
  ['add', t('Add a printer')],
  ['find warn', t('Search the logs for a word')],
  ['report', t('Make a file that helps to find a fault')],
  ['backup', t('Show the copies of your data, and bring one back')],
  ['update', t('Show what is new, and look for a new version')],
  ['theme reef', t('Change the colours: {}', Object.keys(THEMES).join(', ').toLowerCase())],
  ['language de', t('Change the language: {}', Object.keys(LANGUAGES).join(', '))],
  ['files', t('Open a screen: {}', 'dashboard, printers, spools, files, logs, maintenance')],
];
const KEYS: [string, string][] = [
  ['1-6', t('Open a screen')], ['←→', t('Choose another printer')], ['↑↓', t('Choose another spool, on the Spools screen')], ['w', t('Weigh in')], ['a', t('Add a printer')],
  ['c', t('Colours')], ['/', t('Search the logs')], [':', t('Type a command')], ['?', t('Show or hide this list')], ['Esc', t('Close what is open')],
];

/** The help list. It opens above the command line, and a command that is clicked is written there. */
export function Help({ write, close }: { write: (text: string) => void; close: () => void }) {
  const part = (title: string, rows: ReactNode) => <section aria-label={title}><h3>{title}</h3>{rows}</section>;
  return <div className="help" id="help" role="region" aria-label={t('Help')}>
    <div>
      {part(t('Commands'), <>{COMMANDS.map(([c, what]) => <div className="ask" key={c}><button type="button" onClick={() => write(c)}>{c}</button><span>{what}</span></div>)}<div className="dim">{t('Click a command to write it in the command line. Change it there, and press Enter.')}</div></>)}
      {part(t('Keys'), KEYS.map(([k, what]) => <div className="ask" key={k}><span><kbd>{k}</kbd></span><span>{what}</span></div>))}
    </div>
    <button type="button" className="btn" onClick={close}>{t('Close')}<kbd className="after" aria-hidden="true">Esc</kbd></button>
  </div>;
}
