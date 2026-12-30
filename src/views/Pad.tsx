import { useState, type ReactNode } from 'react';
import { api, type AppPads } from '../api';
import { Panel, Segmented } from '../ds/katsudo';
import { formatCount, shortCount, useData } from '../lib';
import { listGap, t } from '../words';
import './pad.css';

/** As in the database: 0 Xbox, 1 PlayStation, 2 any other. */
type Kind = '0' | '1' | '2';

const DIRECTIONS: Record<string, string> = { up: t('Up||key'), down: t('Down||key'), left: t('Left||key'), right: t('Right||key') };
/** What is written on them, and what they are called. Both are names, the same in every language. */
const XBOX: Record<string, string> = {
  a: 'A', b: 'B', x: 'X', y: 'Y', lb: 'LB', rb: 'RB', lt: 'LT', rt: 'RT', back: 'View', start: 'Menu', ls: 'LS', rs: 'RS',
};
const PLAYSTATION: Record<string, string> = {
  a: 'Cross', b: 'Circle', x: 'Square', y: 'Triangle', lb: 'L1', rb: 'R1', lt: 'L2', rt: 'R2', back: 'Create', start: 'Options', ls: 'L3', rs: 'R3',
  guide: 'PS', touch: 'Touchpad', mute: 'Mute', p1: 'Fn 1', p2: 'Fn 2', p3: 'LB', p4: 'RB',
};
const SIGNS: Record<string, string> = { Cross: '✕', Circle: '○', Square: '□', Triangle: '△', View: '', Menu: '', Create: '', Options: '', Touchpad: '', Mute: '' };

const called = (kind: Kind, id: string) =>
  DIRECTIONS[id] ?? (kind === '0' ? XBOX[id] : kind === '1' ? PLAYSTATION[id] : undefined) ?? (/^n\d+$/.test(id) ? t('Button {n}', { n: id.slice(1) }) : id);

const heat = (n: number, max: number) => (n ? Math.min(4, Math.max(1, Math.ceil(Math.sqrt(n / max) * 4))) : 0);

/** Presses on a drawn controller, in the era's heat colours. */
function PadDrawing({ kind, counts, label }: { kind: Kind; counts: Record<string, number>; label: string }) {
  const max = Math.max(1, ...Object.values(counts));
  const button = (id: string, shape: ReactNode, x: number, y: number, size = 15) => {
    const n = counts[id] ?? 0;
    const name = called(kind, id);
    const text = SIGNS[name] ?? (DIRECTIONS[id] ? '' : name);
    return (
      <g key={id} className={`pad-b pad-h${heat(n, max)}`} role="img" aria-label={`${name}: ${formatCount(n)}`} data-hint={`${name} · ${formatCount(n)}`}>
        {shape}
        {text && <text x={x} y={y} fontSize={name in SIGNS ? 24 : size} aria-hidden="true">{text}</text>}
      </g>
    );
  };
  const ps = kind === '1';
  // Where the two sticks and the cross are is what tells the two kinds apart.
  const [stick, cross] = ps ? [[236, 236], [150, 150]] : [[150, 150], [236, 236]];
  const [cx, cy] = cross;
  const arm = 21;
  const round = (id: string, x: number, y: number, r: number, size?: number) => button(id, <circle cx={x} cy={y} r={r} />, x, y, size);
  const box = (id: string, x: number, y: number, w: number, h: number, r: number, size?: number) =>
    button(id, <rect x={x} y={y} width={w} height={h} rx={r} />, x + w / 2, y + h / 2, size);
  return (
    <svg className="pad" viewBox="0 0 640 390" role="group" aria-label={label}>
      <path className="pad-body" d="M170 66 H470 C530 66 562 96 578 158 L606 282 C616 334 590 366 556 366 C526 366 508 346 488 314 C478 298 466 292 446 292 H194 C174 292 162 298 152 314 C132 346 114 366 84 366 C50 366 24 334 34 282 L62 158 C78 96 110 66 170 66 Z" />
      {box('lt', 98, 4, 96, 26, 10, 13)}
      {box('rt', 446, 4, 96, 26, 10, 13)}
      {box('lb', 92, 36, 124, 22, 9, 13)}
      {box('rb', 424, 36, 124, 22, 9, 13)}
      {/* The cross, a piece for each direction. */}
      {button('up', <path d={`M${cx - 14} ${cy - 14} V${cy - 14 - arm} a5 5 0 0 1 5 -5 h18 a5 5 0 0 1 5 5 V${cy - 14} L${cx} ${cy} Z`} />, 0, 0)}
      {button('down', <path d={`M${cx - 14} ${cy + 14} V${cy + 14 + arm} a5 5 0 0 0 5 5 h18 a5 5 0 0 0 5 -5 V${cy + 14} L${cx} ${cy} Z`} />, 0, 0)}
      {button('left', <path d={`M${cx - 14} ${cy - 14} H${cx - 14 - arm} a5 5 0 0 0 -5 5 v18 a5 5 0 0 0 5 5 H${cx - 14} L${cx} ${cy} Z`} />, 0, 0)}
      {button('right', <path d={`M${cx + 14} ${cy - 14} H${cx + 14 + arm} a5 5 0 0 1 5 5 v18 a5 5 0 0 1 -5 5 H${cx + 14} L${cx} ${cy} Z`} />, 0, 0)}
      {[['ls', stick[0], stick[1]], ['rs', 404, 236]].map(([id, x, y]) => (
        <g key={id}>
          <circle className="pad-well" cx={x} cy={y} r={42} />
          {round(id as string, x as number, y as number, 29, 14)}
        </g>
      ))}
      {round('y', 490, 112, 20)}
      {round('x', 452, 150, 20)}
      {round('b', 528, 150, 20)}
      {round('a', 490, 188, 20)}
      {ps ? (
        <>
          {box('touch', 246, 84, 148, 74, 10)}
          {box('back', 218, 86, 14, 30, 7)}
          {box('start', 408, 86, 14, 30, 7)}
          {round('guide', 320, 226, 15, 12)}
          {box('mute', 306, 252, 28, 10, 5)}
        </>
      ) : (
        <>
          {round('back', 280, 150, 13)}
          {round('start', 360, 150, 13)}
        </>
      )}
      {['p1', 'p2'].some((p) => counts[p]) && [box('p1', 222, 274, 44, 16, 6, 10), box('p2', 374, 274, 44, 16, 6, 10)]}
      {['p3', 'p4'].some((p) => counts[p]) && [box('p3', 96, 250, 34, 54, 8, 11), box('p4', 510, 250, 34, 54, 8, 11)]}
    </svg>
  );
}

/** A controller whose layout Katsudō doesn't know: its buttons by number. */
function PadNumbers({ counts, label }: { counts: Record<string, number>; label: string }) {
  const max = Math.max(1, ...Object.values(counts));
  const place = (id: string) => (id[0] === 'n' ? Number(id.slice(1)) : 100 + ['up', 'down', 'left', 'right'].indexOf(id));
  return (
    <ul className="pad-list" aria-label={label}>
      {Object.entries(counts).sort((a, b) => place(a[0]) - place(b[0])).map(([id, n]) => (
        <li key={id} className={`kt-heat-${heat(n, max)}`}><span>{called('2', id)}</span> <span className="data-sm">{formatCount(n)}</span></li>
      ))}
    </ul>
  );
}

const sum = (counts: Record<string, number>) => Object.values(counts).reduce((a, b) => a + b, 0);

/** Every app's presses together, by kind of controller. */
function together(apps: AppPads[]): Record<string, Record<string, number>> {
  const all: Record<string, Record<string, number>> = {};
  for (const a of apps) {
    for (const [kind, counts] of Object.entries(a.kinds)) {
      const to = (all[kind] ??= {});
      for (const [id, n] of Object.entries(counts)) to[id] = (to[id] ?? 0) + n;
    }
  }
  return all;
}

export function PadPanel({ from, to, label }: { from: string; to: string; label: string }) {
  const { data } = useData(() => api.pads(from, to), [from, to], 15000);
  const [appId, setApp] = useState<number | null>(null);
  const [chosen, setChosen] = useState<Kind | null>(null);
  const app = data?.find((a) => a.app_id === appId) ?? null;
  const kinds = app ? app.kinds : together(data ?? []);
  // The one used most, unless you pick another.
  const there = (Object.keys(kinds) as Kind[]).sort((a, b) => sum(kinds[b]) - sum(kinds[a]));
  const kind = chosen && there.includes(chosen) ? chosen : there[0];
  const counts = kind ? kinds[kind] : {};
  const named = [{ value: '0', label: 'Xbox' }, { value: '1', label: 'PlayStation' }, { value: '2', label: t('Other||kind of controller') }];
  const top = Object.entries(counts).sort((a, b) => b[1] - a[1]).slice(0, 5);
  const about = app ? t('Controller presses in {app}, {range}', { app: app.name, range: label }) : t('Controller presses, {range}', { range: label });
  return (
    <Panel title={`${t('Controller')} · ${app ? app.name : label}`}
      action={data?.length ? <div className="kb-actions">
        <select className="kb-app" aria-label={t('Controller in one app')} value={appId ?? ''} onChange={(e) => setApp(e.target.value ? Number(e.target.value) : null)}>
          <option value="">{t('All apps')}</option>
          {data.filter((a) => a.name).map((a) => <option key={a.app_id} value={a.app_id}>{a.name} · {shortCount(a.total)}</option>)}
        </select>
        {there.length > 1 && <Segmented size="sm" label={t('Kind of controller')} options={named.filter((k) => there.includes(k.value as Kind))} value={kind} onChange={(v) => setChosen(v as Kind)} />}
      </div> : undefined}>
      {kind ? (
        <>
          {kind === '2' ? <PadNumbers counts={counts} label={about} /> : <PadDrawing kind={kind} counts={counts} label={about} />}
          <p className="text-small faint pad-note">
            {t('{n} presses. Pressed most: {buttons}', { n: formatCount(sum(counts)), buttons: top.map(([id, n]) => `${called(kind, id)} ${shortCount(n)}`).join(listGap) })}
          </p>
        </>
      ) : (
        <p className="muted">{data && t('No controller used in this range. Plug one in and play: presses are counted per button and per game, never their order.')}</p>
      )}
    </Panel>
  );
}
