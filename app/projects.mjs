// Projects: made, filled, counted, and shown on the Dashboard beside all the files that fit on the spool.
import { existsSync, mkdirSync, renameSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import assert from 'node:assert/strict';
import { several } from './several.mjs';

export async function projects(s) {
  const { page, data, bin, shot, see, click, reply, url } = s;
  const call = async (name, args = {}) => { const r = await fetch(`${url}/call`, { method: 'POST', body: JSON.stringify({ name, args }) }), v = await r.json(); if (!r.ok) throw Error(JSON.stringify(v)); return v; };
  await several(s, true);
  const lamp = join(data, 'prints', 'Lamp'); mkdirSync(lamp);
  for (const [n, x, y, z] of [['Arm_x4.stl', 90, 30, 20], ['Foot.stl', 120, 120, 30], ['Shade.stl', 140, 140, 120], ['Clip_x12.stl', 20, 20, 10]]) writeFileSync(join(lamp, n), bin(x, y, z));
  await call('rescan'); await page.keyboard.press('1');
  const panel = page.getByRole('region', { name: /^Fits (after this print|on this spool)$/ }).or(page.locator('section', { hasText: /Fits (after this print|on this spool)/ })).first();
  await panel.getByRole('button', { name: /^All files \(\d+\)$/ }).waitFor(); await panel.getByText('not sliced yet').first().waitFor();
  await shot('70-fits');
  const list = panel.locator('.fits');
  // As wide as the camera allows, the list takes the height of its row and scrolls inside it.
  await page.setViewportSize({ width: 1900, height: 1000 }); await page.waitForTimeout(150); await shot('71-fits-wide');
  const [box, cam] = await Promise.all([panel.boundingBox(), page.getByRole('region', { name: 'Latest events' }).boundingBox()]);
  assert.ok(Math.abs(box.y + box.height - cam.y - cam.height) <= 1 && (await list.evaluate((e) => e.scrollHeight > e.clientHeight)), JSON.stringify([box, cam]));
  await page.setViewportSize({ width: 1280, height: 1050 });
  // A click opens the file on the Files page.
  const first = panel.locator('.fit').first(), name = (await first.locator('.one').first().innerText()).trim();
  await first.click(); await page.locator('tr.on', { hasText: name }).waitFor(); await page.keyboard.press('1');

  // Without a project the tab says what one is for, and leads to where they are made.
  await panel.getByRole('button', { name: 'Projects' }).first().click(); await panel.getByText('No project has anything left to print.').waitFor(); await shot('72-no-projects');
  await panel.getByRole('button', { name: 'Open projects' }).click(); await see('A project holds the files of one larger print');
  await page.getByLabel('Name of the project').fill('Desk lamp'); await click('Create a project');
  const pick = page.getByRole('dialog', { name: 'Add files to Desk lamp' }); await pick.waitFor();
  await pick.getByPlaceholder('part of a file name').fill('Arm'); await pick.getByRole('checkbox', { name: /Arm_x4/ }).check(); await pick.getByPlaceholder('part of a file name').fill('');
  await pick.getByRole('checkbox', { name: 'All files in Lamp' }).check(); await pick.getByRole('checkbox', { name: /^All files in .*prints$/ }).evaluate((e) => { if (!e.indeterminate) throw Error('part of the folder'); });
  await shot('73-pick'); await pick.getByRole('button', { name: 'Add 4 files' }).click(); await pick.waitFor({ state: 'detached' });
  const lampBox = page.getByRole('region', { name: 'Desk lamp' }), copies = (n) => lampBox.getByLabel(`Copies of ${n}`, { exact: true }), printed = (n) => lampBox.getByLabel(`Printed of ${n}`, { exact: true });
  await lampBox.getByText('0 of 18 printed').waitFor(); assert.deepEqual([await copies('Arm_x4.stl').inputValue(), await copies('Clip_x12.stl').inputValue(), await copies('Foot.stl').inputValue()], ['4', '12', '1']);
  await lampBox.getByText('Best use of this spool:').waitFor(); await shot('74-project');
  // Its rows are marked, and a click on a name leads to the row.
  const marked = () => lampBox.locator('tr.best-row').evaluateAll((all) => all.map((e) => e.querySelector('button.any').textContent)); assert.deepEqual((await marked()).sort(), ['Arm_x4.stl', 'Clip_x12.stl', 'Foot.stl', 'Shade.stl']);
  await lampBox.locator('tr', { hasText: 'Arm_x4.stl' }).getByText('Print 4 now').waitFor(); await lampBox.locator('.best button', { hasText: 'Foot.stl' }).click(); await lampBox.locator('tr.on.best-row', { hasText: 'Foot.stl' }).waitFor();
  // Less on the spool, and the advice follows by itself.
  const white = (await call('snapshot')).spools.find((x) => x.name === 'PLA White').id; await call('weigh', { spool: white, gross: 310, reel: 200 });
  await lampBox.locator('tr.best-row', { hasText: 'Shade.stl' }).waitFor({ state: 'detached' }); assert.ok((await marked()).length); await shot('74-project-less');
  await call('weigh', { spool: white, gross: 1200, reel: 200 }); await lampBox.locator('tr.best-row', { hasText: 'Shade.stl' }).waitFor();
  // Numbers: a wrong one is not taken, Enter and leaving the field save, and so do the buttons.
  await copies('Foot.stl').fill('0'); await copies('Foot.stl').blur(); assert.equal(await copies('Foot.stl').inputValue(), '1');
  await copies('Foot.stl').fill('3'); await page.keyboard.press('Enter'); await lampBox.getByText('0 of 20 printed').waitFor();
  await lampBox.getByRole('button', { name: 'Printed of Shade.stl: one more' }).click(); await lampBox.getByText('1 of 20 printed').waitFor(); await lampBox.locator('tr', { hasText: 'Shade.stl' }).getByText('Done').waitFor();
  // What has all its copies is marked at once, and moves to "Completed" when the pointer leaves its row.
  const shade = lampBox.locator('tr.file', { hasText: 'Shade.stl' }), finished = lampBox.locator('tbody.completed'), fold = finished.getByRole('button', { name: /^.?\s*Completed \(\d+\)$/ }), away = () => page.mouse.move(2, 2);
  await shade.and(lampBox.locator('.complete')).getByLabel('Completed', { exact: true }).waitFor(); assert.equal(await finished.count(), 0, 'it stays under the pointer');
  await away(); await fold.waitFor(); assert.equal(await fold.getAttribute('aria-expanded'), 'false'); assert.equal(await shade.count(), 0);
  await fold.click(); await finished.locator('tr.complete', { hasText: 'Shade.stl' }).waitFor(); await shot('74-project-completed');
  // More copies: the mark goes at once, the row stays for further clicks, and then goes back.
  const more = lampBox.getByRole('button', { name: 'Copies of Shade.stl: one more' }); await more.click(); await lampBox.getByText('1 of 21 printed').waitFor(); assert.equal(await finished.locator('tr.file:not(.complete)', { hasText: 'Shade.stl' }).count(), 1);
  await more.click(); await lampBox.getByText('1 of 22 printed').waitFor(); await away(); await finished.waitFor({ state: 'detached' }); await shade.waitFor(); assert.equal(await copies('Shade.stl').inputValue(), '3');
  // By keyboard the row waits for the focus, also while the pointer goes over other rows.
  await copies('Shade.stl').fill('1'); await page.keyboard.press('Enter'); await shade.and(lampBox.locator('.complete')).waitFor(); await lampBox.locator('tr.file', { hasText: 'Arm_x4.stl' }).hover(); await lampBox.locator('tr.file', { hasText: 'Clip_x12.stl' }).hover(); assert.equal(await finished.count(), 0);
  await page.keyboard.press('Tab'); assert.equal(await finished.count(), 0, 'the focus is still in the row'); await away(); await copies('Arm_x4.stl').focus(); await finished.locator('tr.complete', { hasText: 'Shade.stl' }).waitFor();
  // Less printed brings it back as well. A search opens what is folded.
  await lampBox.getByRole('button', { name: 'Printed of Shade.stl: one less' }).click(); await away(); await finished.waitFor({ state: 'detached' });
  await lampBox.getByRole('button', { name: 'Printed of Shade.stl: one more' }).click(); await away(); await fold.click(); await shade.waitFor({ state: 'detached' });
  await page.getByPlaceholder('part of a file name').fill('shade'); await finished.locator('tr.complete', { hasText: 'Shade.stl' }).waitFor(); await page.getByPlaceholder('part of a file name').fill(''); await shade.waitFor({ state: 'detached' });
  // From the preview, a file goes into a project of its own or into one that is there.
  await lampBox.getByRole('button', { name: 'Clip_x12.stl', exact: true }).click(); await see('In the project: Desk lamp');
  await page.getByLabel('Add to a project').selectOption({ label: 'A new project...' }); const fresh = page.getByLabel('Name of the project').last(); await fresh.fill('Desk lamp'); await click('Create it with this file'); await see('Another project has this name already.');
  await fresh.fill('Spare clips'); await click('Create it with this file'); await see('In the project: Desk lamp, Spare clips');
  await click('Best fit first'); await page.getByPlaceholder('part of a file name').fill('Cats_part_7.'); await page.locator('tr.file', { hasText: 'Cats_part_7.stl' }).first().click();
  await page.getByLabel('Add to a project').selectOption({ label: 'Spare clips' }); await see('In the project: Spare clips'); const find = page.getByPlaceholder('part of a file name'); await find.fill(''); await find.blur();

  // A new plate: models are found by their folders, and the list is as high as the window.
  await click('New plate...'); const plate = page.getByRole('dialog', { name: 'New plate' }), add = plate.getByRole('region', { name: 'Add a model' });
  await add.getByRole('button', { name: /^Lamp/ }).click(); await add.getByRole('button', { name: 'Shade.stl' }).waitFor(); await page.waitForTimeout(300); await shot('74-plate');
  assert.ok(await plate.locator('.models').evaluate((e) => e.clientHeight > 400), 'the list uses the window');
  await add.getByRole('button', { name: 'Arm_x4.stl' }).click(); await plate.getByText('Parts on the plate: 1').waitFor(); await page.waitForTimeout(300); await shot('74-plate-part');
  await add.getByRole('button', { name: /^Lamp/ }).click(); await plate.getByLabel('Find a model').fill('foot'); await add.getByRole('button', { name: 'Foot.stl' }).waitFor();
  await page.setViewportSize({ width: 800, height: 700 }); s.flaws.push(...(await s.spill()).map((x) => `narrow plate: ${x}`)); await page.setViewportSize({ width: 1280, height: 1050 });
  await plate.getByRole('button', { name: 'Close' }).click(); await plate.getByRole('button', { name: /^Close without/ }).click(); await plate.waitFor({ state: 'detached' });

  // The Dashboard follows: what is done is gone, what fits comes first, and the numbers are those that are still to do.
  await page.keyboard.press('1'); await panel.getByRole('button', { name: 'Projects (2)' }).waitFor(); await panel.getByText('1 of 20 printed').waitFor(); assert.equal(await panel.locator('.fits .fit').count(), 0); assert.equal(await panel.locator('.fits .meter').count(), 2); await shot('75-projects-closed'); await panel.getByRole('button', { name: /Desk lamp.*printed/ }).click(); await panel.locator('.fit.best-row', { hasText: 'Foot.stl' }).getByText('Print 3 now').waitFor();
  assert.equal(await panel.locator('.fit', { hasText: 'Shade.stl' }).count(), 0); await panel.locator('.fit', { hasText: '4 × Arm_x4.stl' }).waitFor(); await shot('75-projects-tab');
  // A file that is moved away is named as such.
  renameSync(join(lamp, 'Foot.stl'), join(data, 'Foot.stl')); await call('rescan'); await panel.locator('.fit', { hasText: 'Foot.stl' }).getByText('no longer in your folders').waitFor();
  await page.reload(); await panel.getByText('Desk lamp').waitFor();
  await panel.getByRole('button', { name: 'Open Desk lamp under Files' }).click(); await lampBox.locator('tr', { hasText: 'Foot.stl' }).getByText('no longer in your folders').waitFor();
  await lampBox.getByRole('button', { name: 'Take Foot.stl out of the project' }).click(); await lampBox.getByText('1 of 17 printed').waitFor();
  // Files that belong together: linked by hand, then the numbers follow in both directions.
  await lampBox.getByRole('button', { name: 'What each Arm_x4.stl needs' }).click(); const needs = lampBox.getByRole('form', { name: 'What each Arm_x4.stl needs' });
  await needs.getByLabel('Clip_x12.stl for each copy').fill('x'); assert.ok(await needs.getByRole('button', { name: 'Save' }).isDisabled()); await needs.getByLabel('Clip_x12.stl for each copy').fill('3'); await shot('76-needs'); await needs.getByRole('button', { name: 'Save' }).click(); await needs.waitFor({ state: 'detached' });
  await lampBox.getByText('each needs 3 × Clip_x12.stl').waitFor(); await lampBox.getByRole('button', { name: 'Copies of Arm_x4.stl: one more' }).click(); await see('Changed along with it: Clip_x12.stl 12 → 15'); await lampBox.getByText('1 of 21 printed').waitFor(); assert.equal(await copies('Clip_x12.stl').inputValue(), '15'); await shot('76-followed');
  await lampBox.getByRole('button', { name: 'Copies of Arm_x4.stl: one less' }).click(); await lampBox.getByText('1 of 17 printed').waitFor();
  // A completed file that others need comes back when they ask for more of it, but not while the pointer is on the row that did it.
  const clip = lampBox.locator('tr.file').filter({ has: page.getByLabel('Copies of Clip_x12.stl', { exact: true }) }); await printed('Clip_x12.stl').fill('12'); await page.keyboard.press('Enter'); await lampBox.getByText('13 of 17 printed').waitFor(); await printed('Clip_x12.stl').blur(); await away(); await lampBox.getByRole('button', { name: /Completed \(2\)/ }).waitFor(); assert.equal(await clip.count(), 0);
  await lampBox.getByRole('button', { name: 'Copies of Arm_x4.stl: one more' }).click(); await lampBox.getByText('13 of 21 printed').waitFor(); assert.equal(await clip.count(), 0); await away(); await clip.waitFor(); assert.equal(await copies('Clip_x12.stl').inputValue(), '15');
  await lampBox.getByRole('button', { name: 'Copies of Arm_x4.stl: one less' }).click(); await lampBox.getByText('13 of 17 printed').waitFor(); await away(); await clip.waitFor({ state: 'detached' });
  // The last file does not fold the project away under the pointer.
  await printed('Arm_x4.stl').fill('3'); await page.keyboard.press('Enter'); await lampBox.getByText('16 of 17 printed').waitFor(); await printed('Arm_x4.stl').blur();
  await lampBox.getByRole('button', { name: 'Printed of Arm_x4.stl: one more' }).click(); await lampBox.getByText('17 of 17 printed').waitFor(); await lampBox.locator('tr.complete', { hasText: 'Arm_x4.stl' }).waitFor(); await away(); await lampBox.getByRole('button', { name: /Completed \(3\)/ }).waitFor();
  const lampId = (await call('files', {})).projects.find((x) => x.name === 'Desk lamp').id; for (const n of ['Arm_x4.stl', 'Clip_x12.stl']) await call('project_set', { project: lampId, path: join(lamp, n), done: 0 }); await clip.waitFor(); await lampBox.getByText('1 of 17 printed').waitFor();
  // All at once to the slicer, a new name, and gone after a question.
  await lampBox.getByRole('button', { name: 'Get exact numbers' }).click(); await lampBox.getByText(/^(Slicing|Waiting|sliced)/i).first().waitFor();
  await lampBox.getByRole('button', { name: 'Rename' }).click(); await lampBox.getByLabel('Name of the project').fill('Floor lamp'); await click('Save the name'); await page.getByRole('region', { name: 'Floor lamp' }).waitFor();
  const spare = page.getByRole('region', { name: 'Spare clips' }); await spare.getByRole('button', { name: 'Delete', exact: true }).click(); await shot('76-delete'); await spare.getByRole('button', { name: 'Keep it' }).click();
  await spare.getByRole('button', { name: 'Delete', exact: true }).click(); await spare.getByRole('button', { name: 'Delete it' }).click(); await spare.waitFor({ state: 'detached' }); assert.ok(existsSync(join(lamp, 'Clip_x12.stl')));
  const wide = () => page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
  for (const [w, h] of [[700, 900], [480, 900], [1000, 700]]) { await page.setViewportSize({ width: w, height: h }); await page.waitForTimeout(80); assert.ok((await wide()) <= 0, `${w}`); s.flaws.push(...(await s.spill()).map((x) => `projects at ${w}: ${x}`)); if (w === 480) await shot('77-project-narrow'); }
  await page.keyboard.press('1'); await panel.getByText('Floor lamp').waitFor(); await panel.getByRole('button', { name: /Floor lamp.*printed/, expanded: true }).waitFor(); await page.setViewportSize({ width: 480, height: 900 }); assert.ok((await wide()) <= 0); await panel.scrollIntoViewIfNeeded(); await shot('78-fits-narrow');
  // With little left, the words say what is missing.
  await page.setViewportSize({ width: 1280, height: 1050 }); const { spools } = await call('snapshot'), low = spools.find((x) => x.name === 'PLA White').id; await call('project_set', { project: (await call('files', {})).projects[0].id, path: join(lamp, 'Shade.stl'), done: 1 });
  await call('weigh', { spool: low, gross: 246, reel: 200 }); await panel.locator('.fit', { hasText: 'Arm_x4.stl' }).getByText('Barely enough filament').waitFor();
  await call('weigh', { spool: low, gross: 230, reel: 200 }); await panel.locator('.fit', { hasText: 'Arm_x4.stl' }).getByText('Not enough filament').waitFor(); await panel.getByText(/, 15 g short$/).first().waitFor(); await shot('81-short');
  await panel.getByRole('button', { name: 'Open projects' }).click(); await page.getByRole('region', { name: 'Floor lamp' }).getByText(/^15 g short/).first().waitFor(); await shot('82-short-project');
  await click('Folders'); await page.locator('tr', { hasText: 'large_vase.gcode' }).getByText(/^\d+ g short; runs out near layer \d+ of \d+$/).waitFor(); await shot('83-short-files'); await page.keyboard.press('1');
  // In German too, where words are longer.
  await page.setViewportSize({ width: 1280, height: 1050 }); await page.locator('.top').getByText('EN', { exact: true }).click(); await page.getByRole('button', { name: 'Deutsch', exact: true }).click(); await page.locator('html[lang^=de]').waitFor({ state: 'attached' });
  await shot('79-fits-de'); await page.locator('.fits .head .btn').first().click(); await page.locator('.project .t').first().waitFor(); await shot('80-project-de');
}
