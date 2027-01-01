import { invoke } from '@tauri-apps/api/core';
import { call, inApp, type Printer } from './api';
import { useApp } from './ctx';
import { t, tr } from './i18n';

/** Says that this kind of printer was never tried for real. Nothing for the others. */
export function Untested({ p, ask = false }: { p: Printer; ask?: boolean }) {
  const { snap, say } = useApp();
  if (p.tested) return null;
  const open = () => (inApp ? invoke<void>('visit', { page: 'feedback' }) : call<string>('feedback_page').then((to) => void window.open(to, '_blank', 'noopener'))).catch((e) => say(tr(String(e)), true));
  return <div className="beta gap"><span><strong className="warn">{t('Beta')}</strong>{' '}{p.prints ? t('The app has not been tested with a real printer of this kind yet. Stay with the first print, and compare the filament with a scale.') : t('The app has not been tested with a real printer of this kind yet. Compare the filament with a scale.')}</span>
    {ask && snap.update.page && <button type="button" className="btn" onClick={open}>{t('Tell how it works')}</button>}</div>;
}
