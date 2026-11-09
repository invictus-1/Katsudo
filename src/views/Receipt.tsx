import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { toPng } from 'html-to-image';
import { save } from '@tauri-apps/plugin-dialog';
import { invoke } from '@tauri-apps/api/core';
import { api, type DaySummary, type DayView, type FlowReport, type FlowSession, type RangeView, type Tag, type TagReport } from '../api';
import { Button, Segmented } from '../ds/katsudo';
import { longestStretch, parseDay, shiftDay, todayIso, useData, weekdayMon0 } from '../lib';
import './receipt.css';

const OPEN_EVENT = 'katsudo:receipt';

interface Open { day: string; week: boolean }

/** Show a day's receipt, or the statement for the week it is in, from anywhere (Today, the timeline, the palette). */
export function openReceipt(day: string, week = false) {
  window.dispatchEvent(new CustomEvent<Open>(OPEN_EVENT, { detail: { day, week } }));
}

const WIDTH = 34; // characters across the slip
const n = (v: number) => Math.round(v).toLocaleString('en-US');
/** Time as a price: 3:18 (hours:minutes), or 0:42. */
const hm = (secs: number) => `${Math.floor(secs / 3600)}:${String(Math.floor((secs % 3600) / 60)).padStart(2, '0')}`;
const clock = (ts: number) => new Date(ts * 1000).toTimeString().slice(0, 5);
const cut = (s: string, len: number) => (s.length > len ? `${s.slice(0, len - 1)}…` : s);
const km = (m: number) => (m >= 1000 ? `${(m / 1000).toFixed(2)} km` : `${n(m)} m`);
const gb = (b: number) => (b >= 1e9 ? `${(b / 1e9).toFixed(2)} GB` : `${(b / 1e6).toFixed(1)} MB`);
/** The bottom line: 31H 05M. */
const total = (secs: number) => `${Math.floor(secs / 3600)}H ${String(Math.floor((secs % 3600) / 60)).padStart(2, '0')}M`;

/** Code 39, so the barcode really scans: each character is 9 elements (bar, space, …), 1 = wide. */
const CODE39: Record<string, string> = {
  '0': '000110100', '1': '100100001', '2': '001100001', '3': '101100000', '4': '000110001',
  '5': '100110000', '6': '001110000', '7': '000100101', '8': '100100100', '9': '001100100', '*': '010010100',
};
function Barcode({ text }: { text: string }) {
  const bars: { x: number; w: number }[] = [];
  let x = 0;
  for (const ch of `*${text}*`) {
    [...CODE39[ch]].forEach((wide, i) => {
      const w = wide === '1' ? 3 : 1;
      if (i % 2 === 0) bars.push({ x, w });
      x += w;
    });
    x += 1; // the narrow gap between characters
  }
  return (
    <svg className="rc-barcode" viewBox={`0 0 ${x} 40`} preserveAspectRatio="none" aria-hidden="true">
      {bars.map((b, i) => <rect key={i} x={b.x} y="0" width={b.w} height="40" />)}
    </svg>
  );
}

/** One line: label on the left, amount on the right, dots between. */
function Line({ left, right, strong, sub }: { left: string; right?: string; strong?: boolean; sub?: boolean }) {
  const room = WIDTH - (right?.length ?? 0) - 1;
  return (
    <div className={`rc-line${strong ? ' is-strong' : ''}${sub ? ' is-sub' : ''}`}>
      <span className="rc-left">{cut(left, room)}</span>
      {right !== undefined && <span className="rc-right">{right}</span>}
    </div>
  );
}

const Rule = ({ double }: { double?: boolean }) => <div className={`rc-rule${double ? ' is-double' : ''}`} aria-hidden="true" />;

/** The top of every slip. */
function Head({ sub }: { sub: string }) {
  return (
    <div className="rc-center">
      <div className="rc-kanji">活動</div>
      <div className="rc-shop">KATSUDŌ</div>
      <div>{sub}</div>
      <div>STORE: THIS PC · LOCAL ONLY</div>
    </div>
  );
}

/** And the bottom: a barcode that scans, and the thanks. */
function Foot({ stamp }: { stamp: string }) {
  return (
    <div className="rc-center">
      <Barcode text={stamp} />
      <div className="rc-code">{stamp}</div>
      <div className="rc-thanks">THANK YOU FOR YOUR FOCUS</div>
      <div>NOTHING HERE LEFT YOUR PC</div>
      <div>KEEP FOR YOUR RECORDS</div>
    </div>
  );
}

function ReceiptSlip({ data, firstDay, tags }: { data: DayView; firstDay: string | null; tags: Tag[] }) {
  const day = parseDay(data.day);
  const t = data.totals;
  const present = data.activity.filter((s) => s.ref === 1);
  const midnight = day.getTime() / 1000;
  const opened = present.length ? midnight + Math.min(...present.map((s) => s.from)) * 3600 : null;
  const closed = present.length ? midnight + Math.max(...present.map((s) => s.to)) * 3600 : null;
  // Breaks between the first and last activity, however the source recorded them.
  const away = opened && closed ? Math.max(0, closed - opened - t.active_secs) : 0;
  const number = firstDay ? Math.round((day.getTime() - parseDay(firstDay).getTime()) / 86_400_000) + 1 : null;

  const items = data.apps.filter((a) => a.seconds >= 60);
  const shown = items.slice(0, 12);
  const rest = items.slice(12);
  const restSecs = rest.reduce((a, b) => a + b.seconds, 0);

  const depts = useMemo(() => {
    const by = new Map<number, number>();
    for (const s of data.rule_tags) by.set(s.ref, (by.get(s.ref) ?? 0) + (s.to - s.from) * 3600);
    return [...by.entries()].sort((a, b) => b[1] - a[1]).map(([id, secs]) => ({ id, name: tags.find((x) => x.id === id)?.name ?? 'Tag', secs }));
  }, [data, tags]);
  const flowSecs = data.flow.week[6] ?? 0;
  const longest = data.flow.sessions.reduce<(typeof data.flow.sessions)[number] | null>((a, s) => (!a || s.end - s.start > a.end - a.start ? s : a), null);
  const busiest = data.hourly.reduce((a, h) => (h.keys > a.keys ? h : a), data.hourly[0]);
  const docs = new Map<number, number>();
  for (const s of data.docs_lane) docs.set(s.ref, (docs.get(s.ref) ?? 0) + (s.to - s.from) * 3600);
  const topDoc = [...docs.entries()].sort((a, b) => b[1] - a[1])[0];
  const stamp = data.day.replace(/-/g, '');

  return (
    <div className="rc-slip">
      <Head sub="ACTIVITY & SUNDRIES" />
      <Rule double />
      <Line left={day.toLocaleDateString('en-GB', { weekday: 'short', day: '2-digit', month: 'short', year: 'numeric' }).toUpperCase()}
        right={number ? `#${String(number).padStart(4, '0')}` : ''} />
      {opened && closed && <Line left={`OPENED ${clock(opened)}`} right={`CLOSED ${data.day === todayIso() ? 'NOT YET' : clock(closed)}`} />}
      <Rule />
      <Line left="ITEM" right="H:MM" strong />
      {shown.length === 0 && <Line left="NO ITEMS TODAY" />}
      {shown.map((a) => (
        <div key={a.app_id}>
          <Line left={a.name.toUpperCase()} right={hm(a.seconds)} />
          {a.keys + a.clicks > 0 && <Line sub left={`  ${n(a.keys)} KEYS @ ${n(a.keys / Math.max(1, a.seconds / 60))}/MIN`} right={`${n(a.clicks)} CLK`} />}
        </div>
      ))}
      {rest.length > 0 && <Line left={`${rest.length} MORE ITEMS`} right={hm(restSecs)} />}
      <Rule />
      {depts.length > 0 && (
        <>
          <Line left="BY DEPARTMENT" strong />
          {depts.map((d) => <Line key={d.id}left={`  ${d.name.toUpperCase()}`} right={hm(d.secs)} />)}
          <Rule />
        </>
      )}
      <Line left="SUBTOTAL (ACTIVE)" right={hm(t.active_secs)} />
      <Line left="AWAY (NOT CHARGED)" right={hm(away)} />
      {present.length > 0 && <Line left="LONGEST STRETCH" right={hm(longestStretch(data.activity))} />}
      {flowSecs > 0 && <Line left={`IN FLOW (${data.flow.sessions.length}×)`} right={hm(flowSecs)} />}
      {longest && <Line sub left={`  LONGEST: ${longest.label.toUpperCase()}`} right={hm(longest.end - longest.start)} />}
      <Rule />
      <Line left="KEYSTROKES" right={n(t.keys)} />
      <Line left="CLICKS" right={n(t.clicks)} />
      {t.scrolls > 0 && <Line left="SCROLLS" right={n(t.scrolls)} />}
      {t.distance_m > 0 && <Line left="POINTER TRAVEL" right={km(t.distance_m)} />}
      {t.download > 0 && <Line left="DOWNLOADED" right={gb(t.download)} />}
      {t.upload > 0 && <Line left="UPLOADED" right={gb(t.upload)} />}
      {busiest && busiest.keys > 0 && <Line left="BUSIEST HOUR" right={`${String(busiest.hour).padStart(2, '0')}:00`} />}
      {topDoc && <Line left={`TOP WINDOW: ${(data.titles[topDoc[0]] ?? '').toUpperCase()}`} />}
      <Rule double />
      <Line left="TOTAL" right={total(t.active_secs)} strong />
      <Line left="PAID WITH" right="ATTENTION" />
      <Line left="CHANGE" right="0:00" />
      <Rule />
      <Foot stamp={stamp} />
    </div>
  );
}

/** The Monday-to-Sunday week a day is in, with its ISO year and number. */
function weekOf(day: string) {
  const from = shiftDay(day, -weekdayMon0(day));
  const thursday = parseDay(shiftDay(from, 3)); // an ISO week belongs to the year its Thursday is in
  const year = thursday.getFullYear();
  const number = Math.floor(Math.round((thursday.getTime() - new Date(year, 0, 1).getTime()) / 86_400_000) / 7) + 1;
  return { from, to: shiftDay(from, 6), year, number };
}
const WEEKDAYS = ['MON', 'TUE', 'WED', 'THU', 'FRI', 'SAT', 'SUN'];
const dated = (day: string, opts: Intl.DateTimeFormatOptions) => parseDay(day).toLocaleDateString('en-GB', opts).replace(/,/g, '').toUpperCase();

interface WeekData { now: RangeView; before: RangeView; tags: TagReport; flow: FlowReport }

/** The weekly statement: the same slip, for Monday to Sunday. */
function WeekSlip({ day, data, tags }: { day: string; data: WeekData; tags: Tag[] }) {
  const w = weekOf(day);
  const today = todayIso();
  const open = w.to >= today;
  // A week still running is compared over its finished days: today, half done, would always look short.
  const through = open ? shiftDay(today, -1) : w.to;
  const byDay = new Map(data.now.days.map((d) => [d.day, d]));
  const sum = (pick: (d: DaySummary) => number) => data.now.days.reduce((a, d) => a + pick(d), 0);
  const active = sum((d) => d.active_secs);
  const worked = data.now.days.filter((d) => d.active_secs >= 60);
  const busiest = worked.reduce<DaySummary | null>((a, d) => (!a || d.active_secs > a.active_secs ? d : a), null);
  const secsTo = (days: DaySummary[], last: string) => days.filter((d) => d.day <= last).reduce((a, d) => a + d.active_secs, 0);
  const before = secsTo(data.before.days, shiftDay(through, -7));
  const diff = secsTo(data.now.days, through) - before;
  const versus = !open ? 'VS LAST WEEK' : through === w.from ? 'VS LAST MONDAY' : `VS LAST WEEK, MON–${WEEKDAYS[weekdayMon0(through)]}`;

  const items = data.now.apps.filter((a) => a.seconds >= 60).sort((a, b) => b.seconds - a.seconds);
  const shown = items.slice(0, 10);
  const rest = items.slice(10);
  const depts = Object.entries(data.tags.totals)
    .map(([id, secs]) => ({ id: Number(id), name: tags.find((x) => x.id === Number(id))?.name ?? 'Tag', secs }))
    .filter((d) => d.id !== 0 && d.secs >= 60) // 0 is the time with no tag
    .sort((a, b) => b.secs - a.secs);
  const longest = data.flow.longest.reduce<FlowSession | null>((a, s) => (!a || s.end - s.start > a.end - a.start ? s : a), null);
  const stamp = `${w.year}${String(w.number).padStart(2, '0')}`;
  const [keys, clicks, scrolls, distance, download, upload] = [
    sum((d) => d.keys), sum((d) => d.clicks), sum((d) => d.scrolls), sum((d) => d.distance_m), sum((d) => d.download), sum((d) => d.upload),
  ];

  return (
    <div className="rc-slip">
      <Head sub="WEEKLY STATEMENT" />
      <Rule double />
      <Line left={`WEEK ${w.number}`} right={`${w.year}-W${String(w.number).padStart(2, '0')}`} />
      <Line left={`${dated(w.from, { day: '2-digit', month: 'short' })} – ${dated(w.to, { day: '2-digit', month: 'short', year: 'numeric' })}`} right={open ? 'SO FAR' : ''} />
      <Rule />
      <Line left="DAY" right="H:MM" strong />
      {WEEKDAYS.map((name, i) => {
        const d = shiftDay(w.from, i);
        const secs = byDay.get(d)?.active_secs ?? 0;
        const ahead = d > today;
        return (
          <div key={d} className={ahead ? 'rc-line rc-day is-ahead' : 'rc-line rc-day'}>
            <span className="rc-left">{`${name} ${d.slice(8)}`}</span>
            <span className="rc-bar" aria-hidden="true">
              <i style={{ width: `${busiest ? (secs / busiest.active_secs) * 100 : 0}%` }} />
            </span>
            <span className="rc-right">{ahead ? '-:--' : hm(secs)}</span>
          </div>
        );
      })}
      <Rule />
      <Line left="ITEM" right="H:MM" strong />
      {shown.length === 0 && <Line left="NO ITEMS THIS WEEK" />}
      {shown.map((a) => (
        <div key={a.app_id}>
          <Line left={a.name.toUpperCase()} right={hm(a.seconds)} />
          {a.keys + a.clicks > 0 && <Line sub left={`  ${n(a.keys)} KEYS @ ${n(a.keys / Math.max(1, a.seconds / 60))}/MIN`} right={`${n(a.clicks)} CLK`} />}
        </div>
      ))}
      {rest.length > 0 && <Line left={`${rest.length} MORE ITEMS`} right={hm(rest.reduce((a, b) => a + b.seconds, 0))} />}
      <Rule />
      {depts.length > 0 && (
        <>
          <Line left="BY DEPARTMENT" strong />
          {depts.map((d) => <Line key={d.id} left={`  ${d.name.toUpperCase()}`} right={hm(d.secs)} />)}
          <Rule />
        </>
      )}
      <Line left="SUBTOTAL (ACTIVE)" right={hm(active)} />
      {worked.length > 0 && <Line left={`DAILY AVERAGE (${worked.length} ${worked.length === 1 ? 'DAY' : 'DAYS'})`} right={hm(active / worked.length)} />}
      {busiest && <Line left={`BUSIEST: ${dated(busiest.day, { weekday: 'long' })}`} right={hm(busiest.active_secs)} />}
      {data.flow.total > 0 && <Line left={`IN FLOW (${data.flow.count}×)`} right={hm(data.flow.total)} />}
      {longest && <Line sub left={`  LONGEST: ${longest.label.toUpperCase()}`} right={hm(longest.end - longest.start)} />}
      {before > 0 && <Line left={versus} right={`${diff < 0 ? '-' : '+'}${hm(Math.abs(diff))}`} />}
      <Rule />
      <Line left="KEYSTROKES" right={n(keys)} />
      <Line left="CLICKS" right={n(clicks)} />
      {scrolls > 0 && <Line left="SCROLLS" right={n(scrolls)} />}
      {distance > 0 && <Line left="POINTER TRAVEL" right={km(distance)} />}
      {download > 0 && <Line left="DOWNLOADED" right={gb(download)} />}
      {upload > 0 && <Line left="UPLOADED" right={gb(upload)} />}
      <Rule double />
      <Line left="TOTAL" right={total(active)} strong />
      <Line left="PAID WITH" right="ATTENTION" />
      <Line left="CHANGE" right="0:00" />
      <Rule />
      <Foot stamp={stamp} />
    </div>
  );
}

/** The receipt in a dialog, with print and save. Mount once; opened by `openReceipt`. */
export function ReceiptDialog({ firstDay }: { firstDay: string | null }) {
  const [open, setOpen] = useState<Open | null>(null);
  useEffect(() => {
    const on = (e: Event) => setOpen((e as CustomEvent<Open>).detail);
    window.addEventListener(OPEN_EVENT, on);
    return () => window.removeEventListener(OPEN_EVENT, on);
  }, []);
  if (!open) return null;
  const frame = { week: open.week, onWeek: (week: boolean) => setOpen({ day: open.day, week }), onClose: () => setOpen(null) };
  return open.week ? <WeekReceipt day={open.day} {...frame} /> : <DayReceipt day={open.day} firstDay={firstDay} {...frame} />;
}

interface FrameProps { week: boolean; onWeek: (week: boolean) => void; onClose: () => void }

function DayReceipt({ day, firstDay, ...frame }: FrameProps & { day: string; firstDay: string | null }) {
  const data = useData(() => api.day(day), [day]);
  const tags = useData(api.tags, []);
  return (
    <Frame {...frame} label={`Receipt for ${day}`} file={`katsudo-receipt-${day}.png`} failed={data.error}>
      {data.data && <ReceiptSlip data={data.data} firstDay={firstDay} tags={tags.data?.tags ?? []} />}
    </Frame>
  );
}

function WeekReceipt({ day, ...frame }: FrameProps & { day: string }) {
  const w = weekOf(day);
  const data = useData(async (): Promise<WeekData> => {
    const [now, before, tags, flow] = await Promise.all([
      api.range(w.from, w.to),
      api.range(shiftDay(w.from, -7), shiftDay(w.to, -7)),
      api.tagReport(w.from, w.to),
      api.flowReport(w.from, w.to),
    ]);
    return { now, before, tags, flow };
  }, [w.from]);
  const tags = useData(api.tags, []);
  const name = `${w.year}-W${String(w.number).padStart(2, '0')}`;
  return (
    <Frame {...frame} label={`Statement for week ${w.number}, ${w.year}`} file={`katsudo-week-${name}.png`} failed={data.error}>
      {data.data && <WeekSlip day={day} data={data.data} tags={tags.data?.tags ?? []} />}
    </Frame>
  );
}

/** The dialog around a slip: day or week, print, save, close. `children` is empty while it loads. */
function Frame({ week, onWeek, onClose, label, file, failed, children }: FrameProps & { label: string; file: string; failed: string | null; children: ReactNode }) {
  const slip = useRef<HTMLDivElement>(null);
  const [error, setError] = useState('');
  const dialog = useRef<HTMLDivElement>(null);
  // Once, when it opens: `onClose` is a new function on every render above, and taking the
  // focus again each time would pull it off the buttons.
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const back = document.activeElement as HTMLElement | null;
    dialog.current?.focus();
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && close.current();
    window.addEventListener('keydown', onKey);
    document.body.classList.add('rc-open');
    return () => {
      window.removeEventListener('keydown', onKey);
      document.body.classList.remove('rc-open');
      back?.focus?.();
    };
  }, []);

  const saveImage = async () => {
    const el = slip.current;
    if (!el) return;
    try {
      const path = await save({ defaultPath: file, filters: [{ name: 'PNG image', extensions: ['png'] }] });
      if (!path) return;
      const url = await toPng(el, { pixelRatio: 2, cacheBust: true });
      await invoke('save_png', { path, data: url.slice(url.indexOf(',') + 1) });
    } catch (e) {
      setError(String(e));
    }
  };

  // On <body>, outside the app, so printing can leave everything else out.
  return createPortal(
    <div className="rc-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="rc-dialog" role="dialog" aria-modal="true" aria-label={label} ref={dialog} tabIndex={-1}>
        <div className="rc-tools">
          <Segmented
            size="sm"
            label="Receipt for"
            value={week ? 'week' : 'day'}
            options={[
              { value: 'day', label: 'Day' },
              { value: 'week', label: 'Week' },
            ]}
            onChange={(v) => onWeek(v === 'week')}
          />
          <Button size="sm" icon="export" onClick={() => window.print()} disabled={!children}>Print</Button>
          <Button size="sm" icon="export" onClick={saveImage} disabled={!children}>Save image</Button>
          <Button size="sm" variant="ghost" onClick={onClose}>Close</Button>
        </div>
        {error && <p className="error">{error}</p>}
        <div className="rc-paper" ref={slip}>
          {children || <div className="rc-slip rc-center">{failed ? `COULDN'T PRINT: ${failed}` : 'PRINTING…'}</div>}
        </div>
      </div>
    </div>,
    document.body,
  );
}
