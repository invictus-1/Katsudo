// What the pages say, in the language Katsudō speaks. The English text is the key; the rest is in `lang/`, and a
// text without a translation stays English. `scripts/words.test.mjs` finds every key and checks them all.
//
// In a key, `{name}` is a place to fill, and what follows `||` is a hint for translators that nobody sees.
// Never build a text from pieces: other languages put them in another order.
//
// `loadWords` comes before any other module of a page is loaded, so constants may hold texts too.

export type Values = Record<string, string | number>;
type Table = Record<string, string | string[]>;
export interface Words { lang: string; table: Table; en: Table }

export let lang = 'en';
let table: Table = {};
/** English's two forms for the texts that count something. */
let en: Table = {};

/** For dates and numbers: Windows' own kind of the language (en-GB, de-AT) if that is what's spoken. */
export let locale = 'en-US';
/** Between the names of a list, and between two sentences. */
export let [listGap, sentenceGap] = [', ', ' '];

export function useWords(w: Words) {
  ({ lang, table, en } = w);
  const own = typeof navigator === 'undefined' ? '' : navigator.language;
  locale = own.split('-')[0] === lang ? own : lang === 'en' ? 'en-US' : lang === 'zh' ? 'zh-CN' : lang;
  [listGap, sentenceGap] = lang === 'zh' || lang === 'ja' ? ['、', ''] : [', ', ' '];
  if (typeof document !== 'undefined') document.documentElement.lang = lang === 'zh' ? 'zh-CN' : lang;
}

/** Gets the words from Katsudō, which come ready to use. If that fails the page is in English, which is better than none. */
export async function loadWords(get: () => Promise<Words>) {
  try {
    useWords(await get());
  } catch { /* English */ }
}

const plain = (key: string) => key.split('||')[0];
/** What is put in is never looked at again: an app may be called "{n}". */
const put = (text: string, values?: Values) => (values ? text.replace(/\{(\w+)\}/g, (all, name) => (name in values ? String(values[name]) : all)) : text);

function form(n: number): number {
  switch (lang) {
    case 'zh': case 'ja': case 'ko': return 0;
    case 'ru': {
      if (!Number.isInteger(n)) return 1;
      const [ten, hundred] = [n % 10, n % 100];
      return ten === 1 && hundred !== 11 ? 0 : ten >= 2 && ten <= 4 && (hundred < 12 || hundred > 14) ? 1 : 2;
    }
    default: return n === 1 ? 0 : 1;
  }
}

function text(key: string): string {
  const own = lang === 'en' ? undefined : table[key];
  return typeof own === 'string' ? own : plain(key);
}

/** A text, its places filled. */
export function t(key: string, values?: Values): string {
  return put(text(key), values);
}

/** The text for a number of things. `{n}` is the number, the way the language writes it. */
export function counted(key: string, n: number): string {
  const forms = lang === 'en' ? en[key] : table[key] ?? en[key];
  return Array.isArray(forms) ? forms[Math.min(form(n), forms.length - 1)] : text(key);
}
export function tn(key: string, n: number, values?: Values): string {
  return put(counted(key, n), { n: num(n), ...values });
}

/** Marks a text that is translated where it's shown, so the list of all of them has it. */
export const key = (k: string) => k;

/** Whether there is such a text: some of what is shown comes from the data, saved in English. */
export const known = (k: string) => lang === 'en' || k in table;

// ---- numbers and dates --------------------------------------------------------------

const made = new Map<string, Intl.NumberFormat>();
function format(options: Intl.NumberFormatOptions): Intl.NumberFormat {
  const id = locale + JSON.stringify(options);
  let f = made.get(id);
  if (!f) made.set(id, (f = new Intl.NumberFormat(locale, options)));
  return f;
}
/** 12,345 or 12.345; `digits` after the point if given. */
export const num = (n: number, digits = 0) => format({ minimumFractionDigits: digits, maximumFractionDigits: digits }).format(n);
/** 0.42 → "42%" or "42 %". */
export const percent = (part: number) => format({ style: 'percent', maximumFractionDigits: 0 }).format(part);
/** Above ten thousand in the language's short way: 1.2M, 1,2 Mio., 120万. */
export function shortNum(n: number): string {
  if (n < 1e4) return num(Math.round(n));
  if (lang !== 'en') return format({ notation: 'compact', maximumFractionDigits: 1 }).format(n);
  const [by, unit] = n >= 1e9 ? [1e9, 'B'] : n >= 1e6 ? [1e6, 'M'] : [1e3, 'K'];
  return (n / by).toFixed(1) + unit;
}
export const date = (d: Date, options: Intl.DateTimeFormatOptions) => d.toLocaleDateString(locale, options);
export const time = (d: Date) => d.toLocaleTimeString(locale, { hour: '2-digit', minute: '2-digit' });
/** "Mon" to "Sun". `long`: whole names. */
export const weekdays = (long = false) => Array.from({ length: 7 }, (_, i) => date(new Date(2024, 0, 1 + i), { weekday: long ? 'long' : 'short' }));

/** An hour of the day on a scale: "9 PM", "21 Uhr", "21時". */
export const hourName = (h: number) => (lang === 'en' ? `${h % 12 || 12} ${h < 12 ? 'AM' : 'PM'}` : t('{h}:00||an hour of the day, 0 to 23', { h }));
/** How far the pointer went. */
export const metres = (m: number, digits = 1) => (m >= 1000 ? `${num(m / 1000, digits)} ${t('km')}` : `${num(m)} ${t('m||metres')}`);

/** A length of time, short: "3h 05m", "5m", "12s". */
export function duration(seconds: number): string {
  const sec = Math.max(0, Math.round(seconds || 0));
  const [h, m, s] = [Math.floor(sec / 3600), Math.floor((sec % 3600) / 60), sec % 60];
  if (h) return t('{h}h {m}m', { h, m: String(m).padStart(2, '0') });
  return m ? t('{m}m', { m }) : t('{s}s', { s });
}
/** A chosen length in minutes: "45 min", "2 h", "1 h 30 min". */
export function span(minutes: number): string {
  const [h, m] = [Math.floor(minutes / 60), minutes % 60];
  return h ? (m ? t('{h} h {m} min', { h, m }) : t('{h} h', { h })) : t('{m} min', { m });
}

/** What Settings offers, each by its own name. */
export const LANGUAGES = [
  ['en', 'English'], ['de', 'Deutsch'], ['es', 'Español'], ['ru', 'Русский'], ['zh', '简体中文'], ['ja', '日本語'], ['ko', '한국어'],
] as const;
