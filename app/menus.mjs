// The app's own menu for the right mouse button: what it offers on a file, a spool, a printer and elsewhere, with the mouse and the keys.
import { join } from 'node:path';
import { readFileSync, renameSync } from 'node:fs';
import assert from 'node:assert/strict';
import { several } from './several.mjs';

export async function menus(s) {
  const { page, data, shot, see, click, reply, flaws, spill, url } = s;
  const call = async (name, args = {}) => { const r = await fetch(`${url}/call`, { method: 'POST', body: JSON.stringify({ name, args }) }), v = await r.json(); return r.ok ? v : Promise.reject(Error(v)); };
  await several(s, true);
  // The app needs a moment to find the slicer's settings for a new printer.
  while (!(await call('snapshot')).slicers.some((x) => x.for.includes('Workshop'))) await page.waitForTimeout(100);
  await page.waitForTimeout(1500);
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  const menu = page.getByRole('menu'), entries = () => menu.getByRole('menuitem').evaluateAll((l) => l.map((x) => x.querySelector('span').textContent)), pick = (name) => menu.getByRole('menuitem', { name, exact: true }).click();
  const gone = () => menu.waitFor({ state: 'detached' });
  const inside = async () => { const b = await menu.boundingBox(), v = page.viewportSize(); assert.ok(b.x >= 0 && b.y >= 0 && b.x + b.width <= v.width && b.y + b.height <= v.height, JSON.stringify(b)); };

  // A file on the Dashboard.
  const fit = page.locator('.fit').first(), name = (await fit.locator('.one').first().innerText()).trim();
  await fit.click({ button: 'right' }); await menu.waitFor(); await inside(); await shot('100-file');
  assert.equal(await menu.getAttribute('aria-label'), name);
  const offers = await entries(); assert.ok(offers.includes('Open in ELEGOO Slicer') && offers.includes('Show under Files') && offers.includes('Copy the name'), offers.join());
  await pick('Copy the name'); await gone(); assert.equal(await page.evaluate(() => navigator.clipboard.readText()), name); assert.equal(await reply(), `Copied: ${name}`);
  await fit.click({ button: 'right' }); await pick('Show under Files'); await page.locator('tr.on', { hasText: name }).waitFor();

  // A sliced file leads to the last look before a print, and starts none by itself. Once answered, it does not come back.
  await page.getByPlaceholder('part of a file name').fill('.gcode'); const ready = page.locator('tr.file', { hasText: 'knob' }).first(); await ready.waitFor();
  await ready.click({ button: 'right' }); assert.ok(!(await entries()).includes('Show under Files'), 'it is here already'); await shot('101-sliced'); await pick('Print on Workshop...');
  const last = page.locator('.view .confirm').filter({ hasText: 'Print on Workshop' }); await last.getByText('44 g, leaves').waitFor(); await page.waitForTimeout(600); const seen = await last.boundingBox(); assert.ok(seen.y > 0 && seen.y + seen.height < 1050, 'it can be seen at once'); assert.ok(!(await call('snapshot')).printers[0].sending);
  await last.getByRole('button', { name: 'Cancel' }).click(); await page.keyboard.press('Escape'); await page.keyboard.press('1'); await page.keyboard.press('4');
  await page.locator('.view').getByRole('button', { name: 'Print on Workshop...' }).waitFor(); assert.equal(await last.count(), 0);

  // Without a project, a file goes into a new one: it is named after the file, and the projects page asks for a better name.
  const PROJECT = 'Add to or remove from a project...', all = async () => (await call('files', {})).projects, holds = async (n) => (await all()).find((x) => x.name === n)?.files.map((f) => f.name) ?? [];
  const until = async (ok) => { for (let n = 0; n < 50; n++) { if (await ok()) return; await page.waitForTimeout(100); } assert.fail(`not in time: ${ok}`); };
  await page.keyboard.press('1'); await fit.click({ button: 'right' }); assert.ok((await entries()).includes(PROJECT)); await pick(PROJECT); await gone();
  const stem = name.replace(/\.[^.]+$/, ''), form = page.locator('.project').getByLabel('Name of the project'); await form.waitFor(); await page.getByRole('region', { name: stem, exact: true }).getByRole('button', { name, exact: true }).waitFor();
  assert.deepEqual(await form.evaluate((e) => [e.value, e === document.activeElement, e.selectionEnd - e.selectionStart]), [stem, true, stem.length]); await shot('101-new-project');
  await page.keyboard.type('Shelf'); await page.keyboard.press('Enter'); await page.getByRole('region', { name: 'Shelf', exact: true }).waitFor(); assert.deepEqual(await holds('Shelf'), [name]);
  // With a project, the menu lists them, says which have the file, and a click adds it or takes it out. The page stays.
  const box = (n) => menu.getByRole('menuitemcheckbox', { name: n, exact: true });
  await page.getByRole('button', { name: 'Folders', exact: true }).click(); await page.getByPlaceholder('part of a file name').fill('Cats_part_7.'); const cat = page.locator('tr.file', { hasText: 'Cats_part_7.stl' }).first();
  await cat.click({ button: 'right' }); await pick(PROJECT); await box('Shelf').waitFor(); await inside(); assert.equal(await box('Shelf').getAttribute('aria-checked'), 'false'); await shot('101-projects');
  await box('Shelf').click(); await gone(); await until(async () => (await holds('Shelf')).length === 2); await until(async () => (await reply()) === 'Cats_part_7.stl is in Shelf now'); await cat.waitFor();
  await cat.click({ button: 'right' }); await pick(PROJECT); await box('Shelf').and(menu.locator('[aria-checked=true]')).click(); await until(async () => (await holds('Shelf')).length === 1); await until(async () => (await reply()) === 'Cats_part_7.stl is no longer in Shelf');
  // By keys too, for a second project; a name that is taken gets a number. The preview has the same menu.
  await call('project_add', { name: 'cats_part_7' }); await cat.click(); await page.locator('.view h3', { hasText: 'Cats_part_7.stl' }).click({ button: 'right' }); await pick(PROJECT); await box('Shelf').waitFor(); await page.keyboard.press('End'); await page.keyboard.press('Enter'); await gone();
  await form.waitFor(); assert.equal(await form.inputValue(), 'Cats_part_7 2'); await page.keyboard.press('Escape'); await page.getByRole('region', { name: 'Cats_part_7 2', exact: true }).getByRole('button', { name: 'Cancel' }).click();
  // In a project, a file that is gone from the folders can still be taken out, but not put into another one.
  const was7 = join(data, 'prints', 'Cats', 'Cats_part_7.stl'); renameSync(was7, join(data, 'away.stl')); await call('rescan'); const lost = page.locator('.project tr.file', { hasText: 'no longer in your folders' }); await lost.waitFor();
  await lost.click({ button: 'right' }); assert.deepEqual(await entries(), [PROJECT, 'Copy the name']); await pick(PROJECT); await box('Cats_part_7 2').waitFor(); assert.equal(await menu.getByRole('menuitemcheckbox').count(), 1); assert.equal((await entries()).length, 0); await box('Cats_part_7 2').click(); await lost.waitFor({ state: 'detached' });
  renameSync(join(data, 'away.stl'), was7); await call('rescan'); await page.getByPlaceholder('part of a file name').fill(''); await page.getByRole('button', { name: 'Folders', exact: true }).click();

  // A spool goes on a printer and off again; to weigh it leads to the form.
  await page.keyboard.press('3'); const blue = page.getByRole('row').filter({ hasText: 'PLA Blue' });
  await blue.click({ button: 'right' }); await shot('102-spool'); assert.equal((await entries()).length, 7); await pick('Put it on Bambu A1'); await blue.getByText('On Bambu A1').waitFor();
  await blue.click({ button: 'right' }); await pick('Take it off Bambu A1'); await blue.getByText('On the shelf').waitFor();
  await blue.click({ button: 'right' }); await pick('Weigh in'); await see('Ledger: PLA Blue'); await page.getByLabel(/with its reel|Scale/i).first().waitFor(); await page.keyboard.press('Escape');

  // A printer: its light, and its pages.
  await page.keyboard.press('1'); const card = (n) => page.locator('.pc').filter({ hasText: n });
  const lit = async () => (await call('snapshot')).printers[0].light, was = await lit();
  await card('Workshop').click({ button: 'right' }); await shot('103-printer'); await pick(was ? 'Turn the light off' : 'Turn the light on');
  for (let n = 0; n < 40 && (await lit()) === was; n++) await page.waitForTimeout(100); assert.notEqual(await lit(), was);
  await card('Bambu A1').click({ button: 'right' }); assert.ok(!(await entries()).some((x) => x.includes('light')), 'it takes no orders'); await pick('Maintenance'); await see('Print hours of Bambu A1');

  // Anywhere else, with the keys: they move in the menu and do nothing on the page meanwhile.
  await page.keyboard.press('1'); await page.locator('header.top').click({ button: 'right', position: { x: 2, y: 2 } }); await menu.waitFor(); await shot('104-page');
  await page.keyboard.press('3'); await page.keyboard.press('ArrowDown'); await page.keyboard.press('ArrowDown'); assert.equal(await page.evaluate(() => document.activeElement.querySelector('span').textContent), 'Add a printer');
  assert.equal(await page.locator('.tab.on').first().innerText(), '1 Dashboard'); await page.keyboard.press('ArrowUp'); await page.keyboard.press('ArrowUp'); await page.keyboard.press('Enter'); await gone(); await page.getByRole('region', { name: 'Help' }).waitFor(); await page.keyboard.press('Escape');
  await page.locator('footer').click({ button: 'right', position: { x: 1270, y: 5 } }); await inside(); await page.keyboard.press('Escape'); await gone();
  await page.locator('footer').click({ button: 'right', position: { x: 1270, y: 5 } }); await page.mouse.click(5, 500); await gone();

  // Fields keep the menu of Windows; a window shows the app's only for marked text.
  const own = (sel) => page.locator(sel).evaluate((e) => e.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 50, clientY: 50 })));
  assert.equal(await own('#cmd'), true); assert.equal(await menu.count(), 0);
  await page.keyboard.press(':'); await page.keyboard.type('update'); await page.keyboard.press('Enter'); const win = page.getByRole('dialog'); await win.waitFor();
  const head = win.getByRole('heading', { name: 'This is version' }); await head.click({ button: 'right' }); assert.equal(await menu.count(), 0);
  await head.evaluate((e) => getSelection().selectAllChildren(e)); await head.click({ button: 'right' }); assert.deepEqual(await entries(), ['Copy']); await pick('Copy'); assert.match(await page.evaluate(() => navigator.clipboard.readText()), /^This is version \d/); await page.keyboard.press('Escape');
  // Nothing is shown in Explorer that is not in the user's folders.
  assert.equal(await call('file_place', { path: join(data, 'prints', 'Cats', 'Cats_part_1.stl') }), join(data, 'prints', 'Cats', 'Cats_part_1.stl'));
  await assert.rejects(call('file_place', { path: join(data, 'octoprint') }), /no longer in your folders/);

  // Every language has its words, and a small window its place.
  await card('Workshop').click(); await page.setViewportSize({ width: 700, height: 700 });
  for (const l of ['de', 'es', 'fr', 'zh']) {
    await call('set', { key: 'language', value: l }); await page.reload(); await page.waitForFunction((l) => document.documentElement.lang.startsWith(l) && document.querySelector('.fit'), l);
    const words = JSON.parse(readFileSync(`src/lang/${l}.json`, 'utf8'));
    for (const [on, n] of [[page.locator('.fit').first(), 'file'], [page.locator('.pc').first(), 'printer'], [page.locator('header.top'), 'page']]) {
      await on.click({ button: 'right', position: { x: 3, y: 3 } }); await menu.waitFor(); await inside(); await shot(`105-${l}-${n}`);
      flaws.push(...(await spill()).map((x) => `${l} ${n}: ${x}`), ...(await entries()).filter((x) => words[x] && words[x] !== x).map((x) => `${l} ${n}, English: ${x}`)); await page.keyboard.press('Escape'); await gone();
    }
  }
}
