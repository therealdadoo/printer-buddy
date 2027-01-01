/** Finds text on the page that is hard to read: less than 4.5 to 1, or 3 to 1 for large text (WCAG 2.2, level AA), and edges of fields and buttons below 3 to 1. */
export const hardToRead = (page) => page.evaluate(() => {
  const cv = Object.assign(document.createElement('canvas'), { width: 1, height: 1 }).getContext('2d', { willReadFrequently: true });
  const parsed = new Map();
  const rgba = (c) => { if (!parsed.has(c)) { cv.clearRect(0, 0, 1, 1); cv.fillStyle = c; cv.fillRect(0, 0, 1, 1); const [r, g, b, a] = cv.getImageData(0, 0, 1, 1).data; parsed.set(c, [r, g, b, a / 255]); } return parsed.get(c); };
  const over = (a, b) => [0, 1, 2].map((i) => a[i] * a[3] + b[i] * (1 - a[3])).concat(1);
  const lum = (c) => { const [r, g, b] = c.map((n) => { const v = n / 255; return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  const ratio = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
  const ground = (e) => { const up = []; for (let n = e; n; n = n.parentElement) { const c = rgba(getComputedStyle(n).backgroundColor); up.push(c); if (c[3] === 1) break; } return up.reverse().reduce((b, c) => over(c, b), [255, 255, 255, 1]); };
  const fade = (e) => { let o = 1; for (let n = e; n; n = n.parentElement) o *= +getComputedStyle(n).opacity; return o; };
  const bad = new Set(); let texts = 0;
  const judge = (e, colour, what, size, bold) => { const c = rgba(colour), b = ground(e), need = size >= 24 || (bold && size >= 18.66) ? 3 : 4.5, r = ratio(over([...c.slice(0, 3), c[3] * fade(e)], b), b); texts++; if (r < need) bad.add(`${r.toFixed(2)} "${what.trim().slice(0, 40)}" ${e.tagName}.${e.className?.baseVal ?? e.className}`); };
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) {
    const n = walk.currentNode, e = n.parentElement; if (!n.data.trim() || !e.checkVisibility({ visibilityProperty: true })) continue;
    const s = getComputedStyle(e); if (e.closest("svg") ? s.fill === "none" : e.matches(".lamp i") /* blinks beside its word */) continue;
    judge(e, e.closest('svg') ? s.fill : s.color, n.data, parseFloat(s.fontSize), +s.fontWeight >= 700);
  }
  for (const e of document.querySelectorAll('input,select,button')) {
    if (!e.checkVisibility()) continue; const s = getComputedStyle(e);
    if (e.placeholder && !e.value) judge(e, getComputedStyle(e, '::placeholder').color, e.placeholder, 16);
    if (e.value && e.tagName !== 'BUTTON' && !['color', 'checkbox'].includes(e.type)) judge(e, s.color, e.value, 16);
    if (/\b(box|btn|stop)\b/.test(e.className) && s.borderTopWidth !== '0px') { const r = ratio(rgba(s.borderTopColor), ground(e.parentElement)); if (r < 3) bad.add(`${r.toFixed(2)} edge of ${e.tagName}.${e.className} "${(e.innerText || e.name || '').slice(0, 30)}"`); }
  }
  return { texts, bad: [...bad] };
});
