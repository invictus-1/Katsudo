import { useState } from 'react';
import { api, type ComparePeriod, type DaySummary, type Totals } from '../api';
import { Panel, Segmented } from '../ds/katsudo';
import { bytes, formatDuration, isoDay, parseDay, shiftDay, shortCount, shortDay, todayIso, useData } from '../lib';
import './compare.css';
import { date, hourName, metres, num, percent, t, tn } from '../words';

type PresetId = 'week' | 'month' | 'month-ly' | 'year' | '7' | '30' | 'custom';
const PRESETS: { value: PresetId; label: string }[] = [
  { value: 'week', label: t('This week') },
  { value: 'month', label: t('This month') },
  { value: 'month-ly', label: t('Month vs last year') },
  { value: 'year', label: t('This year') },
  { value: '7', label: t('7 days') },
  { value: '30', label: t('30 days') },
  { value: 'custom', label: t('Custom') },
];
interface Range { from: string; to: string }
interface Pair { a: Range; b: Range; aName: string; bName: string }

const lastDayOf = (y: number, m: number) => new Date(y, m + 1, 0).getDate();
/** The same day of the month in another month, kept inside it (31 Mar → 30 Apr). */
const sameDay = (y: number, m: number, d: number) => isoDay(new Date(y, m, Math.min(d, lastDayOf(y, m))));

/** Periods still running compare "to date": Monday to today against last Monday to the same weekday. */
function presetRanges(id: Exclude<PresetId, 'custom'>): Pair {
  const today = todayIso();
  const now = parseDay(today);
  const [y, m, d] = [now.getFullYear(), now.getMonth(), now.getDate()];
  switch (id) {
    case 'week': {
      const from = shiftDay(today, -((now.getDay() + 6) % 7));
      return { a: { from, to: today }, b: { from: shiftDay(from, -7), to: shiftDay(today, -7) }, aName: t('This week'), bName: t('Last week') };
    }
    case 'month':
      return { a: { from: sameDay(y, m, 1), to: today }, b: { from: sameDay(y, m - 1, 1), to: sameDay(y, m - 1, d) }, aName: t('This month'), bName: t('Last month') };
    case 'month-ly':
      return { a: { from: sameDay(y, m, 1), to: today }, b: { from: sameDay(y - 1, m, 1), to: sameDay(y - 1, m, d) }, aName: t('This month'), bName: t('A year ago') };
    case 'year':
      return { a: { from: `${y}-01-01`, to: today }, b: { from: `${y - 1}-01-01`, to: sameDay(y - 1, m, d) }, aName: String(y), bName: String(y - 1) };
    case '7':
    case '30': {
      const n = Number(id);
      return { a: { from: shiftDay(today, -(n - 1)), to: today }, b: { from: shiftDay(today, -(2 * n - 1)), to: shiftDay(today, -n) }, aName: tn('Last {n} days', n), bName: tn('{n} days before', n) };
    }
  }
}

type MetricKey = 'active_secs' | 'keys' | 'clicks' | 'scrolls' | 'distance_m' | 'download' | 'upload' | 'uptime_ms';
const METRICS: { key: MetricKey; label: string; fmt: (v: number) => string }[] = [
  { key: 'active_secs', label: t('Active time'), fmt: (v) => (v >= 360_000 ? t('{h} h', { h: num(v / 3600) }) : formatDuration(v)) },
  { key: 'keys', label: t('Keys'), fmt: shortCount },
  { key: 'clicks', label: t('Clicks'), fmt: shortCount },
  { key: 'scrolls', label: t('Scrolls'), fmt: shortCount },
  { key: 'distance_m', label: t('Pointer travel'), fmt: metres },
  { key: 'download', label: t('Downloaded'), fmt: (v) => bytes(v).join(' ') },
  { key: 'upload', label: t('Uploaded'), fmt: (v) => bytes(v).join(' ') },
  { key: 'uptime_ms', label: t('Machine on'), fmt: (v) => t('{h} h', { h: num(v / 3_600_000, 1) }) },
];
const CHART_METRICS = [
  { value: 'keys', label: t('Keys') },
  { value: 'active_secs', label: t('Active time') },
  { value: 'clicks', label: t('Clicks') },
];

const change = (a: number, b: number) => (b > 0 ? ((a - b) / b) * 100 : null);
function Delta({ a, b }: { a: number; b: number }) {
  const d = change(a, b);
  if (d === null) return <span className="cmp-delta">{t('new||not there in the period before')}</span>;
  const r = Math.round(d);
  return <span className="cmp-delta">{r === 0 ? `±${percent(0)}` : `${r > 0 ? '▲' : '▼'} ${percent(Math.abs(r) / 100)}`}</span>;
}

function span(r: Range) {
  return r.from === r.to ? shortDay(r.from) : `${shortDay(r.from)} – ${shortDay(r.to)}`;
}

/** Paired bars, A beside B, aligned from each period's first day; long periods are summed by week. */
function DayBars({ a, b, metric }: { a: DaySummary[]; b: DaySummary[]; metric: MetricKey }) {
  const every = Math.max(a.length, b.length) > 62 ? 7 : 1;
  const sum = (days: DaySummary[]) => {
    const out: number[] = [];
    for (let i = 0; i < days.length; i += every) out.push(days.slice(i, i + every).reduce((s, d) => s + d[metric], 0));
    return out;
  };
  const [sa, sb] = [sum(a), sum(b)];
  const n = Math.max(sa.length, sb.length);
  const top = Math.max(1, ...sa, ...sb);
  const fmt = METRICS.find((m) => m.key === metric)!.fmt;
  const label = (i: number) => (every === 7 ? t('wk {n}||week, very short', { n: i + 1 }) : a[i] ? n > 14 ? parseDay(a[i].day).getDate() : date(parseDay(a[i].day), { weekday: 'short' }) : '');
  return (
    <div className="cmp-bars" role="img" aria-label={t('Each day of the first period beside the same day of the second')}>
      {Array.from({ length: n }, (_, i) => (
        <div key={i} className="cmp-bar-group" data-tip={`${label(i)}: ${t('{a} vs {b}', { a: fmt(sa[i] ?? 0), b: fmt(sb[i] ?? 0) })}`}>
          <div className="cmp-bar-pair">
            <span className="cmp-bar is-a" style={{ height: `${((sa[i] ?? 0) / top) * 100}%` }} />
            <span className="cmp-bar is-b" style={{ height: `${((sb[i] ?? 0) / top) * 100}%` }} />
          </div>
          {(n <= 31 || i % Math.ceil(n / 16) === 0) && <span className="cmp-bar-label data-sm">{label(i)}</span>}
        </div>
      ))}
    </div>
  );
}

function Hours({ a, b }: { a: ComparePeriod; b: ComparePeriod }) {
  const per = (p: ComparePeriod) => p.hours.map((k) => k / Math.max(1, p.active_days));
  const [ha, hb] = [per(a), per(b)];
  const top = Math.max(1, ...ha, ...hb);
  return (
    <div className="cmp-hours" role="img" aria-label={t('Keys per hour of the day, per active day, both periods')}>
      {ha.map((v, i) => (
        <div key={i} className="cmp-hour" data-tip={`${i}:00 · ${t('{a} vs {b} keys a day', { a: num(v), b: num(hb[i]) })}`}>
          <span className="cmp-bar is-b" style={{ height: `${(hb[i] / top) * 100}%` }} />
          <span className="cmp-bar is-a" style={{ height: `${(v / top) * 100}%` }} />
        </div>
      ))}
      <div className="cmp-hours-axis data-sm">{[0, 6, 12, 18, 23].map((h) => <span key={h}>{hourName(h)}</span>)}</div>
    </div>
  );
}

function Versus({ a, b, kind, none }: { a: { name: string; secs: number }[]; b: { name: string; secs: number }[]; kind: string; none: string }) {
  const names = [...new Set([...a.slice(0, 12).map((x) => x.name), ...b.slice(0, 6).map((x) => x.name)])];
  const of = (list: typeof a, name: string) => list.find((x) => x.name === name)?.secs ?? 0;
  const rows = names.map((name) => ({ name, a: of(a, name), b: of(b, name) })).sort((x, y) => y.a - x.a || y.b - x.b);
  const top = Math.max(1, ...rows.map((r) => Math.max(r.a, r.b)));
  if (!rows.length) return <p className="muted panel-empty">{none}</p>;
  return (
    <table className="table cmp-table">
      <thead><tr><th className="kt-label">{kind}</th><th className="kt-label cmp-num">A</th><th className="kt-label cmp-num">B</th><th className="kt-label cmp-num">{t('Change')}</th></tr></thead>
      <tbody>
        {rows.map((r) => (
          <tr key={r.name}>
            <td>
              <div className="cmp-name">{r.name}</div>
              <div className="cmp-mini"><span className="is-a" style={{ width: `${(r.a / top) * 100}%` }} /><span className="is-b" style={{ width: `${(r.b / top) * 100}%` }} /></div>
            </td>
            <td className="data-md cmp-num">{r.a ? formatDuration(r.a) : '–'}</td>
            <td className="data-md cmp-num">{r.b ? formatDuration(r.b) : '–'}</td>
            <td className="data-md cmp-num">{!r.a ? <span className="cmp-delta">{t('gone||no longer there')}</span> : <Delta a={r.a} b={r.b} />}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

export function CompareView() {
  const [preset, setPreset] = useState<PresetId>('week');
  const [custom, setCustom] = useState<Pair>(() => ({ ...presetRanges('30'), aName: 'A', bName: 'B' }));
  const [perDay, setPerDay] = useState(false);
  const [chart, setChart] = useState<MetricKey>('keys');
  const pair = preset === 'custom' ? custom : presetRanges(preset);
  const data = useData(() => api.compare(pair.a, pair.b), [pair.a.from, pair.a.to, pair.b.from, pair.b.to]);
  const c = data.data;
  const edit = (side: 'a' | 'b', end: keyof Range, v: string) => v && setCustom({ ...custom, [side]: { ...custom[side], [end]: v } });
  const value = (p: ComparePeriod, k: keyof Totals) => (perDay ? p.totals[k] / Math.max(1, p.active_days) : p.totals[k]);

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1 className="display-lg">{t('Compare')}</h1>
          <p className="text-body">{t('Two stretches of time side by side. Periods still running are compared to the same point in the other.')}</p>
        </div>
        <Segmented label={t('Compare')} options={PRESETS} value={preset} onChange={(v) => setPreset(v as PresetId)} />
      </div>

      <div className="cmp-ranges">
        {(['a', 'b'] as const).map((side) => (
          <div key={side} className={`cmp-range is-${side}`}>
            <span className="cmp-swatch" />
            <div>
              <div className="kt-label">{side.toUpperCase()} · {side === 'a' ? pair.aName : pair.bName}</div>
              {preset === 'custom' ? (
                <div className="cmp-dates">
                  <input type="date" value={pair[side].from} max={pair[side].to} onChange={(e) => edit(side, 'from', e.target.value)} aria-label={t('{period} from', { period: side.toUpperCase() })} />
                  <span>{t('to||from one date to another')}</span>
                  <input type="date" value={pair[side].to} min={pair[side].from} max={todayIso()} onChange={(e) => edit(side, 'to', e.target.value)} aria-label={t('{period} to', { period: side.toUpperCase() })} />
                </div>
              ) : (
                <div className="text-strong">{span(pair[side])}</div>
              )}
              {c && <div className="text-small faint">{tn('{n} active days', c[side].active_days)}</div>}
            </div>
          </div>
        ))}
        <Segmented size="sm" label={t('Show')} value={perDay ? 'day' : 'total'} onChange={(v) => setPerDay(v === 'day')}
          options={[{ value: 'total', label: t('Totals') }, { value: 'day', label: t('Per active day') }]} />
      </div>

      {data.error && <p className="error">{data.error}</p>}
      {c && (
        <>
          <div className="cmp-metrics">
            {METRICS.filter((m) => c.a.totals[m.key] > 0 || c.b.totals[m.key] > 0).map((m) => (
              <div key={m.key} className="kt-stat cmp-metric">
                <div className="kt-label">{m.label}{perDay ? ` · ${t('a day')}` : ''}</div>
                <div className="cmp-metric-a">{m.fmt(value(c.a, m.key))}</div>
                <div className="cmp-metric-b data-sm">{t('vs {b}', { b: m.fmt(value(c.b, m.key)) })}</div>
                <Delta a={value(c.a, m.key)} b={value(c.b, m.key)} />
              </div>
            ))}
            {(c.a.flow_secs > 0 || c.b.flow_secs > 0) && (() => {
              const f = (p: ComparePeriod) => (perDay ? p.flow_secs / Math.max(1, p.active_days) : p.flow_secs);
              return (
                <div className="kt-stat cmp-metric">
                  <div className="kt-label">{t('Time in flow')}{perDay ? ` · ${t('a day')}` : ''}</div>
                  <div className="cmp-metric-a">{METRICS[0].fmt(f(c.a))}</div>
                  <div className="cmp-metric-b data-sm">{t('vs {b}', { b: METRICS[0].fmt(f(c.b)) })}</div>
                  <Delta a={f(c.a)} b={f(c.b)} />
                </div>
              );
            })()}
          </div>

          <Panel title={t('Day by day')} action={<Segmented size="sm" label={t('Metric')} options={CHART_METRICS} value={chart} onChange={(v) => setChart(v as MetricKey)} />}>
            <DayBars a={c.a.days} b={c.b.days} metric={chart} />
          </Panel>

          <div className="split-even">
            <Panel title={t('Hour of day · keys per active day')}><Hours a={c.a} b={c.b} /></Panel>
            <Panel title={t('Sites')} flush><Versus a={c.a.sites} b={c.b.sites} kind={t('Site')} none={t('No sites in either period.')} /></Panel>
          </div>
          <Panel title={t('Apps')} flush><Versus a={c.a.apps} b={c.b.apps} kind={t('App')} none={t('No apps in either period.')} /></Panel>
        </>
      )}
    </div>
  );
}
