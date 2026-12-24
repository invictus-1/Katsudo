import { useEffect, useState } from 'react';
import { api, type DayView } from '../api';
import { Button, KeyboardHeatmap, Panel, StatTile, UsageList } from '../ds/katsudo';
import { bytes, formatCount, formatDuration, dayOnly, todayIso, useData, weekdayName } from '../lib';
import { bucketMax, useLive } from '../live';
import { Hero } from '../themes/Hero';
import type { ThemeId } from '../themes/themes';
import { DayTimeline } from './DayTimeline';
import { GoalsToday } from './Goals';
import { openReceipt } from './Receipt';
import { HourBars } from './Widgets';
import { locale, num, t, tn } from '../words';

/** How long the PC has been on: "2d 4h", "3h 12m". */
function onFor(secs: number) {
  const d = Math.floor(secs / 86400);
  const h = Math.floor((secs % 86400) / 3600);
  const m = Math.floor((secs % 3600) / 60);
  return d ? t('{d}d {h}h||days and hours, short', { d, h }) : t('{h}h {m}m', { h, m: String(m).padStart(2, '0') });
}

export function Today({ theme, bootedAt }: { theme: ThemeId; bootedAt: number | null }) {
  const day = todayIso();
  const { data, error } = useData(() => api.day(day), [day], 10000);
  const keys = useData(() => api.keys(day, day), [day], 15000);
  if (error) return <div className="page"><p className="error">{error}</p></div>;
  if (!data) return <Opening />;
  return <TodayBody data={data} theme={theme} keys={keys.data} bootedAt={bootedAt} />;
}

/** A slow start shouldn't look like an empty day: after a short wait, a quiet line says today is still opening. */
function Opening() {
  const [late, setLate] = useState(false);
  useEffect(() => {
    const wait = window.setTimeout(() => setLate(true), 700);
    return () => window.clearTimeout(wait);
  }, []);
  return <div className="page">{late && <p className="text-body muted" role="status">{t('Opening today…')}</p>}</div>;
}

function TodayBody({ data, theme, keys, bootedAt }: { data: DayView; theme: ThemeId; keys: Record<string, number> | null; bootedAt: number | null }) {
  const { live, history } = useLive();
  const sum = data.totals;
  // Live counters are exact (stored + not yet stored); the day view refreshes every 10 s.
  const keysNow = live?.keys_today ?? sum.keys;
  const clicksNow = live?.clicks_today ?? sum.clicks;
  const series = (f: (d: DayView['week'][number]) => number) => data.week.map(f);
  const empty = !sum.active_secs && !keysNow && !data.apps_lane.length;
  const [down, downUnit] = bytes(sum.download);
  const weekday = weekdayName(data.day);

  return (
    <div className="page">
      <Hero
        theme={theme}
        weekday={weekday}
        date={dayOnly(data.day)}
        hourly={data.hourly.map((h) => h.keys)}
        kps={live?.kps ?? 0}
        peak={live?.peak_kps ?? 0}
        keysToday={keysNow}
      />
      {/* No deltas: a day in progress against whole past days would always read as "down". */}
      <div className="tiles">
        <StatTile label={t('Active time')} icon="clock" tone="amber" value={formatDuration(sum.active_secs)} data={series((d) => d.active_secs)} />
        {/* Shown instead of the header's readout when the window is too narrow for both it and the art. */}
        <div className="kps-tile">
          <StatTile label={t('Keys / sec · peak {n}', { n: live?.peak_kps ?? 0 })} icon="keyboard" tone="cyan" value={String(live?.kps ?? 0)} unit={t('live')}
            data={bucketMax(history, 5).slice(-24)} />
        </div>
        <StatTile label={t('Keystrokes')} icon="keyboard" tone="cyan" value={formatCount(keysNow)} data={series((d) => d.keys)} />
        <StatTile label={t('Clicks')} icon="mouse" tone="rose" value={formatCount(clicksNow)} data={series((d) => d.clicks)} />
        <StatTile label={t('Downloaded')} icon="network" tone="lime" value={down} unit={downUnit} data={series((d) => d.download)} />
        <StatTile label={data.flow.now ? `${t('In flow')} · ${data.flow.now.label}` : `${t('Flow')}${data.flow.sessions.length ? ` · ${tn('{n} sessions', data.flow.sessions.length)}` : ''}`}
          icon="star" tone="lime" value={formatDuration(data.flow.week[6] ?? 0)} data={data.flow.week}
          unit={data.flow.now ? t('now {time}', { time: formatDuration(data.flow.now.end - data.flow.now.start) }) : undefined} />
        {/* Today's hours as before; the label adds how long Windows has been on since it last started. */}
        <div className="uptime-tile" data-hint={bootedAt ? t('Windows last started {when}. With Fast Startup on, Shut down keeps counting; Restart starts it again.', { when: new Date(bootedAt * 1000).toLocaleString(locale, { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' }) }) : undefined}>
          <StatTile label={bootedAt ? `${t('Uptime')} · ${t('PC on {time}', { time: onFor(Date.now() / 1000 - bootedAt) })}` : t('Uptime')} icon="clock" tone="sky"
            value={num(sum.uptime_ms / 3_600_000, 1)} unit={t('h||hours')} data={series((d) => d.uptime_ms)} />
        </div>
      </div>
      <GoalsToday day={data.day} />
      {empty ? (
        <Panel>
          <div className="empty">
            <h2 className="display-md">{t('Nothing tracked yet today.')}</h2>
            <p className="text-body">{t('Katsudō starts counting when you do. Bring your history in from ManicTime or WhatPulse under Import.')}</p>
          </div>
        </Panel>
      ) : (
        <div className="split">
          <div className="stack">
            <Panel title={t('Timeline · today')} action={<Button size="sm" variant="ghost" icon="export" onClick={() => openReceipt(data.day)}>{t('Receipt')}</Button>}>
              <DayTimeline data={data} live />
            </Panel>
            <Panel title={t('Hour by hour')} action={<div className="legend text-small"><span className="k">{t('Keys')}</span><span className="c">{t('Clicks')}</span></div>}>
              <HourBars hourly={data.hourly} live />
            </Panel>
          </div>
          <div className="stack">
            <Panel title={t('Applications · today')} flush>
              <UsageList
                items={data.apps.slice(0, 8).map((a, i) => ({
                  name: a.name,
                  seconds: a.seconds,
                  meta: a.keys || a.clicks ? t('{keys} keys · {clicks} clicks', { keys: formatCount(a.keys), clicks: formatCount(a.clicks) }) : undefined,
                  tone: (['amber', 'cyan', 'rose', 'lime', 'sky'] as const)[i] ?? 'sky',
                }))}
              />
            </Panel>
            <Panel title={t('Keyboard · today')}>
              {keys && Object.keys(keys).length ? (
                <KeyboardHeatmap counts={keys} label={t('Key presses today')} />
              ) : (
                <p className="muted">{t('No key presses yet today.')}</p>
              )}
            </Panel>
          </div>
        </div>
      )}
    </div>
  );
}
