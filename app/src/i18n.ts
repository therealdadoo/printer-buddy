/** The languages of the interface. The English text is the key: a text that is not in a dictionary is shown in English.
    A new language is one file in `lang/`, one line here, and one in crates/core/src/lang.rs. */
export const LANGUAGES = { en: 'English', de: 'Deutsch', es: 'Español', fr: 'Français', zh: '简体中文' } as const;
export type Language = keyof typeof LANGUAGES;
const isLanguage = (s: unknown): s is Language => typeof s === 'string' && s in LANGUAGES;

/** Loaded once, before anything is drawn. Another choice loads the page again. */
export let language: Language = 'en';
/** Dates and times: the user's own habits where they fit the language. */
export let locale: string | undefined;
let words: Record<string, string> = {};
/** Texts with gaps, by their beginning, so that a line of the log is compared with a few of them only. */
let forms: { re: RegExp; to: string; own: boolean[]; head: string }[] = [];
const kept = new Map<string, string>();

const fromWindows = (): Language => navigator.languages.map((l) => l.split('-')[0]).find(isLanguage) ?? 'en';
const files = import.meta.glob<Record<string, string>>('./lang/*.json', { import: 'default' });

export async function speak(wish: string | null) {
  language = isLanguage(wish) ? wish : fromWindows();
  locale = navigator.languages.find((l) => l.split('-')[0] === language) ?? (language === 'zh' ? 'zh-CN' : language);
  document.documentElement.lang = language === 'zh' ? 'zh-Hans' : language;
  words = language === 'en' ? {} : await files[`./lang/${language}.json`]();
  forms = Object.entries(words).filter(([k]) => /\{\w?\}/.test(k)).map(([k, to]) => {
    const own: boolean[] = [];
    const re = k.replace(/[.*+?^$()|[\]\\]/g, '\\$&').replace(/\{(\w?)\}/g, (_, w) => { own.push(w === 't'); return '([^]*?)'; });
    return { re: new RegExp(`^${re}$`), to, own, head: k.slice(0, k.indexOf('{')) };
  }).sort((a, b) => b.re.source.replace(/\(\[\^\]\*\?\)/g, '').length - a.re.source.replace(/\(\[\^\]\*\?\)/g, '').length);
  kept.clear();
}

/** Puts the values into the gaps: `{}` takes the next one, `{2}` the second. */
function fill(text: string, values: unknown[]): string {
  let n = 0;
  return text.replace(/\{(\w?)\}/g, (_, w: string) => { const v = values[/\d/.test(w) ? +w - 1 : n++]; return v == null || v === false ? '' : String(v); });
}

/** A text of the interface in the user's language. */
export const t = (text: string, ...values: unknown[]): string => (values.length ? fill(words[text] ?? text, values) : words[text] ?? text);

/** A text that the counting part wrote, such as a line of the log or an error. It comes whole and in English, so its form is looked up.
    `{t}` in a form stands for a word that is translated too, `{}` for a name or a number. */
export function tr(text: string): string {
  if (language === 'en' || !text) return text;
  const known = words[text] ?? kept.get(text);
  if (known != null) return known;
  let out = text;
  for (const f of forms) {
    if (!text.startsWith(f.head)) continue;
    const m = f.re.exec(text);
    if (m) { out = fill(f.to, m.slice(1).map((v, i) => (f.own[i] ? tr(v) : v))); break; }
  }
  if (kept.size > 5000) kept.clear();
  kept.set(text, out);
  return out;
}

/** Shows the whole app in another language. */
export const reload = () => window.location.reload();
