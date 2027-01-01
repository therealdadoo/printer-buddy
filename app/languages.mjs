// Goes through every page in the given languages. Without `full`, each page is only looked at once, for texts left in English.
import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';

export async function speak({ page, shot, flaws }, only, full) {
  // Every language: complete, in one line at the top, nothing cut off or beyond the edge, and chosen again after a restart.
  await page.setViewportSize({ width: 1280, height: 1050 }); await page.keyboard.press('Escape');
  const names = { de: 'Deutsch', es: 'Español', fr: 'Français', zh: '简体中文', en: 'English' }; let from2 = 'EN';
  for (const [l, name] of Object.entries(names).filter(([l]) => only.includes(l))) {
    const words = l === 'en' ? {} : JSON.parse(readFileSync(`src/lang/${l}.json`, 'utf8'));
    const forms = Object.entries(words).filter(([k, v]) => /[a-z]{3}/.test(k.replace(/\{t\}/g, '')) && v !== k).map(([k]) => k.replace(/[.*+?^$()|[\]\\]/g, '\\$&').replace(/\{\w?\}/g, '.*'));
    await page.locator('.top').getByText(from2, { exact: true }).click(); if (full) await shot(`14-choose-${l}`); await page.getByRole('button', { name, exact: true }).click(); from2 = l.toUpperCase();
    await page.waitForFunction((l) => document.documentElement.lang.startsWith(l) && document.querySelector('nav button'), l);
    // The last ones are the Printers and Maintenance pages of the Klipper printer and of the OctoPrint, and
    // the Maintenance pages of the other two.
    for (const n of [1, 2, 3, 4, 5, 6, '2k', '6k', '2o', '6o', '6p', '6b']) {
      if (['2k', '2o', '6p', '6b'].includes(n)) await page.keyboard.press('ArrowRight');
      await page.keyboard.press(String(n)[0]); if (n === '2k') { await page.keyboard.press('a'); await page.locator('form').first().waitFor(); } await page.waitForTimeout(700);
      const look = () => page.evaluate((forms) => {
        const left = [], own = forms.map((f) => new RegExp(`^${f}$`)), walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
        while (walk.nextNode()) { const e = walk.currentNode.parentElement, x = walk.currentNode.data.trim(); if (x && e.checkVisibility() && !e.closest('[lang]:not(html)') && own.some((r) => r.test(x))) left.push(`English: ${x}`); }
        for (const b of document.querySelectorAll('button,th,dt,h1,h2,h3,h4,.lamp')) if (b.checkVisibility() && b.scrollWidth > b.clientWidth + 1 && getComputedStyle(b).display !== 'inline') left.push(`cut off: ${b.textContent}`);
        if (document.documentElement.scrollWidth > innerWidth) left.push('wider than the window');
        if (innerWidth >= 1100 && document.querySelector('.top').offsetHeight >= 50) left.push('header in two lines');
        return left;
      }, forms);
      if (full) await shot(`14-${l}-${n}`); flaws.push(...(await look()).map((x) => `${l} ${n}: ${x}`));
      if (full) for (const [width, height] of [[1100, 700], [480, 900]]) { await page.setViewportSize({ width, height }); await page.waitForTimeout(60); flaws.push(...(await look()).map((x) => `${l} ${n} at ${width}: ${x}`));  }
      await page.setViewportSize({ width: 1280, height: 1050 });
    }
    for (let n = 0; n < 4; n++) await page.keyboard.press('ArrowLeft');
    await page.keyboard.press('?'); if (full) await shot(`15-help-${l}`); await page.keyboard.press('Escape');
    if (full) { await page.keyboard.press(':'); await page.keyboard.type('report'); await page.keyboard.press('Enter'); await page.locator('dialog textarea').waitFor(); await shot(`16-report-${l}`); await page.keyboard.press('Escape'); }
  }
  await page.reload(); await page.locator('nav button').first().waitFor(); assert.equal(await page.evaluate(() => document.documentElement.lang.slice(0, 2)), only.at(-1));
}
