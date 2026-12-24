import { shiftDay, todayIso } from '../lib';
import { t } from '../words';

export type RangeId = 'day' | 'week' | 'month' | 'year' | 'all';
export const RANGE_OPTIONS = [
  { value: 'day', label: t('Day'), name: t('day||what is shown: Keys · day') },
  { value: 'week', label: t('Week'), name: t('week||what is shown: Keys · week') },
  { value: 'month', label: t('Month'), name: t('month||what is shown: Keys · month') },
  { value: 'year', label: t('Year'), name: t('year||what is shown: Keys · year') },
  { value: 'all', label: t('All||every day there is'), name: t('all||what is shown: Keys · all') },
];

/** The range the way a panel's title says it. */
export const rangeName = (id: RangeId) => RANGE_OPTIONS.find((r) => r.value === id)!.name;

/** Inclusive [from, to] ending today. */
export function rangeDays(id: RangeId, firstDay: string | null): [string, string] {
  const to = todayIso();
  const back = { day: 0, week: 6, month: 29, year: 364, all: 0 }[id];
  const from = id === 'all' ? firstDay ?? to : shiftDay(to, -back);
  return [from, to];
}
