// The window for one file: every setting of the chosen slicer, presets, and the layers of the sliced file.
import { copyFileSync, readFileSync, utimesSync, writeFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { join } from 'node:path';
import assert from 'node:assert/strict';
import { several } from './several.mjs';

/** The window is made smaller and moved, keeps its size, and gets large again. */
export async function resized({ page, shot, flaws, spill }, win, name = 'window') {
  const box = async () => { const b = await win.boundingBox(); return [b.x, b.y, b.width, b.height].map(Math.round); }, near = (a, b, why) => assert.ok(a.every((v, i) => Math.abs(v - b[i]) <= 3), `${why}: ${a} and not ${b}`);
  const pull = async (from, dx, dy) => { await page.mouse.move(...from); await page.mouse.down(); await page.mouse.move(from[0] + dx, from[1] + dy, { steps: 4 }); await page.mouse.up(); await page.waitForTimeout(100); };
  const whole = await box(), [x, y, w, h] = whole;
  await pull([x + w - 5, y + h - 5], -300, -250); near(await box(), [x, y, w - 300, h - 250], 'by its corner');
  await pull([x + 2, y + 300], 100, 0); near(await box(), [x + 100, y, w - 400, h - 250], 'by its left edge');
  await pull([x + 300, y + 4], 0, 60); near(await box(), [x + 100, y + 60, w - 400, h - 310], 'by its upper edge');
  const bar = await win.locator('header').boundingBox(); await pull([bar.x + 200, bar.y + bar.height - 5], 40, 30); near(await box(), [x + 140, y + 90, w - 400, h - 310], 'moved');
  flaws.push(...(await spill()).map((v) => `small ${name}: ${v}`)); await shot(`52-small-${name}`);
  await pull([x + 140 + w - 400 - 2, y + 400], -2000, 0); assert.equal((await box())[2], 420, 'never too small'); flaws.push(...(await spill()).map((v) => `smallest ${name}: ${v}`)); if (await win.locator('.inner').evaluate((d) => d.scrollWidth > d.clientWidth + 1)) flaws.push(`smallest ${name}: wider than itself`); await shot(`52-smallest-${name}`);
  const grip = win.getByRole('button', { name: /^Size of this window/ }), was = await box(); await grip.focus(); await page.keyboard.press('ArrowRight'); near(await box(), [was[0], was[1], was[2] + 20, was[3]], 'by keyboard');
  await page.keyboard.press('Home'); near(await box(), whole, 'large again');
}

export async function bench(s) {
  const { page, data, slicer, bin, shot, see, click, flaws, spill, url } = s;
  for (const n of ['Clip.stl', 'Hook.stl']) { const p = join(data, 'prints', n); writeFileSync(p, bin(60, 60, 12)); utimesSync(p, 1.7e9, 1.7e9); }
  const ready = join(data, 'prints', 'Frame.gcode'); copyFileSync(join(slicer, 'lines'), ready); utimesSync(ready, 1.7e9, 1.7e9);
  await several(s, true);
  const win = page.getByRole('dialog'), find = page.getByPlaceholder('part of a file name'), search = win.getByLabel('Search the settings');
  const button = (name, o = {}) => win.getByRole('button', { name, ...o }), slice = button('Slice with these settings');
  const row = (n) => win.locator('.opt', { hasText: n }).first();
  const open = async (n) => { await find.fill(n); await click(n); await click('Layers and all settings...'); await win.waitFor(); };
  const total = async () => { await search.waitFor({ timeout: 20000 }); return +(await search.getAttribute('placeholder')).match(/\d+/)[0]; };
  const seen = async () => { await win.locator('.solid canvas[data-drawn]').first().waitFor(); await win.locator('.wait').waitFor({ state: 'detached' }); await page.waitForTimeout(400); };
  /** Without the frame, which tells where the keys go. */
  const picture = async () => { const b = await win.getByRole('application').boundingBox(); return (await page.screenshot({ clip: { x: b.x + 6, y: b.y + 6, width: b.width - 12, height: b.height - 12 } })).toString('base64'); };
  /** How often each colour is seen. */
  const light = async () => new Map(Object.entries(await page.evaluate(async (b) => { const i = new Image(); i.src = `data:image/png;base64,${b}`; await i.decode(); const c = Object.assign(document.createElement('canvas'), { width: i.width, height: i.height }), g = c.getContext('2d'), n = {}; g.drawImage(i, 0, 0); const d = g.getImageData(0, 0, c.width, c.height).data; for (let k = 0; k < d.length; k += 4) { const q = `${d[k]},${d[k + 1]},${d[k + 2]}`; n[q] = (n[q] ?? 0) + 1; } return n; }, await picture())));
  await page.keyboard.press('4'); await page.getByText('Reading the shapes').waitFor({ state: 'hidden', timeout: 60000 });

  // ELEGOO Slicer offers what it has itself. Nothing is sliced only to show that.
  await open('Clip.stl'); const elegoo = await total(); assert.ok(elegoo > 10, String(elegoo));
  await win.getByText('Slice this file to see its layers.').waitFor(); await seen(); assert.ok((await light()).size > 20, 'the model in 3D'); await shot('40-open');
  await resized(s, win);
  await search.fill('pattern'); assert.equal(await row('Infill pattern').locator('select').inputValue(), 'grid');
  await row('Infill pattern').locator('select').selectOption({ label: 'Honeycomb' }); await search.fill('zzz'); await win.getByText('No setting has this name.').waitFor();
  // The name in the slicer finds it too. What is no number is not sent.
  await search.fill('initial_layer_speed'); const speed = row('First layer').locator('input'); assert.equal(await speed.inputValue(), '50');
  await speed.fill('fast'); await win.getByText('Give a number here.').waitFor(); assert.ok(await slice.isDisabled()); await speed.fill('30'); assert.ok(await slice.isEnabled());
  await search.fill(''); await button('Changed: 2').click(); assert.equal(await win.locator('.opt').count(), 2); await shot('40-changed');
  // Keys of the pages behind do nothing here, and nothing is lost by Escape.
  await button('Close', { exact: true }).focus(); await page.keyboard.press('1'); assert.ok(await win.isVisible()); assert.equal(await page.locator('nav .on').innerText(), '4 Files');
  await page.keyboard.press('Escape'); await win.getByText('You have changed settings, but not sliced with them.').waitFor(); await shot('40-sure'); await button('Stay here').click();

  await win.getByLabel('Nozzle, °C').fill('300'); await slice.click(); await win.getByRole('status').getByText('Give a nozzle temperature from 190 to 240').waitFor(); await win.getByLabel('Nozzle, °C').fill('210');
  // The slicer gets them, and the layers appear.
  await slice.click(); await win.getByText('Layer 3 of 3, 0.6 mm').waitFor({ timeout: 20000 }); await win.getByText('1 h 20 min').waitFor();
  // The whole print in 3D: turned, up to a layer, and without its outside.
  const inks = async (f) => { let n = 0; for (const [c, k] of await light()) if (f(...c.split(',').map(Number))) n += k; return n; }, wall = (r, g, b) => r > g * 1.3 && g > b * 1.6 && r > 90, fill = (r, g, b) => b > 100 && b > r * 2 && b > g * 1.7;
  await seen(); assert.ok(await inks(wall) > 300, 'the walls'); assert.ok(await inks(fill) > 300, 'the infill of the last layer'); await shot('40-solid');
  await win.getByRole('application').focus(); const same = async () => createHash('md5').update(await picture()).digest('hex'), front = await same(); await page.keyboard.press('ArrowRight'); await page.waitForTimeout(400); assert.notEqual(await same(), front, 'it turns'); await page.keyboard.press('0'); await page.waitForTimeout(400); assert.equal(await same(), front, 'and goes back');
  const spot = await win.getByRole('application').boundingBox(), centre = [spot.x + spot.width / 2, spot.y + spot.height / 2];
  await page.mouse.move(...centre); await page.mouse.down(); await page.mouse.move(centre[0] + 90, centre[1] + 30, { steps: 3 }); await page.mouse.up(); await page.waitForTimeout(400); const turned = await same(); assert.notEqual(turned, front);
  await page.mouse.down({ button: 'right' }); await page.mouse.move(centre[0] + 20, centre[1], { steps: 3 }); await page.mouse.up({ button: 'right' }); await page.mouse.wheel(0, -300); await page.waitForTimeout(400); assert.notEqual(await same(), turned); await page.mouse.dblclick(...centre); await page.waitForTimeout(400); assert.equal(await same(), front);
  const walls = await inks(wall); await button('Outer wall').click(); await seen(); assert.ok(await inks(wall) < walls / 3, 'the outer wall is gone'); await button('Outer wall').click();
  await button('One layer down').click(); await win.getByText('Layer 2 of 3, 0.4 mm').waitFor(); await button('One layer down').click();
  // Still at rest: no picture is drawn.
  await seen(); const drawn = () => win.locator('.solid canvas').first().getAttribute('data-drawn'), count = await drawn(); await page.waitForTimeout(3000); assert.equal(await drawn(), count, 'nothing is drawn while nothing changes');
  await button('From above').click(); await win.getByText('Layer 1 of 3, 0.2 mm').waitFor();
  const canvas = win.locator('canvas'), paint = () => canvas.evaluate((c) => { const d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data, n = {}; for (let i = 0; i < d.length; i += 4) if (d[i + 3] === 255) { const k = [d[i], d[i + 1], d[i + 2]].join(); n[k] = (n[k] ?? 0) + 1; } return n; });
  await page.waitForTimeout(300); const all = await paint(); for (const c of ['209,150,61', '241,241,197', '65,98,234']) assert.ok(all[c] > 100, `${c}: ${JSON.stringify(all[c])}`);
  await win.locator('.legend, .pens').getByRole('button', { name: 'Infill', exact: true }).click(); await page.waitForTimeout(200); assert.ok(!((await paint())['65,98,234'] > 100), 'a kind of line can be hidden'); await win.locator('.legend, .pens').getByRole('button', { name: 'Infill', exact: true }).click();
  await button('One layer up').click(); await win.getByText('Layer 2 of 3, 0.4 mm').waitFor(); await shot('40-layers');
  // A setting that goes back, and what that brings.
  await search.fill('pattern'); await button('Infill pattern: back to Grid').click(); await slice.click(); await win.getByText('before: 1 h 20 min').waitFor({ timeout: 20000 }); await win.getByText('1 h 5 min').waitFor();

  // Under a name, for another file.
  await button('Save as a preset...').click(); await win.getByLabel('Name of the preset').fill('Slow start'); await button('Save', { exact: true }).click(); await win.getByLabel('Preset', { exact: true }).waitFor(); await shot('40-preset');
  await button('Close', { exact: true }).click(); await win.waitFor({ state: 'detached' });
  await click(/^Print settings/); await see('Other settings changed for this file: 1');
  await open('Hook.stl'); await total(); await win.getByLabel('Preset', { exact: true }).selectOption('Slow start'); await button('Changed: 1').click(); assert.equal(await row('First layer').locator('input').inputValue(), '30');
  await slice.click(); await win.getByText('Layer 1 of 3, 0.2 mm').waitFor({ timeout: 20000 }); await button('3D', { exact: true }).click(); await seen();
  for (const [width, height] of [[1920, 1000], [1100, 700], [760, 900], [480, 900]]) {
    await page.setViewportSize({ width, height }); await page.waitForTimeout(100); flaws.push(...(await spill()).map((x) => `window at ${width}: ${x}`));
    if (await win.locator('.inner').evaluate((d) => d.scrollWidth > d.clientWidth + 1)) flaws.push(`window at ${width}: wider than itself`);
    await shot(`40-at-${width}`);
  }
  await page.setViewportSize({ width: 1280, height: 1050 }); await button('Close', { exact: true }).click();

  // Another slicer, another list. What it does not know waits, and presets are its own.
  await click('Settings'); await click('PrusaSlicer', { exact: true }); await page.locator('.setup').getByText('Sample PETG').waitFor(); await click('← Back to your files');
  await open('Hook.stl'); const prusa = await total(); assert.notEqual(prusa, elegoo);
  assert.equal(await win.getByLabel('Preset', { exact: true }).count(), 0);
  await search.fill('first layer'); assert.equal(await row('First layer').locator('input').inputValue(), '30');
  await search.fill('Infill pattern'); await row('Infill pattern').locator('select').selectOption({ label: 'Stars' }); await shot('40-prusa');
  await button('Close', { exact: true }).click(); await button('Close without them').click().catch(() => {}); await win.waitFor({ state: 'detached' });

  // A file that is already sliced shows its layers without any slicer.
  await find.fill('Frame'); await click('Frame.gcode'); await click('Look at the layers...'); await win.getByText('Layer 3 of 3, 0.6 mm').waitFor(); await seen(); assert.equal(await win.getByLabel('Search the settings').count(), 0); await shot('40-sliced');
  await page.keyboard.press('Escape'); await win.waitFor({ state: 'detached' });
  // Without a graphics driver there is still the view from above.
  await page.evaluate(() => { const old = HTMLCanvasElement.prototype.getContext; window.withCard = () => { HTMLCanvasElement.prototype.getContext = old; }; HTMLCanvasElement.prototype.getContext = function (k, ...a) { return k === 'webgl2' ? null : old.call(this, k, ...a); }; });
  await click('Look at the layers...'); await win.locator('canvas[data-layer]').waitFor(); assert.ok(await button('3D', { exact: true }).isDisabled()); await shot('40-flat'); await button('Close', { exact: true }).click(); await page.evaluate(() => window.withCard());
  // One without any lines in it says so.
  await find.fill('voron_cube'); await click('voron_cube.gcode'); await click('Look at the layers...'); await win.getByText('This file does not tell where its layers begin.').waitFor(); await button('Close', { exact: true }).click();

  // In the other languages: nothing in English, and nothing cut off.
  for (const l of ['de', 'es', 'fr', 'zh']) {
    const words = JSON.parse(readFileSync(`src/lang/${l}.json`, 'utf8')), left = new Set(Object.entries(words).filter(([k, v]) => /[a-z]{3}/.test(k) && !k.includes('{') && v !== k && !Object.values(words).includes(k)).map(([k]) => k));
    await fetch(`${url}/call`, { method: 'POST', body: JSON.stringify({ name: 'set', args: { key: 'language', value: l } }) });
    await page.reload(); await page.locator('nav button').first().waitFor(); await page.keyboard.press('4');
    await page.getByPlaceholder(words['part of a file name']).fill('Hook'); await click('Hook.stl'); await click(words['Layers and all settings...']);
    const heads = win.locator('.all-set .head'); await heads.first().waitFor({ timeout: 20000 }); for (let n = await heads.count(); n--;) await heads.nth(n).click();
    for (const [width, height] of [[1280, 1050], [1000, 800], [480, 900]]) {
      await page.setViewportSize({ width, height }); await page.waitForTimeout(100); flaws.push(...(await spill()).map((x) => `${l}, window at ${width}: ${x}`));
      if (await win.locator('.inner').evaluate((d) => d.scrollWidth > d.clientWidth + 1)) flaws.push(`${l}, window at ${width}: wider than itself`);
    }
    const said = await win.evaluate((d) => { const all = [], w = document.createTreeWalker(d, NodeFilter.SHOW_TEXT); while (w.nextNode()) all.push(w.currentNode.data.trim()); return all; });
    flaws.push(...said.filter((x) => left.has(x)).map((x) => `${l}: English: ${x}`));
    await page.setViewportSize({ width: 1280, height: 1050 }); await shot(`41-${l}`); await win.getByRole('button', { name: words.Close, exact: true }).click();
  }
}
