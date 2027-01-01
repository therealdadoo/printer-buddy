import { createRoot } from 'react-dom/client';
import './style.css';
import { call } from './api';
import { language, speak } from './i18n';
import { Guard, trace } from './Report';

addEventListener('error', (e) => trace(e.error ?? e.message));
addEventListener('unhandledrejection', (e) => trace(e.reason));

// The window on Linux, which paints its own boxes for lists (see style.css).
if (/Linux/.test(navigator.userAgent) && !/Chrom/.test(navigator.userAgent)) document.documentElement.classList.add('gtk');

// The language comes first, because every other part takes its texts when it is loaded.
call<string | null>('language').then(async (kept) => {
  await speak(kept);
  // The first start takes the language of the system and keeps it, so that notifications speak it too.
  if (!kept) await call('set', { key: 'language', value: language });
}).catch(() => {}).then(() => import('./App')).then(({ App }) => createRoot(document.getElementById('root')!).render(<Guard><App /></Guard>));
