import { invoke } from '@tauri-apps/api/core';
import { call, inApp } from './api';
import { t } from './i18n';

const LIST = 'https://api.github.com/repos/suchmememanyskill/cc2-firmwares/git/trees/main';

/** Fetches the names of the published firmware files, the only thing the app reads from the internet. Nothing about the user or the printer is sent. */
export async function checkFirmware() {
  let v: { tree?: { path: string }[] };
  try {
    const r = await fetch(LIST, { cache: 'no-store', referrerPolicy: 'no-referrer', signal: AbortSignal.timeout(15000) });
    if (!r.ok) throw r.status;
    v = await r.json();
  } catch { throw t('The list of firmware could not be reached. Check the internet connection, or try again later.'); }
  await call('firmware_files', { names: (v.tree ?? []).map((f) => f.path) });
}

/** Opens one of the pages that the app knows, in the user's browser. */
export const PAGES = { elegoo: 'https://wiki.elegoo.com/en/download-center/firmware/centauri-series', notes: 'https://docs.opencentauri.cc/software/updates-cc2/' };
export const visit = (page: keyof typeof PAGES) => (inApp ? invoke<void>('visit', { page }) : Promise.resolve(void window.open(PAGES[page], '_blank', 'noopener')));
