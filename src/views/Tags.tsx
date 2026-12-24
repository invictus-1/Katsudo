import { useEffect, useMemo, useRef, useState } from 'react';
import { save } from '@tauri-apps/plugin-dialog';
import { invoke } from '@tauri-apps/api/core';
import { api, type Tag, type TagRule } from '../api';
import { Button, Icon, Input, Panel, Segmented } from '../ds/katsudo';
import { formatDuration, parseDay, useData } from '../lib';
import { RANGE_OPTIONS, rangeDays, rangeName, type RangeId } from './range';
import './tags.css';
import { date, num, t } from '../words';

const TONES = ['amber', 'cyan', 'rose', 'lime', 'sky'] as const;
const UNTAGGED = 0;
const hours = (s: number) => (s >= 360_000 ? t('{h} h', { h: num(s / 3600) }) : formatDuration(s));

/** Time per tag: one stacked bar per day (per week past two months). */
function TagBars({ days, tags }: { days: [string, Record<string, number>][]; tags: Tag[] }) {
  const every = days.length > 62 ? 7 : 1;
  const groups: { label: string; by: Record<number, number> }[] = [];
  for (let i = 0; i < days.length; i += every) {
    const by: Record<number, number> = {};
    for (const [, d] of days.slice(i, i + every)) for (const [k, v] of Object.entries(d)) by[Number(k)] = (by[Number(k)] ?? 0) + v;
    const first = parseDay(days[i][0]);
    groups.push({ label: every === 7 ? date(first, { day: 'numeric', month: 'short' }) : days.length > 14 ? String(first.getDate()) : date(first, { weekday: 'short' }), by });
  }
  const top = Math.max(1, ...groups.map((g) => Object.values(g.by).reduce((a, b) => a + b, 0)));
  const order = [...tags.map((t) => t.id), UNTAGGED];
  const tone = (id: number) => tags.find((t) => t.id === id)?.color ?? 'idle';
  return (
    <div className="tg-bars" role="img" aria-label={t('Time per tag over the range')}>
      {groups.map((g, i) => (
        <div key={i} className="tg-bar-col" data-tip={`${g.label}: ${order.filter((id) => g.by[id]).map((id) => `${tags.find((x) => x.id === id)?.name ?? t('Untagged')} ${hours(g.by[id])}`).join(' · ') || t('nothing||no time at all')}`}>
          <div className="tg-stack">
            {order.map((id) => (g.by[id] ? <span key={id} className={`tg-seg tone-${tone(id)}`} style={{ height: `${(g.by[id] / top) * 100}%` }} /> : null))}
          </div>
          {(groups.length <= 31 || i % Math.ceil(groups.length / 16) === 0) && <span className="tg-bar-label data-sm">{g.label}</span>}
        </div>
      ))}
    </div>
  );
}

const toneName = (tone: string) => ({ amber: t('amber'), cyan: t('cyan'), rose: t('rose||colour'), lime: t('lime||colour'), sky: t('sky blue') })[tone] ?? tone;

export function TagsView({ firstDay }: { firstDay: string | null }) {
  const [range, setRange] = useState<RangeId>('week');
  const setup = useData(api.tags, []);
  const [tags, setTags] = useState<Tag[]>([]);
  const [rules, setRules] = useState<TagRule[]>([]);
  const [dirty, setDirty] = useState(false);
  const [error, setError] = useState('');
  const [version, setVersion] = useState(0);
  useEffect(() => {
    if (setup.data && !dirty) {
      setTags(setup.data.tags);
      setRules(setup.data.rules);
    }
  }, [setup.data]);
  const [from, to] = rangeDays(range, firstDay);
  const report = useData(() => api.tagReport(from, to), [from, to, version]);
  // While history is being re-tagged, check back until it's done, then load the new totals.
  const wasBuilding = useRef(false);
  useEffect(() => {
    const building = !!setup.data?.building;
    if (wasBuilding.current && !building) setVersion((v) => v + 1);
    wasBuilding.current = building;
    if (!building) return;
    const t = window.setInterval(() => setup.reload(), 1000);
    return () => window.clearInterval(t);
  }, [setup.data]);

  const persist = async (nextTags: Tag[], nextRules: TagRule[]) => {
    try {
      const s = await api.saveTags(nextTags, nextRules);
      setTags(s.tags);
      setRules(s.rules);
      setDirty(false);
      setError('');
      setup.reload();
      setVersion((v) => v + 1);
    } catch (e) {
      setError(String(e));
    }
  };
  const editTags = (t: Tag[]) => { setTags(t); setDirty(true); };
  const editRules = (r: TagRule[]) => { setRules(r); setDirty(true); };
  const addTag = (name = t('New tag')) => {
    const tag = { id: -(Date.now() % 1e9), name, color: TONES[tags.length % TONES.length] };
    editTags([...tags, tag]);
    return tag;
  };
  /** Rules may point at tags that aren't saved yet: send those as -(position + 1). */
  const resolve = (rs: TagRule[], ts: Tag[]) =>
    rs.map((r) => (r.tag_id < 0 ? { ...r, tag_id: -(ts.findIndex((t) => t.id === r.tag_id) + 1) } : r));
  const saveAll = () => persist(tags.map((t) => (t.id < 0 ? { ...t, id: 0 } : t)), resolve(rules, tags));
  const quickTag = (field: 'app' | 'title', value: string, tagId: number) => {
    const next = [{ field, op: field === 'app' ? 'is' : 'contains', value, tag_id: tagId }, ...rules] as TagRule[];
    persist(tags.map((t) => (t.id < 0 ? { ...t, id: 0 } : t)), resolve(next, tags));
  };

  const totals = report.data?.totals ?? {};
  const all = Object.values(totals).reduce((a, b) => a + b, 0);
  const rows = useMemo(() => [...tags.map((x) => ({ id: x.id, name: x.name, color: x.color })), { id: UNTAGGED, name: t('Untagged'), color: 'idle' }]
    .map((x) => ({ ...x, secs: totals[x.id] ?? 0 })).filter((x) => x.secs > 0 || x.id !== UNTAGGED), [tags, totals]);
  const rangeLabel = rangeName(range);

  const exportCsv = async () => {
    if (!report.data) return;
    const name = (id: number) => (id === UNTAGGED ? t('Untagged') : tags.find((x) => x.id === id)?.name ?? `${t('Tag')} ${id}`);
    const q = (s: string) => `"${s.replace(/"/g, '""')}"`;
    const lines = [t('Date,Tag,Hours||first line of a table in a file; keep the commas')];
    for (const [day, by] of report.data.days) for (const [id, secs] of Object.entries(by)) lines.push(`${day},${q(name(Number(id)))},${(secs / 3600).toFixed(2)}`);
    lines.push('', t('Total,Tag,Hours||line of a table in a file; keep the commas'));
    for (const r of rows) lines.push(`${t('{from} to {to}', { from, to })},${q(r.name)},${(r.secs / 3600).toFixed(2)}`);
    try {
      const path = await save({ defaultPath: `katsudo-tags-${from}-to-${to}.csv`, filters: [{ name: 'CSV', extensions: ['csv'] }] });
      if (path) await invoke('save_csv', { path, data: lines.join('\r\n') + '\r\n' });
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div className="page">
      <div className="page-head">
        <div>
          <h1 className="display-lg">{t('Tags')}</h1>
          <p className="text-body">{t('Label your time with rules: by app, or by window title, document or site. They apply to your whole history at once.')}</p>
        </div>
        <Segmented label={t('Range')} options={RANGE_OPTIONS.filter((o) => o.value !== 'day')} value={range} onChange={(v) => setRange(v as RangeId)} />
      </div>
      {error && <p className="error">{error}</p>}

      <div className="split">
        <Panel title={`${t('Time by tag')} · ${rangeLabel}`} action={<Button size="sm" variant="ghost" icon="export" onClick={exportCsv} disabled={!report.data}>{t('Export CSV')}</Button>}>
          {setup.data?.building && <p className="text-small faint tg-note">{t('Re-tagging your history…')}</p>}
          {report.data && <TagBars days={report.data.days} tags={tags.filter((t) => t.id > 0)} />}
        </Panel>
        <Panel title={t('Totals')} flush>
          <ul className="tg-totals">
            {rows.map((r) => (
              <li key={r.id}>
                <span className={`tg-dot tone-${r.color}`} />
                <span className="tg-total-name">{r.name}</span>
                <span className="data-md">{hours(r.secs)}</span>
                <span className="data-sm faint tg-pct">{all ? Math.round((r.secs / all) * 100) : 0}%</span>
              </li>
            ))}
          </ul>
        </Panel>
      </div>

      <div className="split">
        <Panel title={t('Tags and rules')}
          action={<Button size="sm" variant={dirty ? 'primary' : 'ghost'} onClick={saveAll} disabled={!dirty}>{dirty ? t('Save and re-tag history') : t('Saved')}</Button>}>
          <div className="tg-tags">
            {tags.map((tag, i) => (
              <div key={tag.id} className="tg-tag">
                <div className="tg-swatches" role="radiogroup" aria-label={t('Colour for {name}', { name: tag.name })}>
                  {TONES.map((tone) => (
                    <button key={tone} className={`tg-swatch tone-${tone}${tag.color === tone ? ' is-on' : ''}`} role="radio" aria-checked={tag.color === tone} aria-label={toneName(tone)}
                      onClick={() => editTags(tags.map((x, j) => (j === i ? { ...x, color: tone } : x)))} />
                  ))}
                </div>
                <Input value={tag.name} aria-label={t('Tag name')} onChange={(e) => editTags(tags.map((x, j) => (j === i ? { ...x, name: e.target.value } : x)))} />
                <Button size="sm" variant="ghost" aria-label={t('Delete {name}', { name: tag.name })} onClick={() => { editTags(tags.filter((_, j) => j !== i)); editRules(rules.filter((r) => r.tag_id !== tag.id)); }}>{t('Delete')}</Button>
              </div>
            ))}
            <Button size="sm" onClick={() => addTag()}>{t('New tag')}</Button>
          </div>

          <div className="kt-label tg-sub">{t('Rules · checked top to bottom, titles and sites before apps')}</div>
          <datalist id="tg-apps">{report.data?.untagged_apps.map(([n]) => <option key={n} value={n} />)}</datalist>
          <datalist id="tg-sites">{report.data?.untagged_sites.map(([n]) => <option key={n} value={n} />)}</datalist>
          <div className="tg-rules">
            {rules.map((r, i) => {
              const set = (patch: Partial<TagRule>) => editRules(rules.map((x, j) => (j === i ? { ...x, ...patch } : x)));
              const move = (d: number) => { const n = [...rules]; const [x] = n.splice(i, 1); n.splice(i + d, 0, x); editRules(n); };
              return (
                <div key={i} className="tg-rule">
                  <select value={r.field} onChange={(e) => set({ field: e.target.value as TagRule['field'] })} aria-label={t('What to match')}>
                    <option value="app">{t('App')}</option>
                    <option value="title">{t('Title or site')}</option>
                  </select>
                  <select value={r.op} onChange={(e) => set({ op: e.target.value as TagRule['op'] })} aria-label={t('How to match')}>
                    <option value="is">{t('is||app is Firefox')}</option>
                    <option value="contains">{t('contains||title contains GitHub')}</option>
                  </select>
                  <Input value={r.value} list={r.field === 'app' ? 'tg-apps' : 'tg-sites'} placeholder={r.field === 'app' ? 'Visual Studio Code' : 'github.com'}
                    aria-label={t('Value')} onChange={(e) => set({ value: e.target.value })} />
                  <Icon name="chevron" />
                  <select value={r.tag_id} onChange={(e) => set({ tag_id: Number(e.target.value) })} aria-label={t('Tag')}>
                    {tags.map((t) => <option key={t.id} value={t.id}>{t.name}</option>)}
                  </select>
                  <div className="tg-rule-actions">
                    <Button size="sm" variant="ghost" aria-label={t('Move up')} disabled={i === 0} onClick={() => move(-1)}>↑</Button>
                    <Button size="sm" variant="ghost" aria-label={t('Move down')} disabled={i === rules.length - 1} onClick={() => move(1)}>↓</Button>
                    <Button size="sm" variant="ghost" aria-label={t('Remove rule')} onClick={() => editRules(rules.filter((_, j) => j !== i))}>✕</Button>
                  </div>
                </div>
              );
            })}
            <Button size="sm" disabled={!tags.length} onClick={() => editRules([...rules, { field: 'app', op: 'is', value: '', tag_id: tags[0].id }])}>
              {tags.length ? t('Add rule') : t('Make a tag first')}
            </Button>
          </div>
        </Panel>

        <Panel title={`${t('Biggest untagged')} · ${rangeLabel}`}>
          <p className="text-small faint tg-note">{t('Pick a tag to add a rule for it straight away.')}</p>
          {(['app', 'title'] as const).map((field) => {
            const list = field === 'app' ? report.data?.untagged_apps : report.data?.untagged_sites;
            if (!list?.length) return null;
            return (
              <div key={field}>
                <div className="kt-label tg-sub">{field === 'app' ? t('Apps') : t('Sites')}</div>
                <ul className="tg-untagged">
                  {list.slice(0, 8).map(([name, secs]) => (
                    <li key={name}>
                      <span className="tg-total-name">{name}</span>
                      <span className="data-sm faint">{hours(secs)}</span>
                      <select value="" aria-label={t('Tag {name}||give it a tag', { name })} disabled={dirty || !tags.some((t) => t.id > 0)}
                        onChange={(e) => e.target.value && quickTag(field, name, Number(e.target.value))}>
                        <option value="">{dirty ? t('Save first') : t('Tag as…')}</option>
                        {tags.filter((x) => x.id > 0).map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}
                      </select>
                    </li>
                  ))}
                </ul>
              </div>
            );
          })}
        </Panel>
      </div>
    </div>
  );
}
