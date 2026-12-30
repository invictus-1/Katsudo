import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { t } from './words';

export interface Totals {
  active_secs: number;
  keys: number;
  clicks: number;
  scrolls: number;
  distance_m: number;
  download: number;
  upload: number;
  uptime_ms: number;
}
export interface DaySummary extends Totals { day: string }
export interface LaneSeg { from: number; to: number; ref: number; source: number }
export interface AppTotal { app_id: number; name: string; seconds: number; keys: number; clicks: number }
export interface DayView {
  day: string;
  totals: Totals;
  activity: LaneSeg[];
  apps_lane: LaneSeg[];
  docs_lane: LaneSeg[];
  tags_lane: LaneSeg[];
  /** Time tagged by your rules (ref = tag id). */
  rule_tags: LaneSeg[];
  names: Record<string, string>;
  titles: Record<string, string>;
  apps: AppTotal[];
  hourly: { hour: number; keys: number; clicks: number }[];
  week: DaySummary[];
  flow: DayFlow;
}
export interface FlowSession {
  start: number;
  end: number;
  /** A tag id (> 0), or minus an app id. */
  task: number;
  app_id: number;
  focus: number;
  breaks: number;
  /** The tag's name or the app's. */
  label: string;
  /** The tag's colour; null for an app. */
  color: string | null;
  /** The app used most. */
  app: string;
}
export interface DayFlow {
  /** from/to in hours from the day's midnight. */
  sessions: (FlowSession & { from: number; to: number })[];
  /** Flow seconds on each of the seven days ending with this one. */
  week: number[];
  /** The session you're in right now. */
  now: FlowSession | null;
}
export interface FlowTask { task: number; label: string; color: string | null; secs: number; sessions: number }
export interface FlowReport {
  minutes: number;
  total: number;
  count: number;
  active: number;
  days: [string, number][];
  /** [weekday, Monday first][hour]: seconds in flow. */
  week_hours: number[][];
  tasks: FlowTask[];
  skipped: FlowTask[];
  longest: FlowSession[];
  untagged: boolean;
}
/** Position (the key's US id) -> [key id it types, legend], where the layout in use differs. */
export interface KeyLayout { us: boolean; keys: Record<string, [string, string]> }
export interface Update { current: string; latest: string; newer: boolean; url: string; notes: string; size: number }
export interface Pc { device: string; name: string; first_day: string | null; last_day: string | null; imported_at: number | null }
export interface Pcs { this: Pc; others: Pc[]; sync_dir: string | null; last_sync: number | null }
export interface AppKeys { app_id: number; name: string; total: number; keys: Record<string, number> }
/** Presses per controller button in one app, by kind: 0 Xbox, 1 PlayStation, 2 any other. */
export interface AppPads { app_id: number; name: string; total: number; kinds: Record<string, Record<string, number>> }
/** One uptime; no end while it lasts. kind: 0 full start, 1 Fast Startup, 2 out of hibernation. */
export interface Run { start: number; end: number | null; on_secs: number; asleep_secs: number; kind: number | null }
export interface Streak { days: number; from: string | null; to: string | null }
export interface UptimeView { now: Run | null; longest: Run | null; shortest: Run | null; runs: Run[]; starts: number; streak: Streak; best: Streak; spread: boolean }
export interface RangeView { days: DaySummary[]; apps: AppTotal[] }
/** A daily target ("goal": at least) or cap ("limit": at most) for an app or a tag. */
export interface Goal { id: number; kind: 'app' | 'tag'; target: number; mode: 'goal' | 'limit'; minutes: number }
/** A goal with its day so far. The name is empty when the app or tag is gone; the color is a tag's. */
export interface GoalProgress extends Goal { name: string; color: string; seconds: number }
export interface GoalsView { on: boolean; goals: GoalProgress[] }
export interface Stat { label: string; value: string }
export interface SourceInfo { id: number; kind: string; label: string; path: string | null; created_at: number; summary: Stat[] | null }
export interface BackupInfo { file: string; created_at: number; size: number; verified: boolean; kind: string; note: string | null }
export interface Status {
  today: string;
  tracking: boolean;
  paused_until: number | null;
  active: boolean;
  app_name: string | null;
  db_bytes: number;
  data_dir: string;
  db_path: string;
  first_day: string | null;
  /** Lifetime amounts with no dates (WhatPulse totals beyond its pulse history). */
  undated: Undated;
  last_backup: BackupInfo | null;
  sources: SourceInfo[];
  version: string;
  /** When Windows last started (Unix seconds). */
  /** When the PC came on, and how long it has slept since. */
  booted_at: number | null;
  asleep_secs: number;
  /** A newer version a check found. */
  update: string | null;
}
export interface Tag { id: number; name: string; color: 'amber' | 'cyan' | 'rose' | 'lime' | 'sky' | string }
export interface TagRule { field: 'app' | 'title'; op: 'is' | 'contains'; value: string; tag_id: number }
export interface TagReport {
  totals: Record<string, number>;
  days: [string, Record<string, number>][];
  untagged_apps: [string, number][];
  untagged_sites: [string, number][];
}
export interface WrappedNamed { name: string; secs: number }
export interface ComparePeriod {
  from: string;
  to: string;
  totals: Totals;
  active_days: number;
  days: DaySummary[];
  hours: number[];
  apps: WrappedNamed[];
  sites: WrappedNamed[];
  flow_secs: number;
  flow_sessions: number;
}
export interface Wrapped {
  year: number;
  years: number[];
  totals: { active_secs: number; keys: number; clicks: number; scrolls: number; distance_m: number; download: number; upload: number; uptime_ms: number };
  days_tracked: number;
  longest_day: { day: string; value: number } | null;
  most_keys_day: { day: string; value: number } | null;
  /** Length, first day, last day. */
  streak: [number, string | null, string | null];
  top_apps: WrappedNamed[];
  new_apps: number;
  top_new_app: WrappedNamed | null;
  top_sites: WrappedNamed[];
  keys: Record<string, number>;
  hours: number[];
  weekdays: number[];
  months: [number, number][];
  rhythm: { secs: number; games: WrappedNamed[]; sessions: number; peak_kps: number; best_stream: number };
  prev: Wrapped['totals'] | null;
  prev_days: number;
}
export interface SearchHit {
  kind: 'app' | 'title';
  id: number;
  name: string;
  app: string | null;
  secs: number;
  first: string | null;
  last: string | null;
  days: number;
}
export interface SearchDetail {
  secs: number; first: string | null; last: string | null; days: number;
  busiest: [string, number][];
  years: [string, number][];
}
export interface OverlayConfig {
  enabled: boolean;
  /** Key names separated by spaces, e.g. "Z X". */
  keys: string;
  show: string;
  era: string;
  speed: number;
}
export interface OverlayStatus { config: OverlayConfig; url: string; running: boolean; error: string | null }
export interface RhythmSession {
  id: number; app_id: number; app: string; start: number; end: number;
  keys: number; peak_kps: number; best_stream: number; streams: number;
}
export interface RhythmBest {
  app_id: number; app: string; sessions: number; seconds: number; keys: number;
  peak_kps: number; peak_at: number; best_stream: number; stream_at: number; most_keys: number;
}
export interface RhythmOverview {
  sessions: RhythmSession[];
  bests: RhythmBest[];
  apps: { key: string; name: string; game: boolean; known: boolean; keys: number }[];
  /** Keys in a second that count as streaming. */
  stream_kps: number;
}
export interface RhythmLive {
  app_id: number; app: string; started: number; keys: number; peak_kps: number;
  best_stream: number; stream: number;
  /** Keys per second for the last two minutes, oldest first. */
  recent: number[];
}
export interface Screen { x: number; y: number; w: number; h: number; primary: boolean }
/** Pointer heatmap: squares of `cell` pixels, each [x, y, clicks, moves] in square units. */
export interface MouseMap { cell: number; screens: Screen[]; cells: [number, number, number, number][] }
export interface Undated {
  keys: number;
  clicks: number;
  scrolls: number;
  distance_m: number;
  download: number;
  upload: number;
  uptime_ms: number;
}
export interface Settings {
  idle_minutes: number;
  track_titles: boolean;
  skip_private: boolean;
  /** The browsers found on this PC, and which of them are never recorded (saved as `never_record`, a JSON list of keys). */
  browsers: { key: string; name: string; never: boolean }[];
  never_record?: string;
  private_seconds: number;
  track_input: boolean;
  /** Calls (mic or camera in use) and videos count as present. */
  presence_aware: boolean;
  /** Check for a new version once a day (on unless turned off). */
  update_auto: boolean;
  nightly_backup: boolean;
  /** Katsudō's language: a tag, or "" for the one of Windows. */
  language: string;
  theme: string;
  ui_scale: number;
  welcome: boolean;
  motion: boolean;
  /** JSON: { starred: string[], mine: { id, title, created }[] } */
  roadmap: string;
  /** Shortest flow session, in minutes. */
  flow_minutes: number;
  /** Write-only: the folder every PC syncs through ("" for none). */
  sync_dir?: string;
  /** Finger maps (JSON, see hands.ts). */
  hands: string;
  /** Break nudges: off by default. */
  break_nudges: boolean;
  /** Minutes of unbroken activity before a nudge. */
  break_minutes: number;
  /** Write-only: JSON list of flow tasks that don't count (the Flow page reads them from its report). */
  flow_skip?: string;
  /** Goals and limits: off by default. */
  goals_on: boolean;
  /** A note above the tray when one is reached. */
  goal_notes: boolean;
  /** JSON: Goal[]. */
  goals: string;
  /** The "Day and night" era: the two eras, and when each begins ("HH:MM"). */
  theme_day: string;
  theme_night: string;
  day_at: string;
  night_at: string;
}
export interface Live { keys_today: number; clicks_today: number; kps: number; peak_kps: number }
export interface ScanResult {
  kind: string;
  path: string;
  first_day: string | null;
  last_day: string | null;
  days: number;
  stats: Stat[];
  notes: string[];
  overlap_days: number;
  previous_import: number | null;
}
export interface ImportProgress { kind: string; phase: string; done: number; total: number }
export interface ImportOutcome { kind: string; result: Stat[] | null; error: string | null }
export interface ImportStatus { running: ImportProgress | null; last: ImportOutcome | null }
export interface AccountComputer {
  id: number;
  name: string;
  os: string | null;
  archived: boolean;
  pulses: number;
  last_pulse: string | null;
  keys: number;
  clicks: number;
  /** 'this-pc', the device of an imported Katsudō PC ('pc:…'), or 'other'. */
  suggested: string;
}
export interface AccountScan {
  username: string;
  first_pulse: string | null;
  last_pulse: string | null;
  pulses: number;
  stats: Stat[];
  computers: AccountComputer[];
  /** Other PCs whose Katsudō history is already here: a computer may be one of them. */
  pcs: { device: string; name: string }[];
  previous_import: number | null;
}
/** 'this-pc', 'other', 'skip', or the device of an imported Katsudō PC ('pc:…'). */
export type AccountRole = string;

/** Something the user changed didn't take: say so, wherever it was changed. The shell shows it. */
export function reportError(what: string, e: unknown) {
  window.dispatchEvent(new CustomEvent<string>('katsudo-error', { detail: `${what} ${String(e)}` }));
}
/** A write the caller may not wait for: a failure is shown instead of vanishing. */
function saving<T>(what: string, p: Promise<T>): Promise<T> {
  p.catch((e) => reportError(what, e));
  return p;
}

export const api = {
  day: (day: string) => invoke<DayView>('get_day', { day }),
  range: (from: string, to: string) => invoke<RangeView>('get_range', { from, to }),
  days: (from: string, to: string) => invoke<DaySummary[]>('get_days', { from, to }),
  keys: (from: string, to: string) => invoke<Record<string, number>>('get_keys', { from, to }),
  appKeys: (from: string, to: string) => invoke<AppKeys[]>('get_app_keys', { from, to }),
  pads: (from: string, to: string) => invoke<AppPads[]>('get_pads', { from, to }),
  uptime: () => invoke<UptimeView>('get_uptime'),
  pcs: () => invoke<Pcs>('get_pcs'),
  exportPc: (path: string) => invoke<void>('export_pc', { path }),
  removePc: (device: string) => invoke<void>('remove_pc', { device }),
  syncNow: () => invoke<string[]>('sync_now'),
  checkUpdate: () => invoke<Update>('check_update'),
  keyLayout: () => invoke<KeyLayout>('get_key_layout'),
  installUpdate: () => invoke<void>('install_update'),
  mouse: (from: string, to: string) => invoke<MouseMap>('get_mouse', { from, to }),
  rhythm: () => invoke<RhythmOverview>('get_rhythm'),
  overlay: () => invoke<OverlayStatus>('get_overlay'),
  searchPrepare: () => invoke<void>('search_prepare'),
  tags: () => invoke<{ tags: Tag[]; rules: TagRule[]; building: boolean }>('get_tags'),
  saveTags: (tags: Tag[], rules: TagRule[]) => invoke<{ tags: Tag[]; rules: TagRule[]; building: boolean }>('save_tags', { tags, rules }),
  tagReport: (from: string, to: string) => invoke<TagReport>('tag_report', { from, to }),
  flowReport: (from: string, to: string) => invoke<FlowReport>('flow_report', { from, to }),
  wrapped: (year: number | null) => invoke<Wrapped>('get_wrapped', { year }),
  compare: (a: { from: string; to: string }, b: { from: string; to: string }) =>
    invoke<{ a: ComparePeriod; b: ComparePeriod }>('get_compare', { aFrom: a.from, aTo: a.to, bFrom: b.from, bTo: b.to }),
  searchHistory: (q: string) => invoke<{ hits: SearchHit[]; ready: boolean }>('search_history', { q }),
  searchDetail: (kind: string, id: number) => invoke<SearchDetail>('search_detail', { kind, id }),
  setOverlay: (config: OverlayConfig) => invoke<OverlayStatus>('set_overlay', { config }),
  setOverlayEra: (era: string) => invoke<void>('set_overlay_era', { era }),
  setTitleBar: (color: string) => invoke<void>('set_title_bar', { color }),
  rhythmSeries: (id: number) => invoke<number[]>('get_rhythm_series', { id }),
  rhythmLive: () => invoke<RhythmLive | null>('get_rhythm_live'),
  setRhythmGame: (key: string, game: boolean) => saving(t('That change wasn’t saved.'), invoke<void>('set_rhythm_game', { key, game })),
  status: () => invoke<Status>('get_status'),
  takeSettingsRequest: () => invoke<boolean>('take_settings_request'),
  live: () => invoke<Live>('get_live'),
  setPaused: (minutes: number | null) => saving(t('Tracking couldn’t be paused or resumed.'), invoke<void>('set_paused', { minutes })),
  settings: () => invoke<Settings>('get_settings'),
  /** `quiet`: the caller shows a failure itself. */
  setSetting: (key: keyof Settings, value: string, quiet = false) =>
    quiet ? invoke<void>('set_setting', { key, value }) : saving(t('That setting wasn’t saved.'), invoke<void>('set_setting', { key, value })),
  autostart: () => invoke<boolean>('get_autostart'),
  setAutostart: (enabled: boolean) => saving(t('Windows didn’t take that change.'), invoke<void>('set_autostart', { enabled })),
  admin: () => invoke<{ wanted: boolean; working: boolean }>('get_admin'),
  setAdmin: (enabled: boolean) => invoke<void>('set_admin', { enabled }),
  openLink: (url: string) => invoke<void>('open_link', { url }),
  nudgePreview: () => saving(t('The nudge couldn’t be shown.'), invoke<void>('nudge_preview')),
  goals: (day: string) => invoke<GoalsView>('get_goals', { day }),
  goalPreview: () => saving(t('The note couldn’t be shown.'), invoke<void>('goal_preview')),
  detect: () => invoke<[string, string][]>('import_detect'),
  scan: (kind: string, path: string) => invoke<ScanResult>('import_scan', { kind, path }),
  runImport: (kind: string, path: string) => invoke<Stat[]>('import_run', { kind, path }),
  cancelImport: () => invoke<void>('import_cancel'),
  importStatus: () => invoke<ImportStatus>('import_status'),
  wpScan: (user: string, token: string) => invoke<AccountScan>('wp_account_scan', { user, token }),
  wpImport: (user: string, token: string, choices: { computer_id: number; name: string; role: AccountRole }[]) =>
    invoke<Stat[]>('wp_account_import', { user, token, choices }),
  backups: () => invoke<BackupInfo[]>('list_backups'),
  backupNow: () => invoke<BackupInfo>('backup_now'),
  restore: (file: string) => invoke<string | null>('restore_backup', { file }),
  onImportProgress: (cb: (p: ImportProgress) => void): Promise<UnlistenFn> =>
    listen<ImportProgress>('import-progress', (e) => cb(e.payload)),
  onImportFinished: (cb: (o: ImportOutcome) => void): Promise<UnlistenFn> =>
    listen<ImportOutcome>('import-finished', (e) => cb(e.payload)),
};
