import { useRef, useState, type ReactNode } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { open, save } from '@tauri-apps/plugin-dialog';
import { toPng } from 'html-to-image';
import { api, type Wrapped as Year, type WrappedNamed } from '../api';
import { Button, KeyboardHeatmap, Segmented } from '../ds/katsudo';
import { bytes, formatCount, longDay, shortCount, useData } from '../lib';
import { Hanko, NAME } from '../kanji';
import './wrapped.css';
import { date, hourName, key, num, percent, sentenceGap, t, tn, weekdays } from '../words';
import { keyLabel } from '../hands';
import { tx, txn } from '../tx';

const MONTHS = Array.from({ length: 12 }, (_, m) => date(new Date(2024, m, 1), { month: 'long' }));
const WEEKDAYS = weekdays(true);
const keyName = (k: string) => (k === 'meta' ? 'Windows' : keyLabel(k));
const h = (secs: number) => num(secs / 3600);
const pct = (now: number, then: number) => (then > 0 ? Math.round(((now - then) / then) * 100) : null);

function persona(hours: number[]): { title: string; line: string; peak: number } {
  const peak = hours.indexOf(Math.max(...hours));
  if (peak >= 21 || peak < 4) return { title: t('Night owl'), line: t('You came alive after dark.'), peak };
  if (peak < 10) return { title: t('Early bird'), line: t('Most of your typing happened before lunch.'), peak };
  if (peak < 17) return { title: t('Daytime grinder'), line: t('Your busiest hours were the middle of the day.'), peak };
  return { title: t('Evening person'), line: t('Your keyboard peaked as the sun went down.'), peak };
}


function Card({ id, kicker, children, onSave, className }: { id: string; kicker: string; children: ReactNode; onSave: (el: HTMLElement, id: string) => void; className?: string }) {
  const ref = useRef<HTMLDivElement>(null);
  return (
    <div className="wr-slot">
      <article ref={ref} className={`wr-card ${className ?? ''}`} data-card={id} data-title={`Katsudō — ${t('Year in review')}`}>
        <div className="wr-kicker">{kicker}</div>
        {children}
        <div className="wr-brand"><Hanko className="wr-hanko" />Katsudō</div>
      </article>
      <Button size="sm" variant="ghost" className="wr-save" onClick={() => ref.current && onSave(ref.current, id)}>{t('Save image')}</Button>
    </div>
  );
}

function List({ items, hidden, onHide, unit = t('h||hours') }: { items: WrappedNamed[]; hidden: Set<string>; onHide: (name: string) => void; unit?: string }) {
  const shown = items.filter((i) => !hidden.has(i.name));
  const top = Math.max(1, ...shown.map((i) => i.secs));
  return (
    <ol className="wr-list">
      {shown.map((i, n) => (
        <li key={i.name}>
          <span className="wr-rank">{n + 1}</span>
          <span className="wr-name">{i.name}</span>
          <span className="wr-val">{h(i.secs)} {unit}</span>
          <span className="wr-bar" style={{ width: `${(i.secs / top) * 100}%` }} />
          <button className="wr-hide wr-noexport" onClick={() => onHide(i.name)} aria-label={t('Hide {name} from the card', { name: i.name })}>{t('Hide')}</button>
        </li>
      ))}
    </ol>
  );
}

function Cards({ y, hidden, onHide, onSave }: { y: Year; hidden: Set<string>; onHide: (n: string) => void; onSave: (el: HTMLElement, id: string) => void }) {
  const sum = y.totals;
  const topKey = Object.entries(y.keys).sort((a, b) => b[1] - a[1])[0];
  const topLetter = Object.entries(y.keys).filter(([k]) => /^[a-z]$/.test(k)).sort((a, b) => b[1] - a[1])[0];
  const busiestMonth = y.months.reduce((best, m, i) => (m[0] > y.months[best][0] ? i : best), 0);
  const favDay = y.weekdays.indexOf(Math.max(...y.weekdays));
  const who = persona(y.hours);
  const topHour = Math.max(1, ...y.hours);
  const [down, downU] = bytes(sum.download);
  const [up, upU] = bytes(sum.upload);
  const km = sum.distance_m / 1000;
  const apps = y.top_apps.filter((a) => !hidden.has(a.name));
  const p = y.prev;
  return (
    <div className="wr-grid">
      <Card id="cover" kicker={t('Year in review')} onSave={onSave} className="wr-cover">
        <div className="wr-watermark" aria-hidden="true">{NAME}</div>
        <div className="wr-year">{y.year}</div>
        <div className="wr-lede">{t('Your year, counted on your own PC.')}</div>
        <div className="wr-cover-facts">
          <span>{tx('{n} hours||big number', { n: <b>{h(sum.active_secs)}</b> })}</span>
          <span>{tx('{n} keys||big number', { n: <b>{shortCount(sum.keys)}</b> })}</span>
          <span>{txn('{n} days', y.days_tracked, { n: <b>{y.days_tracked}</b> })}</span>
        </div>
      </Card>

      <Card id="time" kicker={t('Time')} onSave={onSave}>
        <div className="wr-big">{h(sum.active_secs)}<small>{t('hours||under a big number')}</small></div>
        <p className="wr-line">{t('active at your PC in {year}: about {n} a day.||after a number of hours', { year: y.year, n: num(sum.active_secs / 3600 / Math.max(1, y.days_tracked), 1) })}</p>
        <dl className="wr-facts">
          {y.longest_day && <div><dt>{t('Longest day')}</dt><dd>{longDay(y.longest_day.day)} · {t('{h} h', { h: num(y.longest_day.value / 3600, 1) })}</dd></div>}
          <div><dt>{t('Longest streak')}</dt><dd>{tn('{n} days in a row', y.streak[0])}</dd></div>
          <div><dt>{t('Busiest month')}</dt><dd>{MONTHS[busiestMonth]}</dd></div>
        </dl>
      </Card>

      {apps.length > 0 && (
        <Card id="apps" kicker={t('Top apps')} onSave={onSave}>
          <div className="wr-headline">{tx('#1 was {app}', { app: <em>{apps[0].name}</em> })}</div>
          <List items={y.top_apps.slice(0, 6)} hidden={hidden} onHide={onHide} />
          {y.top_new_app && !hidden.has(y.top_new_app.name) && (
            <p className="wr-foot">{txn('{n} apps were new this year. The biggest newcomer: {app}, {h} h.', y.new_apps, { app: <b>{y.top_new_app.name}</b>, h: h(y.top_new_app.secs) })}</p>
          )}
        </Card>
      )}

      <Card id="keys" kicker={t('Keys')} onSave={onSave}>
        <div className="wr-big">{shortCount(sum.keys)}<small>{t('keys pressed||under a big number')}</small></div>
        {topKey && <p className="wr-line">{tx(topLetter && topLetter[0] !== topKey[0] ? key('Most pressed: {key} ({n}), top letter {letter}.') : key('Most pressed: {key} ({n}).'), {
          key: <b>{keyName(topKey[0])}</b>, n: shortCount(topKey[1]), letter: <b>{topLetter?.[0].toUpperCase()}</b>,
        })}</p>}
        <p className="wr-line">{tx('About {n} a day.||keys pressed', { n: <b>{formatCount(Math.round(sum.keys / Math.max(1, y.days_tracked)))}</b> })}</p>
        {Object.keys(y.keys).length > 0 && <div className="wr-kb"><KeyboardHeatmap counts={y.keys} layout="compact" label={t('Key presses in {year}', { year: y.year })} /></div>}
        {y.most_keys_day && <p className="wr-foot">{t('Biggest typing day: {day}, {n} keys.', { day: longDay(y.most_keys_day.day), n: formatCount(y.most_keys_day.value) })}</p>}
      </Card>

      <Card id="mouse" kicker={t('Mouse')} onSave={onSave}>
        <div className="wr-big">{shortCount(sum.clicks)}<small>{t('clicks||under a big number')}</small></div>
        <dl className="wr-facts">
          <div><dt>{t('A day')}</dt><dd>{tn('{n} clicks', Math.round(sum.clicks / Math.max(1, y.days_tracked)))}</dd></div>
          {sum.scrolls > 0 && <div><dt>{t('Scrolled')}</dt><dd>{t('{n} notches||of the mouse wheel', { n: shortCount(sum.scrolls) })}</dd></div>}
          {km >= 0.1 && <div><dt>{t('Pointer travel')}</dt><dd>{num(km, km >= 100 ? 0 : 1)} {t('km')}</dd></div>}
          {km >= 4.2 && <div><dt>{t('That\'s||in front of: 3.2 marathons')}</dt><dd>{t('{n} marathons', { n: num(km / 42.195, 1) })}</dd></div>}
        </dl>
      </Card>

      {y.rhythm.secs > 0 && (
        <Card id="rhythm" kicker={t('Rhythm')} onSave={onSave} className="wr-rhythm">
          <div className="wr-big">{num(y.rhythm.secs / 3600, y.rhythm.secs >= 36000 ? 0 : 1)}<small>{t('hours in rhythm games||under a big number')}</small></div>
          <List items={y.rhythm.games.filter((g) => g.secs >= 1800)} hidden={hidden} onHide={onHide} />
          {y.rhythm.sessions > 0 && (
            <dl className="wr-facts">
              <div><dt>{t('Peak')}</dt><dd>{t('{n} keys / s', { n: y.rhythm.peak_kps })}</dd></div>
              <div><dt>{t('Longest stream')}</dt><dd>{t('{s} s', { s: y.rhythm.best_stream })}</dd></div>
              <div><dt>{t('Sessions')}</dt><dd>{y.rhythm.sessions}</dd></div>
            </dl>
          )}
        </Card>
      )}

      {y.top_sites.filter((s) => !hidden.has(s.name)).length > 0 && (
        <Card id="web" kicker={t('On the web')} onSave={onSave}>
          <div className="wr-headline">{t('Where your tabs lived')}</div>
          <List items={y.top_sites} hidden={hidden} onHide={onHide} />
        </Card>
      )}

      <Card id="day" kicker={t('Your day')} onSave={onSave}>
        <div className="wr-headline"><em>{who.title}</em></div>
        <p className="wr-line">{who.line}{sentenceGap}{t('Peak hour: {hour}.', { hour: hourName(who.peak) })}</p>
        <div className="wr-hours" role="img" aria-label={t('Keys per hour of the day')}>
          {y.hours.map((v, i) => <span key={i} className={i === who.peak ? 'is-peak' : ''} style={{ height: `${Math.max(2, (v / topHour) * 100)}%` }} />)}
        </div>
        <div className="wr-hours-axis">{[0, 6, 12, 18, 23].map((hr) => <span key={hr}>{hourName(hr)}</span>)}</div>
        <p className="wr-foot">{tx('Favourite day of the week: {day}.', { day: <b>{WEEKDAYS[favDay]}</b> })}</p>
      </Card>

      {sum.download + sum.upload > 0 && (
        <Card id="network" kicker={t('Network')} onSave={onSave}>
          <div className="wr-big">{down}<small>{t('{unit} downloaded||after a number: 120 GB downloaded', { unit: downU })}</small></div>
          <p className="wr-line">{t('and {size} sent the other way.', { size: `${up} ${upU}` })}</p>
          <dl className="wr-facts">
            <div><dt>{t('Machine on')}</dt><dd>{t('{n} hours||big number', { n: h(sum.uptime_ms / 1000) })}</dd></div>
          </dl>
        </Card>
      )}

      {p && (
        <Card id="versus" kicker={t('{a} vs {b}', { a: y.year, b: y.year - 1 })} onSave={onSave}>
          <div className="wr-headline">{t('Compared with last year')}</div>
          <p className="wr-line">{t('Per active day, so a short year compares fairly.')}</p>
          <dl className="wr-versus">
            {([[t('Keys'), sum.keys, p.keys], [t('Clicks'), sum.clicks, p.clicks], [t('Hours'), sum.active_secs, p.active_secs], [t('Pointer travel'), sum.distance_m, p.distance_m]] as const)
              .filter(([, now, then]) => now > 0 && then > 0).map(([label, now, then]) => {
              const d = pct(now / Math.max(1, y.days_tracked), then / Math.max(1, y.prev_days));
              return (
                <div key={label}>
                  <dt>{label}</dt>
                  <dd className={d !== null && d >= 0 ? 'is-up' : 'is-down'}>{d === null ? '–' : `${d > 0 ? '+' : ''}${percent(d / 100)}`}</dd>
                </div>
              );
            })}
          </dl>
          {y.prev_days < 120 && <p className="wr-foot">{tn('{year} only has {n} days of data.', y.prev_days, { year: y.year - 1 })}</p>}
        </Card>
      )}
    </div>
  );
}

export function WrappedView() {
  const [year, setYear] = useState<number | null>(null);
  const data = useData(() => api.wrapped(year), [year]);
  const [hidden, setHidden] = useState<Set<string>>(new Set());
  const [note, setNote] = useState('');
  const y = data.data;

  const render = (el: HTMLElement) =>
    toPng(el, { pixelRatio: 1080 / el.offsetWidth, cacheBust: true, filter: (n) => !(n instanceof HTMLElement && n.classList.contains('wr-noexport')) });
  const write = async (path: string, el: HTMLElement) => {
    const url = await render(el);
    await invoke('save_png', { path, data: url.slice(url.indexOf(',') + 1) });
  };
  const saveOne = async (el: HTMLElement, id: string) => {
    if (!y) return;
    try {
      const path = await save({ defaultPath: `katsudo-${y.year}-${id}.png`, filters: [{ name: t('PNG image'), extensions: ['png'] }] });
      if (!path) return;
      await write(path, el);
      setNote(t('Saved {file}', { file: path }));
    } catch (e) {
      setNote(String(e));
    }
  };
  const saveAll = async () => {
    if (!y) return;
    const cards = [...document.querySelectorAll<HTMLElement>('.wr-card')];
    try {
      const dir = await open({ directory: true, title: t('Save every card into…') });
      if (typeof dir !== 'string') return;
      for (const [i, el] of cards.entries()) {
        setNote(t('Saving {a} of {b}…', { a: i + 1, b: cards.length }));
        await write(`${dir}\\katsudo-${y.year}-${String(i + 1).padStart(2, '0')}-${el.dataset.card}.png`, el);
      }
      setNote(tn('Saved {n} images to {folder}', cards.length, { folder: dir }));
    } catch (e) {
      setNote(String(e));
    }
  };

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1 className="display-lg">{t('Year in review')}</h1>
          <p className="text-body">{t('Your year in cards, worked out on this PC. Save any of them as an image to share; hide anything you\'d rather not.')}</p>
        </div>
        <div className="row">
          {y && y.years.length > 1 && (
            <Segmented label={t('Year')} options={y.years.slice(0, 8).map((v) => ({ value: String(v), label: String(v) }))} value={String(y.year)}
              onChange={(v) => setYear(Number(v))} />
          )}
          <Button variant="primary" onClick={saveAll} disabled={!y}>{t('Save all as images')}</Button>
        </div>
      </div>
      {data.error && <p className="error">{data.error}</p>}
      {(note || hidden.size > 0) && (
        <p className="text-small faint wr-note">
          {note}
          {hidden.size > 0 && <> {note && '· '}{tn('{n} hidden from the cards', hidden.size)} · <button className="pal-link" onClick={() => setHidden(new Set())}>{t('show them again')}</button></>}
        </p>
      )}
      {!y && !data.error && <p className="muted">{t('Counting your year… the first time takes a few seconds.')}</p>}
      {y && <Cards y={y} hidden={hidden} onHide={(n) => setHidden(new Set(hidden).add(n))} onSave={saveOne} />}
    </div>
  );
}
