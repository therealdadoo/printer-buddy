// Drives the real interface against the real core and simulated printers.
// Run: cargo build -p buddy-core --example devserver && (cd app && npm run build && node test.mjs [picture folder] [part ...])
// The parts run beside each other, each with a server of its own.
import { spawn } from 'node:child_process';
import { appendFileSync, existsSync, readFileSync, renameSync, rmSync, utimesSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import assert from 'node:assert/strict';
import { stage } from './stage.mjs';
import { speak } from './languages.mjs';
import { several } from './several.mjs';
import { background } from './background.mjs';
import { bench } from './bench.mjs';
import { plates } from './plates.mjs';
import { report } from './report.mjs';
import { projects } from './projects.mjs';
import { updates } from './updates.mjs';
import { backup } from './backup.mjs';
import { menus } from './menus.mjs';

const PARTS = {
  main: (s) => main(s),
  others: (s) => others(s),
  several: (s) => several(s),
  background: (s) => background(s),
  bench: (s) => bench(s),
  plates: (s) => plates(s),
  report: (s) => report(s),
  projects: (s) => projects(s),
  updates: (s) => updates(s),
  backup: (s) => backup(s),
  menus: (s) => menus(s),
  german: async (s) => { await several(s, true); await speak(s, ['de', 'es'], true); },
  chinese: async (s) => { await several(s, true); await speak(s, ['zh', 'fr', 'en'], true); },
};
const [, , out, ...chosen] = process.argv;
if (chosen.length !== 1) {
  // The part with the camera needs a computer with time to spare, so no more than three run at once.
  const wait = chosen.length ? chosen : Object.keys(PARTS), bad = [];
  const run = async () => { for (let n; (n = wait.shift());) if (await new Promise((ok) => spawn(process.execPath, ['test.mjs', out ?? '', n], { stdio: 'inherit' }).on('exit', ok))) bad.push(n); };
  await Promise.all([run(), run(), run()]);
  console.log(bad.length ? `failed: ${bad.join(', ')}` : 'interface test passed');
  process.exit(bad.length ? 1 : 0);
}

async function main(s) {
  const { page, data, slicer, project, bin, shot, see, click, reply, flaws, url } = s;
const { frame, moodOf, STILL } = await import('./src/buddy.ts');
// The pixel printer: every state has its own mood, words that fit, and a picture of its own.
{
  const now = 1e12, base = { on: true, link: true, state: 'ready', step: null, status: 'idle', alarms: [], filament: true, job: null, last: null, sending: null, nozzle: [25, 0], bed: [25, 0] };
  const job = { progress: 43, layer: 12 }, all = [
    ['none', 'no printer', undefined], ['ready', 'ready', {}], ['asleep', 'disconnected', { on: false, link: false }], ['search', 'connecting', { on: false, state: 'connecting' }],
    ['locked', 'wrong code', { on: false, state: 'wrong access code' }], ['lost', 'not reachable', { on: false, state: 'not reachable', job }],
    ['print', 'printing 43%', { state: 'printing', job, nozzle: [205, 220] }], ['heat', 'nozzle 120°', { state: 'printing', job: { progress: 0, layer: 0 }, nozzle: [120, 220], bed: [40, 60] }],
    ['heat', 'bed 40°', { state: 'printing', job: { progress: 0, layer: 0 }, nozzle: [219, 220], bed: [40, 60] }], ['heat', 'heating up', { state: 'printing', job, step: 'heating bed' }],
    ['paused', 'paused', { state: 'paused', job }], ['empty', 'no filament', { state: 'paused', job, filament: false, alarms: [109] }], ['alarm', 'alarm 1211', { state: 'printing', job, alarms: [1211, 3] }],
    ['ready', 'ready', { filament: false }], ['level', 'levelling', { state: 'printing', job, step: 'levelling' }], ['level', 'homing', { state: 'busy', status: 'homing' }],
    ['load', 'loading', { state: 'busy', step: 'loading filament' }], ['unload', 'unloading', { state: 'busy', step: 'unloading filament' }], ['busy', 'self-check', { state: 'busy', status: 'self-check' }],
    ['receive', 'receiving 45%', { sending: { step: 'sending', part: 0.45, problem: null } }], ['receive', 'receiving 99%', { sending: { step: 'sending', part: 1, problem: null } }], ['ready', 'ready', { sending: { step: 'sending', part: 0.45, problem: 'no' } }],
    ['done', 'finished', { last: { ended: now - 60000, result: 'completed' } }], ['ready', 'ready', { last: { ended: now - 3600000, result: 'completed' } }], ['ready', 'ready', { last: { ended: now - 60000, result: 'stopped' } }],
  ];
  for (const [mood, text, p] of all) { const m = moodOf(p && { ...base, ...p }, now); assert.deepEqual([m.mood, m.text], [mood, text]); assert.ok(text.length <= 13); }
  const film = (m) => JSON.stringify(Array.from({ length: 80 }, (_, t) => frame(m, t, 0.45)));
  assert.equal(new Set(Object.keys(STILL).map(film)).size, 17); assert.equal(new Set(all.map((a) => a[0])).size, 17, 'every mood is reached');
  assert.equal(new Set(Object.entries(STILL).map(([m, t]) => JSON.stringify(frame(m, t, 0.45)))).size, 17, 'and can be told apart without movement');
  assert.equal(new Set([0, 0.1, 0.4, 0.9].map((full) => JSON.stringify(frame('print', 3, 0.45, full)))).size, 4, 'the spool gets emptier');
  for (const m of Object.keys(STILL)) if (m !== 'none') assert.ok(new Set(Array.from({ length: 80 }, (_, t) => JSON.stringify(frame(m, t, 0.45)))).size > 1, `${m} moves`);
}
  // The list of firmware comes from here and not from the internet.
  let lookups = 0;
  await page.route('https://api.github.com/**', (r) => { lookups++; return r.fulfill({ json: { tree: [{ path: 'README.md' }, { path: 'cc2-02.02.00.03-ab-release-abroad.zip.sig' }] }, headers: { 'access-control-allow-origin': '*' } }); });
  await page.goto(url);
  await see('Connect your printer to begin'); await shot('1-welcome');
  await page.keyboard.press('a');
  await page.getByLabel('Address').fill('127.0.0.1');
  await click('Connect', { exact: true });
  await see('● printing').catch(() => see('● ready')); await shot('2-printers');

  // The pipeline shows what is true now, and only moves data where data moves.
  await page.keyboard.press('Escape'); await page.keyboard.press('2');
  const pipe = page.getByRole('region', { name: 'How everything connects' });
  const lane = (n) => pipe.locator('.leg').filter({ hasText: n });
  const place = (n) => lane(n).locator('.lane i').evaluate((e) => getComputedStyle(e).transform);
  await lane('Workshop').getByText('live data').waitFor(); await lane('Workshop').getByText(/^\d+\.\d messages\/s$/).waitFor();
  const from = await place('Workshop'); await page.waitForTimeout(350); assert.notEqual(await place('Workshop'), from, 'data moves');
  const look = async (change) => { await page.unroute('**/call'); await page.route('**/call', async (r) => { if (r.request().postDataJSON().name !== 'snapshot') return r.continue(); const v = await (await r.fetch()).json(); Object.assign(v.printers[0], change); await r.fulfill({ json: v }); }); };
  // The pixel printer in the header does what the chosen printer does.
  const buddy = page.locator('.buddy canvas'), mood = (m) => page.locator(`.buddy canvas[data-mood=${m}]`).waitFor({ timeout: 5000 }), drawn = () => buddy.evaluate((c) => c.toDataURL());
  await mood('print'); assert.match(await buddy.getAttribute('aria-label'), /^Workshop: printing \d+%$/);
  const then = await drawn(); await page.waitForTimeout(400); assert.notEqual(await drawn(), then, 'it moves');
  await look({ on: false, state: 'not reachable', rate: 0 }); await mood('lost'); await lane('Workshop').getByText('offline').waitFor(); await pipe.getByText(/^\d of \d available$/).waitFor();
  assert.equal(await lane('Workshop').locator('.lane i').evaluate((e) => getComputedStyle(e).animationName), 'none');
  await look({ on: false, state: 'connecting', rate: 0 }); await lane('Workshop').locator('.lamp').getByText('connecting').waitFor();
  await look({ on: false, link: false, state: 'disconnected', rate: 0 }); await lane('Workshop').getByText('switched off').waitFor();
  await look({ rate: 0 }); await lane('Workshop').getByText('connected', { exact: true }).waitFor();
  assert.equal(await lane('Workshop').locator('.back').count(), 1);
  await look({ sending: { name: 'knob.gcode', step: 'sending', part: 0.45, problem: null } }); await lane('Workshop').getByText('sending 45%').waitFor();
  assert.equal(await lane('Workshop').locator('.back').count(), 0, 'a file goes the other way');
  await mood('receive');
  await look({ job: null, alarms: [], filament: true, state: 'ready', step: null, last: { ended: Date.now(), result: 'completed' } }); await mood('done');
  await page.emulateMedia({ reducedMotion: 'reduce' }); await page.waitForTimeout(400); const calm = await drawn(); await page.waitForTimeout(700); assert.equal(await drawn(), calm, 'it rests if the user wants no movement');
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  assert.ok(await page.evaluate(() => document.querySelector('.top').offsetHeight < 50), 'one line in the header');
  await page.setViewportSize({ width: 1100, height: 700 }); assert.ok(await page.evaluate(() => document.querySelector('.top').offsetHeight < 50), 'also in a small window'); await page.setViewportSize({ width: 1280, height: 1050 });
  await page.unroute('**/call');

  // Folders first, so that the running print is matched with its file.
  await page.keyboard.press('Escape'); await page.keyboard.press('4');
  await page.getByLabel('Folder path').fill(join(data, 'prints'));
  await page.getByRole('button', { name: 'Add', exact: true }).click();
  await see('306 files'); await see('70 files');
  await page.keyboard.press('Escape'); await page.keyboard.press('2');
  await lane('prints').getByText('● available').waitFor({ timeout: 30000 }); await lane('ELEGOO Slicer').waitFor(); await shot('2-pipeline');
  renameSync(join(data, 'prints'), join(data, 'unplugged'));
  await lane('prints').getByText('not available').waitFor({ timeout: 6000 });
  renameSync(join(data, 'unplugged'), join(data, 'prints'));
  await lane('prints').getByText('not available').waitFor({ state: 'detached', timeout: 6000 });
  await page.keyboard.press('4'); await see('306 files');
  assert.equal(await page.getByRole('columnheader', { name: 'On this spool' }).count(), 0, 'no fit columns without a spool'); await see('to see which files fit on it'); await shot('4-files');
  assert.equal(await page.getByText('Cats_part_1.stl').count(), 0, 'folders start closed');
  // A file that is saved into the folder appears by itself, a changed count and a deleted file too.
  const late = join(data, 'prints', 'Cats', 'late_cat.stl'), since = Date.now();
  writeFileSync(late, bin(40, 40, 20)); await see('307 files', {}, 6000); await see('71 files'); console.log(`a new file was shown after ${Date.now() - since} ms`);
  rmSync(late); await see('306 files', {}, 6000); await see('70 files');
  await page.keyboard.press('Escape'); await page.keyboard.press('1');
  await see('No spool is chosen');
  await click('Add a spool'); await shot('3-new-spool');
  await click('Red'); await click('Part used, I know');
  await page.getByLabel('Filament left now').fill('250');
  await page.getByLabel('Reel', { exact: true }).selectOption('own'); await page.getByLabel('Empty reel').fill('180');
  await click('Add PLA Red');
  await see('Loaded spool'); await see('Enough for this print');
  // Older prints come from the printer, with the grams of the files that it still has.
  const low = (n) => page.getByRole('region', { name: n });
  const prints = low('Recent prints'), used = low('Filament used, last 14 days'), warm = low('Temperatures, last 60 minutes');
  const shelf = prints.getByRole('row').filter({ hasText: 'tall_planter' });
  await shelf.getByText('319 g').waitFor(); await shelf.getByText('10 h', { exact: true }).waitFor();
  await prints.getByRole('row').filter({ hasText: 'knob_v2' }).getByText('stopped').waitFor();
  await prints.getByRole('row').filter({ hasText: 'bracket' }).getByText('0 g').waitFor({ state: 'detached' });
  await prints.getByText('5 of the last 6 prints finished.').waitFor();
  await used.getByText('1 print with an unknown amount is not included.', { exact: false }).waitFor();
  const point = async (l, x) => { const b = await l.locator('svg').boundingBox(); await page.mouse.move(b.x + b.width * x, b.y + 80); };
  await point(used, 0.99); await used.getByText(/^today: \d+ g$/).waitFor();
  await point(warm, (await warm.locator('svg').evaluate((e) => 1 - 64 / e.clientWidth))); await warm.getByText(/^\d\d:\d\d/).nth(2).waitFor();
  await page.mouse.move(5, 5);
  // The camera's picture moves, can be hidden, and is not asked for on other pages.
  const film = page.getByRole('img', { name: 'Camera view of Workshop' });
  await film.waitFor(); await page.getByText(/^[1-9]\d* (of \d+ )?pictures a second/).waitFor(); await page.waitForTimeout(1500); await shot('4-dashboard');
  assert.equal(await film.evaluate((c) => c.width), 1280);
  // As high as in 0.2.3, and as wide as its panel at every width.
  for (const [w, h, high] of [[1280, 1050, 400], [1100, 800, 320], [1500, 1100, 400], [1640, 1100, 400], [2000, 1200, 400], [2240, 1330, 400], [2560, 1400, 400]]) {
    await page.setViewportSize({ width: w, height: h }); await page.waitForTimeout(250);
    const f = await film.boundingBox(), box = await page.locator('.film').locator('..').boundingBox();
    assert.ok(Math.abs(f.height - high) < 1 && box.width - f.width < 34, `${w}: ${JSON.stringify([f, box])}`);
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `no sideways scrolling at ${w}`);
    assert.ok(await page.evaluate(() => [...document.querySelectorAll('.tile .big')].every((e) => { const r = document.createRange(); r.selectNodeContents(e); return r.getBoundingClientRect().width + 14 < e.clientWidth; })), `room for "12 h 34 min" at ${w}`);
    assert.ok(await page.evaluate(() => [...document.querySelectorAll('.low .p')].every((p) => [...p.querySelectorAll('table,svg,.read')].every((e) => e.getBoundingClientRect().right <= p.getBoundingClientRect().right - 16))), `the lower panels hold their contents at ${w}`);
    assert.ok(await page.evaluate(() => document.querySelector('.last tbody td').clientWidth > 150), `room for file names at ${w}`);
    await shot(`4-wide-${w}`);
  }
  await page.setViewportSize({ width: 1280, height: 1050 });
  const first = await film.evaluate((c) => c.toDataURL('image/jpeg')); for (let n = 0; (await film.evaluate((c) => c.toDataURL('image/jpeg'))) === first; n++) { assert.ok(n < 50, 'the picture moves'); await page.waitForTimeout(100); }
  const rate = parseInt(await page.getByText(/pictures a second/).innerText()); console.log(`${rate} pictures a second of about 30`); assert.ok(rate >= 15);
  // The light follows the button, and the button follows the printer.
  const lamp = page.getByRole('switch', { name: 'Light' });
  await lamp.click(); await see('Light: on'); assert.equal(await lamp.getAttribute('aria-checked'), 'true'); await shot('4-light');
  await lamp.click(); await see('Light: off');
  // Nothing but the camera and the events changes its place.
  const places = () => page.evaluate(() => [...document.querySelectorAll('.p')].filter((e) => e.checkVisibility()).filter((e) => !/^(Camera|Latest)/.test(e.ariaLabel)).map((e) => { const r = e.getBoundingClientRect(); return [e.ariaLabel, r.x, r.y + scrollY, r.width, r.height].join(' '); }).concat(`page ${document.documentElement.scrollHeight}`));
  for (const [w, h] of [[900, 800], [1100, 700], [1500, 1100], [1640, 1100], [2240, 1360], [1280, 1050]]) {
    await page.setViewportSize({ width: w, height: h }); await film.waitFor(); await page.getByText(/pictures a second/).waitFor(); await page.waitForTimeout(200);
    // A print that begins or ends in between moves things too; then it is compared once more.
    const doing = () => page.evaluate(() => [...document.querySelectorAll('.p')].filter((e) => e.checkVisibility()).map((e) => e.ariaLabel).join() + !!document.querySelector('.board [role=progressbar], .board .tile .big'));
    for (let n = 0; ; n++) {
      const was = await doing(), shown = await places();
      await click('Hide camera'); await film.waitFor({ state: 'detached' }); await page.waitForTimeout(200);
      const now = await places();
      if (n < 3 && (await doing()) !== was) { await click('Show camera'); await film.waitFor(); await page.getByText(/pictures a second/).waitFor(); await page.waitForTimeout(200); continue; }
      assert.deepEqual(now, shown, `hiding the camera at ${w}`); break;
    }
    await shot(`4-hidden-${w}`);
    await click('Show camera');
  }
  await film.waitFor(); await click('Hide camera'); await see('The camera view is off.'); await film.waitFor({ state: 'detached' });
  let asked = 0; page.on('request', (r) => { if (r.url().endsWith('/film')) asked++; });
  await page.waitForTimeout(700); assert.equal(asked, 0, 'hidden');
  await click('Show camera'); await film.waitFor(); assert.ok(asked > 0);
  const events = page.getByRole('log'), size = await events.evaluate((e) => [e.clientHeight, e.scrollHeight]);
  assert.ok(size[0] < 160 && size[1] > size[0], `the events scroll: ${size}`);
  assert.ok((await film.boundingBox()).y < (await events.boundingBox()).y);

  // The runout question, answered with a new spool.
  await see('Filament ran out on Workshop', {}, 40000); await shot('5-runout');
  await click('A new spool'); await click('White'); await click('Add PLA White');
  await see(/^9\d\d g/);
  await page.getByText('Filament ran out on Workshop').waitFor({ state: 'hidden' });
  await page.keyboard.press('Escape');
  await page.keyboard.press(':'); await page.keyboard.type('weigh 700 200'); await page.keyboard.press('Enter');
  await see(/PLA White: 500 g left/); await shot('6-weighed');
  assert.match(await reply(), /far from the count|500 g left/);

  await page.keyboard.press('Escape'); await page.keyboard.press('3');
  await see('Used up'); await shot('7-spools');
  // The shelf: several spools at once, their exact type, one threshold for all of them.
  await click('Add a spool'); await click('PETG'); await click('Blue');
  await page.waitForFunction(() => [...document.querySelectorAll('#types option')].some((o) => o.value === 'Elegoo PETG'));
  await page.getByLabel('Exact type').fill('PETG-CF'); await page.getByLabel('How many of these').fill('2'); await click('Add 2 x PETG-CF Blue');
  await see('2 spools together'); await see('2000 ± 40'); await see('2 on the shelf');
  // Several of the same are one line until they are opened.
  const group = (n) => page.getByRole('row').filter({ hasText: 'spools together' }).getByRole('button', { name: n });
  assert.equal(await page.getByText('PETG-CF Blue 2').count(), 0, 'closed'); assert.equal(await group('PETG-CF Blue').getAttribute('aria-expanded'), 'false');
  await group('PETG-CF Blue').click(); await see('PETG-CF Blue 2'); await shot('7-open'); await group('PETG-CF Blue').click(); await page.getByText('PETG-CF Blue 2').waitFor({ state: 'hidden' });
  await click(/^Warning: below 200 g/); await page.getByLabel('Warn me below').last().fill('2500'); await click('Save'); await see('Low, below 2500 g'); await see('Low: PETG-CF Blue.', { exact: false });
  await click(/^Warning: below 2500 g/); await click('Use the usual 200 g'); await page.getByText('Low, below 2500 g').waitFor({ state: 'hidden' });
  // Six at once, with what the label says; temperatures come from the slicer until the user types others.
  await click('Add a spool'); await page.getByRole('group', { name: 'Material' }).getByText('PETG').click(); await click('Grey');
  for (let n = 0; n < 5; n++) await page.getByRole('button', { name: 'One more' }).click();
  await page.waitForFunction(() => [...document.querySelectorAll('#types option')].some((o) => o.value === 'Elegoo PETG'));
  await page.getByLabel('Exact type').fill('Elegoo PETG');
  assert.deepEqual([await page.getByLabel('Print temperature').inputValue(), await page.getByLabel('Plate temperature').inputValue()], ['250', '70']);
  await page.getByLabel('Print temperature').fill('240-260'); await page.getByLabel('Brand', { exact: true }).fill('ELEGOO'); await page.getByLabel('Batch number').fill('A-17'); await shot('7-six');
  await click('Add 6 x Elegoo PETG Grey'); await see('6 spools together'); await see('240-260 °C'); await see('A-17');
  await click('Edit'); await page.getByLabel('Manufacturer').fill('Somebody'); await page.getByLabel('Change the other 5 spools').check(); await shot('7-edit'); await click('Save');
  await group('Elegoo PETG Grey').click(); await click('Elegoo PETG Grey 6'); await see('Somebody');
  // Back leaves a form first, then the ledger.
  for (const form of ['Measure with a caliper', 'Edit', 'Weigh in', /^Warning/]) { await click(form); await click('Back to the ledger'); await see('Back to all spools'); }
  await click('Back to all spools'); assert.equal(await page.getByText(/^Ledger: /).count(), 0);
  assert.equal(await page.evaluate(() => document.activeElement.textContent), 'Elegoo PETG Grey 6', 'back where it was'); await shot('7-back');
  await group('Elegoo PETG Grey').click(); await page.keyboard.press('Escape'); await page.keyboard.press('ArrowDown'); await page.getByText(/^Ledger: /).waitFor();
  // A part-used spool without an empty reel: first a full spool on the scale, then a caliper.
  await click('Add a spool'); await click('Green'); await click('Part used, amount not known'); await click('Add PLA Green');
  await page.getByLabel('This spool with its reel').fill('700'); await page.getByLabel('Reel', { exact: true }).selectOption('fresh');
  await page.getByLabel('Full spool with its reel').fill('1160'); await page.getByLabel('Name for this kind of reel').fill('Mine'); await shot('7-weigh'); await click('Save weigh-in');
  await see(/PLA Green: 540 g left, give or take 24 g/);
  await click('Add a spool'); await click('Yellow'); await click('Part used, amount not known'); await click('Add PLA Yellow');
  assert.equal(await page.getByLabel('Reel', { exact: true }).evaluate((e) => e.selectedOptions[0].text), 'Mine: 160 ± 22 g', 'the last kind of reel comes first');
  await click('No scale: use a caliper');
  for (const [k, v] of [['A', 200], ['B', 80], ['C', 8], ['D', 31]]) await page.getByLabel(new RegExp(`^${k} `)).fill(String(v));
  await see('461 g'); await shot('7-caliper'); await click('Save the amount'); await see(/^Measured: 31 mm below the rim/);
  await click('Measure with a caliper'); assert.equal(await page.getByLabel(/^C /).inputValue(), '8', 'remembered'); await click('Cancel');
  await click(/PLA Red/); await see('Ran out during printing'); await shot('8-ledger');
  await page.keyboard.press('Escape'); await page.keyboard.press('4');
  await see('large_vase.gcode'); await see('Not enough filament'); await see(/^\d+ g short; runs out near layer \d+ of \d+$/);
  await click(/Yard/); await click(/Pots/); await click(/Oval/); await see('Oval_part_10.stl');
  await page.getByText('Reading the shapes').waitFor({ state: 'hidden', timeout: 60000 });
  await click('Oval_part_10.stl'); await see('Estimated from the shape with 2 walls, 15% infill and 0.2 mm layers');
  await see('40 x 85 x 56 mm'); await see(/^~\d+ g$/); await see('Likely fits');
  const picture = () => page.locator('.stage img').getAttribute('src');
  await page.getByAltText('Preview of Oval_part_10.stl').waitFor(); await page.waitForTimeout(500); await shot('9-tree');
  const before = await picture(), at = await page.locator('.stage').boundingBox();
  await page.mouse.move(at.x + 100, at.y + 100); await page.mouse.down(); await page.mouse.move(at.x + 220, at.y + 60, { steps: 8 }); await page.mouse.up();
  await page.waitForTimeout(600); assert.notEqual(await picture(), before, 'dragging turns the model'); await shot('9-turned');
  await page.getByRole('button', { name: 'Oval_part_10.stl' }).focus(); await page.keyboard.press('ArrowDown'); await page.getByAltText('Preview of Oval_part_11.stl').waitFor();
  const need = async () => (await page.locator('.view dd.fil').innerText());
  const light = await need();
  await click('Settings'); await page.getByLabel('% infill').fill('100'); await shot('9-setup'); await click('Use these'); await click('← Back to your files'); await click('Oval_part_11.stl');
  for (let i = 0; i < 100 && (await need()) === light; i++) await page.waitForTimeout(200);
  assert.notEqual(await need(), light, 'other settings change the estimate');
  await click('Settings'); await page.getByLabel('% infill').fill('15'); await click('Use these'); await click('← Back to your files'); await page.getByText('Reading the shapes').waitFor({ state: 'hidden', timeout: 60000 });
  await page.keyboard.press('1'); await page.keyboard.press('4'); await see('Oval_part_10.stl');
  await click('Open all'); await see('Cats_part_70.stl'); await click('Close all');
  await page.getByText('large_vase.gcode').waitFor({ state: 'hidden' });
  await page.getByPlaceholder('part of a file name').fill('round_part_9'); await see('Round_part_90.stl'); await shot('9-found');
  await page.getByPlaceholder('part of a file name').fill('gear'); await see('There is no shape in this file');
  await page.getByPlaceholder('part of a file name').fill(''); await click('Only sliced files'); await click('Open all'); await see('ring_set.gcode');
  assert.equal(await page.getByText(/^Likely/).count(), 0); await shot('9-sliced');
  await click('Only sliced files'); await click('Open all'); await click('Oval_part_12.stl'); await click('Get exact numbers');
  await see('ELEGOO Slicer is working...'); await see('From ELEGOO Slicer, with 0.20mm Standard and Elegoo PLA'); await shot('9-exact');
  assert.equal(await page.locator('.view dd.fil').innerText(), '45 g');
  await click('Settings'); await click('Test it with a small cube'); await see('It works: 44.7 g and 1 h 5 min for a 40 mm cube'); await page.getByText('It works').scrollIntoViewIfNeeded(); await shot('9-slicer'); await click('← Back to your files');
  // The other slicer, with its own settings.
  await click('Settings'); await click('Orca Slicer', { exact: true }); await page.locator('option', { hasText: 'As chosen in Orca Slicer' }).first().waitFor({ state: 'attached' }); await page.locator('.setup').getByText('Elegoo PETG @CC2').waitFor(); await shot('9-orca');
  await click('Bambu Studio', { exact: true }); await page.locator('option', { hasText: 'As chosen in Bambu Studio' }).first().waitFor({ state: 'attached' }); await page.locator('.setup').getByText('Elegoo PLA Silk @CC2').waitFor(); await shot('9-bambu');
  await click('Cura', { exact: true }); await page.locator('option', { hasText: 'As chosen in Cura' }).first().waitFor({ state: 'attached' }); await page.locator('.setup').getByText('Generic PLA').waitFor(); await shot('9-cura');
  await click('Test it with a small cube'); await see('It works: 3.0 g and 10 min for a 40 mm cube');
  // And one of another family.
  await click('PrusaSlicer', { exact: true }); await page.locator('option', { hasText: 'As chosen in PrusaSlicer' }).first().waitFor({ state: 'attached' }); await page.locator('.setup').getByText('Sample PETG').waitFor(); await shot('9-prusa');
  await click('Test it with a small cube'); await see('It works: 33.6 g and 2 h 5 min for a 40 mm cube'); await click('← Back to your files');
  await click('Oval_part_14.stl'); await click('Print settings'); await page.getByRole('group', { name: 'Brim' }).getByRole('button', { name: 'Off' }).waitFor();
  assert.equal(await page.getByRole('group', { name: 'Brim' }).getByRole('button', { name: 'Auto' }).count(), 0);
  await click('Get exact numbers'); await see('From PrusaSlicer, with 0.15mm Fine and Sample PETG'); await shot('9-prusa-exact'); await click('Settings');
  await click('ELEGOO Slicer', { exact: true }); await page.locator('option', { hasText: 'As chosen in ELEGOO Slicer' }).first().waitFor({ state: 'attached' }); await click('← Back to your files');
  await click('Oval_part_14.stl'); await click('Slice again'); await see('From ELEGOO Slicer, with 0.20mm Standard and Elegoo PLA');
  await click('Only sliced files'); await see('Oval_part_12.stl');
  const row = page.locator('tr', { hasText: 'Oval_part_12.stl' }).first();
  await row.getByText('sliced', { exact: true }).waitFor(); await shot('9-marked');
  await click('Only sliced files'); appendFileSync(join(data, 'prints/Yard/Pots/Oval/Oval_part_12.stl'), Buffer.alloc(1));
  await row.getByText('file changed').waitFor({ timeout: 90000 }); await see('1 sliced file is out of date'); await shot('9-drift');
  await click('Slice it again'); await row.getByText('sliced', { exact: true }).waitFor({ timeout: 20000 });
  // Settings for one file, then a print from the app.
  writeFileSync(join(data, 'idle'), '');
  await row.getByRole('button').click(); await click('Print settings');
  assert.equal(await page.getByLabel('Nozzle, °C').inputValue(), '210');
  // Another filament brings its temperatures; the first one brings the old ones back.
  const filament = page.getByLabel('Filament', { exact: true }), slicing = page.getByRole('button', { name: 'Slice with these settings' });
  assert.ok(await slicing.isDisabled());
  await filament.selectOption({ label: 'Elegoo PETG' }); await see('For PETG on the Textured PEI Plate, nozzle from 200 to 270');
  assert.deepEqual([await page.getByLabel('Nozzle, °C').inputValue(), await page.getByLabel('Bed, °C').inputValue(), await slicing.isDisabled()], ['250', '70', false]); await shot('9-filament');
  await filament.selectOption('Elegoo PLA'); await see('nozzle from 190 to 240'); assert.ok(await slicing.isDisabled());
  await page.getByLabel('Nozzle, °C').fill('300'); await click('Slice with these settings'); await see('Give a nozzle temperature from 190 to 240');
  await page.getByLabel('Nozzle, °C').fill('220'); await page.getByRole('group', { name: 'Supports' }).getByRole('button', { name: 'On' }).click(); await see('Slice with the new settings before you print'); await shot('9-settings');
  await click('Slice with these settings'); await see('and your settings for this file', {}, 20000);
  await page.locator('.view').getByRole('button', { name: 'Print on Workshop...' }).click(); await see('220 °C nozzle, 55 °C bed');
  await see('Level the bed first', {}, 60000); await page.waitForTimeout(300);
  assert.ok(await page.getByRole('button', { name: 'Start printing' }).isDisabled(), 'the bed must be confirmed');
  await page.getByLabel('The bed is empty').check(); await shot('9-print');
  await click('Start printing'); await see('Sending Oval_part_12_PLA_1h5m.gcode'); await shot('9-sending');
  await page.keyboard.press('Escape'); await page.keyboard.press('1'); await see('Oval_part_12_PLA_1h5m.gcode'); await see('● printing', {}, 20000); await shot('9-started');
  // Maintenance: the schedule, the firmware, and no orders during a print.
  await page.keyboard.press('6'); await see('Version 02.02.00.03 is out.'); assert.equal(lookups, 1, 'the firmware is looked up once');
  await see('The printer is printing. The controls work when it is ready.'); assert.ok(await page.getByLabel('I can see the printer').isDisabled());
  await click('Check the belts'); await see('both belts should feel equally tight');
  await page.getByLabel('Done on another day').fill(new Date(Date.now() - 101 * 864e5).toISOString().slice(0, 10)); await click('Save this day');
  await see(/10[01] days/); await page.getByRole('button', { name: '6 Maintenance 1 due' }).waitFor(); await shot('13-due');
  await click('Count from today'); await page.getByText('The app does not know when').waitFor({ state: 'detached' });
  await click('Done now: Check the belts'); await page.locator('.count').waitFor({ state: 'detached' });
  await click('Add a task of your own'); await page.getByLabel('Task', { exact: true }).fill('Oil the hinge'); await click('Save', { exact: true }); await see('Give the hours of printing, the days, or both.');
  await page.getByLabel('Days', { exact: true }).fill('30'); await click('Save', { exact: true }); await see('▸Oil the hinge').catch(() => see('Oil the hinge'));
  await click('How to update'); await see('ELEGOO publishes no command for it'); await shot('13-maintenance');
  await page.getByText('Diagnostics', { exact: true }).scrollIntoViewIfNeeded(); await see('5.5 GB of 8.0 GB free');
  // When the print has ended, the controls work.
  await page.getByLabel('I can see the printer').check({ timeout: 90000 });
  await click('Home all axes'); await see('Axes homed'); const z = page.getByRole('group', { name: 'Z axis' }).getByRole('button', { name: 'apart' });
  await z.click(); await see('Z: 10 mm apart'); await see('Z 20.0');
  await page.getByRole('group', { name: 'Exhaust fan' }).getByRole('button', { name: '50%' }).click(); await see('Exhaust fan: 50%');
  await page.getByLabel('Nozzle, °C').fill('400'); await click('Heat up'); await see('Give up to 300 °C');
  await page.getByLabel('Nozzle, °C').fill('60'); await click('Heat up'); await see('The app turns the heat off in 15 min.'); await shot('13-controls');
  await click('Turn all heat off'); await see('after 15 minutes, as long as');
  await page.setViewportSize({ width: 480, height: 900 }); await shot('13-narrow'); assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'no sideways scrolling');
  await page.setViewportSize({ width: 1280, height: 1050 });
  rmSync(join(data, 'idle')); await page.keyboard.press('4');
  // To the slicer's window and back.
  const opened = join(slicer, 'opened');
  await page.getByPlaceholder('part of a file name').fill('part_13'); await click('Oval_part_13.stl'); await click('Open in ELEGOO Slicer'); await see('In step with ELEGOO Slicer.');
  for (let n = 0; !existsSync(opened) && n < 50; n++) await page.waitForTimeout(100);
  assert.ok(readFileSync(opened, 'utf8').trim().endsWith('Oval_part_13.3mf'));
  await page.getByLabel('Walls', { exact: true }).waitFor(); await page.getByText('In step with').scrollIntoViewIfNeeded(); await shot('9-open');
  project(readFileSync(opened, 'utf8').trim(), '6');
  await page.waitForFunction(() => [...document.querySelectorAll('.settings label')].some((l) => l.textContent === 'Walls' && l.querySelector('input').value === '6'), null, { timeout: 20000 });
  await see('with the settings in the file', {}, 20000);
  await click('Go back to my own file...'); await page.getByRole('button', { name: 'Go back', exact: true }).click(); await see('It opens with the settings above', {}, 20000);
  await page.getByPlaceholder('part of a file name').fill(''); await click('Only sliced files');
  await click('Best fit first'); await see('large_vase.gcode'); await see('Sliced for ABS'); await shot('9-plan');
  await page.keyboard.press('Escape'); await page.keyboard.press('/'); await page.keyboard.type('weighed');
  await see('PLA White weighed: 700 g'); await see(/^Today, /); assert.equal(await page.getByPlaceholder('a printer, spool or word').inputValue(), 'weighed'); await shot('10-found');
  await page.getByPlaceholder('a printer, spool or word').fill('heating bed'); await see('No lines match.'); await click('Search everything'); await see(/printing, heating bed/);
  await page.getByPlaceholder('a printer, spool or word').fill(''); await click('Important'); await page.getByText(/printer is /).first().waitFor({ state: 'detached' }); await see('PLA White weighed: 700 g');
  assert.equal(await page.getByText(/printer is |: layer \d/).count(), 0, 'only important lines'); await shot('10-logs');
  await page.keyboard.press('Escape'); await page.keyboard.press('c'); await click('Daylight'); await see('Colours: Daylight');
  await page.keyboard.press('Escape'); await page.keyboard.press('1'); await shot('11-daylight');
  await page.setViewportSize({ width: 480, height: 900 }); await shot('12-narrow');
  assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'no sideways scrolling');
  await page.setViewportSize({ width: 1280, height: 1050 });
  // Help: from the key, the button, the command and after a wrong command. A clicked command is written, not run.
  await page.keyboard.press('Escape'); const list = page.getByRole('region', { name: 'Help' });
  await page.keyboard.press('?'); await list.waitFor(); await shot('15-help'); await page.keyboard.press('Escape'); await list.waitFor({ state: 'detached' });
  await page.keyboard.press(':'); await page.keyboard.type('helo'); await page.keyboard.press('Enter'); await see('There is no command helo.'); await list.waitFor();
  await list.getByRole('button', { name: 'weigh 1180', exact: true }).click(); assert.equal(await page.getByLabel('Command', { exact: true }).inputValue(), 'weigh 1180');
  await page.getByLabel('Command', { exact: true }).fill('files'); await page.keyboard.press('Enter'); await list.waitFor({ state: 'detached' }); await page.getByPlaceholder('part of a file name').waitFor();
  await page.locator('.keys').getByRole('button', { name: 'help' }).click(); await list.waitFor(); await page.keyboard.press('?'); await list.waitFor({ state: 'detached' });
  await page.setViewportSize({ width: 1280, height: 860 });
  // Wrong input is explained and changes nothing.
  await page.keyboard.press(':'); await page.keyboard.type('weigh 9'); await page.keyboard.press('Enter');
  await see('That would leave');
  // What happened here is in the logs now, in every language.
  await speak(s, ['de', 'es', 'fr', 'zh', 'en'], false);
}

/** One printer of every other kind is added by hand, and prints. */
async function others({ page, data, shot, see, click, url }) {
  const call = (name, args) => fetch(`${url}/call`, { method: 'POST', body: JSON.stringify({ name, args }) }).then((r) => r.json());
  await page.route('https://api.github.com/**', (r) => r.fulfill({ json: { tree: [{ path: 'cc2-02.02.00.03-ab-release-abroad.zip.sig' }] }, headers: { 'access-control-allow-origin': '*' } }));
  await call('add_printer', { address: '127.0.0.1', code: '123456', name: 'Workshop' }); await call('add_folder', { path: join(data, 'prints'), deep: true });
  await call('add_spool', { name: 'PLA White', material: 'PLA', color: '#eeeeee', left: 'new', printer: 1 });
  const lane = (n) => page.getByRole('region', { name: 'How everything connects' }).locator('.leg').filter({ hasText: n }), mood = (m) => page.locator(`.buddy canvas[data-mood=${m}]`).waitFor({ timeout: 5000 });
  await page.goto(url); await see('1 of 1 connected');
  // A Klipper printer beside the other one.
  const cube = join(data, 'voron_cube.gcode'); utimesSync(cube, 1.7e9, 1.7e9); renameSync(cube, join(data, 'prints', 'voron_cube.gcode'));
  await page.keyboard.press('2'); await click('Add a printer'); await page.getByLabel('Address').fill('nobody:1'); await click('Connect', { exact: true }); await see('No device with this name'); await shot('16-add');
  await page.getByLabel('Address').fill(readFileSync(join(data, 'klipper'), 'utf8')); await page.getByLabel('Name').fill('Voron'); await click('Connect', { exact: true });
  await page.getByRole('region', { name: 'Voron', exact: true }).waitFor(); await lane('Voron').getByText('live data').waitFor(); await see('filament present'); assert.equal(await page.getByText('Side fan').count(), 0, 'only the fans that it has'); await shot('16-printers');
  await page.keyboard.press('6'); await see('Software of the printer'); await see('Clean and grease the guides'); assert.equal(await page.getByText(/ELEGOO/).count(), 0, 'nothing about another maker');
  await page.getByLabel('I can see the printer').check(); await click('Home all axes'); await see('X 150.0'); await page.getByLabel('Nozzle, °C').fill('290'); await click('Heat up'); await see('Give up to 280 °C'); await shot('16-maintenance');
  await page.keyboard.press('1'); const view = page.getByRole('img', { name: 'Camera view of Voron' }); await view.waitFor(); assert.ok(await view.evaluate((c) => c.width < c.height), 'the picture is turned upright'); await shot('16-dashboard');
  await page.keyboard.press('4'); await page.getByPlaceholder('part of a file name').fill('voron'); await click('voron_cube.gcode'); await page.locator('.view').getByRole('button', { name: 'Print on Voron...' }).click();
  await see('Make sure that this is Voron'); assert.equal(await page.getByText('Level the bed first').count(), 0); await page.getByLabel('The bed is empty').check(); await shot('16-print'); await click('Start printing');
  await page.keyboard.press('Escape'); await page.keyboard.press('1'); await see('● printing', {}, 20000); await see(/^layer \d+ of 20$/, {}, 20000); await shot('16-printing');
  await see('● ready', {}, 30000); writeFileSync(join(data, 'fault'), ''); await see('● fault'); await see('The printer reports a fault: MCU'); await mood('alarm'); await shot('16-fault');
  rmSync(join(data, 'fault')); await see('● ready'); await page.keyboard.press('ArrowLeft'); await see(/Camera, Workshop/);
  // An OctoPrint, which is asked for access instead of copying a key.
  const clip = join(data, 'ender_clip.gcode'); utimesSync(clip, 1.7e9, 1.7e9); renameSync(clip, join(data, 'prints', 'ender_clip.gcode'));
  await page.keyboard.press('2'); await click('Add a printer'); await page.getByLabel('Address').fill(readFileSync(join(data, 'octoprint'), 'utf8')); await page.getByLabel('Name').fill('Ender 3'); await click('Connect', { exact: true });
  await see('OctoPrint asks for a key.'); await click('Ask OctoPrint for access'); await see('Open OctoPrint in your browser'); await shot('17-ask'); writeFileSync(join(data, 'allow'), '');
  await page.getByRole('region', { name: 'Ender 3', exact: true }).waitFor(); await lane('Ender 3').getByText('live data').waitFor(); await shot('17-printers');
  await page.keyboard.press('6'); await see('Print hours of Ender 3'); await see('OctoPrint keeps only the last print of each file'); await see('OctoPrint does not report where the nozzle is'); assert.equal(await page.getByText(/ELEGOO|Klipper/).count(), 0);
  await click("Enter the total from the printer's screen"); await page.getByLabel('Total print hours').fill('412'); await click('Save', { exact: true }); await see('412 h read on'); await shot('17-maintenance');
  await page.keyboard.press('4'); await page.getByPlaceholder('part of a file name').fill('ender_clip'); await click('ender_clip.gcode'); await page.locator('.view').getByRole('button', { name: 'Print on Ender 3...' }).click();
  await page.getByLabel('The bed is empty').check(); await shot('17-print'); await click('Start printing');
  await page.keyboard.press('Escape'); await page.keyboard.press('1'); await see('● printing', {}, 20000); await see(/^layer \d+ of 12$/, {}, 20000); await shot('17-printing');
  await see('● ready', {}, 30000); await page.keyboard.press('ArrowLeft'); await page.keyboard.press('ArrowLeft'); await see(/Camera, Workshop/);
  // A Prusa printer: a binary file is sent and started, but there are no controls.
  const badge = join(data, 'badge.bgcode'); utimesSync(badge, 1.7e9, 1.7e9); renameSync(badge, join(data, 'prints', 'badge.bgcode'));
  await page.keyboard.press('6'); await see('Diagnostics'); await page.evaluate(() => scrollTo(0, 9999)); assert.ok(await page.evaluate(() => scrollY > 0)); await page.keyboard.press('2'); await page.waitForTimeout(100); assert.equal(await page.evaluate(() => scrollY), 0, 'a page begins at its top');
  await click('Add a printer'); await page.getByLabel('Address').fill(readFileSync(join(data, 'prusa'), 'utf8')); await page.getByLabel('Name').fill('Prusa MK4S'); await click('Connect', { exact: true }); await see('PrusaLink asks for its password.'); await shot('18-add');
  await page.getByLabel('Access code, password or key').fill('linkpassword'); await click('Connect', { exact: true });
  await page.getByRole('region', { name: 'Prusa MK4S', exact: true }).waitFor(); await lane('Prusa MK4S').getByText('live data').waitFor(); await shot('18-printers');
  await page.keyboard.press('6'); await see('Print hours of Prusa MK4S'); await see('not sent by this printer'); await see('PrusaLink lets no other program move'); assert.equal(await page.getByRole('button', { name: 'Home all axes' }).count(), 0, 'no controls'); await shot('18-maintenance');
  await page.keyboard.press('4'); await page.getByPlaceholder('part of a file name').fill('badge'); await click('badge.bgcode'); await page.locator('.view').getByRole('button', { name: 'Print on Prusa MK4S...' }).click();
  await page.getByLabel('The bed is empty').check(); await shot('18-print'); await click('Start printing'); await page.keyboard.press('Escape'); await page.keyboard.press('1'); await see('● printing', {}, 20000); await see(/^layer \d+ of 100$/, {}, 20000); await shot('18-printing');
  await see('● ready', {}, 30000);
  // One of Bambu Lab, which the app only reads from.
  await page.keyboard.press('2'); await click('Add a printer'); await page.getByLabel('Address').fill(readFileSync(join(data, 'bambu'), 'utf8')); await page.getByLabel('Name').fill('Bambu A1'); await page.getByLabel('Access code, password or key').fill('87654321'); await click('Connect', { exact: true }); await see('The printer refused this access code.');
  await page.getByLabel('Access code, password or key').fill('12345678'); await click('Connect', { exact: true }); await page.getByRole('region', { name: 'Bambu A1', exact: true }).waitFor(); await lane('Bambu A1').getByText('live data').waitFor(); await shot('19-printers');
  await page.keyboard.press('6'); await see('01.04.00.00'); await see('The app only reads from printers of Bambu Lab.'); await shot('19-maintenance');
  await page.keyboard.press('4'); await page.getByPlaceholder('part of a file name').fill('voron'); await click('voron_cube.gcode'); await page.locator('.view').getByRole('button', { name: 'Print on Bambu A1...' }).click(); await see('The app cannot start prints on a printer of Bambu Lab yet.'); await shot('19-print');
  writeFileSync(join(data, 'bambu run'), ''); await page.keyboard.press('Escape'); await page.keyboard.press('1'); await see('● printing', {}, 20000); await see(/^layer \d+ of 20$/, {}, 20000);
  await page.getByRole('img', { name: 'Camera view of Bambu A1' }).waitFor(); assert.ok(await page.getByRole('switch', { name: 'Light' }).isDisabled(), 'the light is only shown'); await shot('19-printing');
  await see('● ready', {}, 30000); for (let n = 0; n < 4; n++) await page.keyboard.press('ArrowLeft'); await see(/Camera, Workshop/);}

const [part] = chosen;
await stage(part, 4650 + Object.keys(PARTS).indexOf(part), out, PARTS[part]);
