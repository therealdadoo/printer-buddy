// The forms for spools: adding one, weighing it, and measuring it with a caliper.
import { useEffect, useState, type FormEvent } from 'react';
import { call, type Filament, type Spool, type Stock } from './api';
import { useApp } from './ctx';
import { grams } from './format';
import { number } from './parts';
import { useFilaments } from './print';
import { t, tr } from './i18n';

const INKS: [string, string][] = [[t('Black'), '#17181c'], [t('White'), '#f4f2ea'], [t('Grey'), '#8b9097'], [t('Red'), '#d2372f'], [t('Orange'), '#ee7d22'], [t('Yellow'), '#f2c928'], [t('Green'), '#2f9e58'], [t('Blue'), '#2b62c9'], [t('Purple'), '#7d4bb8'], [t('Brown'), '#7a4b2c']];
/** The base types, each with the kinds that most makers have. */
const MATERIALS: Record<string, string[]> = {
  PLA: ['PLA+', 'PLA Silk', 'PLA Matte', 'High-speed PLA', 'PLA-CF', 'PLA Wood', 'PLA Marble', 'PLA Glow', 'PLA Translucent'], PETG: ['High-speed PETG', 'PETG Translucent', 'PETG-CF', 'PETG-GF'],
  ABS: ['ABS-GF'], ASA: ['ASA-CF'], TPU: ['TPU 95A', 'TPU 85A', 'High-speed TPU'], PC: ['PC-ABS', 'PC-CF'], PA: ['PA6-CF', 'PA12-CF', 'PAHT-CF'], PET: ['PET-CF', 'PET-GF'],
};
const wide = (w: number) => ({ '--w': `${w}px` }) as React.CSSProperties;
/** "PLA-CF" is a kind of PLA. */
const base = (m: string) => (/^PA\d|^PAHT/.test(m) ? 'PA' : m.split(/[^A-Z0-9]/i)[0]);

/** The exact type: common kinds, those of the slicer, or anything the user types. */
export function TypeField({ material, value, on, all }: { material: string; value: string; on: (v: string) => void; all: Filament[] }) {
  const list = all.filter((f) => base(f.material) === material).map((f) => f.short);
  return <label>{t('Exact type (optional)')}<input className="box" list="types" maxLength={60} value={value} onChange={(e) => on(e.target.value)} placeholder={t('such as {}', MATERIALS[material]?.[0] ?? t('a brand'))} />
    <datalist id="types">{[...new Set([...(MATERIALS[material] ?? []), ...list])].map((x) => <option key={x} value={x} />)}</datalist></label>;
}

/** What the label of a spool says, as typed. */
export interface Label { brand: string; maker: string; batch: string; nozzle: string; bed: string; diameter: string }
export const labelOf = (s?: Spool): Label => ({ brand: s?.brand ?? '', maker: s?.maker ?? '', batch: s?.batch ?? '', nozzle: s?.nozzle ?? '', bed: s?.bed ?? '', diameter: String(s?.diameter ?? 1.75) });
export const labelArgs = (l: Label) => ({ ...l, diameter: number(l.diameter) ?? -1 });
const BRANDS = ['ELEGOO', 'Bambu Lab', 'Creality', 'eSUN', 'Hatchbox', 'Inland', 'Overture', 'Polymaker', 'Prusament', 'SUNLU'];
const FIELDS: [keyof Label, string, string][] = [['brand', t('Brand'), t('such as ELEGOO')], ['maker', t('Manufacturer'), t('if not the brand')], ['diameter', t('Diameter, mm'), '1.75'], ['nozzle', t('Print temperature, °C'), t('210 or 190-230')], ['bed', t('Plate temperature, °C'), t('60 or 50-60')], ['batch', t('Batch number'), t('on the label')]];

export function LabelFields({ value, on }: { value: Label; on: (l: Label) => void }) {
  const { snap } = useApp();
  const seen = (k: 'brand' | 'maker', more: string[]) => [...new Set([...snap.spools.map((s) => s[k]).filter(Boolean), ...more])];
  return <div className="grid" style={wide(300)} role="group" aria-label={t('Details of the filament')}>
    {FIELDS.map(([k, text, hint]) => <label key={k}>{text}<input className="box" list={k === 'brand' || k === 'maker' || k === 'diameter' ? `list-${k}` : undefined} inputMode={k === 'diameter' ? 'decimal' : undefined} maxLength={60} value={value[k]} placeholder={hint} onChange={(e) => on({ ...value, [k]: e.target.value })} /></label>)}
    <datalist id="list-brand">{seen('brand', BRANDS).map((x) => <option key={x} value={x} />)}</datalist><datalist id="list-maker">{seen('maker', []).map((x) => <option key={x} value={x} />)}</datalist><datalist id="list-diameter"><option value="1.75" /><option value="2.85" /></datalist>
  </div>;
}

/** The slicer's temperatures for a type, where the user has not given any. */
export const filled = (l: Label, f?: Filament, before?: Filament): Label => {
  const take = (k: 'nozzle' | 'bed') => (l[k] === '' || (before && l[k] === String(before[k])) ? String(f?.[k] ?? '') : l[k]);
  return { ...l, nozzle: take('nozzle'), bed: take('bed') };
};

export interface ReelPick { kind: string; grams: string; name: string; gross: string }
/** The kind of reel of the newest spool is the best guess for the next one. */
const usual = (all: Spool[]) => [...all].sort((a, b) => b.id - a.id).find((s) => s.reel_kind != null)?.reel_kind;
/** What the core needs to know about the reel. */
const reelArgs = (r: ReelPick) => ({ reel: r.kind === 'own' ? number(r.grams) : null, reel_kind: number(r.kind), reel_new: r.kind === 'fresh' ? { name: r.name, gross: number(r.gross) } : null });

function ReelFields({ value: v, on, fresh, unknown }: { value: ReelPick; on: (v: ReelPick) => void; fresh?: boolean; unknown: string }) {
  const { snap } = useApp();
  const set = (x: Partial<ReelPick>) => on({ ...v, ...x });
  return <>
    <label>{t('Reel')}<select aria-label={t('Reel')} className="box" value={v.kind} onChange={(e) => set({ kind: e.target.value })}>
      <option value="">{unknown}</option>
      <optgroup label={t('Known kinds')}>{snap.reels.filter((r) => r.grams != null).map((r) => <option key={r.id} value={r.id}>{tr(r.name)}: {r.grams!.toFixed(0)} ± {r.err.toFixed(0)} g</option>)}</optgroup>
      <optgroup label={t('Another')}>{fresh && <option value="fresh">{t('Find out with a full spool of the same kind')}</option>}<option value="own">{t('I know the weight of the empty reel')}</option></optgroup>
    </select></label>
    {v.kind === 'own' && <label>{t('Empty reel, g')}<input className="box" inputMode="decimal" required value={v.grams} onChange={(e) => set({ grams: e.target.value })} /></label>}
    {v.kind === 'fresh' && <>
      <label>{t('Full spool with its reel, g')}<input className="box" inputMode="decimal" required value={v.gross} onChange={(e) => set({ gross: e.target.value })} /></label>
      <label>{t('Name for this kind of reel')}<input className="box" required value={v.name} onChange={(e) => set({ name: e.target.value })} placeholder={t('such as ELEGOO, plastic')} /></label>
    </>}
  </>;
}

/** `onDone` gets the new spool, and whether its amount is still to be found out. */
export function SpoolForm({ onDone, printer, question, material: m0 = 'PLA', color: c0 }: { onDone: (id?: number, find?: boolean) => void; printer?: number; question?: number; material?: string; color?: string | null }) {
  const { act, snap, printer: chosen } = useApp();
  const [material, setMaterial] = useState(base(m0) in MATERIALS ? base(m0) : 'PLA');
  const [variant, setVariant] = useState('');
  const [label, setLabel] = useState(labelOf());
  const filaments = useFilaments(true, chosen?.id, 'any');
  const known = (v: string) => filaments.find((f) => f.short === v.trim());
  const retype = (v: string) => { setLabel(filled(label, known(v), known(variant))); setVariant(v); };
  const [color, setColor] = useState(/^#[0-9a-f]{6}$/i.test(c0 ?? '') ? c0! : INKS[0][1]);
  const [own, setOwn] = useState<string | null>(null);
  const [kind, setKind] = useState<'new' | 'some' | 'unknown'>('new');
  const [size, setSize] = useState('1000');
  const [count, setCount] = useState('1');
  const [left, setLeft] = useState('');
  const [reel, setReel] = useState<ReelPick>({ kind: String(usual(snap.spools) ?? ''), grams: '', name: '', gross: '' });
  const ink = INKS.find((i) => i[1] === color);
  const type = variant.trim() || material, brand = label.brand.trim();
  const name = own ?? `${brand && !type.toLowerCase().startsWith(brand.toLowerCase()) ? `${brand} ` : ''}${type} ${ink ? ink[0] : t('custom colour')}`;
  const many = Math.round(number(count) ?? 0);
  const save = async (e: FormEvent) => {
    e.preventDefault();
    const { reel: g, reel_kind } = reelArgs(reel);
    const id = await act<number>('add_spool', { name, material, variant, density: known(variant)?.density, ...labelArgs(label), color, count: many, nominal: number(size), left: kind === 'some' ? (number(left) ?? -1) : kind, reel: g, reel_kind, printer: question ? undefined : printer, question }, many > 1 ? t('{} spools of {} added', many, name) : t('{} added', name));
    if (id !== undefined) onDone(id, kind === 'unknown');
  };
  return (
    <form onSubmit={save} className="tile" style={{ display: 'grid', gap: 12 }}>
      <div className="row" role="group" aria-label={t('Material')}>{Object.keys(MATERIALS).map((m) => <button type="button" key={m} className={m === material ? 'btn on' : 'btn'} aria-pressed={m === material} onClick={() => { setMaterial(m); retype(''); }}>{m}</button>)}</div>
      <div className="row" role="group" aria-label={t('Colour')}>
        {INKS.map(([n, hex]) => <button type="button" key={hex} className={hex === color ? 'swatch on' : 'swatch'} style={{ background: hex }} aria-label={n} aria-pressed={hex === color} title={n} onClick={() => setColor(hex)} />)}
        <label className="row" style={{ gap: 8, cursor: 'pointer' }}><input type="color" value={color} onChange={(e) => setColor(e.target.value)} />{t('Other colour')}</label>
      </div>
      <div className="row" role="group" aria-label={t('Amount')}>
        {([['new', t('New, unused')], ['some', t('Part used, I know about how much is left')], ['unknown', t('Part used, amount not known')]] as const).map(([k, text]) => <button type="button" key={k} className={k === kind ? 'btn on' : 'btn'} aria-pressed={k === kind} onClick={() => setKind(k)}>{text}</button>)}
      </div>
      <div className="row" role="group" aria-label={t('Quantity')}>
        <label className="row" style={{ gap: 10 }}>{t('How many of these spools?')}<input className="box" style={{ width: 80 }} inputMode="numeric" value={count} onChange={(e) => setCount(e.target.value)} onFocus={(e) => e.target.select()} /></label>
        <button type="button" className="btn" aria-label={t('One less')} disabled={many <= 1} onClick={() => setCount(String(many - 1))}>−</button><button type="button" className="btn" aria-label={t('One more')} disabled={many >= 50} onClick={() => setCount(String(many + 1))}>+</button>
        {many > 1 && <span className="dim">{printer || question ? t('The first goes on the printer, the others on the shelf.') : t('They are named {}, {} 2 and so on.', name, name)}</span>}
      </div>
      <div className="grid" style={wide(210)}>
        <TypeField material={material} value={variant} on={retype} all={filaments} />
        <label>{t('Name')}<input className="box" value={name} onChange={(e) => setOwn(e.target.value)} /></label>
        <label>{t('Filament on a full spool, g')}<input className="box" inputMode="decimal" value={size} onChange={(e) => setSize(e.target.value)} /></label>
        {kind === 'some' && <label>{t('Filament left now, g')}<input className="box" inputMode="decimal" value={left} onChange={(e) => setLeft(e.target.value)} autoFocus /></label>}
        <ReelFields value={reel} on={setReel} unknown={t('Not known')} />
      </div>
      <LabelFields value={label} on={setLabel} />
      <div className="dim">{kind === 'unknown' ? t('Add it first. Then weigh it, or measure it with a caliper, to find out what is left.') : t('The base type {} decides which print files suit the spool. The other details are for your inventory. They do not change the settings of a print.', material)}</div>
      <div className="row"><button type="submit" className="go">{many > 1 ? t('Add {} x {}', many, name) : t('Add {}', name)}</button><button type="button" className="btn" onClick={() => onDone()}>{t('Cancel')}</button></div>
    </form>
  );
}

export function EditForm({ spool: s, group, onDone }: { spool: Spool; group: Stock; onDone: () => void }) {
  const { act, printer } = useApp();
  const [name, setName] = useState(s.name), [color, setColor] = useState(s.color), [variant, setVariant] = useState(s.variant), [label, setLabel] = useState(labelOf(s)), [all, setAll] = useState(false);
  const filaments = useFilaments(true, printer?.id, 'any');
  const known = (v: string) => filaments.find((f) => f.short === v.trim());
  const others = group.there - (s.finished ? 0 : 1);
  const save = async (e: FormEvent) => {
    e.preventDefault();
    const r = await act('edit_spool', { spool: s.id, name, material: s.material, color, variant, density: variant === s.variant ? null : known(variant)?.density, ...labelArgs(label), all: all && others > 0 }, all && others > 0 ? t('{} spools changed', others + 1) : t('Saved'));
    if (r !== undefined) onDone();
  };
  return <form className="tile" style={{ display: 'grid', gap: 12 }} onSubmit={save}>
    <div className="grid" style={wide(210)}><label>{t('Name')}<input className="box" autoFocus value={name} onChange={(e) => setName(e.target.value)} /></label><TypeField material={s.material} value={variant} on={(v) => { setLabel(filled(label, known(v), known(variant))); setVariant(v); }} all={filaments} /><label>{t('Colour')}<input type="color" style={{ display: 'block' }} value={color} onChange={(e) => setColor(e.target.value)} /></label></div>
    <LabelFields value={label} on={setLabel} />
    {others > 0 && <label className="tick"><input type="checkbox" checked={all} onChange={(e) => setAll(e.target.checked)} />{others === 1 ? t('Change the other spool of {} too, except names and batch numbers', group.name) : t('Change the other {} spools of {} too, except names and batch numbers', others, group.name)}</label>}
    <div className="row"><button type="submit" className="go">{t('Save')}</button><button type="button" className="btn" onClick={onDone}>{t('Cancel')}</button></div>
  </form>;
}

export function WeighForm({ spool, onDone, onMeasure }: { spool: Spool; onDone: () => void; onMeasure?: () => void }) {
  const { act, snap } = useApp();
  const [gross, setGross] = useState('');
  const [other, setOther] = useState(spool.reel == null);
  const [reel, setReel] = useState<ReelPick>({ kind: spool.reel == null && spool.balance.left == null ? String(usual(snap.spools) ?? '') : '', grams: '', name: '', gross: '' });
  const save = async (e: FormEvent) => {
    e.preventDefault();
    const r = await act<{ left: number; err: number; odd: string | null }>('weigh', { spool: spool.id, gross: number(gross), ...(other ? reelArgs(reel) : {}) }, (v) => t('{}: {} left, give or take {}. {}', spool.name, grams(v.left), grams(v.err), tr(v.odd ?? '')));
    if (r) onDone();
  };
  return (
    <form onSubmit={save} className="tile gap" style={{ display: 'grid', gap: 10 }}>
      <div className="grid" style={wide(230)}>
        <label>{t('This spool with its reel, g')}<input className="box" inputMode="decimal" value={gross} onChange={(e) => setGross(e.target.value)} autoFocus /></label>
        {other ? <ReelFields value={reel} on={setReel} fresh unknown={spool.balance.left == null ? t('Choose the reel') : t('Not known')} />
          : <div>{t('Reel')}<div className="row" style={{ minHeight: 44 }}><span>{grams(spool.reel)}{spool.reel_err >= 1 ? ` ± ${spool.reel_err.toFixed(0)} g` : ''}</span><button type="button" className="btn" onClick={() => setOther(true)}>{t('Change')}</button></div></div>}
      </div>
      <div className="dim">{!other ? t('The app subtracts the reel.') : reel.kind === 'fresh' ? t('Use a new, unused one. It holds {} of filament, so the rest is its reel. Makers fill to about 2%, so this is good to about 20 g. The app keeps the reel for your other spools.', grams(spool.nominal))
        : spool.balance.left == null ? t('No empty reel at hand? Choose its maker, or weigh a full spool that has the same reel. When a reel of this kind is empty one day, weigh it: earlier weigh-ins correct themselves.')
        : t('If the reel is not known, the app works it out from what should be left. Weighing the empty reel later makes every earlier weigh-in exact.')}</div>
      <div className="row"><button type="submit" className="go">{t('Save weigh-in')}</button>{onMeasure && <button type="button" className="btn" onClick={onMeasure}>{t('No scale: use a caliper')}</button>}<button type="button" className="btn" onClick={onDone}>{t('Cancel')}</button></div>
    </form>
  );
}

const SIZES = [['outer', 'A', t('Reel, diameter')], ['hub', 'B', t('Core, diameter')], ['full', 'C', t('Full spool, depth')], ['now', 'D', t('This spool, depth')]] as const;
type Sizes = Record<(typeof SIZES)[number][0], string>;

export function MeasureForm({ spool, onDone }: { spool: Spool; onDone: () => void }) {
  const { act, snap } = useApp();
  const from = (id: number | null) => { const r = snap.reels.find((x) => x.id === id), text = (n?: number | null) => (n == null ? '' : String(n)); return { outer: text(r?.outer), hub: text(r?.hub), full: text(r?.depth) }; };
  const [kind, setKind] = useState(String(spool.reel_kind ?? ''));
  const [called, setCalled] = useState('');
  const [v, setV] = useState<Sizes>({ ...from(spool.reel_kind), now: '' });
  const [got, setGot] = useState<{ left?: number; err?: number; new?: boolean; bad?: string }>({});
  const mm = Object.fromEntries(SIZES.map(([k]) => [k, number(v[k])])) as Record<keyof Sizes, number | null>;
  const all = SIZES.every(([k]) => mm[k] != null);
  useEffect(() => {
    if (!all) return setGot({});
    let live = true;
    const wait = setTimeout(() => call<typeof got>('measure', { spool: spool.id, ...mm }).then((r) => live && setGot(r), (e) => live && setGot({ bad: tr(String(e)) })), 200);
    return () => { live = false; clearTimeout(wait); };
  }, [spool.id, v.outer, v.hub, v.full, v.now]);
  const save = async (e: FormEvent) => {
    e.preventDefault();
    const r = await act<{ left: number; err: number; new: boolean }>('measure', { spool: spool.id, ...mm, reel_kind: number(kind), reel_new: kind === 'new' ? called : null, save: true }, (x) => (x.new ? t('{}: about {} left', spool.name, grams(x.left)) : t('Nothing changed: the app already knows this amount more exactly')));
    if (r) onDone();
  };
  return <form onSubmit={save} className="tile gap measure">
    <Drawing mm={mm} />
    <div style={{ display: 'grid', gap: 10, alignContent: 'start' }}>
      <div className="grid" style={wide(200)}>
        {SIZES.map(([k, letter, text]) => <label key={k}><strong className="main">{letter}</strong>{' '}{t('{}, mm', text)}<input className="box" inputMode="decimal" value={v[k]} onChange={(e) => setV({ ...v, [k]: e.target.value })} /></label>)}
      </div>
      <label>{t('Kind of reel, to remember A, B and C')}<select aria-label={t('Kind of reel')} className="box" value={kind} onChange={(e) => { setKind(e.target.value); const f = from(number(e.target.value)); setV({ outer: f.outer || v.outer, hub: f.hub || v.hub, full: f.full || v.full, now: v.now }); }}>
        <option value="">{t('Do not remember')}</option>{snap.reels.map((r) => <option key={r.id} value={r.id}>{tr(r.name)}</option>)}<option value="new">{t('A new kind...')}</option></select></label>
      {kind === 'new' && <label>{t('Name for this kind of reel')}<input className="box" required value={called} onChange={(e) => setCalled(e.target.value)} placeholder={t('such as ELEGOO, plastic')} /></label>}
      <div role="status" style={{ minHeight: 52 }}>{got.bad ? <span className="warn">{got.bad}</span> : got.left != null ? <><strong className="fil" style={{ fontSize: 22 }}>{grams(got.left)}</strong>{' '}{t('± {} of {}', grams(got.err), grams(spool.nominal))}{!got.new && <div className="dim">{t('The app already knows it more exactly: {} ± {}. It keeps that.', grams(spool.balance.left), grams(spool.balance.err))}</div>}</> : <span className="dim">{t('C and D go from the rim of the reel down to the filament. Measure C on a full spool with the same reel. Use the caliper\'s depth rod for C and D, at two or three places, and take the average.')}</span>}</div>
      <div className="row"><button type="submit" className="go" disabled={got.left == null || !!got.bad}>{t('Save the amount')}</button><button type="button" className="btn" onClick={onDone}>{t('Cancel')}</button></div>
    </div>
  </form>;
}

/** Both spools from the side. It follows the numbers as soon as they make sense. */
function Drawing({ mm }: { mm: Record<keyof Sizes, number | null> }) {
  const A = mm.outer && mm.outer >= 60 ? mm.outer : 200, B = mm.hub && mm.hub > 9 && mm.hub < A - 10 ? mm.hub : A * 0.4, deep = (A - B) / 2;
  const C = mm.full != null && mm.full >= 0 && mm.full < deep ? mm.full : deep * 0.14, D = mm.now != null && mm.now >= 0 && mm.now <= deep ? mm.now : Math.max(C, deep * 0.55);
  const k = 150 / A, R = 75;
  const reel = (x: number, depth: number, letter: string, title: string) => <g transform={`translate(${x} 92)`}>
    <circle r={R} className="rim" /><circle r={R - depth * k} className="wound" /><circle r={(B / 2) * k} className="core" />
    <path className="mark" d={`M-6 ${-R}H26M-6 ${-R + depth * k}H26M20 ${-R}V${-R + depth * k}`} /><text x="30" y={-R + (depth * k) / 2 + 5}>{letter}</text>
    <text y="112" textAnchor="middle" className="name">{title}</text>
  </g>;
  return <svg viewBox="0 0 350 212" role="img" aria-label={t('Where to measure: A across the whole reel, B across the core, C from the rim down to the filament on a full spool, D the same on this spool')}>
    {reel(88, C, 'C', t('Full spool'))}{reel(262, D, 'D', t('This spool'))}
    <g transform="translate(88 92)"><path className="mark" d={`M${-(B / 2) * k} 0H${(B / 2) * k}`} /><text y="-5" textAnchor="middle">B</text><path className="mark" d={`M${-R} 84H${R}M${-R} 79V89M${R} 79V89`} /><text x={-R - 2} y="104">A</text></g>
  </svg>;
}
