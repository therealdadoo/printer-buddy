// Run: node tree.test.mjs
import assert from 'node:assert/strict';
import { branches, flatten, tree } from './src/tree.ts';

const f = (folder, path, more = {}) => ({ folder, path, plate: '', name: path.split(/[\\/]/).pop(), level: 'none', label: '', ...more });
const D = 'C:\\Users\\me\\Prints';
const roots = tree([{ id: 1, path: D }, { id: 2, path: 'E:\\' }, { id: 3, path: 'F:\\empty' }], [
  f(1, `${D}\\Bins\\10_bin.stl`), f(1, `${D}\\Bins\\2_bin.gcode`, { need: 12, level: 'fits' }), f(1, `${D}\\Bins\\Old\\a.stl`), f(1, `${D}\\top.stl`), f(1, `${D}\\Arms\\a.stl`),
  f(2, 'E:\\Bins\\b.gcode', { need: 900, level: 'change' }),
]);
const show = (open) => flatten(roots, open).map((l) => l.guides.map((g) => ({ pipe: '| ', tee: '+ ', end: '` ', none: '  ' })[g]).join('') + (l.file ? l.file.name : `[${l.branch.name}] ${l.branch.count}/${l.branch.known}/${l.branch.fits}`));
assert.deepEqual(show(null), [
  `[${D}] 5/1/1`,
  '+ [Arms] 1/0/0', '| ` a.stl',
  '+ [Bins] 3/1/1', '| + [Old] 1/0/0', '| | ` a.stl', '| + 2_bin.gcode', '| ` 10_bin.stl',
  '` top.stl',
  '[E:\\] 1/1/0', '` [Bins] 1/1/0', '  ` b.gcode',
]);
assert.deepEqual(show(new Set([D])), [`[${D}] 5/1/1`, '+ [Arms] 1/0/0', '+ [Bins] 3/1/1', '` top.stl', '[E:\\] 1/1/0']);
assert.deepEqual(branches(roots), [D, `${D}\\Arms`, `${D}\\Bins`, `${D}\\Bins\\Old`, 'E:\\', 'E:\\Bins']);
console.log('folder tree test passed');
