// The stage for the interface tests: the built interface, the real core, simulated printers and stand-ins for the slicers.
import { execFileSync, spawn } from 'node:child_process';
import { appendFileSync, chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, utimesSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import assert from 'node:assert/strict';

const { THEMES, readable, vars, withColour } = await import('./src/themes.ts');
const { hardToRead } = await import('./contrast.mjs'), { spilled } = await import('./spill.mjs');
// The app's own themes need no correction, and a user's own colours become readable whatever they are.
for (const [n, c] of Object.entries(THEMES)) assert.deepEqual(readable(c), c, n);
const LOOKS = Object.entries(THEMES).map(([n, c]) => [n, vars(c)]);
for (const [bg, ink] of [['#777777', '#777777'], ['#808080', '#ffffff'], ['#ffee00', '#ffffff'], ['#101010', '#202020']]) {
  let own = withColour(withColour(THEMES.Midnight, 'bg', bg), 'text', ink); for (const k of ['main', 'fil', 'hot', 'plan']) own = withColour(own, k, bg);
  LOOKS.push([`own ${bg}`, vars(readable(own))]);
}

/** Runs one part of the tests, `play`, with everything that it needs, on a port of its own. Pictures go to the folder `out`. */
export async function stage(name, port, out, play) {
const { chromium } = createRequire(import.meta.url)('playwright');
const data = mkdtempSync(join(tmpdir(), 'buddy-ui-'));
// A stand-in for ELEGOO Slicer, with the settings folder that it keeps.
const slicer = join(data, 'slicer'), sys = join(slicer, 'system', 'Elegoo');
for (const [kind, name] of [['machine', 'CC2 0.4'], ['process', '0.20mm Standard'], ['filament', 'Elegoo PLA']]) {
  mkdirSync(join(sys, kind), { recursive: true });
  writeFileSync(join(sys, kind, `${name}.json`), JSON.stringify({ name, ...{ machine: { printer_model: 'Elegoo Centauri Carbon 2', default_bed_type: '4', printable_area: ['0x0', '256x0', '256x256', '0x256'], bed_exclude_area: ['246x0', '256x0', '256x20', '246x20'], printable_height: '256' }, process: { layer_height: '0.2', wall_loops: '2', sparse_infill_density: '15%', enable_support: '0' }, filament: { instantiation: 'true', filament_type: ['PLA'], nozzle_temperature: ['210'], textured_plate_temp: ['55'], nozzle_temperature_range_low: ['190'], nozzle_temperature_range_high: ['240'] } }[kind] }));
}
for (const [name, type, heat, bed] of [['Elegoo PETG @CC2', 'PETG', '250', '70'], ['Elegoo TPU 95A @CC2', 'TPU', '225', '35'], ['Elegoo PLA Silk @CC2', 'PLA', '230', '65']])
  writeFileSync(join(sys, 'filament', `${name}.json`), JSON.stringify({ name, instantiation: 'true', filament_type: [type], nozzle_temperature: [heat], textured_plate_temp: [bed], nozzle_temperature_range_low: ['200'], nozzle_temperature_range_high: ['270'] }));
writeFileSync(join(slicer, 'ElegooSlicer.conf'), JSON.stringify({ presets: { machine: 'CC2 0.4', filaments: null }, elegoo_presets: [{ machine: 'CC2 0.4', process: '0.20mm Standard', filament: 'Elegoo PLA' }] }) + '\n# MD5 checksum 00\n');
// Orca Slicer keeps the same in a file of its own.
writeFileSync(join(slicer, 'OrcaSlicer.conf'), JSON.stringify({ presets: { machine: 'CC2 0.4', filaments: null }, orca_presets: [{ machine: 'CC2 0.4', process: '0.20mm Standard', filament: 'Elegoo PETG @CC2' }] }) + '\n# MD5 checksum 00\n');
// Bambu Studio only keeps what is chosen now, and the plate of each printer.
writeFileSync(join(slicer, 'BambuStudio.conf'), JSON.stringify({ app: { curr_bed_type: '4' }, presets: { machine: 'CC2 0.4', process: '0.20mm Standard', filaments: ['Elegoo PLA Silk @CC2'] }, user_bed_type_list: { 'CC2 0.4': 'Textured PEI Plate' } }) + '\n# MD5 checksum 00\n');
// What the slicer lists of itself, and three layers with different kinds of lines.
writeFileSync(join(slicer, 'all.json'), JSON.stringify({ sparse_infill_pattern: 'grid', top_shell_layers: '4', bottom_shell_layers: '3', initial_layer_speed: '50', outer_wall_speed: '200', support_type: 'normal(auto)', support_threshold_angle: '30', brim_width: '5', ironing_type: 'no ironing', seam_position: 'aligned', spiral_mode: '0', fuzzy_skin: 'none', filament_flow_ratio: ['0.98'], fan_max_speed: ['100'], nozzle_temperature_initial_layer: ['215'], initial_layer_print_height: '0.2', infill_direction: '45' }));
const ring = (d, kind) => `;TYPE:${kind}\nG1 X${d} Y${d} F9000\nG1 X${60 - d} Y${d} E1\nG1 X${60 - d} Y${60 - d} E1\nG1 X${d} Y${60 - d} E1\nG1 X${d} Y${d} E1\n`;
const lines = ([outer, inner, fill], mark) => [0.2, 0.4, 0.6].map((z, n) => `${mark(n + 1)}\nG1 Z${z} F600\n${ring(0, outer)}${ring(1, inner)};TYPE:${fill}\n${[6, 14, 22, 30, 38, 46, 54].map((x) => `G1 X${x} Y3 F9000\nG1 X${x} Y57 E1\n`).join('')}`).join('');
writeFileSync(join(slicer, 'lines'), `M83\n${lines(['Outer wall', 'Inner wall', 'Sparse infill'], (n) => `SET_PRINT_STATS_INFO CURRENT_LAYER=${n}`)}G1 X1 E14955\n`);
writeFileSync(join(slicer, 'run.sh'), `#!/bin/sh\ncase "$*" in *--export-settings*) for x; do [ "$l" = --export-settings ] && cp ${slicer}/all.json "$x"; l=$x; done; exit;; *--export-3mf*) cp ${slicer}/made.3mf out/project.3mf; exit;; *--slice*) ;; *) echo "$1" > ${slicer}/opened; exit;; esac\nfor p in 5 25 50 80; do echo "default_status_callback: percent=$p, warning_step=-1, message=Slicing" >> 00000.log; sleep 0.25; done\nfor i in $(seq 100); do [ -e ${slicer}/slow ] || break; sleep 0.1; done\nmkdir -p out; { echo '; filament_density: 1.24'; cat ${slicer}/lines; } > out/plate_1.gcode; m=5; grep -q honeycomb process.json && m=20
printf '; filament_type = PLA\\n; estimated printing time (normal mode) = 1h %sm\\n; filament used [g] = 44.74\\n; printer_model = %s\\n; curr_bed_type = Textured PEI Plate\\n; textured_plate_temp = 55\\n; nozzle_diameter = 0.4\\n; enable_support = 1\\n; nozzle_temperature = %s\\n' $m "$(grep -o '"printer_model":"[^"]*' machine.json | cut -d'"' -f4)" $(grep -o '"nozzle_temperature":\\["[0-9]*' filament.json | grep -o '[0-9]*$') >> out/plate_1.gcode\n`);
chmodSync(join(slicer, 'run.sh'), 0o755);
/** A project as the slicer saves it. */
const project = (to, walls) => { mkdirSync(join(slicer, 'z/Metadata'), { recursive: true }); writeFileSync(join(slicer, 'z/Metadata/project_settings.config'), JSON.stringify({ printer_model: 'Elegoo Centauri Carbon 2', wall_loops: walls, layer_height: '0.2', sparse_infill_density: '15%', filament_type: ['PLA'], filament_settings_id: ['Elegoo PLA'], nozzle_temperature: ['210'], textured_plate_temp: ['55'], curr_bed_type: 'Textured PEI Plate' })); execFileSync('zip', ['-qrFS', to, 'Metadata'], { cwd: join(slicer, 'z') }); };
project(join(slicer, 'made.3mf'), '2');
// PrusaSlicer keeps its settings as lines of text.
const prusa = join(data, 'prusaslicer'); mkdirSync(join(prusa, 'vendor'), { recursive: true });
writeFileSync(join(prusa, 'PrusaSlicer.ini'), '[presets]\nprinter = Sample One\nprint = 0.15mm Fine\nfilament = Sample PETG\n');
writeFileSync(join(prusa, 'vendor/Sample.ini'), '[printer:Sample One]\nprinter_model = S1\nnozzle_diameter = 0.4\n[print:0.15mm Fine]\nlayer_height = 0.15\nperimeters = 2\nfill_density = 15%\nbrim_width = 0\n[filament:Sample PETG]\nfilament_type = PETG\ntemperature = 240\nbed_temperature = 80\n[filament:Sample PLA]\nfilament_type = PLA\ntemperature = 210\nbed_temperature = 60\n');
writeFileSync(join(prusa, 'all.ini'), 'fill_pattern = stars\nfirst_layer_speed = 30\nexternal_perimeter_speed = 25\nfuzzy_skin = none\nfill_angle = 45\ntop_solid_layers = 5\ngap_fill_enabled = 1\nfirst_layer_temperature = 215\nmax_fan_speed = 100\n');
writeFileSync(join(prusa, 'lines'), `M83\n${lines(['External perimeter', 'Perimeter', 'Internal infill'], () => ';LAYER_CHANGE')}G1 X1 E10955\n`);
writeFileSync(join(prusa, 'prusa-slicer'), `#!/bin/sh\nfor x; do [ "$l" = --save ] && cp ${prusa}/all.ini "$x"; l=$x; case "$x" in *plate.gcode) { echo "; filament_density = 1.27"; cat ${prusa}/lines; } > "$x"; printf "; filament used [g] = 33.60\\n; estimated printing time (normal mode) = 2h 5m 0s\\n; filament_type = PETG\\n" >> "$x";; esac; done\n`);
chmodSync(join(prusa, 'prusa-slicer'), 0o755);
// The stand-in for Cura is the one of the tests in crates/core.
const cura = join(data, 'cura');
const server = spawn('../target/debug/examples/devserver', ['--dist', 'dist', '--data', data, '--step', '120', '--port', String(port), '--cura', cura], { stdio: 'pipe', env: { ...process.env, PRINTER_BUDDY_PAGE: 'https://github.com/example/printer-buddy', PRINTER_BUDDY_SLICER: join(slicer, 'run.sh'), PRINTER_BUDDY_SLICER_DATA: slicer, PRINTER_BUDDY_ORCA: join(slicer, 'run.sh'), PRINTER_BUDDY_ORCA_DATA: slicer, PRINTER_BUDDY_BAMBU: join(slicer, 'run.sh'), PRINTER_BUDDY_BAMBU_DATA: slicer, PRINTER_BUDDY_PRUSA: join(prusa, 'prusa-slicer'), PRINTER_BUDDY_PRUSA_DATA: prusa, PRINTER_BUDDY_CURA: join(cura, 'Cura/UltiMaker-Cura'), PRINTER_BUDDY_CURA_DATA: join(cura, 'data') } });
await new Promise((ok, no) => { server.stdout.on('data', (d) => String(d).includes('http') && ok()); server.on('exit', no); });
/** An open box with 2 mm walls, as binary STL. */
function bin(x, y, z) {
  const box = (a, b, out) => {
    const p = (i) => [i & 1 ? b[0] : a[0], i & 2 ? b[1] : a[1], i & 4 ? b[2] : a[2]];
    const quads = [[0, 2, 3, 1], [0, 1, 5, 4], [1, 3, 7, 5], [3, 2, 6, 7], [2, 0, 4, 6]];
    return quads.flatMap(([q, r, s, t]) => [[q, r, s], [q, s, t]]).map((f) => (out ? f : [f[0], f[2], f[1]]).map(p));
  };
  const outer = [[0, 0, 0], [x, y, z]], inner = [[2, 2, 2], [x - 2, y - 2, z]];
  const o = [[0, 0, z], [x, 0, z], [x, y, z], [0, y, z]], i = [[2, 2, z], [x - 2, 2, z], [x - 2, y - 2, z], [2, y - 2, z]];
  const rim = [0, 1, 2, 3].flatMap((k) => [[o[k], o[(k + 1) % 4], i[(k + 1) % 4]], [o[k], i[(k + 1) % 4], i[k]]]);
  const all = [...box(...outer, true), ...box(...inner, false), ...rim];
  const b = Buffer.alloc(84 + all.length * 50);
  b.writeUInt32LE(all.length, 80);
  all.forEach((t, n) => t.flat().forEach((v, k) => b.writeFloatLE(v, 84 + n * 50 + 12 + k * 4)));
  return b;
}
// Hundreds of models in nested folders, as people keep them.
for (const [dir, n] of [['Yard/Pots/Round', 90], ['Yard/Pots/Oval', 60], ['Yard/Stakes', 80], ['Cats', 70]]) {
  mkdirSync(join(data, 'prints', dir), { recursive: true });
  for (let i = 1; i <= n; i++) { const p = join(data, 'prints', dir, `${dir.split('/').pop()}_part_${i}.stl`); writeFileSync(p, bin(30 + i, 90 - i / 2, 20 + (i % 7) * 12)); utimesSync(p, 1.7e9, 1.7e9); }
}
const browser = await chromium.launch({ args: ['--lang=en-US'] });
try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 1050 }, deviceScaleFactor: +(process.env.SCALE ?? 1) });
  page.setDefaultTimeout(10000);
  const errors = []; const began = Date.now(); process.on('exit', () => console.log(name, Math.round((Date.now() - began) / 1000), 's'));
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('console', (m) => m.type() === 'error' && !m.text().includes('400') && errors.push(m.text()));
  // At every picture, the text and the edges on the page are measured in every theme.
  const faint = new Map(); let measured = 0;
  const flaws = [];
  const shot = async (n) => {
    if (out) await page.screenshot({ path: join(out, `${n}.png`) });
    flaws.push(...(await spill()).map((x) => `${n}: ${x}`));
    const was = await page.evaluate(() => document.documentElement.style.cssText);
    for (const [look, v] of LOOKS) {
      await page.evaluate((v) => { for (const k in v) document.documentElement.style.setProperty(k, v[k]); }, v);
      const { texts, bad } = await hardToRead(page); measured += texts;
      for (const b of bad) if (!faint.has(b.slice(5))) faint.set(b.slice(5), `${n}, ${look}: ${b}`);
    }
    await page.evaluate((s) => { document.documentElement.style.cssText = s; }, was);
  };
  // Pages that are left stay in the background; the tests look only at the one that is shown.
  for (const k of ['getByText', 'getByLabel', 'getByPlaceholder', 'getByAltText', 'locator']) { const find = page[k].bind(page); page[k] = (...a) => (k === 'locator' && /option|head/.test(a[0]) ? find(...a) : find(...a).filter({ visible: true })); }
  const spill = () => spilled(page);
  const see = (t, o = {}, timeout = 15000) => page.getByText(t, o).first().waitFor({ timeout });
  const click = (name, o = {}) => page.getByRole('button', { name, ...o }).first().click();
  const reply = () => page.locator('footer [role=status]').innerText();

  await play({ page, data, slicer, project, bin, shot, see, click, reply, flaws, errors, spill, url: `http://127.0.0.1:${port}` });
  for (const x of [...faint.values(), ...new Set(flaws)]) console.log(x);
  assert.deepEqual(errors, []);
  assert.deepEqual([[...faint.values()], [...new Set(flaws)]], [[], []], 'text that is hard to read, or faults in a language'); console.log(`contrast: ${measured} texts in ${LOOKS.length} colour sets`);
  console.log(`${name}: passed`);
} catch (e) {
  if (out) await browser.contexts()[0]?.pages()[0]?.screenshot({ path: join(out, `failed-${name}.png`), fullPage: true });
  throw e;
} finally {
  await browser.close();
  server.kill();
}
}
