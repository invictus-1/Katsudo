// What an import found is kept in the database in English, whatever language Katsudō speaks, so it means the same
// when that changes. Here it is said in the language of now.
import type { ImportProgress, Stat } from './api';
import { bytesText } from './lib';
import { lang, num, shortNum, t } from './words';

const BY: Record<string, number> = { K: 1e3, M: 1e6, B: 1e9, KB: 1e3, MB: 1e6, GB: 1e9, TB: 1e12 };
const plainNum = (s: string) => Number(s.replace(/,/g, ''));

/** "1,234", "1.2M", "3.4 GB", "120 h", "3 of 5" and the like, as the import writes them. */
function shownValue(v: string): string {
  if (lang === 'en') return v;
  let m = /^-?[\d,]+$/.exec(v);
  if (m) return num(plainNum(v));
  m = /^([\d.]+)([KMB])$/.exec(v);
  if (m) return shortNum(Number(m[1]) * BY[m[2]]);
  m = /^([\d.]+) ([KMGT]B)$/.exec(v);
  if (m) return bytesText(Number(m[1]) * BY[m[2]]);
  m = /^([\d,]+) h$/.exec(v);
  if (m) return t('{h} h', { h: num(plainNum(m[1])) });
  m = /^([\d,]+) of ([\d,]+)$/.exec(v);
  if (m) return t('{a} of {b}', { a: num(plainNum(m[1])), b: num(plainNum(m[2])) });
  m = /^([\d,]+) \((\S+) keys\)$/.exec(v);
  if (m) return t('{days} ({keys} keys)||days, and how many keys they had', { days: num(plainNum(m[1])), keys: shownValue(m[2]) });
  m = /^(\S+) keys \(all-time only\)$/.exec(v);
  return m ? t('{keys} keys (all-time only)', { keys: shownValue(m[1]) }) : v;
}
export const shownStat = (s: Stat): Stat => ({ label: t(s.label), value: shownValue(s.value) });
/** In a row of them: "1,234 days", or "Tage: 1.234" where a noun can't follow a number just like that. */
export const statLine = (s: Stat) => (lang === 'en' ? `${s.value} ${s.label.toLowerCase()}` : t('{label}: {value}', { ...shownStat(s) }));

/** Where an import is. Katsudō says the step already in the right language. */
export const progressText = (p: ImportProgress | null) => (!p ? t('Starting')
  : p.total > 10 ? `${p.phase} · ${t('{a} of {b}', { a: num(p.done), b: num(p.total) })}` : p.phase);

const KINDS: Record<string, string> = {
  nightly: t('daily||kind of backup'), manual: t('by hand||kind of backup'), 'pre-import': t('before an import||kind of backup'),
  'pre-restore': t('before a restore||kind of backup'), 'pre-sync': t('before a sync||kind of backup'),
  synced: t('synced||kind of backup'), 'synced-again': t('synced||kind of backup'),
};
export const backupKind = (kind: string) => (lang === 'en' ? kind : KINDS[kind] ?? kind);
