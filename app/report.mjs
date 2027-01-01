// Reports of problems: what the file holds, how it is saved, and what a fault of the window leads to.
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { several } from './several.mjs';

export async function report(s) {
  const { page, data, shot, see, click, errors, flaws, spill, url } = s;
  await several(s, true);
  const win = page.getByRole('dialog', { name: 'Report a problem' }), text = win.getByLabel('Text of the report');
  await page.keyboard.press('5'); await click('Report a problem'); await text.waitFor();
  const all = await text.inputValue();
  for (const want of ['Printer Buddy: problem report', 'Language     en', 'Graphics     ', 'Chrome', '[printer 1]', '[printer 2]', '== Slicers ==', '== Technical log ==', 'start    version']) assert.ok(all.includes(want), `${want} is missing`);
  const { printers, folders } = (await (await fetch(`${url}/call`, { method: 'POST', body: JSON.stringify({ name: 'snapshot', args: {} }) })).json());
  assert.ok(printers.length > 1);
  for (const never of [...printers.map((p) => p.name), '127.0.0.1', data, 'Yard', '_part_']) assert.ok(!all.toLowerCase().includes(never.toLowerCase()), `${never} is in it`);
  await shot('60-report');
  // Keys belong to the text, and what is saved is what the user left in it.
  await text.fill('1w only this'); assert.equal(await text.inputValue(), '1w only this');
  const [file] = await Promise.all([page.waitForEvent('download'), click('Save the report...')]);
  assert.match(file.suggestedFilename(), /^printer-buddy-report-\d{4}-\d\d-\d\d\.txt$/); assert.equal(readFileSync(await file.path(), 'utf8'), '1w only this'); await see(/^Saved as /);
  await page.context().route('https://github.com/**', (r) => r.fulfill({ body: 'form', contentType: 'text/html' }));
  const [form] = await Promise.all([page.waitForEvent('popup'), click('Open the report form on GitHub')]);
  assert.match(form.url(), /^https:\/\/github\.com\/example\/printer-buddy\/issues\/new\?template=problem\.yml&version=\d+\.\d+\.\d+&system=[\w.+]+$/); await form.close();
  await page.setViewportSize({ width: 700, height: 700 }); flaws.push(...(await spill()).map((v) => `narrow report: ${v}`)); await shot('61-report-narrow'); await page.setViewportSize({ width: 1280, height: 1050 });
  await page.keyboard.press('Escape'); await win.waitFor({ state: 'detached' });

  // A fault in the window: it says so instead of staying empty, and the next report tells of it.
  await page.route('**/call', async (r) => { if (r.request().postDataJSON().name !== 'snapshot') return r.fallback(); const a = await r.fetch(), v = await a.json(); return r.fulfill({ response: a, json: { ...v, printers: 7 } }); });
  await see('Something went wrong'); await shot('62-fault'); await click('Report a problem'); await text.waitFor();
  assert.match(await text.inputValue(), /window +TypeError/);
  await page.keyboard.press('Escape'); await page.unrouteAll({ behavior: 'wait' });
  await click('Load the window again'); await see('● printing').catch(() => see('● ready'));
  assert.ok(errors.length && errors.every((e) => /snap\.printers|is not a function|TypeError/.test(e)), errors.join('\n')); errors.length = 0;
  // The word in the command line does the same.
  await page.keyboard.press(':'); await page.keyboard.type('report'); await page.keyboard.press('Enter'); await text.waitFor(); await page.keyboard.press('Escape');
}
