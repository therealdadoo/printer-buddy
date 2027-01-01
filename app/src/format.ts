import { locale, t } from './i18n';
export const grams = (g: number | null | undefined, digits = 0) => (g == null ? t('unknown') : `${g.toFixed(digits)} g`);
export const degrees = (v: number | null) => (v == null ? t('no data') : `${Math.round(v)} °C`);
export function span(s: number | null | undefined): string {
  if (s == null) return t('unknown');
  const m = Math.max(0, Math.round(s / 60));
  return m >= 60 ? (m % 60 ? t('{} h {} min', Math.floor(m / 60), m % 60) : t('{} h', m / 60)) : t('{} min', m);
}
const clock = new Intl.DateTimeFormat(locale, { hour: '2-digit', minute: '2-digit' });
const seconds = new Intl.DateTimeFormat(locale, { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false });
const day = new Intl.DateTimeFormat(locale, { month: 'short', day: 'numeric' });
const daysBetween = (a: number, b: number) => Math.round((new Date(b).setHours(0, 0, 0, 0) - new Date(a).setHours(0, 0, 0, 0)) / 86_400_000);
const weekday = new Intl.DateTimeFormat(locale, { weekday: 'long', month: 'long', day: 'numeric' });
/** "Today, Wednesday, December 30" */
export const dayName = (at: number, today: boolean) => (today ? t('Today, {}', weekday.format(at)) : weekday.format(at));
export const time = (at: number) => seconds.format(at);
export const when = (at: number) => `${day.format(at)} ${clock.format(at)}`;
const old = new Intl.DateTimeFormat(locale, { year: 'numeric', month: 'short', day: 'numeric' });
/** With the year, if it is not this one. */
export const stamp = (at: number) => (new Date(at).getFullYear() === new Date().getFullYear() ? when(at) : `${old.format(at)} ${clock.format(at)}`);
export const hour = (at: number) => clock.format(at);
export const date = (at: number) => day.format(at);
/** "14:05", "02:10 tomorrow" or "Jan 3 02:10". */
export function until(at: number, now: number): string {
  const d = daysBetween(now, at);
  return d === 0 ? clock.format(at) : d === 1 ? t('{} tomorrow', clock.format(at)) : when(at);
}
/** "14:05" for today, "yesterday" or "Jan 3". */
export function recent(at: number, now: number): string {
  const d = daysBetween(at, now);
  return d === 0 ? clock.format(at) : d === 1 ? t('yesterday') : date(at);
}
export const countDays = (n: number) => (n === 1 ? t('1 day') : t('{} days', n));
export const signed = (g: number) => `${g < 0 ? '−' : '+'}${Math.abs(g).toFixed(1)}`;
