// Several printers at once, on every page.
import { readFileSync, renameSync, utimesSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import assert from 'node:assert/strict';

/** Connects five printers and gives them files and spools. `only`: stops there. */
export async function several({ page, data, slicer, shot, see, click, reply, url }, only) {
  const call = async (name, args = {}) => { const r = await fetch(`${url}/call`, { method: 'POST', body: JSON.stringify({ name, args }) }), v = await r.json(); if (!r.ok) throw Error(`${name}: ${v}`); return v; };
  await page.route('https://api.github.com/**', (r) => r.fulfill({ json: { tree: [{ path: 'cc2-02.02.00.03-ab-release-abroad.zip.sig' }] }, headers: { 'access-control-allow-origin': '*' } }));
  // The slicer is set up for the first printer and for the Voron.
  const conf = (n) => JSON.parse(readFileSync(join(slicer, n), 'utf8').split('\n# MD5')[0]);
  writeFileSync(join(slicer, 'system/Elegoo/machine/Voron 2.4 0.4.json'), JSON.stringify({ name: 'Voron 2.4 0.4', printer_model: 'Voron 2.4', default_bed_type: '4' }));
  const orca = conf('OrcaSlicer.conf'); orca.orca_presets.push({ machine: 'Voron 2.4 0.4', process: '0.20mm Standard', filament: 'Elegoo PETG @CC2' }); writeFileSync(join(slicer, 'OrcaSlicer.conf'), JSON.stringify(orca));
  for (const f of ['voron_cube.gcode', 'ender_clip.gcode', 'badge.bgcode']) { utimesSync(join(data, f), 1.7e9, 1.7e9); renameSync(join(data, f), join(data, 'prints', f)); }
  writeFileSync(join(data, 'idle'), ''); writeFileSync(join(data, 'allow'), '');
  const at = (n) => readFileSync(join(data, n), 'utf8'), ids = {};
  ids.Workshop = await call('add_printer', { address: '127.0.0.1', code: '123456', name: 'Workshop' });
  ids.Voron = await call('add_printer', { address: at('klipper'), name: 'Voron' });
  const ask = await call('ask_access', { address: at('octoprint') }); let key = null;
  for (let n = 0; !key && n < 50; n++) { await new Promise((r) => setTimeout(r, 200)); key = await call('access', ask); }
  ids['Ender 3'] = await call('add_printer', { address: at('octoprint'), code: key, name: 'Ender 3' });
  ids.MK4S = await call('add_printer', { address: at('prusa'), code: 'linkpassword', name: 'MK4S' });
  ids['Bambu A1'] = await call('add_printer', { address: at('bambu'), code: '12345678', name: 'Bambu A1' });
  await call('add_folder', { path: join(data, 'prints'), deep: true });
  const spool = (name, material, color, left, printer) => call('add_spool', { name, material, color, left, printer });
  await spool('PLA White', 'PLA', '#eeeeee', 'new', ids.Workshop); await spool('PETG Orange', 'PETG', '#e07020', 'new', ids.Voron);
  await spool('PLA Black', 'PLA', '#202020', 'new', ids['Ender 3']); const blue = await spool('PLA Blue', 'PLA', '#3060d0', 'new', null);
  await page.goto(url); await see('5 of 5 connected', {}, 30000);
  if (only) return;

  // Dashboard: a card for each printer, and the filament of one of them or of all.
  const low = (n) => page.getByRole('region', { name: n });
  await see('● ready'); await page.locator('.pc').nth(4).waitFor(); await low('Recent prints').getByRole('row').filter({ hasText: 'tall_planter' }).waitFor();
  await page.locator('.pc').filter({ hasText: 'Ender 3' }).click(); await low('Recent prints').getByRole('row').filter({ hasText: 'old.gcode' }).waitFor();
  assert.equal(await low('Recent prints').getByText('tall_planter').count(), 0);
  await click('All printers'); await low('Recent prints').getByRole('row').filter({ hasText: 'tall_planter' }).getByText('Workshop').waitFor();
  await low('Recent prints').getByRole('row').filter({ hasText: 'old.gcode' }).getByText('Ender 3').waitFor(); await shot('20-dashboard');
  // The chosen printer is still chosen after a restart, and a command chooses another one.
  await page.reload(); await page.locator('.pc.on').filter({ hasText: 'Ender 3' }).waitFor();
  const type = async (text) => { await page.keyboard.press('Escape'); await page.keyboard.press(':'); await page.keyboard.type(text); await page.keyboard.press('Enter'); };
  await type('printer vor'); await see('Voron is chosen'); await page.locator('.pc.on').filter({ hasText: 'Voron' }).waitFor();
  await type('printer o'); await see('More than one: Workshop, Voron'); await page.keyboard.press('Escape');

  // Printers: every slicer with the printers that it is for.
  await page.keyboard.press('2'); const pipe = page.getByRole('region', { name: 'How everything connects' });
  await pipe.locator('.leg').filter({ hasText: /for .*Workshop/ }).waitFor(); await shot('20-printers');

  // Files: the printer is chosen beside the buttons, and each has its own sliced version.
  await page.keyboard.press('4'); await page.getByPlaceholder('part of a file name').fill('Oval_part_12'); await click('Oval_part_12.stl');
  const on = page.getByRole('radiogroup', { name: 'Print on' }), choice = (n) => on.getByRole('radio', { name: n });
  await choice('Workshop').getByText('PLA White').waitFor(); assert.equal(await on.getByRole('radio').count(), 5);
  await choice('Bambu A1').getByText('no spool').waitFor(); assert.equal(await choice('Voron').getAttribute('aria-checked'), 'true');
  await see('may have no settings for Voron.'); await shot('20-files');
  await click('Choose the settings'); await see('The app is not sure that these settings are for Voron.');
  await click('Orca Slicer', { exact: true }); await page.locator('option', { hasText: 'As chosen in Orca Slicer' }).first().waitFor({ state: 'attached' });
  await page.getByLabel('Settings for this printer').selectOption('Voron 2.4 0.4'); await page.getByText('The app is not sure').waitFor({ state: 'detached' }); await see('Elegoo PETG'); await shot('20-settings');
  await page.getByRole('group', { name: 'Slicer settings for' }).getByRole('button', { name: 'Workshop' }).click(); await see('Elegoo Centauri Carbon 2').catch(() => see('CC2 0.4'));
  assert.equal(await page.getByRole('group', { name: 'Which slicer to use' }).getByRole('button', { name: 'ELEGOO Slicer' }).getAttribute('aria-pressed'), 'true', 'the choice counts for one printer');
  await click('← Back to your files'); await click('Oval_part_12.stl');
  await click('Get exact numbers'); await page.locator('.view').getByRole('button', { name: 'Print on Workshop...' }).waitFor({ timeout: 20000 });
  await choice('Voron').click(); await click('Get exact numbers'); await see('From Orca Slicer, with 0.20mm Standard and Elegoo PETG', {}, 20000); await shot('20-print-on');
  await choice('Workshop').click(); await see('From ELEGOO Slicer, with 0.20mm Standard and Elegoo PLA');
  // A file that was sliced for one printer is not offered as fitting for another.
  await page.getByPlaceholder('part of a file name').fill('badge'); await click('badge.bgcode'); await choice('Workshop').getByText('Sliced for MK4S').waitFor(); await shot('20-other');

  // Spools: put on a printer from their own page.
  await page.keyboard.press('Escape'); await page.keyboard.press('3'); await page.getByRole('row').filter({ hasText: 'PLA Blue' }).getByRole('button').first().click();
  await click('Put it on a printer'); await see('Which printer is PLA Blue on?'); await shot('20-spool'); await page.getByRole('group', { name: 'Which printer is' }).getByRole('button', { name: /^Bambu A1/ }).click();
  await see('PLA Blue is now on Bambu A1'); await page.getByRole('row').filter({ hasText: 'PLA Blue' }).getByText('On Bambu A1').waitFor();
  await click('On Bambu A1', { exact: true }); await click('On none, back to the shelf'); await see('PLA Blue is on the shelf'); assert.ok(blue);

  // Logs of one printer, and of all.
  await page.keyboard.press('5'); await click('Everything'); await page.locator('.log').filter({ hasText: /Voron/ }).first().waitFor();
  await page.getByRole('group', { name: 'Lines of' }).getByRole('button', { name: 'Bambu A1' }).click(); await page.locator('.log').filter({ hasText: /Voron/ }).first().waitFor({ state: 'detached' });
  await page.locator('.log').filter({ hasText: 'Bambu A1' }).first().waitFor(); await shot('20-logs');

  // Maintenance: chosen on the page; what is due on any printer is counted.
  await page.keyboard.press('6'); const tabs = page.getByRole('group', { name: 'Maintenance of' });
  const care = async (n) => (await call('care', { printer: ids[n] })).tasks.find((x) => x.days).id;
  await call('care_done', { task: await care('Voron'), t: Date.now() - 400 * 864e5 }); await call('care_done', { task: await care('Ender 3'), t: Date.now() - 400 * 864e5 });
  await tabs.getByRole('button', { name: /Voron.*1 due/ }).waitFor(); await page.getByRole('button', { name: '6 Maintenance 2 due' }).waitFor();
  await tabs.getByRole('button', { name: /MK4S/ }).click(); await see('Print hours of MK4S'); await shot('20-maintenance');
  // In a small window too.
  for (const n of ['1', '2', '3', '4', '5', '6']) { await page.setViewportSize({ width: 480, height: 900 }); await page.keyboard.press(n); await page.waitForTimeout(300); assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `no sideways scrolling on page ${n}`); await shot(`20-narrow-${n}`); }
}
