import { revealItemInDir } from '@tauri-apps/plugin-opener';
import { useState } from 'react';
import { api, type Status } from '../api';
import type { Appearance } from '../App';
import { Button, Panel, Segmented, Switch } from '../ds/katsudo';
import { bytesText, useData } from '../lib';
import { THEMES, resolveTheme } from '../themes/themes';
import { GoalsPanel } from './Goals';
import { ProblemsPanel } from './Problems';
import { UpdatesPanel } from './Updates';

const SCALES = [90, 100, 115, 130, 150, 175];

export function SettingsView({ status, appearance, onAppearance }: {
  status: Status | null;
  appearance: Appearance;
  onAppearance: (a: Appearance) => void;
}) {
  const { data } = useData(api.settings, []);
  type Recording = 'track_titles' | 'track_input' | 'skip_private';
  const [saved, setSaved] = useState<Partial<Record<Recording, boolean>>>({});
  const [saving, setSaving] = useState(false);
  const record = async (key: Recording, value: boolean) => {
    if (saving) return;
    setSaving(true);
    try {
      await api.setSetting(key, String(value));
      setSaved((old) => ({ ...old, [key]: value }));
    } catch {
      // The API reports the failure. Keep showing the last confirmed setting.
    } finally {
      setSaving(false);
    }
  };
  const [neverSaved, setNeverSaved] = useState<string[] | null>(null);
  const never = neverSaved ?? data?.browsers.filter((b) => b.never).map((b) => b.key) ?? [];
  const recordBrowser = async (key: string, leaveOut: boolean) => {
    if (saving) return;
    setSaving(true);
    const next = never.filter((k) => k !== key).concat(leaveOut ? [key] : []);
    try {
      await api.setSetting('never_record', JSON.stringify(next));
      setNeverSaved(next);
    } catch {
      // As above: the last confirmed choice stays.
    } finally {
      setSaving(false);
    }
  };
  const autostartData = useData(api.autostart, []);
  const adminData = useData(api.admin, []);
  const [adminNote, setAdminNote] = useState<string | null>(null);
  // If Windows can't be asked, show the page with both off rather than nothing at all.
  const autostart = { ...autostartData, data: autostartData.data ?? (autostartData.error ? false : null) };
  const admin = { ...adminData, data: adminData.data ?? (adminData.error ? { wanted: false, working: false } : null) };
  if (!data || autostart.data === null || admin.data === null) return <div className="page" />;
  const seconds = data.private_seconds ?? 0;
  const privateTime = `${Math.floor(seconds / 3600)}h ${Math.floor(seconds / 60) % 60}m ${seconds % 60}s`;
  const setAdmin = (v: boolean) => {
    setAdminNote('Windows asks for your OK…');
    api.setAdmin(v).then(() => setAdminNote(null), (e) => setAdminNote(String(e))).finally(admin.reload);
  };
  const adminHint = adminNote
    ?? (admin.data.wanted && !admin.data.working
      ? 'On, but the counter isn\'t running, so input in apps run as administrator isn\'t counted. Turn it off and on to try again.'
      : 'Many games, often those with anti-cheat, run as administrator and hide their keys and clicks. A small counter that runs as administrator counts them (Windows asks once, and antivirus programs may too). Which keys they were follows in batches, and the stream overlay can\'t show single keys there.');

  const set = (patch: Partial<Appearance>, key: 'theme' | 'ui_scale' | 'motion' | 'welcome', value: string) => {
    onAppearance({ ...appearance, ...patch });
    api.setSetting(key, value);
  };
  const today = resolveTheme('mixtape');
  const clock = appearance.clock;
  const eraOf = (id: string) => THEMES.find((t) => t.id === id) ?? THEMES[0];
  const setClock = (patch: Partial<Appearance['clock']>, key: 'theme_day' | 'theme_night' | 'day_at' | 'night_at', value: string) => {
    if (!value) return; // a time being typed, not one yet
    onAppearance({ ...appearance, clock: { ...clock, ...patch } });
    api.setSetting(key, value);
  };

  return (
    <div className="page">
      <div className="page-head"><h1 className="display-lg">Settings</h1></div>

      <Panel title="Era">
        <div className="themes">
          {THEMES.map((t) => (
            <button key={t.id} type="button" className={`theme-card${appearance.theme === t.id ? ' is-on' : ''}`}
              aria-pressed={appearance.theme === t.id} onClick={() => set({ theme: t.id }, 'theme', t.id)}>
              <div className="theme-swatches">{t.swatches.map((c) => <i key={c} style={{ background: c }} />)}</div>
              <div className="row"><span className="text-strong">{t.name}</span><span className="data-sm theme-era">{t.era}</span></div>
              <span className="text-small muted">{t.blurb}</span>
            </button>
          ))}
          <button type="button" className={`theme-card${appearance.theme === 'mixtape' ? ' is-on' : ''}`}
            aria-pressed={appearance.theme === 'mixtape'} onClick={() => set({ theme: 'mixtape' }, 'theme', 'mixtape')}>
            <div className="theme-swatches">{THEMES.map((t) => <i key={t.id} style={{ background: t.swatches[1] }} />)}</div>
            <div className="row"><span className="text-strong">Mixtape</span><span className="data-sm theme-era">Every era</span></div>
            <span className="text-small muted">A different era each day. Today: {THEMES.find((t) => t.id === today)?.name}.</span>
          </button>
          <button type="button" className={`theme-card${appearance.theme === 'shuffle' ? ' is-on' : ''}`}
            aria-pressed={appearance.theme === 'shuffle'} onClick={() => set({ theme: 'shuffle' }, 'theme', 'shuffle')}>
            <div className="theme-swatches">{[...THEMES].reverse().map((t) => <i key={t.id} style={{ background: t.swatches[2] }} />)}</div>
            <div className="row"><span className="text-strong">Shuffle</span><span className="data-sm theme-era">Every era</span></div>
            <span className="text-small muted">A new era, picked at random, every time you open Katsudō.{appearance.theme === 'shuffle' ? ` Now: ${THEMES.find((t) => t.id === resolveTheme('shuffle'))?.name}.` : ''}</span>
          </button>
          <button type="button" className={`theme-card${appearance.theme === 'daynight' ? ' is-on' : ''}`}
            aria-pressed={appearance.theme === 'daynight'} onClick={() => set({ theme: 'daynight' }, 'theme', 'daynight')}>
            <div className="theme-swatches">{[...eraOf(clock.day).swatches, ...eraOf(clock.night).swatches].map((c, i) => <i key={i} style={{ background: c }} />)}</div>
            <div className="row"><span className="text-strong">Day and night</span><span className="data-sm theme-era">By the clock</span></div>
            <span className="text-small muted">{eraOf(clock.day).name} from {clock.dayAt}, {eraOf(clock.night).name} from {clock.nightAt}.</span>
          </button>
        </div>
        {appearance.theme === 'daynight' && (
          <div className="dn-row">
            <span className="dn-pair">
              <label className="text-body" htmlFor="dn-day">By day</label>
              <select id="dn-day" value={clock.day} onChange={(e) => setClock({ day: e.target.value }, 'theme_day', e.target.value)}>
                {THEMES.map((t) => <option key={t.id} value={t.id}>{t.name}</option>)}
              </select>
              <label className="text-body" htmlFor="dn-day-at">from</label>
              <input id="dn-day-at" type="time" value={clock.dayAt} onChange={(e) => setClock({ dayAt: e.target.value }, 'day_at', e.target.value)} />
            </span>
            <span className="dn-pair">
              <label className="text-body" htmlFor="dn-night">By night</label>
              <select id="dn-night" value={clock.night} onChange={(e) => setClock({ night: e.target.value }, 'theme_night', e.target.value)}>
                {THEMES.map((t) => <option key={t.id} value={t.id}>{t.name}</option>)}
              </select>
              <label className="text-body" htmlFor="dn-night-at">from</label>
              <input id="dn-night-at" type="time" value={clock.nightAt} onChange={(e) => setClock({ nightAt: e.target.value }, 'night_at', e.target.value)} />
            </span>
          </div>
        )}
      </Panel>

      <div className="split-even">
        <Panel title="Display">
          <div className="settings-list">
            <div className="setting-row">
              <div>
                <div className="text-body">Interface scale</div>
                <div className="text-small faint">Bigger on 4K screens. Applies at once.</div>
              </div>
              <Segmented label="Interface scale" value={String(appearance.scale)}
                options={SCALES.map((s) => ({ value: String(s), label: `${s}%` }))}
                onChange={(v) => set({ scale: Number(v) }, 'ui_scale', v)} />
            </div>
            <Switch checked={appearance.theme === 'shuffle'} label="Shuffle eras"
              hint="A new era, at random, every time you open Katsudō from the tray or the taskbar. Off keeps the era you're on."
              onChange={(v) => { const keep = resolveTheme(appearance.theme); set({ theme: v ? 'shuffle' : keep }, 'theme', v ? 'shuffle' : keep); }} />
            <Switch checked={appearance.motion} label="Animations"
              hint="The era's moving art. Paused whenever the window is hidden, so it costs nothing in the tray."
              onChange={(v) => set({ motion: v }, 'motion', String(v))} />
            <Switch checked={appearance.welcome} label="Welcome on launch"
              hint="The era's short intro when Katsudō opens. Any key or click skips it."
              onChange={(v) => set({ welcome: v }, 'welcome', String(v))} />
          </div>
        </Panel>

        <Panel title="Tracking">
          <div className="settings-list">
            <Switch defaultChecked={autostart.data} label="Start with Windows"
              hint="Opens in the tray when you sign in, so no day goes untracked. Closing the window keeps it running."
              onChange={(v) => api.setAutostart(v).catch(() => autostart.reload())} />
            <Switch disabled={saving} checked={saved.track_input ?? data.track_input} label="Count keys and clicks"
              hint="Counts presses per key and per app. Never records what you type or in what order."
              onChange={(v) => record('track_input', v)} />
            <Switch checked={admin.data.wanted} label="Count in apps run as administrator" hint={adminHint} onChange={setAdmin} />
            <Switch defaultChecked={data.presence_aware} label="Calls and videos count as present"
              hint="While the microphone or camera is in use, or a video keeps the screen on, you aren't marked away for not typing. Break nudges wait for calls to end."
              onChange={(v) => api.setSetting('presence_aware', String(v))} />
            <Switch disabled={saving} checked={saved.track_titles ?? data.track_titles} label="Record window titles"
              hint="Off: only app names are stored, and the Documents lane stays empty."
              onChange={(v) => record('track_titles', v)} />
            <Switch disabled={saving} checked={saved.skip_private ?? data.skip_private ?? true} label="Skip private browser windows"
              hint={`Only anonymous time is kept for detected windows. Unmarked windows can be missed. Private browsing total · ${privateTime}`}
              onChange={(v) => record('skip_private', v)} />
            {data.browsers.length > 0 && (
              <div className="never-list" role="group" aria-label="Browsers that are never recorded">
                <div>
                  <div className="text-body">Browsers that are never recorded</div>
                  <div className="text-small faint">Of a browser you turn on here nothing new is kept: no time, no window titles, no keys or clicks. What was recorded before stays.</div>
                </div>
                {data.browsers.map((b) => (
                  <Switch key={b.key} disabled={saving} checked={never.includes(b.key)} label={b.name} onChange={(v) => recordBrowser(b.key, v)} />
                ))}
              </div>
            )}
            <div className="setting-row">
              <div>
                <div className="text-body">Count as away after</div>
                <div className="text-small faint">No keyboard or mouse input for this long.</div>
              </div>
              <Segmented label="Away after" defaultValue={String(data.idle_minutes)}
                options={['2', '5', '10', '15'].map((m) => ({ value: m, label: `${m} min` }))}
                onChange={(v) => api.setSetting('idle_minutes', v)} />
            </div>
            <div className="setting-row">
              <div>
                <div className="text-body">Flow needs at least</div>
                <div className="text-small faint">The shortest stretch on one task that counts as a flow session.</div>
              </div>
              <Segmented label="Flow needs at least" defaultValue={String(data.flow_minutes)}
                options={['15', '25', '45', '60'].map((m) => ({ value: m, label: `${m} min` }))}
                onChange={(v) => api.setSetting('flow_minutes', v)} />
            </div>
            <Switch defaultChecked={data.break_nudges} label="Break nudges"
              hint="After a long stretch without a break, a small note above the tray suggests one. Never during a flow session, a game or anything fullscreen; sooner after hard typing. Going away for a few minutes resets it."
              onChange={(v) => api.setSetting('break_nudges', String(v))} />
            <div className="setting-row">
              <div>
                <div className="text-body">Nudge after</div>
                <div className="text-small faint">Unbroken time at the computer. <button className="link-button" onClick={() => api.nudgePreview()}>Show me one</button></div>
              </div>
              <Segmented label="Nudge after" defaultValue={String(data.break_minutes)}
                options={['45', '60', '90', '120'].map((m) => ({ value: m, label: Number(m) < 60 ? `${m} min` : `${Number(m) / 60} h`.replace('1.5 h', '1½ h') }))}
                onChange={(v) => api.setSetting('break_minutes', v)} />
            </div>
          </div>
        </Panel>
      </div>

      <GoalsPanel settings={data} />

      <Panel title="Data">
        <div className="settings-list">
          <div className="setting-row">
            <div>
              <div className="text-body">Database{status ? ` · ${bytesText(status.db_bytes)}` : ''}</div>
              <div className="path">{status?.db_path}</div>
            </div>
            {status && <Button icon="database" onClick={() => revealItemInDir(status.db_path)}>Show in Explorer</Button>}
          </div>
          <p className="text-small faint">One SQLite file on this machine, readable by any SQLite tool. Nothing is sent anywhere.</p>
        </div>
      </Panel>
      <UpdatesPanel version={status?.version ?? ''} found={status?.update ?? null} auto={data.update_auto} />
      <ProblemsPanel />
      <Panel title="Licence">
        <p className="text-small faint">
          © 2026 invictus-1. Katsudō is free software under the GPLv3 with additional terms, and comes without any warranty. The full
          texts are in the licences folder where Katsudō is installed. If you paid someone for Katsudō, the money didn't go to the people who made it.
        </p>
      </Panel>
    </div>
  );
}
