import { useMemo, type ReactNode } from 'react';
import type { FileRow } from './api';
import { useApp } from './ctx';
import { PLATES } from './plate';
import { keyOf } from './preview';
import { useKept } from './screens/Files';
import { flatten, tree, type Branch } from './tree';
import { t } from './i18n';

/** All files inside a folder, also those in the folders in it. */
export const inside = (b: Branch): FileRow[] => [...b.files, ...b.branches.flatMap(inside)];

/** The user's folders, to open and close, with the files in them. A search opens all that hold a match. `name`: under which the open folders are kept. */
export function Browse({ name, files, find, before, children }: { name: string; files: FileRow[]; find: string; /** Stands before the name of a folder. */ before?: (b: Branch) => ReactNode; children: (f: FileRow) => ReactNode }) {
  const { snap } = useApp(), word = find.trim().toLowerCase();
  const [open, setOpen] = useKept<string[] | null>(name, null);
  const lines = useMemo(() => {
    const roots = tree([{ id: PLATES, path: t('Plates') }, ...snap.folders], files.filter((f) => f.name.toLowerCase().includes(word)));
    return { shown: flatten(roots, word ? null : new Set(open ?? snap.folders.map((f) => f.path))) };
  }, [files, word, open, snap.folders]).shown;
  const turn = (path: string) => { const n = new Set(open ?? snap.folders.map((f) => f.path)); if (!n.delete(path)) n.add(path); setOpen([...n]); };
  return <>{lines.slice(0, 500).map((l) => {
    const guides = l.guides.map((g, i) => <span key={i} className={`guide ${g}`} aria-hidden="true" />);
    if (l.file) return <div key={keyOf(l.file)} className="pickrow">{guides}{children(l.file)}</div>;
    const b = l.branch!, isOpen = !!word || (open ?? snap.folders.map((f) => f.path)).includes(b.path);
    return <div key={l.guides.length + b.path} className="pickrow">{guides}{before?.(b)}
      <button type="button" className="any folder" aria-expanded={isOpen} title={b.path} onClick={() => turn(b.path)}><span className="main" aria-hidden="true">{isOpen ? '▾ ' : '▸ '}</span><strong>{l.guides.length ? b.name : b.name.split(/[\\/]/).filter(Boolean).pop() ?? b.name}</strong><span className="dim">{'  '}{b.count === 1 ? t('1 file') : t('{} files', b.count)}</span></button></div>;
  })}{!lines.length && <div className="dim">{t('No file matches.')}</div>}{lines.length > 500 && <div className="dim">{t('{} more. Type part of a name.', lines.length - 500)}</div>}</>;
}
