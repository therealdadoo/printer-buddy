// Copies of the data: the list, one made by hand, bringing one back with a real start of the app, and the marks for what is beta.
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import assert from 'node:assert/strict';
import { several } from './several.mjs';

export async function backup(s) {
  const { page, data, shot, click, flaws, spill, url } = s;
  const call = async (name, args = {}) => { const r = await fetch(`${url}/call`, { method: 'POST', body: JSON.stringify({ name, args }) }); return r.json(); };
  await several(s, true);
  const win = page.getByRole('dialog', { name: 'Copies of your data' }), rows = win.getByRole('row');
  const open = async () => { await page.keyboard.press(':'); await page.keyboard.type('backup'); await page.keyboard.press('Enter'); await win.waitFor(); };
  await open(); await click('Make a copy now'); await win.getByText('made by you').waitFor();
  writeFileSync(join(data, 'backups', 'notes.db'), 'not a database');
  await page.keyboard.press('Escape'); await win.waitFor({ state: 'detached' }); await open();
  await win.getByText('This file is not a copy').waitFor(); await win.getByText('notes.db').waitFor(); await shot('90-copies');
  await page.setViewportSize({ width: 700, height: 700 }); flaws.push(...(await spill()).map((v) => `narrow copies: ${v}`)); await shot('91-copies-narrow'); await page.setViewportSize({ width: 1280, height: 1050 });
  // Asked first, and nothing happens without a yes.
  const back = win.getByRole('button', { name: /^Bring back the copy of/ }).first(), sure = win.getByRole('alertdialog', { name: 'Bring this copy back' });
  await back.click(); await sure.waitFor(); await shot('92-sure'); await sure.getByRole('button', { name: 'Cancel' }).click(); await sure.waitFor({ state: 'detached' });
  assert.ok(!readdirSync(data).includes('restore.txt'));
  await back.click(); await click('Bring it back and start the app again'); await win.getByText('The app starts again now').waitFor();
  assert.match(readFileSync(join(data, 'restore.txt'), 'utf8'), /^buddy-.*-asked\.db$/); await page.keyboard.press('Escape');
  // After such a start the window comes by itself, and only once.
  const made = Date.now() - 864e5, tell = async (backup) => { await page.route('**/call', async (r) => { if (r.request().postDataJSON().name !== 'snapshot') return r.fallback(); const a = await r.fetch(), v = await a.json(); Object.assign(v.backup, backup); return r.fulfill({ response: a, json: v }); }); };
  for (const [state, text, n] of [[{ back: { made, damaged: false } }, /is back\. What was there before/, '93-back'], [{ back: { made, damaged: true } }, /was damaged and could not be read/, '94-damaged'], [{ failed: 'This copy is no longer there.' }, /no longer there/, '95-failed']]) {
    await tell(state); await win.getByText(text).waitFor(); await shot(n); await page.unrouteAll({ behavior: 'wait' });
    await page.waitForTimeout(1300); await page.keyboard.press('Escape'); await win.waitFor({ state: 'detached' });
  }
  assert.ok(await rows.count() === 0);

  // What was never tried with a real printer says so where it matters, and the tested one does not.
  await page.keyboard.press('2');
  const note = page.getByText('has not been tested with a real printer of this kind'), names = (await call('snapshot')).printers;
  assert.ok(names.some((p) => p.tested) && names.some((p) => !p.tested));
  for (const p of names) {
    for (let n = 0; n < 9 && !(await page.getByRole('heading', { name: p.name, exact: true }).count()); n++) { await page.keyboard.press('ArrowRight'); await page.waitForTimeout(150); }
    await page.getByRole('heading', { name: p.name, exact: true }).first().waitFor(); assert.equal(await note.count(), p.tested ? 0 : 1, p.name);
    if (!p.tested) {
      await shot('96-beta'); await page.context().route('https://github.com/**', (r) => r.fulfill({ body: 'page', contentType: 'text/html' }));
      const [site] = await Promise.all([page.waitForEvent('popup'), click('Tell how it works')]); assert.match(site.url(), /issues\/new\?template=feedback\.yml&version=\d/); await site.close();
    }
  }
  await page.keyboard.press('a'); await page.getByText('Beta: tested with a simulated printer only').waitFor(); await shot('97-add'); await page.keyboard.press('Escape');
}
