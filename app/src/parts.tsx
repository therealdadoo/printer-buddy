import { useEffect, useRef, type ReactNode } from 'react';
import type { LogLine, Printer, Spool } from './api';
import { shelf, stateClass, useApp } from './ctx';
import { grams, time } from './format';
import { t, tr } from './i18n';
import { printerMenu } from './menu';

export function Panel({ title, tone = '', loud, children, style, label, menu }: { title: string; tone?: string; loud?: boolean; children: ReactNode; style?: React.CSSProperties; label?: string; /** What a right click on it is about. */ menu?: object }) {
  return <section {...menu} className={`p ${tone} ${loud ? 'loud' : ''}`} style={style} role={loud ? 'group' : undefined} aria-label={label ?? title}><h2>{title}</h2><div className="in">{children}</div></section>;
}

/** A bar of small blocks that fills its row. */
export function Meter({ part, cls }: { part: number; cls: string }) {
  return <div className={`meter ${cls}`} aria-hidden="true" style={{ '--part': `${Math.max(0, Math.min(100, part * 100))}%` } as React.CSSProperties} />;
}

/** Runs something when `key` changes, but not when a page is only shown again. */
export function useChanged(key: string, f: () => void) {
  const last = useRef(key);
  useEffect(() => { if (last.current !== key) { last.current = key; f(); } }, [key]);
}

export const Swatch = ({ color }: { color: string }) => <span className="sw" aria-hidden="true" style={{ background: color }} />;

/** The key that does the same as a button. It stands apart, so that nobody reads it as part of the text. */
export const Key = ({ k }: { k: string }) => <kbd className="after" aria-hidden="true" title={t('Shortcut: the {} key', k)}>{k}</kbd>;

const KIND: Record<string, string> = { print: 'ok', spool: 'fil', plan: 'plan', files: 'plan', warn: 'warn', care: 'plan', link: 'main', status: 'dim' };
/** What the log calls them. The words are translated like every other text. */
const LABEL: Record<string, string> = { print: t('print'), spool: t('spool'), files: t('files'), warn: t('warning'), care: t('upkeep'), link: t('link'), status: t('status') };
export function LogRows({ lines, stamp = time }: { lines: LogLine[]; stamp?: (t: number) => string }) {
  return <>{lines.map((l) => <div className="log" key={l.id}><span className="dim">{stamp(l.t)}</span><span className={KIND[l.kind] ?? 'main'}>{LABEL[l.kind] ?? l.kind}</span><span className="any">{tr(l.text)}</span></div>)}</>;
}

export const number = (s: string) => { const n = parseFloat(s.replace(',', '.')); return Number.isFinite(n) ? n : null; };

/** Buttons for every spool that could be meant. */
export function SpoolChoice({ except, onPick }: { except?: number | null; onPick: (s: Spool) => void }) {
  const { snap } = useApp();
  return <div className="grid" style={{ '--w': '210px' } as React.CSSProperties}>{shelf(snap).filter((s) => s.id !== except).map((s) => {
    const other = snap.printers.find((p) => p.id === s.printer);
    return <button type="button" key={s.id} className="btn" onClick={() => onPick(s)}><Swatch color={s.color} />{s.name}<span className="dim" style={{ display: 'block' }}>{s.balance.left == null ? t('amount unknown') : grams(s.balance.left)}{other ? t(', on {}', other.name) : ''}</span></button>;
  })}</div>;
}

/** Which printer a page is about, where there are several. `more` adds something to a name. */
export function PrinterTabs({ label, more }: { label: string; more?: (p: Printer) => ReactNode }) {
  const { snap, printer, pick } = useApp();
  if (snap.printers.length < 2) return null;
  return <div className="row" role="group" aria-label={label}><span className="dim">{label}</span>{snap.printers.map((x) => <button type="button" key={x.id} {...printerMenu(x.id)} className={x.id === printer?.id ? 'btn on' : 'btn'} aria-pressed={x.id === printer?.id} title={tr(x.state)} onClick={() => pick(x.id)}><span className={stateClass(x)} aria-hidden="true">● </span>{x.name}{more?.(x)}</button>)}</div>;
}

/** What the printer itself says about its fault, in its own words. */
export function Fault({ p }: { p: Printer }) {
  return <div className="bad gap any" role="alert" style={{ marginBottom: 10 }}>{t('The printer reports a fault: {}', tr(p.fault!))}</div>;
}
