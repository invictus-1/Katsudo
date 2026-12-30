// The roadmap shown in the app. Edit here as plans change; stars and your own ideas are
// saved locally (setting "roadmap") and never leave the machine.

import { t } from './words';

export type Stage = 'done' | 'next' | 'planned' | 'idea';
export type Area = 'Tracking' | 'Insight' | 'Rhythm' | 'Look & feel' | 'Data' | 'Performance' | 'Polish';

/** How an area is shown. */
export const areaName = (a: Area) => ({
  Tracking: t('Tracking'), Insight: t('Insight'), Rhythm: t('Rhythm'), 'Look & feel': t('Look & feel'), Data: t('Data'), Performance: t('Performance'), Polish: t('Polish||finishing touches'),
})[a];

export interface RoadmapItem {
  id: string;
  title: string;
  blurb: string;
  stage: Stage;
  area: Area;
  version?: string;
}

export const STAGES: { id: Stage; title: string; note: string }[] = [
  { id: 'next', title: t('Next up'), note: t('Being built or about to be.') },
  { id: 'planned', title: t('Planned'), note: t('Agreed, on the road to 1.0. Star to move something up.') },
  { id: 'idea', title: t('Your ideas'), note: t('Add anything here. Star what matters most; stars move things up everywhere.') },
  { id: 'done', title: t('Shipped'), note: t('In your hands.') },
];

export const ROADMAP: RoadmapItem[] = [
  // ---- shipped ----
  { id: 'import', stage: 'done', area: 'Data', version: '0.1', title: t('ManicTime and WhatPulse import'), blurb: t('Read-only, transactional, replaces itself on re-import. 7 years in under a minute.') },
  { id: 'backups', stage: 'done', area: 'Data', version: '0.1', title: t('Verified daily backups'), blurb: t('Integrity-checked snapshots, 14 daily and 8 weekly, safety snapshots before imports and restores.') },
  { id: 'live', stage: 'done', area: 'Rhythm', version: '0.2', title: t('Live, exact key counting'), blurb: t('Counted on key-down, 18 ns per press, a keys-per-second meter sampled every 20 ms.') },
  { id: 'setup', stage: 'done', area: 'Polish', version: '0.3', title: t('Bespoke installer'), blurb: t('Its own animated setup in a random era each run, a matching uninstaller, clean upgrades that save before closing.') },
  { id: 'tips', stage: 'done', area: 'Rhythm', version: '0.3', title: t('Instant key read-outs'), blurb: t('Hover any key or calendar day and its count pops up at once.') },
  { id: 'install', stage: 'done', area: 'Polish', version: '0.2', title: t('Installer, autostart, tray'), blurb: t('Per-user installer with era art, starts with Windows in the tray, one copy at a time.') },

  // ---- next ----
  { id: 'wp-account', stage: 'done', area: 'Data', version: '0.4', title: t('Your whole WhatPulse account'), blurb: t('Every computer you ever pulsed from, archived ones too, back to day one, through your WhatPulse API key. Then you can leave WhatPulse.') },
  { id: 'roadmap', stage: 'done', area: 'Polish', version: '0.2', title: t('This roadmap'), blurb: t('Planned work and ideas inside the app, with stars and your own notes.') },
  { id: 'layouts', stage: 'done', area: 'Rhythm', version: '0.5', title: t('Full keyboard layouts'), blurb: t('60%, TKL and full size with the F-row, navigation keys, arrows and numpad. Native tracking tells numpad keys apart from their twins.') },
  { id: 'net-ranges', stage: 'done', area: 'Insight', version: '0.5', title: t('Network by day, week, month, year and all time'), blurb: t('The same ranges as Input, with busiest days per range.') },
  { id: 'eras', stage: 'done', area: 'Look & feel', version: '0.2', title: t('Eras and welcomes'), blurb: t('Phosphor, Arcade, Synthwave, Beige Box, Night shift, Paper and Mixtape, each with its own intro.') },
  { id: 'a11y', stage: 'done', area: 'Polish', version: '0.19', title: t('Accessibility pass'), blurb: t('Every era passes WCAG AA contrast and every page passes an automated WCAG 2.1 audit: a skip link, focus rings everywhere, dialogs that take and return focus, labels on charts, and Windows reduced motion respected app-wide.') },
  { id: 'optimize', stage: 'done', area: 'Performance', version: '0.18', title: t('Optimization pass'), blurb: t('The window unloads a minute after it goes to the tray (about 35 MB instead of about 450), never loads at all when started at sign-in, and background threads mostly sleep while you are not typing.') },
  { id: 'shuffle', stage: 'done', area: 'Look & feel', version: '0.18', title: t('Shuffle eras'), blurb: t('A new era at random every time you open Katsudō, from the tray or the taskbar, with its transition.') },
  { id: 'app-keys', stage: 'done', area: 'Rhythm', version: '0.18', title: t('Per-app keyboard heatmaps'), blurb: t('Pick any app above the keyboard heatmap to see only its keys, with its most pressed keys and its share of all your typing.') },
  { id: 'ergonomics', stage: 'done', area: 'Rhythm', version: '0.17', title: t('Hand and finger balance'), blurb: t('Left vs right, the load on each finger, home row vs reaching. Fingers come from a finger map: touch typing or gaming, per app, with any key moved to the finger you really use.') },
  { id: 'more-eras', stage: 'done', area: 'Look & feel', version: '0.16', title: t('More eras'), blurb: t('Ten more, from 1645 to somewhere else: Ronin, Ukiyo-e, Steampunk, Ramen shop, Anime, Cyberpunk, Starship, Signal, Vapor and Vapor night, each with its own art, welcome and transition.') },
  { id: 'breaks', stage: 'done', area: 'Tracking', version: '0.15', title: t('Gentle break nudges'), blurb: t('Opt-in: after a long stretch without a break, a small note above the tray. Waits out flow, games and fullscreen, comes sooner after hard typing, never repeats until you have had a break.') },
  { id: 'transitions', stage: 'done', area: 'Look & feel', version: '0.14', title: t('Era transitions'), blurb: t('Switching era plays a piece of the one you pick: CRT power-off, pixel dissolve, VHS tracking roll, a Windows 95 window zoom, or a reveal from your click.') },
  { id: 'receipt', stage: 'done', area: 'Look & feel', version: '0.13', title: t('Daily receipt'), blurb: t('A thermal-receipt slip for any day, itemised by app with keys per minute, departments from your tags, flow and a real barcode; print it or save it as an image.') },
  { id: 'flow', stage: 'done', area: 'Insight', version: '0.12', title: t('Flow detection'), blurb: t('Deep-work stretches found automatically (one task, no long breaks or switching), with your best hours, longest sessions and a Flow lane on the timeline.') },
  { id: 'tags', stage: 'done', area: 'Tracking', version: '0.11', title: t('Tags and rules'), blurb: t('Tag time by app, window title, document or site; rules apply to your whole history in seconds, sites beat their browser, and reports export to CSV for invoices.') },
  { id: 'compare', stage: 'done', area: 'Insight', version: '0.10', title: t('Compare periods'), blurb: t('This week against last, this month against last month or a year ago, this year so far, or any two ranges: totals or per day, day by day, hour of day, apps and sites.') },
  { id: 'kanji', stage: 'done', area: 'Look & feel', version: '0.9.1', title: '活動', blurb: t('The name in kanji, in each era\'s own hand: a hanko seal by the logo, a kanji line over every page title, in every welcome and on the year-in-review cards. Fonts cut to just these characters.') },
  { id: 'wrapped', stage: 'done', area: 'Insight', version: '0.9', title: t('Year in review'), blurb: t('Any year as era-styled cards: hours, top apps, keys, mouse, rhythm games, sites, your peak hours and last year compared. Hide anything, save them as images.') },
  { id: 'palette', stage: 'done', area: 'Insight', version: '0.8', title: t('Command palette'), blurb: t('Ctrl K anywhere: jump to a page, switch era, back up, or search every app, window and site in your whole history with time, first and last seen and busiest days.') },
  { id: 'overlay', stage: 'done', area: 'Rhythm', version: '0.7', title: t('Stream overlay'), blurb: t('A page for OBS on 127.0.0.1: keys per second, peak and streams, and a key viewer with rising trails, in any era. Only the keys you pick are ever sent to it.') },
  { id: 'rhythm-mode', stage: 'done', area: 'Rhythm', version: '0.6', title: t('Rhythm mode'), blurb: t('Every session in a rhythm game kept second by second: true peak keys per second, streams of 10+ a second, personal bests per game. osu!, Quaver, Etterna, StepMania and more recognised; mark any other game.') },
  { id: 'wp-keys', stage: 'done', area: 'Data', version: '0.5.1', title: t('Every WhatPulse key placed'), blurb: t('Shift, Ctrl, Alt, Windows, arrows, F-keys and the whole numpad, matched by a key test against Katsudō\'s own counts. Old history re-placed automatically.') },
  { id: 'mouse-map', stage: 'done', area: 'Insight', version: '0.5.1', title: t('Mouse heatmap'), blurb: t('Where you click and where the pointer travels, over your monitors as they are arranged, in the era\'s heat colours. WhatPulse\'s last three months of clicks come along.') },
  { id: 'iso', stage: 'done', area: 'Rhythm', version: '1.0', title: t('ISO and other layouts'), blurb: t('An ISO board (tall Enter, short Left Shift and the extra key), and keys shown and counted where they physically are on your Windows keyboard layout.') },

  // ---- planned ----
  { id: 'signing', stage: 'done', area: 'Polish', version: '1.0', title: t('Signed installers and updates'), blurb: t('Check for updates from Settings; every installer is signed and checked against Katsudō\'s key before it runs.') },

  // ---- planned: every idea approved for the road to 1.0 (Oct 2026) ----
  { id: 'aware', stage: 'done', area: 'Tracking', version: '1.0', title: t('Meeting and media awareness'), blurb: t('A call (microphone or camera in use) or a video keeping the screen on counts as present, not away; break nudges wait for calls to end.') },
  { id: 'multi-pc', stage: 'done', area: 'Data', version: '1.0', title: t('Several PCs, one history'), blurb: t('Export a PC and import it on another, or point every PC at one sync folder: each PC\'s history adds up, and nothing goes through any cloud of ours.') },

  // ---- 1.12 ----
  { id: 'controllers', stage: 'done', area: 'Tracking', version: '1.12', title: t('Controllers'), blurb: t('Presses per button and per game, on a drawn Xbox or PlayStation controller; others by number. Playing with one counts as being here.') },
  { id: 'uptime', stage: 'done', area: 'Insight', version: '1.12', title: t('Uptime and days in a row'), blurb: t('Longest and shortest uptime, every start with its kind, and how many days in a row your PC was on. Knows Fast Startup, hibernation and sleep.') },

  // ---- 1.5 ----
  { id: 'goals', stage: 'done', area: 'Tracking', version: '1.5', title: t('Goals and limits'), blurb: t('A daily target or cap for an app or a tag: at least 2 h of writing, at most 1 h of a game. Off until you turn it on in Settings; Today then shows how each one is going, with a small note above the tray when one is reached.') },
  { id: 'weekly', stage: 'done', area: 'Insight', version: '1.5', title: t('Weekly statement'), blurb: t('The receipt for a whole week: a line per day, the items and departments of the week, time in flow, and how it compares with the week before. Print it or save it as an image.') },
  { id: 'daynight', stage: 'done', area: 'Look & feel', version: '1.5', title: t('Day and night'), blurb: t('One era by day and another by night, changing by the clock at the times you pick.') },
  { id: 'detail', stage: 'done', area: 'Look & feel', version: '1.5', title: t('Every era, more detailed'), blurb: t('All sixteen eras gone over again: more in the art, the panels and the small touches, each in keeping with its own time.') },
  { id: 'update-note', stage: 'done', area: 'Polish', version: '1.5', title: t('A note when an update is out'), blurb: t('Katsudō asks GitHub once a day which version is newest and says so when you open it, with Install and Later. One switch in Settings turns it off.') },
  { id: 'checkup', stage: 'done', area: 'Polish', version: '1.5', title: t('A full check-up'), blurb: t('Time that two sources both cover counts once, restoring a backup is safer, an update is checked against the very version on offer, and a setting that fails to save says so.') },
];
