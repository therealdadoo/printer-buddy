// New versions of the app: before it is published, one that is out, loading, faults, and the start after an update.
import { rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import assert from 'node:assert/strict';
import { several } from './several.mjs';

export async function updates(s) {
  const { page, data, shot, see, click, flaws, spill, url } = s;
  const call = async (name, args = {}) => { const r = await fetch(`${url}/call`, { method: 'POST', body: JSON.stringify({ name, args }) }); return r.json(); };
  await several(s, true);
  const win = page.getByRole('dialog', { name: 'Versions of this app' }), news = (version, fail = '', notes = '') => writeFileSync(join(data, 'updates'), `${version}\n${fail}\n${notes}`);
  // A copy without an address says so, and offers nothing that can not work.
  await page.route('**/call', async (r) => { if (r.request().postDataJSON().name !== 'snapshot') return r.fallback(); const a = await r.fetch(), v = await a.json(); v.update.page = false; return r.fulfill({ response: a, json: v }); });
  await page.waitForTimeout(1200);
  await page.getByRole('button', { name: /^version \d/ }).click(); await win.getByText('The app is not published yet').waitFor(); await win.getByText(/^New in version/).waitFor();
  assert.ok(await win.getByRole('listitem').count() > 1); for (const n of ['Check now', 'Open the download page']) assert.equal(await win.getByRole('button', { name: n }).count(), 0, n);
  await shot('80-not-published'); await page.keyboard.press('Escape'); await win.waitFor({ state: 'detached' }); await page.unrouteAll({ behavior: 'wait' });

  // Found by itself, and seen on every page.
  news('99.1.0', '', '- Prints <b>twice</b> as many boats\n- [A link](https://example.com) stays text\n\nThanks to everybody.');
  const top = () => page.evaluate(() => document.querySelector('main').getBoundingClientRect().top + scrollY), before = await top();
  const mark = page.getByRole('contentinfo').getByRole('button', { name: '99.1.0 is out' });
  await mark.waitFor(); assert.equal(await top(), before, 'the page stays in its place'); await shot('81-mark'); await mark.click();
  await win.getByRole('heading', { name: 'Version 99.1.0 is out' }).waitFor(); await win.getByText('Prints <b>twice</b> as many boats').waitFor(); await shot('82-out');
  await page.setViewportSize({ width: 700, height: 700 }); flaws.push(...(await spill()).map((v) => `narrow update: ${v}`)); await shot('83-out-narrow'); await page.setViewportSize({ width: 1280, height: 1050 });
  await page.context().route('https://github.com/**', (r) => r.fulfill({ body: 'page', contentType: 'text/html' }));
  const [site] = await Promise.all([page.waitForEvent('popup'), click('Open the download page')]); assert.equal(site.url(), 'https://github.com/example/printer-buddy/releases'); await site.close();

  // Its size can be changed like that of the other windows.
  { const b = await win.boundingBox(); assert.ok(b.height < 700, 'no larger than it needs'); await page.mouse.move(b.x + b.width - 5, b.y + b.height - 5); await page.mouse.down(); await page.mouse.move(b.x + b.width - 105, b.y + b.height - 55, { steps: 4 }); await page.mouse.up(); await page.waitForTimeout(100); const n = await win.boundingBox(); assert.ok(Math.abs(n.width - b.width + 100) < 4 && Math.abs(n.height - b.height + 50) < 4 && Math.abs(n.x - b.x) < 4, JSON.stringify([b, n])); await page.keyboard.press('Home'); }

  // Loading shows how far it is; a wrong signature ends it.
  const load = () => win.getByRole('button', { name: 'Load and install version 99.1.0' });
  news('99.1.0', 'load The file that was loaded is not signed by the makers of this app. It was not installed.');
  await load().click(); await win.getByText(/^[3-9]\d%$/).waitFor(); assert.ok(await load().isDisabled()); await shot('84-loading');
  await win.getByText('is not signed by the makers').waitFor(); await shot('85-not-signed');
  // Closing the window takes the message away, but not the version.
  await page.keyboard.press('Escape'); await win.waitFor({ state: 'detached' }); await mark.click(); await win.waitFor(); await page.waitForTimeout(1200); assert.equal(await win.getByText('is not signed').count(), 0);

  // While a slicer works, nothing is installed.
  const model = (await call('files', { printer: 1 })).files.find((f) => /\.stl$/i.test(f.path) && f.printer !== 2);
  writeFileSync(join(data, 'slicer', 'slow'), '6'); news('99.1.0');
  await call('slice', { path: model.path, printer: 1 });
  for (let n = 0; n < 40 && !(await call('snapshot')).work.now; n++) await page.waitForTimeout(100);
  await load().click(); await win.getByText('The slicer is still working').waitFor(); await shot('86-busy');
  assert.equal((await call('snapshot')).update.step, ''); rmSync(join(data, 'slicer', 'slow'), { force: true });
  for (let n = 0; n < 200 && (await call('snapshot')).work.now; n++) await page.waitForTimeout(100);

  // The installer does not start: the app goes on, and says why.
  news('99.1.0', 'install The update could not be installed. The technical log tells more.');
  await load().click(); await win.getByText('Installing. The app closes now').waitFor(); await win.getByText('The update could not be installed').waitFor();
  // Not wanted: the mark goes, but the version stays to be had.
  await click('Do not remind me of this version'); await win.getByRole('button', { name: 'Do not remind me of this version' }).waitFor({ state: 'detached' });
  await page.keyboard.press('Escape'); await page.waitForTimeout(1200); assert.equal(await mark.count(), 0);
  // By command; no newer version, and no internet.
  await page.keyboard.press(':'); await page.keyboard.type('update'); await page.keyboard.press('Enter'); await load().waitFor();
  news(''); await click('Check now'); await win.getByText(/^No newer version was found\. Last look: /).waitFor(); await win.getByText(/^New in version/).waitFor(); await shot('87-newest');
  news('', 'look The page with new versions could not be reached. Check the internet connection, or try again later.'); await click('Check now'); await win.getByText('could not be reached').waitFor();
  const daily = win.getByRole('switch', { name: 'Look for new versions every day' }); await daily.click(); await win.getByRole('switch', { checked: false }).waitFor(); assert.equal((await call('snapshot')).update.auto, false); await daily.click();
  await page.keyboard.press('Escape');

  // The start after an update.
  await page.route('**/call', async (r) => { if (r.request().postDataJSON().name !== 'snapshot') return r.fallback(); const a = await r.fetch(), v = await a.json(); v.update.from = '0.2.1'; return r.fulfill({ response: a, json: v }); });
  await page.getByRole('contentinfo').getByRole('button', { name: 'Updated' }).click(); await win.getByText('The app was updated from version 0.2.1 to').waitFor(); await shot('88-updated');
  await page.unrouteAll({ behavior: 'wait' }); await page.keyboard.press('Escape'); await see('● ready').catch(() => see('● printing'));
}
