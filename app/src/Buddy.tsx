import { useEffect, useRef } from 'react';
import type { Printer, Spool } from './api';
import { frame, H, moodOf, STILL, TICK, W, type Paint } from './buddy';
import { tr } from './i18n';
import { contrast, type Palette } from './themes';

const calm = () => matchMedia('(prefers-reduced-motion: reduce)').matches;

/** A small pixel printer that does what the chosen printer does, and says so in a word or two. */
export function Buddy({ p, on, now, colours }: { p: Printer | undefined; /** The spool on it. */ on: Spool | undefined; now: number; colours: Palette }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const { mood, text, tone, part } = moodOf(p, now);
  const wish = on?.color ?? p?.job?.color ?? '';
  // A spool of unknown weight is drawn full.
  const full = on?.balance.left != null && on.nominal > 0 ? on.balance.left / on.nominal : 1;
  // Black filament in a dark window would not be seen.
  const spool = /^#[0-9a-f]{6}$/i.test(wish) && contrast(wish, colours.bg) > 1.6 ? wish : colours.fil;
  const latest = useRef({ part, spool, colours, full });
  latest.current = { part, spool, colours, full };
  useEffect(() => {
    const g = canvas.current?.getContext('2d');
    if (!g) return;
    let t = 0;
    const draw = () => {
      if (document.hidden) return;
      const { part, spool, colours, full } = latest.current;
      const hex = (c: Paint) => (c === 'spool' ? spool : c === 'ink' ? colours.panel : colours[c!]);
      g.clearRect(0, 0, W, H);
      frame(mood, calm() ? STILL[mood] : t++, part, full).forEach((c, i) => { if (c) { g.fillStyle = hex(c); g.fillRect(i % W, Math.floor(i / W), 1, 1); } });
    };
    draw();
    const timer = window.setInterval(draw, TICK);
    return () => clearInterval(timer);
  }, [mood]);
  const word = tr(text), says = p ? `${p.name}: ${word}` : word;
  return <div className="buddy" title={says}><canvas ref={canvas} width={W} height={H} role="img" aria-label={says} data-mood={mood} /><div><h1>printer-buddy</h1><span className={tone}>{word}</span></div></div>;
}
