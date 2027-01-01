// Several models on one plate: put together, moved, checked, saved, sliced, changed and removed.
import { existsSync, readdirSync, readFileSync, utimesSync, writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { join } from 'node:path';
import assert from 'node:assert/strict';
import { several } from './several.mjs';
import { resized } from './bench.mjs';

export async function plates(s) {
  const { page, data, bin, shot, see, click, flaws, spill, url } = s;
  for (const [n, b] of [['Clip.stl', bin(60, 40, 12)], ['Hook.stl', bin(30, 20, 80)], ['Bar.stl', bin(300, 10, 10)]]) { const p = join(data, 'prints', n); writeFileSync(p, b); utimesSync(p, 1.7e9, 1.7e9); }
  await several(s, true);
  const win = page.getByRole('dialog'), find = page.getByPlaceholder('part of a file name').first();
  const button = (name, o = {}) => win.getByRole('button', { name, ...o }), sheet = win.getByRole('application');
  const field = (n) => win.getByLabel(n, { exact: true }), value = async (n) => +(await field(n).inputValue()), set = async (n, v) => { await field(n).fill(String(v)); await field(n).press('Enter'); };
  const parts = win.getByRole('region', { name: 'Parts', exact: true }).getByRole('button'), count = (n) => win.getByText(`Parts on the plate: ${n}`).waitFor();
  const fine = () => win.getByText('Everything has its place.').waitFor();
  const seen = async () => { await win.locator('.solid canvas[data-drawn]').first().waitFor(); await win.locator('.wait').waitFor({ state: 'detached' }); await page.waitForTimeout(400); };
  const add = async (n) => { await field('Find a model').fill(n); await win.getByRole('region', { name: 'Add a model' }).getByRole('button', { name: n }).click(); };
  await page.keyboard.press('4'); await page.getByText('Reading the shapes').waitFor({ state: 'hidden', timeout: 60000 });

  // Begun with a model, then copies and another one. All find a place by themselves.
  await find.fill('Clip'); await click('Clip.stl'); await click('Several on one plate...'); await win.waitFor(); await count(1); await fine();
  await win.getByText('Plate of Workshop, 256 x 256 mm').waitFor();
  assert.deepEqual([await value('From the left'), await value('From the front')], [128, 128]);
  await set('Copies', 3); await button('Add copies').click(); await count(4); await fine();
  await add('Hook.stl'); await count(5); await fine(); await seen(); await shot('50-solid');
  // In 3D a part is taken by the pointer too, and beside the parts the view turns.
  const area = await sheet.boundingBox(), look = async () => createHash('md5').update(await sheet.screenshot()).digest('hex'); await sheet.focus(); await page.waitForTimeout(100); const start = await look();
  await page.mouse.move(area.x + 20, area.y + area.height - 20); await page.mouse.down(); await page.mouse.move(area.x + 90, area.y + area.height - 20, { steps: 3 }); await page.mouse.up(); await page.waitForTimeout(400); assert.notEqual(await look(), start); assert.ok(await button('Undo').isEnabled());
  await sheet.focus(); await page.keyboard.press('0'); await page.waitForTimeout(400); assert.equal(await look(), start);
  const own = [await value('From the left'), await value('From the front')], c = [area.x + area.width / 2, area.y + area.height / 2];
  await page.mouse.click(...c); await win.getByRole('region', { name: 'Chosen part' }).getByRole('heading', { name: /Clip\.stl/ }).waitFor(); const old = [await value('From the left'), await value('From the front')];
  await page.mouse.move(...c); await page.mouse.down(); await page.mouse.move(c[0], c[1] + 110, { steps: 5 }); await page.mouse.up(); await page.waitForTimeout(300);
  const now = [await value('From the left'), await value('From the front')]; assert.ok(now[1] < old[1] - 25 && now[0] > old[0] + 15, `towards the viewer: ${old} to ${now}`); await shot('50-solid-moved');
  await sheet.focus(); await page.keyboard.press('Control+z'); await fine(); assert.deepEqual([await value('From the left'), await value('From the front')], old);
  await resized(s, win, 'plate'); await parts.nth(4).click(); assert.deepEqual([await value('From the left'), await value('From the front')], own);
  await button('From above').click(); await shot('50-plate');
  // By keyboard, by numbers and by mouse.
  const x = await value('From the left'), y = await value('From the front');
  await sheet.focus(); await page.keyboard.press('ArrowRight'); await page.keyboard.press('ArrowRight'); await page.keyboard.press('Shift+ArrowUp'); await page.waitForTimeout(200);
  assert.deepEqual([await value('From the left'), await value('From the front')], [x + 2, y + 10]);
  await page.keyboard.press('r'); await page.waitForTimeout(100); const turned = await value('Turned'); assert.ok([90, 180].includes(turned), String(turned));
  await button('Undo').click(); await page.waitForTimeout(150); assert.notEqual(await value('Turned'), turned);
  await parts.nth(0).click(); const from = [await value('From the left'), await value('From the front')]; assert.deepEqual(from, [128, 128]);
  const b = await sheet.boundingBox(), mid = [b.x + b.width / 2, b.y + b.height / 2], k = Math.min(b.width, b.height) / 272;
  await page.mouse.move(...mid); await page.mouse.down(); await page.mouse.move(mid[0] + 20 * k, mid[1] - 30 * k, { steps: 4 }); await page.mouse.up(); await page.waitForTimeout(200);
  const to = [await value('From the left'), await value('From the front')]; assert.ok(Math.abs(to[0] - 148) < 1 && Math.abs(to[1] - 158) < 1, String(to));
  await win.getByText(/Parts with a problem/).waitFor(); assert.ok(await button('Save and slice').isDisabled()); await shot('50-touch');
  await button('Undo').click(); await fine();
  // Off the plate; too tall; larger; on another side.
  await set('From the left', 10); await win.getByText('Not on the plate').waitFor(); await button('Undo').click(); await fine();
  await parts.nth(4).click(); await win.getByText('30 x 20 x 80 mm').waitFor(); await set('Size', 400); await win.getByText('Too tall for the printer').or(win.getByText('Not on the plate')).first().waitFor(); await set('Size', 100); await win.getByText('30 x 20 x 80 mm').waitFor();
  const lie = field('Lies on'); await lie.locator('option').nth(3).waitFor({ state: 'attached' }); await lie.selectOption({ index: 1 }); await win.getByText(/^(30 x 80 x 20|80 x 30 x 20|80 x 20 x 30|20 x 80 x 30) mm$/).waitFor();
  await button('Arrange all').click(); await fine(); await shot('50-arranged');
  // The group lies in the middle of the plate, and away from its edges.
  const rest = async () => { const at = []; for (let n = 0; n < await parts.count(); n++) { await parts.nth(n).click(); const [w, d] = (await win.getByRole('region', { name: 'Chosen part' }).getByText(/^[\d.]+ x [\d.]+ x [\d.]+ mm$/).textContent()).split(' x ').map(parseFloat), a = await value('Turned') % 180 ? [d, w] : [w, d]; for (const [k, l] of ['From the left', 'From the front'].entries()) { const v = await value(l); (at[k] ??= []).push(v - a[k] / 2, 256 - v - a[k] / 2); } } return at.map((v) => [0, 1].map((s) => Math.min(...v.filter((_, i) => i % 2 === s)))); };
  for (const [a, b] of await rest()) assert.ok(Math.abs(a - b) <= 2 && a >= 5, `${a} and ${b} mm to the edges`);
  await parts.nth(4).click();
  // More than there is room for, and one that is larger than the plate.
  await add('Bar.stl'); await win.getByText('No room on the plate for these parts: 6.').waitFor(); await shot('50-left'); await button('Take it off the plate').click(); await count(5); await fine();

  // It needs a name, and is not lost by accident.
  assert.ok(await button('Save', { exact: true }).isDisabled());
  await page.keyboard.press('Escape'); await win.getByText('The plate is not saved.').waitFor(); await button('Stay here').click();
  await field('Name of the plate').fill('a/b'); await button('Save', { exact: true }).click(); await win.getByRole('status').getByText('Windows does not allow this name').waitFor();
  await field('Name of the plate').fill('Clips and hook'); await button('Save and slice').click(); await win.waitFor({ state: 'detached' });
  // Then it is a file like the others: sliced, with its layers, and ready to print.
  await page.getByRole('heading', { name: 'Clips and hook.3mf' }).waitFor(); await see('Parts on this plate: 5'); await page.locator('.view').getByRole('button', { name: 'Print on Workshop...' }).waitFor({ timeout: 20000 });
  assert.deepEqual(readdirSync(join(data, 'plates')), ['Clips and hook.3mf']); await shot('50-file');
  await click('Several on one plate...').then(() => assert.fail('a plate cannot go on a plate'), () => {});

  // Changed later; a smaller printer sees at once that it does not fit there.
  await click('Change the plate...'); await count(5); await fine(); await parts.nth(4).click(); await button('Take it off the plate').click(); await count(4); await button('Save', { exact: true }).click(); await win.waitFor({ state: 'detached' }); await see('Parts on this plate: 4'); await see('file changed');
  // The model changes, and the plate follows.
  const clip = join(data, 'prints', 'Clip.stl'); writeFileSync(clip, bin(50, 40, 12)); utimesSync(clip, 1.71e9, 1.71e9);
  await click('Change the plate...'); await win.getByText('50 x 40 x 12 mm').waitFor({ timeout: 20000 }).catch(async () => { await button('Close', { exact: true }).click(); await click('Change the plate...'); await win.getByText('50 x 40 x 12 mm').waitFor({ timeout: 20000 }); });

  await button('3D', { exact: true }).click(); await seen();
  for (const [width, height] of [[1920, 1000], [1280, 700], [760, 900], [480, 900]]) {
    await page.setViewportSize({ width, height }); await page.waitForTimeout(150); flaws.push(...(await spill()).map((v) => `plate at ${width}: ${v}`));
    if (await win.locator('.inner').evaluate((d) => d.scrollWidth > d.clientWidth + 1)) flaws.push(`plate at ${width}: wider than itself`);
    await shot(`50-at-${width}`);
  }
  await page.setViewportSize({ width: 1280, height: 1050 }); await button('Close', { exact: true }).click(); await win.waitFor({ state: 'detached' });

  // In the other languages: nothing in English, and nothing cut off.
  for (const l of ['de', 'es', 'fr', 'zh']) {
    const words = JSON.parse(readFileSync(`src/lang/${l}.json`, 'utf8')), left = new Set(Object.entries(words).filter(([k, v]) => /[a-z]{3}/.test(k) && !k.includes('{') && v !== k && !Object.values(words).includes(k)).map(([k]) => k));
    await fetch(`${url}/call`, { method: 'POST', body: JSON.stringify({ name: 'set', args: { key: 'language', value: l } }) });
    await page.reload(); await page.locator('nav button').first().waitFor(); await page.keyboard.press('4');
    await page.getByPlaceholder(words['part of a file name']).fill('Clips'); await click('Clips and hook.3mf'); await click(words['Change the plate...']);
    await win.getByText(words['Everything has its place.']).waitFor(); await win.getByLabel(words['From the left'], { exact: true }).fill('10'); await win.getByLabel(words['From the left'], { exact: true }).press('Enter'); await win.getByText(words['Not on the plate']).waitFor();
    for (const [width, height] of [[1280, 1050], [1000, 800], [480, 900]]) {
      await page.setViewportSize({ width, height }); await page.waitForTimeout(100); flaws.push(...(await spill()).map((v) => `${l}, plate at ${width}: ${v}`));
      if (await win.locator('.inner').evaluate((d) => d.scrollWidth > d.clientWidth + 1)) flaws.push(`${l}, plate at ${width}: wider than itself`);
    }
    const said = await win.evaluate((d) => { const all = [], w = document.createTreeWalker(d, NodeFilter.SHOW_TEXT); while (w.nextNode()) all.push(w.currentNode.data.trim()); return all; });
    flaws.push(...said.filter((v) => left.has(v)).map((v) => `${l}: English: ${v}`));
    await page.setViewportSize({ width: 1280, height: 1050 }); await shot(`51-${l}`);
    await win.getByRole('button', { name: words.Close, exact: true }).click(); await win.getByRole('button', { name: words['Close without saving'] }).click(); await win.waitFor({ state: 'detached' });
  }
  await fetch(`${url}/call`, { method: 'POST', body: JSON.stringify({ name: 'set', args: { key: 'language', value: 'en' } }) }); await page.reload(); await page.locator('nav button').first().waitFor(); await page.keyboard.press('4');
  // Removed; the models stay.
  await find.fill('Clips'); await click('Clips and hook.3mf'); await click('Remove the plate'); await click('Remove it'); await see('No file matches.');
  assert.ok(existsSync(clip) && !readdirSync(join(data, 'plates')).length);
}
