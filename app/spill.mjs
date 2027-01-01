/** Finds text that runs out of the box that it stands in, or over the text beside it. */
export const spilled = (page) => page.evaluate(() => {
  const bad = new Set(), walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT), range = document.createRange(), seen = new Map();
  const clips = (s) => /hidden|auto|scroll|clip/.test(s.overflowX);
  // A box has an edge or a ground of its own; a cell of a table counts as one too.
  const isBox = (e, s) => e.tagName === 'TD' || e.tagName === 'TH' || s.borderLeftWidth !== '0px' || (s.backgroundColor !== 'rgba(0, 0, 0, 0)' && e.parentElement && s.backgroundColor !== getComputedStyle(e.parentElement).backgroundColor);
  while (walk.nextNode()) {
    const n = walk.currentNode, e = n.parentElement;
    if (!n.data.trim() || !e.checkVisibility() || e.closest('svg,select,.hush,.meter')) continue;
    range.selectNodeContents(n);
    const r = [...range.getClientRects()].filter((x) => x.width > 0);
    if (!r.length) continue;
    const right = Math.max(...r.map((x) => x.right)), left = Math.min(...r.map((x) => x.left)), bottom = Math.max(...r.map((x) => x.bottom));
    // A short word is never cut in two.
    for (const m of n.data.matchAll(/[\p{L}\d]{2,14}/gu)) if (!/[\u3000-\u9fff]/.test(m[0]) && !/[\w/\\.-]{15,}/.test((n.data.slice(0, m.index).match(/\S*$/)[0]) + m[0] + n.data.slice(m.index + m[0].length).match(/^\S*/)[0])) { range.setStart(n, m.index); range.setEnd(n, m.index + m[0].length); const q = [...range.getClientRects()].filter((x) => x.width > 0); if (q.length > 1 && q.at(-1).top > q[0].top + 6) bad.add(`word cut in two: "${m[0]}" in "${n.data.trim().slice(0, 50)}"`); }
    for (let b = e; b && b !== document.body; b = b.parentElement) {
      const s = getComputedStyle(b);
      if (clips(s) && b !== e && !isBox(b, s)) break;
      if (clips(s) && s.textOverflow === 'ellipsis') break;
      if (!isBox(b, s) || s.display === 'inline') { if (clips(s)) break; continue; }
      const f = b.getBoundingClientRect();
      if (right > f.right + 1 || left < f.left - 1 || (bottom > f.bottom + 2 && s.overflowY !== 'auto')) bad.add(`text out of its box: "${n.data.trim().slice(0, 60)}" in ${b.tagName}.${b.className} by ${Math.round(Math.max(right - f.right, f.left - left, bottom - f.bottom))} px`);
      break;
    }
    // Two texts of one row over each other.
    const row = e.closest('button,tr,.row,dl,.log,form,.work,.apart');
    if (row && !clips(getComputedStyle(e))) { const all = seen.get(row) ?? []; for (const [m, q] of all) for (const x of r) for (const y of q) if (Math.min(x.right, y.right) - Math.max(x.left, y.left) > 2 && Math.min(x.bottom, y.bottom) - Math.max(x.top, y.top) > 6) bad.add(`text over text: "${n.data.trim().slice(0, 40)}" and "${m.trim().slice(0, 40)}"`); all.push([n.data, r]); seen.set(row, all); }
  }
  return [...bad];
});
