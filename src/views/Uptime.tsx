import type { ReactNode } from 'react';
import { api, type Run, type Streak } from '../api';
import { CalendarHeatmap, Panel, StatTile, UsageList } from '../ds/katsudo';
import { dateTime, onFor, shiftDay, shortDay, todayIso, useData, weekdayMon0 } from '../lib';
import { num, t } from '../words';

/** How it came to be on. Nothing if Windows didn't say. */
const start = (kind: number | null) =>
  kind === 0 ? t('Full start') : kind === 1 ? t('Fast Startup') : kind === 2 ? t('Out of hibernation') : null;

const span = (r: Run) => (r.end === null ? t('since {when}', { when: dateTime(r.start) }) : `${dateTime(r.start)} – ${dateTime(r.end)}`);
const days = (s: Streak) => (s.from && s.to ? (s.from === s.to ? shortDay(s.from) : `${shortDay(s.from)} – ${shortDay(s.to)}`) : undefined);

/** The calendar's colours go by the square root, for counts with a few huge days. Squared, each of the four is six hours. */
const DAY = 86_400_000;

function Tile({ hint, children }: { hint?: string; children: ReactNode }) {
  return <div className="uptime-tile" data-hint={hint}>{children}</div>;
}

export function Uptime() {
  const { data, error } = useData(api.uptime, [], 60000);
  const yearTo = todayIso();
  const yearFrom = shiftDay(yearTo, -363);
  const year = useData(() => api.days(yearFrom, yearTo), [yearFrom, yearTo]);
  const runs = data?.runs.slice(0, 20) ?? [];
  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1 className="display-lg">{t('Uptime')}</h1>
          <p className="text-body">{t('How long this PC stays on, and how many days in a row you use it.')}</p>
        </div>
      </div>
      {error && <p className="error">{error}</p>}
      {data && (
        <>
          <div className="tiles">
            <Tile hint={data.now ? span(data.now) : undefined}>
              <StatTile label={t('On now')} icon="power" tone="sky" value={data.now ? onFor(data.now.on_secs) : '–'} />
            </Tile>
            <Tile hint={data.longest ? span(data.longest) : undefined}>
              <StatTile label={t('Longest uptime')} icon="clock" tone="amber" value={data.longest ? onFor(data.longest.on_secs) : '–'} />
            </Tile>
            <Tile hint={data.shortest ? span(data.shortest) : undefined}>
              <StatTile label={t('Shortest uptime')} icon="clock" tone="cyan" value={data.shortest ? onFor(data.shortest.on_secs) : '–'} />
            </Tile>
            <Tile hint={days(data.streak)}>
              <StatTile label={t('Days in a row')} icon="calendar" tone="lime" value={num(data.streak.days)} />
            </Tile>
            <Tile hint={days(data.best)}>
              <StatTile label={t('Most days in a row')} icon="star" tone="rose" value={num(data.best.days)} />
            </Tile>
          </div>
          {data.spread && (
            <p className="tiles-note">{t('Days from your WhatPulse account are partly a guess: what it counted between two pulses is spread over the days between them.')}</p>
          )}
          <div className="split">
            <Panel title={`${t('Last 52 weeks')} · ${t('hours on per day')}`}>
              {year.data && (
                <div className="scroll-x">
                  <CalendarHeatmap values={year.data.map((d) => d.uptime_ms ** 2)} max={DAY ** 2} startWeekday={weekdayMon0(yearFrom)}
                    format={(v) => t('{h} h on||the PC was on', { h: num(Math.sqrt(v) / 3_600_000, 1) })} />
                </div>
              )}
              <p className="text-small faint kb-top">
                {t('Shutting down, restarting and hibernating end an uptime, with Fast Startup too. Sleep doesn\'t end it, but isn\'t counted.')}{' '}
                {t('What happened before Katsudō kept this comes from Windows\' own log, which goes back a few weeks.')}
              </p>
            </Panel>
            <Panel title={t('Latest starts')} flush>
              {runs.length ? (
                <UsageList items={runs.map((r) => ({
                  name: dateTime(r.start),
                  icon: 'power',
                  seconds: r.on_secs,
                  value: onFor(r.on_secs),
                  meta: [start(r.kind), r.end === null ? t('on now') : null, r.asleep_secs >= 60 ? t('asleep for {time}', { time: onFor(r.asleep_secs) }) : null].filter(Boolean).join(' · ') || undefined,
                  tone: r.end === null ? 'sky' : 'lime',
                }))} />
              ) : (
                <p className="muted panel-empty">{t('Nothing known yet.')}</p>
              )}
            </Panel>
          </div>
        </>
      )}
    </div>
  );
}
