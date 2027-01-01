import type { FileRow, Folder } from './api';

export interface Branch { path: string; name: string; branches: Branch[]; files: FileRow[]; count: number; known: number; fits: number }
export type Guide = 'pipe' | 'tee' | 'end' | 'none';
export interface Line { branch?: Branch; file?: FileRow; guides: Guide[] }

const byName = (a: { name: string }, b: { name: string }) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' });
const branch = (path: string, name: string): Branch => ({ path, name, branches: [], files: [], count: 0, known: 0, fits: 0 });

/** The files as they are saved, with one root for every chosen folder. Folders without print files are left out. */
export function tree(folders: Pick<Folder, 'id' | 'path'>[], files: FileRow[]): Branch[] {
  const roots = folders.map((d) => ({ id: d.id, root: branch(d.path, d.path) }));
  const known = new Map<string, Branch>();
  for (const f of files) {
    const root = roots.find((r) => r.id === f.folder)?.root;
    if (!root) continue;
    // The plates of the app lie in one place, whose path tells the user nothing.
    const parts = root.path === root.name && !/[\\/]/.test(root.path) ? [] : f.path.slice(root.path.length).split(/[\\/]/).filter(Boolean).slice(0, -1);
    const sep = root.path.includes('\\') ? '\\' : '/';
    let at = root;
    const way = [root];
    for (const p of parts) {
      const path = at.path.replace(/[\\/]$/, '') + sep + p;
      const key = `${f.folder}:${path}`;
      let next = known.get(key);
      if (!next) { next = branch(path, p); known.set(key, next); at.branches.push(next); }
      way.push(at = next);
    }
    at.files.push(f);
    for (const b of way) { b.count++; if (f.need != null) b.known++; if (f.level === 'fits') b.fits++; }
  }
  const sort = (b: Branch) => { b.branches.sort(byName); b.files.sort(byName); b.branches.forEach(sort); };
  return roots.map((r) => r.root).filter((r) => r.count).map((r) => (sort(r), r));
}

/** The lines to show. `open` holds the paths of the open folders; null means all of them. */
export function flatten(roots: Branch[], open: Set<string> | null): Line[] {
  const out: Line[] = [];
  const add = (b: Branch, before: Guide[], own: Guide[]) => {
    out.push({ branch: b, guides: [...before, ...own] });
    if (open && !open.has(b.path)) return;
    const pass: Guide[] = [...before, ...own.map((g): Guide => (g === 'tee' ? 'pipe' : 'none'))];
    const n = b.branches.length + b.files.length;
    b.branches.forEach((c, i) => add(c, pass, [i + 1 === n ? 'end' : 'tee']));
    b.files.forEach((f, i) => out.push({ file: f, guides: [...pass, b.branches.length + i + 1 === n ? 'end' : 'tee'] }));
  };
  roots.forEach((r) => add(r, [], []));
  return out;
}

/** The paths of all folders. */
export const branches = (roots: Branch[]): string[] => roots.flatMap((b) => [b.path, ...branches(b.branches)]);
