// What goes on in the background, what stays on a page that is left, prints that are too large, and long names.
import { existsSync, rmSync, utimesSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import assert from 'node:assert/strict';
import { several } from './several.mjs';

const LONG = 'Garden_gate_front_with_a_very_long_name_that_nobody_would_type_twice_and_no_space_in_it_v12_final_PLA_14h52m';

export async function background(s) {
  const { page, data, slicer, bin, shot, see, click, url, flaws, spill } = s;
  const prints = join(data, 'prints'), slow = join(slicer, 'slow'), old = 1.7e9;
  writeFileSync(join(prints, 'Rail.stl'), bin(320, 40, 10)); utimesSync(join(prints, 'Rail.stl'), old, old);
  writeFileSync(join(prints, 'Tower.stl'), bin(400, 390, 340)); utimesSync(join(prints, 'Tower.stl'), old, old);
  writeFileSync(join(prints, 'Lid.stl'), bin(240, 230, 10)); utimesSync(join(prints, 'Lid.stl'), old, old);
  await page.waitForTimeout(50);
  writeFileSync(join(prints, `${LONG}.stl`), bin(60, 40, 20));
  await several(s, true);
  const strip = page.getByRole('group', { name: 'In the background' }), find = page.getByPlaceholder('part of a file name');
  const call = async (name, args = {}) => { const r = await fetch(`${url}/call`, { method: 'POST', body: JSON.stringify({ name, args }) }), v = await r.json(); if (!r.ok) throw Error(`${name}: ${v}`); return v; };

  // Files: when each came, the newest first, and what does not fit on the plate.
  await page.keyboard.press('4'); await page.getByText('Reading the shapes').waitFor({ state: 'hidden', timeout: 60000 });
  await click('Newest first'); const first = page.locator('tr.file').first();
  await first.getByText(LONG).waitFor(); assert.match(await first.locator('.stamp').innerText(), /^\w{3} \d+ \d\d:\d\d/); assert.match(await first.locator('.stamp').getAttribute('title'), /^Last modified: .*\nAdded: /);
  await shot('30-newest');
  await find.fill('Rail'); const rail = page.locator('tr', { hasText: 'Rail.stl' }).first(); await rail.getByText('Fits the plate only when turned').waitFor();
  assert.match(await rail.locator('.stamp').innerText(), /2023.*\n+added /s);
  await see('Fits on Workshop only when turned'); await see('It is 320 x 40 x 10 mm. There is room for 256 x 256 x 256 mm.'); await page.setViewportSize({ width: 1280, height: 1560 }); await shot('30-plate'); await page.setViewportSize({ width: 1280, height: 1050 });

  // Slicing goes on, and shows how far it is, on every page.
  writeFileSync(slow, '');
  await click('Make it smaller, 79% of this size, and slice'); await rail.getByRole('progressbar').getByText(/^[1-9]\d%$/).waitFor(); await shot('30-slicing');
  await page.keyboard.press('1'); await strip.getByText('ELEGOO Slicer slices Rail.stl').waitFor(); await strip.getByText(/^\d\d%$/).waitFor(); await shot('30-strip');
  await page.keyboard.press('5'); await strip.getByRole('button').click(); await see('Rail.stl'); assert.equal(await page.locator('nav .on').innerText(), '4 Files');
  rmSync(slow); await strip.getByText('Sliced: Rail.stl').waitFor({ timeout: 20000 });
  await see('252.8 x 31.6 x 7.9 mm'); await see('and your settings for this file'); await page.getByText('Fits on Workshop only when turned').waitFor({ state: 'detached' });
  await click('Print settings'); assert.equal(await page.getByLabel('Size, %').inputValue(), '79');
  // Back to its own size, and turned.
  await click("Back to the slicer's settings"); await click('Turn it by 45° and slice'); await strip.getByText('Sliced: Rail.stl').waitFor({ timeout: 20000 });
  await page.waitForFunction(() => [...document.querySelectorAll('.settings label')].some((l) => l.textContent.startsWith('Turned') && l.querySelector('input').value === '45'));
  // A larger printer is offered, or it is said that there is none.
  await find.fill('Tower'); await click('Tower.stl'); await see('Too large for Workshop'); await see('The app knows of no other printer of yours with room for it at this size.'); await shot('30-tower');

  await page.getByRole('group', { name: 'Files for' }).getByRole('button', { name: 'Ender 3' }).click(); await find.fill('Lid'); await click('Lid.stl'); await see('Too large for Ender 3');
  await click('Print it on Workshop, where it fits'); await page.locator('tr', { hasText: 'Lid.stl' }).getByText('Likely fits').waitFor(); assert.equal(await page.getByRole('radio', { name: 'Workshop' }).getAttribute('aria-checked'), 'true');

  // What was typed is still there after a look at other pages.
  await find.fill('Oval_part_12'); await click('Oval_part_12.stl'); await page.getByLabel('Nozzle, °C').fill('221');
  await page.keyboard.press('Escape'); await page.keyboard.press('3'); await click('Add a spool'); await page.getByLabel('Brand').fill('Sample brand');
  await page.keyboard.press('Escape'); await page.keyboard.press('1'); await page.keyboard.press('4');
  assert.deepEqual([await find.inputValue(), await page.getByLabel('Nozzle, °C').inputValue()], ['Oval_part_12', '221']);
  await page.keyboard.press('3'); assert.equal(await page.getByLabel('Brand').inputValue(), 'Sample brand');

  // OctoPrint is still asked for its key, and connected, while another page is shown.
  const octo = (await call('snapshot')).printers.find((p) => p.kind === 'octoprint'); await call('remove_printer', { printer: octo.id });
  rmSync(join(data, 'allow')); await page.keyboard.press('2'); await click(/^Add a printer/); await page.getByLabel('Address').fill(octo.host); await page.getByLabel('Name', { exact: true }).fill('Ender again');
  await click('Connect', { exact: true }); await click('Ask OctoPrint for access'); await see('The app waits, and then connects by itself.');
  await page.keyboard.press('Escape'); assert.equal(await page.getByText('The app waits, and then').count(), 0, 'Escape closes the form');
  await click(/^Add a printer/); await page.getByLabel('Address').fill(octo.host); await page.getByLabel('Name', { exact: true }).fill('Ender again'); await click('Connect', { exact: true }); await click('Ask OctoPrint for access'); await see('The app waits, and then connects by itself.');
  await page.locator('nav button').nth(4).click(); await page.waitForTimeout(3000); writeFileSync(join(data, 'allow'), '');
  await see('5 of 5 connected', {}, 30000); await page.keyboard.press('2'); await see('Ender again');

  // Long names everywhere, in wide and narrow windows.
  const snap = await call('snapshot');
  await call('edit_printer', { printer: snap.printers[0].id, name: 'Printer_in_the_workshop_under_the_stairs_beside_the_window' });
  await call('add_spool', { name: 'Extraordinarily_long_filament_name_without_any_space_in_it_matt', material: 'PLA', color: '#22aa88', left: 'new', printer: snap.printers[0].id });
  await page.keyboard.press('4'); await click("Back to the slicer's settings").catch(() => {}); await find.fill('Garden_gate'); await click(`${LONG}.stl`); await click('Get exact numbers');
  await page.locator('.view').getByRole('button', { name: /^Print on Printer_in/ }).click({ timeout: 30000 }); await page.getByLabel('The bed is empty').check(); await shot('30-long');
  await click('Start printing'); await strip.getByText(/Sending Garden_gate_front/).waitFor(); await shot('30-sending');
  for (const n of ['4', '1', '2', '3', '5', '6']) {
    await page.keyboard.press(n); await page.waitForTimeout(400);
    for (const [width, height] of [[1920, 1000], [1280, 900], [1100, 700], [760, 900], [480, 900]]) {
      await page.setViewportSize({ width, height }); await page.waitForTimeout(80);
      flaws.push(...(await spill()).map((x) => `page ${n} at ${width}: ${x}`));
      if (await page.evaluate(() => document.documentElement.scrollWidth > innerWidth)) flaws.push(`page ${n} at ${width}: wider than the window`);
    }
    await page.setViewportSize({ width: 1280, height: 1050 }); await shot(`30-long-${n}`);
  }
  assert.ok(!existsSync(slow));
}
