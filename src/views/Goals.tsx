// Goals and limits: opt-in daily targets ("at least 2 h of Work") and caps ("at most 1 h of a
// game"), per app or per tag. Settings holds the list; Today shows how far along each one is.
import { useState } from 'react';
import { api, type Goal, type GoalProgress, type Settings } from '../api';
import { Badge, Button, Meter, Panel, Segmented, Switch } from '../ds/katsudo';
import { formatDuration, shiftDay, todayIso, useData } from '../lib';
import './goals.css';
import { key, span, t } from '../words';

const MAX = 12;
const MINUTES = [15, 30, 45, 60, 90, 120, 180, 240, 300, 360, 480];



function parse(json: string): Goal[] {
  try {
    const v = JSON.parse(json);
    return Array.isArray(v) ? v : [];
  } catch {
    return [];
  }
}

/** Settings: the switch (off by default), and the list once it is on. */
export function GoalsPanel({ settings }: { settings: Settings }) {
  const [on, setOn] = useState(settings.goals_on);
  const [notes, setNotes] = useState(settings.goal_notes);
  const [goals, setGoals] = useState<Goal[]>(() => parse(settings.goals));
  const today = todayIso();
  const tags = useData(api.tags, []);
  const recent = useData(() => api.range(shiftDay(today, -29), today), [today]);
  const saved = useData(() => api.goals(today), [today]);

  const tagList = tags.data?.tags ?? [];
  const appList = (recent.data?.apps ?? []).filter((a) => a.seconds >= 60).slice(0, 40);
  // A goal for something outside those lists (an app not opened this month) keeps its name.
  const names = new Map((saved.data?.goals ?? []).map((g) => [`${g.kind}:${g.target}`, g.name]));
  const listed = new Set([...tagList.map((x) => `tag:${x.id}`), ...appList.map((a) => `app:${a.app_id}`)]);
  const first: Pick<Goal, 'kind' | 'target'> | null = tagList[0]
    ? { kind: 'tag', target: tagList[0].id }
    : appList[0]
      ? { kind: 'app', target: appList[0].app_id }
      : null;

  const save = (next: Goal[]) => {
    setGoals(next);
    api.setSetting('goals', JSON.stringify(next));
  };
  const change = (id: number, patch: Partial<Goal>) => save(goals.map((g) => (g.id === id ? { ...g, ...patch } : g)));
  const add = () => first && save([...goals, { id: Math.max(0, ...goals.map((g) => g.id)) + 1, ...first, mode: 'goal', minutes: 60 }]);

  return (
    <Panel title={t('Goals and limits')}>
      <div className="settings-list">
        <Switch
          checked={on}
          label={t('Goals and limits')}
          hint={t('A daily target or cap for an app or a tag: at least 2 h of writing, at most 1 h of a game. Today shows how each one is going. Off unless you turn it on.')}
          onChange={(v) => {
            setOn(v);
            api.setSetting('goals_on', String(v));
          }}
        />
        {on && (
          <>
            {goals.length > 0 && (
              <ul className="gl-rows">
                {goals.map((g) => {
                  const key = `${g.kind}:${g.target}`;
                  return (
                    <li key={g.id} className="gl-row">
                      <Segmented
                        size="sm"
                        label={t('Goal or limit')}
                        value={g.mode}
                        options={[
                          { value: 'goal', label: t('At least') },
                          { value: 'limit', label: t('At most') },
                        ]}
                        onChange={(v) => change(g.id, { mode: v as Goal['mode'] })}
                      />
                      <select aria-label={t('How long')} value={g.minutes} onChange={(e) => change(g.id, { minutes: Number(e.target.value) })}>
                        {[...new Set([...MINUTES, g.minutes])]
                          .sort((a, b) => a - b)
                          .map((m) => (
                            <option key={m} value={m}>
                              {span(m)}
                            </option>
                          ))}
                      </select>
                      <span className="text-body">{t('of||at least 2 h of Work a day')}</span>
                      <select
                        aria-label={t('App or tag')}
                        value={key}
                        onChange={(e) => {
                          const [kind, target] = e.target.value.split(':');
                          change(g.id, { kind: kind as Goal['kind'], target: Number(target) });
                        }}
                      >
                        {!listed.has(key) && <option value={key}>{names.get(key) || t('No longer here')}</option>}
                        {tagList.length > 0 && (
                          <optgroup label={t('Tags')}>
                            {tagList.map((x) => (
                              <option key={x.id} value={`tag:${x.id}`}>
                                {x.name}
                              </option>
                            ))}
                          </optgroup>
                        )}
                        {appList.length > 0 && (
                          <optgroup label={t('Apps')}>
                            {appList.map((a) => (
                              <option key={a.app_id} value={`app:${a.app_id}`}>
                                {a.name}
                              </option>
                            ))}
                          </optgroup>
                        )}
                      </select>
                      <span className="text-body">{t('a day||at least 2 h of Work a day')}</span>
                      <Button size="sm" variant="ghost" onClick={() => save(goals.filter((x) => x.id !== g.id))}>
                        {t('Remove')}
                      </Button>
                    </li>
                  );
                })}
              </ul>
            )}
            <div className="row">
              <Button icon="flag" disabled={!first || goals.length >= MAX} onClick={add}>
                {t('Add a goal or limit')}
              </Button>
              <span className="text-small faint">
                {!first
                  ? t('Once Katsudō has tracked an app, you can set one.')
                  : goals.length >= MAX
                    ? t('{n} is the most.', { n: MAX })
                    : t('For an app, or for a tag from the Tags page.')}
              </span>
            </div>
            <Switch
              checked={notes}
              label={t('Say when one is reached')}
              hint={t('A small note above the tray, once per goal per day. It waits for a call, a game or anything fullscreen to end, and a goal reached also waits for a flow session to end. Off: Today still keeps count.')}
              onChange={(v) => {
                setNotes(v);
                api.setSetting('goal_notes', String(v));
              }}
            />
            <p className="text-small faint gl-foot">
              <span>{t('Wondering what the note looks like?')} </span>
              <button className="link-button" onClick={() => api.goalPreview()}>
                {t('Show me one')}
              </button>
            </p>
          </>
        )}
      </div>
    </Panel>
  );
}

/** Whole minutes, rounded up: what is left to a mark. */
const left = (secs: number) => formatDuration(Math.ceil(secs / 60) * 60);

function GoalMeter({ g }: { g: GoalProgress }) {
  const mark = g.minutes * 60;
  const done = g.seconds >= mark;
  const limit = g.mode === 'limit';
  const over = g.seconds - mark;
  return (
    <div className="gl-item">
      <div className="gl-head">
        <span className="text-strong gl-name">{g.name}</span>
        {limit ? (
          done ? (
            <Badge tone="danger" dot>
              {over >= 60 ? t('Over by {time}', { time: formatDuration(over) }) : t('At the limit')}
            </Badge>
          ) : (
            <Badge>{t('{time} left', { time: left(-over) })}</Badge>
          )
        ) : done ? (
          <Badge tone="success" dot>
            {t('Reached')}
          </Badge>
        ) : (
          <Badge>{t('{time} to go', { time: left(-over) })}</Badge>
        )}
      </div>
      <Meter
        value={Math.min(1, g.seconds / mark)}
        label={t(limit ? key('At most {time}') : key('At least {time}'), { time: span(g.minutes) })}
        valueText={formatDuration(g.seconds)}
        tone={limit ? (done ? 'rose' : g.seconds >= mark * 0.8 ? 'amber' : 'cyan') : done ? 'lime' : 'amber'}
      />
    </div>
  );
}

/** Today: one meter per goal. Nothing at all while goals are off or there are none. */
export function GoalsToday({ day }: { day: string }) {
  const { data } = useData(() => api.goals(day), [day], 10000);
  const goals = (data?.goals ?? []).filter((g) => g.name); // one whose app or tag is gone has nothing to count
  if (!data?.on || goals.length === 0) return null;
  return (
    <Panel title={t('Goals and limits · today')}>
      <div className="gl-today">
        {goals.map((g) => (
          <GoalMeter key={g.id} g={g} />
        ))}
      </div>
    </Panel>
  );
}
