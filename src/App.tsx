import { useEffect, useRef, useState } from 'react';
import { flushSync } from 'react-dom';
import { listen } from '@tauri-apps/api/event';
import { api, reportError } from './api';
import { Button, Icon, NavItem, StatusBar } from './ds/katsudo';
import type { IconName } from './ds/katsudo';
import { bytesText, dateTime, shiftDay, todayIso, useData } from './lib';
import { LiveProvider, useLive } from './live';
import { applyMotion, applyScale, applyTheme, DAY_NIGHT, reshuffle, resolveTheme, setDayNight, THEMES, type DayNight, type ThemeId } from './themes/themes';
import { Welcome } from './themes/Welcome';
import { transitionEra } from './themes/transitions';
import { Today } from './views/Today';
import { TimelineView } from './views/Timeline';
import { Applications } from './views/Applications';
import { InputView } from './views/Input';
import { Rhythm } from './views/Rhythm';
import { Network } from './views/Network';
import { UpdateNotice } from './views/Updates';
import { Import } from './views/Import';
import { Backups } from './views/Backups';
import { SettingsView } from './views/Settings';
import { Roadmap } from './views/Roadmap';
import { Palette, type Command } from './views/Palette';
import { CrashNotice, openAtProblems } from './views/Problems';
import { Uptime } from './views/Uptime';
import { WrappedView } from './views/Wrapped';
import { CompareView } from './views/Compare';
import { TagsView } from './views/Tags';
import { FlowView } from './views/Flow';
import { openReceipt, ReceiptDialog } from './views/Receipt';
import { Hanko, PAGE_KANJI } from './kanji';
import { key, t } from './words';
import { reopened } from './reopen';

type View = 'today' | 'timeline' | 'apps' | 'input' | 'rhythm' | 'network' | 'uptime' | 'wrapped' | 'compare' | 'tags' | 'flow' | 'import' | 'backups' | 'roadmap' | 'settings';

const NAV: { id: View; label: string; icon: IconName; kbd?: string }[] = [
  { id: 'today', label: t('Today'), icon: 'clock', kbd: '1' },
  { id: 'timeline', label: t('Timeline'), icon: 'timeline', kbd: '2' },
  { id: 'apps', label: t('Applications'), icon: 'apps', kbd: '3' },
  { id: 'input', label: t('Input'), icon: 'keyboard', kbd: '4' },
  { id: 'rhythm', label: t('Rhythm'), icon: 'rhythm', kbd: '5' },
  { id: 'network', label: t('Network'), icon: 'network' },
  { id: 'uptime', label: t('Uptime'), icon: 'power' },
  { id: 'wrapped', label: t('Year in review'), icon: 'calendar' },
  { id: 'compare', label: t('Compare'), icon: 'timeline' },
  { id: 'tags', label: t('Tags'), icon: 'tag' },
  { id: 'flow', label: t('Flow'), icon: 'star' },
];
const NAV_DATA: { id: View; label: string; icon: IconName }[] = [
  { id: 'import', label: t('Import'), icon: 'import' },
  { id: 'backups', label: t('Backups'), icon: 'backup' },
  { id: 'roadmap', label: t('Roadmap'), icon: 'flag' },
  { id: 'settings', label: t('Settings'), icon: 'settings' },
];

export interface Appearance {
  theme: string;
  scale: number;
  motion: boolean;
  welcome: boolean;
  /** The two eras of "Day and night", and when each begins. */
  clock: DayNight;
}

export function App() {
  const [appearance, setAppearance] = useState<Appearance | null>(null);
  const [shuffles, setShuffles] = useState(0);
  const latest = useRef<Appearance | null>(null);
  latest.current = appearance;

  useEffect(() => {
    api.settings().then(
      (s) => {
        const clock = { day: s.theme_day, night: s.theme_night, dayAt: s.day_at, nightAt: s.night_at };
        setDayNight(clock);
        setAppearance({ theme: s.theme, scale: s.ui_scale, motion: s.motion, welcome: s.welcome, clock });
      },
      () => setAppearance({ theme: 'dark', scale: 100, motion: true, welcome: true, clock: DAY_NIGHT }),
    );
    // Pause every animation while the window is hidden in the tray.
    const vis = () => document.documentElement.classList.toggle('is-hidden', document.hidden);
    vis();
    document.addEventListener('visibilitychange', vis);
    // Opened again (from the tray or the taskbar) with Shuffle on: a new era, with its transition.
    // A fresh page (after the window was unloaded) has already picked one.
    const opened = listen('katsudo-opened', () => {
      const a = latest.current;
      if (a?.theme !== 'shuffle') return;
      const from = resolveTheme('shuffle');
      const to = reshuffle();
      window.setTimeout(() => transitionEra(from, to, a.motion, () => {
        applyTheme('shuffle');
        flushSync(() => setShuffles((n) => n + 1));
      }), 120);
    });
    return () => {
      document.removeEventListener('visibilitychange', vis);
      opened.then((off) => off());
    };
  }, []);

  useEffect(() => {
    if (!appearance) return;
    applyTheme(appearance.theme);
    // An overlay set to "Match app" follows the era showing here (Mixtape resolved).
    api.setOverlayEra(resolveTheme(appearance.theme)).catch(() => {});
    // So does the window's title bar: the page's own background.
    api.setTitleBar(getComputedStyle(document.documentElement).getPropertyValue('--surface-100').trim()).catch(() => {});
    applyScale(appearance.scale);
    applyMotion(appearance.motion);
  }, [appearance, shuffles]);

  // Day and night: when the clock passes one of its two times, the other era comes in.
  const byClock = appearance?.theme === 'daynight';
  useEffect(() => {
    if (!byClock) return;
    const id = window.setInterval(() => {
      const from = document.documentElement.getAttribute('data-theme') ?? '';
      const to = resolveTheme('daynight');
      if (from === to) return;
      transitionEra(from, to, latest.current?.motion ?? true, () => {
        applyTheme('daynight');
        flushSync(() => setShuffles((n) => n + 1));
      });
    }, 20_000);
    return () => window.clearInterval(id);
  }, [byClock]);

  // A new era plays its transition: the update has to land in the DOM before the browser
  // captures the new look, so render synchronously and set the era straight away.
  const changeAppearance = (next: Appearance) => {
    const from = appearance ? resolveTheme(appearance.theme) : null;
    setDayNight(next.clock);
    if (!from || resolveTheme(next.theme) === from) return setAppearance(next);
    transitionEra(from, next.theme, next.motion, () => {
      applyTheme(next.theme);
      flushSync(() => setAppearance(next));
    });
  };

  if (!appearance) return null;
  return (
    <LiveProvider>
      <Shell appearance={appearance} onAppearance={changeAppearance} />
      <Welcome theme={resolveTheme(appearance.theme)} enabled={appearance.welcome && appearance.motion} />
    </LiveProvider>
  );
}

/** Things that didn't save, said out loud above the status bar until dismissed. */
function Notices() {
  const [notes, setNotes] = useState<{ id: number; text: string }[]>([]);
  useEffect(() => {
    let next = 0;
    const on = (e: Event) => {
      const text = (e as CustomEvent<string>).detail;
      // The same failure again (a switch flicked twice) is one note, not a pile.
      setNotes((n) => [...n.filter((x) => x.text !== text).slice(-2), { id: ++next, text }]);
    };
    window.addEventListener('katsudo-error', on);
    return () => window.removeEventListener('katsudo-error', on);
  }, []);
  return (
    <>
      {notes.map((n) => (
        <div key={n.id} className="notice" role="alert">
          <Icon name="alert" />
          <span className="text-body notice-text">{n.text}</span>
          <Button size="sm" variant="ghost" onClick={() => setNotes((all) => all.filter((x) => x.id !== n.id))}>{t('Dismiss')}</Button>
        </div>
      ))}
    </>
  );
}

type StatusItems = NonNullable<React.ComponentProps<typeof StatusBar>['items']>;

/** The status bar. The only part of the shell that follows the live counters, so the pages
 *  aren't drawn again ten times a second for one number down here. */
function LiveStatus({ tracking, items, right }: { tracking: boolean; items: StatusItems; right: string }) {
  const { live } = useLive();
  return (
    <StatusBar
      tracking={tracking}
      items={[...(live && live.kps > 0 ? [{ icon: 'keyboard' as const, label: t('{n} keys/s', { n: live.kps }) }] : []), ...items]}
      right={right}
    />
  );
}

function Shell({ appearance, onAppearance }: { appearance: Appearance; onAppearance: (a: Appearance) => void }) {
  const [view, setViewState] = useState<View>(() => (reopened() === 'settings' ? 'settings' : 'today'));
  const [timelineDay, setTimelineDay] = useState<string | null>(null);
  // Counts openings, so asking for the day already showing still goes back to it.
  const [timelineOpened, setTimelineOpened] = useState(0);
  const [palette, setPalette] = useState(false);
  const setView = (v: View) => {
    if (v === 'timeline') setTimelineDay(null);
    setViewState(v);
  };
  const openDay = (day: string) => {
    setTimelineDay(day);
    setTimelineOpened((n) => n + 1);
    setViewState('timeline');
  };
  // Started with --settings, here or by a second copy that handed the request over.
  useEffect(() => {
    const go = () => { api.takeSettingsRequest().then((want) => { if (want) setViewState('settings'); }, () => {}); };
    const off = listen('katsudo-settings', go);
    off.then(go, go);
    return () => { off.then((f) => f(), () => {}); };
  }, []);
  const openProblems = () => { openAtProblems(); setViewState('settings'); };
  const status = useData(api.status, [], 5000);
  const s = status.data;
  const theme: ThemeId = resolveTheme(appearance.theme);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        setPalette((p) => !p);
        return;
      }
      const el = e.target as HTMLElement | null;
      const typing = !!el?.closest?.('input, textarea, select, [contenteditable="true"]');
      if (typing || e.ctrlKey || e.altKey || e.metaKey || document.querySelector('[aria-modal="true"]')) return;
      const hit = NAV.find((n) => n.kbd === e.key);
      if (hit) setView(hit.id);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  const togglePause = async () => {
    try {
      await api.setPaused(s?.tracking === false ? null : 60);
    } finally {
      status.reload();
    }
  };

  const setEra = (theme: string) => {
    onAppearance({ ...appearance, theme });
    api.setSetting('theme', theme);
  };
  const commands: Command[] = [
    ...[...NAV, ...NAV_DATA].map((n) => ({
      id: `go-${n.id}`, label: n.label, icon: n.icon, hint: 'kbd' in n && n.kbd ? t('Go to · {key}', { key: String(n.kbd) }) : t('Go to'), run: () => setView(n.id),
    })),
    { id: 'problems', icon: 'alert', label: t('Problems'), hint: t('Go to · Settings'), keywords: 'error crash log report help', run: openProblems },
    {
      id: 'pause', icon: s?.tracking === false ? 'play' : 'pause', run: togglePause, keywords: 'tracking stop resume',
      label: s?.tracking === false ? t('Resume tracking') : t('Pause tracking for 1 hour'),
    },
    { id: 'backup', icon: 'backup', label: t('Back up now'), keywords: 'backup save snapshot', run: () => { api.backupNow().then(status.reload, (e) => reportError(t('The backup failed.'), e)); } },
    { id: 'receipt-today', icon: 'export', label: t('Today\'s receipt'), keywords: 'receipt print slip summary day', run: () => openReceipt(todayIso()) },
    { id: 'receipt-week', icon: 'export', label: t('This week\'s receipt'), keywords: 'receipt print slip summary week weekly statement', run: () => openReceipt(todayIso(), true) },
    { id: 'receipt-last-week', icon: 'export', label: t('Last week\'s receipt'), keywords: 'receipt print slip summary week weekly statement', run: () => openReceipt(shiftDay(todayIso(), -7), true) },
    { id: 'receipt-yesterday', icon: 'export', label: t('Yesterday\'s receipt'), keywords: 'receipt print slip summary day', run: () => {
      const d = new Date(); d.setDate(d.getDate() - 1);
      openReceipt(`${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`);
    } },
    { id: 'day-yesterday', icon: 'calendar', label: t('Yesterday on the timeline'), keywords: 'day', run: () => {
      const d = new Date(); d.setDate(d.getDate() - 1);
      openDay(`${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`);
    } },
    ...THEMES.map((e) => ({
      id: `era-${e.id}`, icon: 'star' as const, label: t('Era: {name}', { name: e.name }), hint: e.era, keywords: `theme look ${e.id} ${e.blurb}`, run: () => setEra(e.id),
    })),
    { id: 'era-mixtape', icon: 'star', label: t('Era: {name}', { name: t('Mixtape') }), hint: t('a different era each day'), keywords: 'theme look random daily', run: () => setEra('mixtape') },
    { id: 'era-shuffle', icon: 'star', label: t('Era: {name}', { name: t('Shuffle') }), hint: t('a new era every time you open Katsudō'), keywords: 'theme look random cycle shuffle', run: () => setEra('shuffle') },
    { id: 'era-daynight', icon: 'star', label: t('Era: {name}', { name: t('Day and night') }), hint: t('one era by day, another by night'), keywords: 'theme look clock time schedule auto light dark sunrise sunset evening morning', run: () => setEra('daynight') },
    {
      id: 'motion', icon: 'play', label: appearance.motion ? t('Turn animations off') : t('Turn animations on'), keywords: 'motion reduce',
      run: () => { onAppearance({ ...appearance, motion: !appearance.motion }); api.setSetting('motion', String(!appearance.motion)); },
    },
  ];

  const pausedText = s?.paused_until
    ? s.paused_until > 4e12
      ? t('Paused until resumed')
      : t('Resumes {time}', { time: new Date(s.paused_until * 1000).toTimeString().slice(0, 5) })
    : null;

  return (
    <div className="shell">
      <a className="skip-link" href="#main" onClick={(e) => { e.preventDefault(); document.getElementById('main')?.focus(); }}>{t('Skip to content')}</a>
      <aside className="sidebar">
        <div className="brand"><Hanko /><span>Katsudō</span></div>
        <button className="nav-search" aria-label={`${t('Search')}, ${t('Ctrl')} K`} onClick={() => setPalette(true)}>
          <Icon name="search" />
          <span>{t('Search')}</span>
          <kbd className="kt-kbd">{t('Ctrl')} K</kbd>
        </button>
        <nav className="nav">
          {NAV.map((n) => (
            <NavItem key={n.id} icon={n.icon} label={n.label} kbd={n.kbd} active={view === n.id} onClick={() => setView(n.id)} />
          ))}
          <div className="nav-gap" />
          {NAV_DATA.map((n) => (
            <NavItem key={n.id} icon={n.icon} label={n.label} active={view === n.id} onClick={() => setView(n.id)} />
          ))}
        </nav>
        <div className="sidebar-foot">
          <Button size="sm" icon={s?.tracking === false ? 'play' : 'pause'} onClick={togglePause}>
            {s?.tracking === false ? t('Resume tracking') : t('Pause for 1 hour')}
          </Button>
        </div>
      </aside>
      {palette && <Palette commands={commands} onClose={() => setPalette(false)} onDay={openDay} />}
      {/* The keyboard stays where it is when the page changes, so a screen reader is told which one is there now. */}
      <p className="page-said" role="status">{[...NAV, ...NAV_DATA].find((n) => n.id === view)?.label}</p>
      <main id="main" tabIndex={-1} className="main" style={{ ['--page-kanji' as string]: `"${PAGE_KANJI[view] ?? ''}"` }}>
        {view === 'today' && <Today theme={theme} bootedAt={s?.booted_at ?? null} asleep={s?.asleep_secs ?? 0} />}
        {view === 'timeline' && <TimelineView key={`${timelineDay ?? 'today'}-${timelineOpened}`} initialDay={timelineDay ?? undefined} />}
        {view === 'apps' && <Applications firstDay={s?.first_day ?? null} />}
        {view === 'input' && <InputView firstDay={s?.first_day ?? null} undated={s?.undated ?? null} />}
        {view === 'rhythm' && <Rhythm />}
        {view === 'wrapped' && <WrappedView />}
        {view === 'compare' && <CompareView />}
        {view === 'tags' && <TagsView firstDay={s?.first_day ?? null} />}
        {view === 'flow' && <FlowView firstDay={s?.first_day ?? null} />}
        {view === 'network' && <Network firstDay={s?.first_day ?? null} undated={s?.undated ?? null} />}
        {view === 'uptime' && <Uptime />}
        {view === 'import' && <Import onImported={status.reload} sources={s?.sources ?? []} />}
        {view === 'backups' && <Backups dataDir={s?.data_dir ?? ''} />}
        {view === 'roadmap' && <Roadmap />}
        {view === 'settings' &&<SettingsView status={s} appearance={appearance} onAppearance={onAppearance} />}
      </main>
      <ReceiptDialog firstDay={s?.first_day ?? null} />
      <div className="notices">
        <CrashNotice onShow={openProblems} />
        <UpdateNotice version={s?.version ?? ''} latest={s?.update ?? null} />
        <Notices />
      </div>
      <div className="statusbar">
        <LiveStatus
          tracking={s?.tracking !== false}
          items={[
            ...(s?.app_name && s.tracking ? [{ icon: 'apps' as const, label: s.app_name }] : []),
            { icon: 'database', label: `katsudo.db · ${s ? bytesText(s.db_bytes) : '…'}` },
            {
              icon: 'backup',
              label: s?.last_backup
                ? t(s.last_backup.verified ? key('Backed up {when} · verified') : key('Backed up {when} · NOT verified'), { when: dateTime(s.last_backup.created_at) })
                : t('No backup yet'),
            },
            { icon: 'lock', label: t('Local only') },
          ]}
          right={pausedText ?? (s ? (s.update ? t('v{version} · {latest} available (Settings)', { version: s.version, latest: s.update }) : `v${s.version}`) : '')}
        />
      </div>
    </div>
  );
}
