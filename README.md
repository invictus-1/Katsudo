![Katsudō · See where your day went](docs/banner.svg)

# 活動 Katsudō

**Your PC, your data.** A local-first activity tracker for Windows that combines a ManicTime-style timeline (apps, windows, away time) with WhatPulse-style input stats (every key, click, scroll and byte), in sixteen eras from woodblock print to starship. Built for people who type a lot, game a lot, or just want to know where their days go.

[Install on Windows](#install) · [Build from source](#build)

![Today in the 1986 Synthwave era](docs/screenshots/today-synthwave.png)

**Want the whole suite?** [Get Seikatsu](https://github.com/invictus-1/Seikatsu/releases/latest): one installer for every app, and it keeps them up to date.

<sub>All screenshots use generated demo data (`scripts/demo-data.py`): a made-up person who codes by day and plays osu! at night.</sub>

## 🔒 What Katsudō records and shares

- **No account, no cloud, no telemetry, no analytics.** The one thing Katsudō does by itself is ask GitHub, once a day, which version is newest, so it can tell you when an update is out. Nothing about you or your data goes with the question, nothing installs unless you say so, and one switch in Settings turns it off.
- **Keys, controllers and titles.** Katsudō counts presses per key and per controller button without keeping their order. Window titles can include document names, sites and searches. Turn off **Record window titles** in Settings to stop saving new titles.
- **Browsers that are never recorded**, also under Settings → Tracking, are off until you choose them. Of a browser you turn on there nothing new is kept: no time, titles, keys, clicks or network use, not even in the private total. What was recorded before stays, and so does what you import. Katsudō checks once a second, so a quick switch can still count for up to a second. Firefox there includes Tor Browser. Going back to a backup brings back the choice it was made with.
- **Skip private browser windows** is on by default under Settings → Tracking. For detected windows, only active time goes into a single **Private browsing** total. Turning the switch off resumes ordinary recording. Katsudō checks roughly once a second. This catches private windows in Chrome (Incognito), Edge, Firefox, Brave and Opera (checked in December 2026). Edge and Firefox say it in the window's title. Chrome, Brave and Opera don't, so Katsudō reads the name their windows give to screen readers, never the page, and leaves a new window out until it knows. Guest windows there are skipped too. Tor Browser and Mullvad Browser are always skipped, Tor Browser only while it runs from its own Tor Browser folder. Other browsers may not say it at all, a browser that gives no answer for 10 seconds is recorded as usual, and quick switches can be missed. A page title mentioning private mode, a blank title or a very long title can also cause ordinary browsing to be skipped. Pause tracking first if you need certainty.
- **Older history stays.** Changing either switch leaves previous entries and copies intact. Restoring a backup brings back its recording and sync settings too.
- **When your PC was on.** Starts, shutdowns and sleep are read from Windows' own event log, only on this PC, and only their times are kept.
- **One file you own:** everything is a single SQLite database in `%APPDATA%\app.katsudo.desktop\katsudo.db`. Copy it, back it up, open it in any SQLite tool, delete it.
- **Verified backups, automatically:** a checked snapshot every day (14 daily and 8 weekly kept), plus safety snapshots before every import and restore. Restore in two clicks.
- **Everything else that touches the internet happens only when you ask:** importing your WhatPulse account calls whatpulse.org with the API key you paste in, which is used for that import and never saved. Installing an update downloads it from GitHub, and installers are signed and checked before they run. The optional OBS overlay listens on `127.0.0.1` only, refuses requests from any other site, and is only ever sent the keys you choose to show.
- **A list of problems that names nothing:** when something goes wrong, Katsudō writes down what, in which part of it, and when, in fixed sentences. Never the name of an app, a website, a person, a PC or a folder, never a window title, and nothing you type. It stays in `%LOCALAPPDATA%\app.katsudo.desktop\Problems`, entries go after 30 days, and Settings shows it, empties it or turns it off.
- **Open source (GPLv3).** Read every line that touches your data.

## Several PCs, one history

A work laptop, a gaming rig, a server: export a PC's history and import it on another, or point every PC at one **sync folder** (OneDrive, Dropbox, a NAS, a USB stick). Each PC writes its own file there and brings in the others every few hours. Their keys, clicks and network add up; time spent on two at once counts once. Katsudō itself still sends nothing anywhere: your sync tool carries the files. Each export or sync file contains the whole database, including settings, any private browsing total and previously imported history. Anyone who can read the folder can read those files. Share the folder only with people you trust with the full history.

## Leave ManicTime and WhatPulse behind

Katsudō imports your whole history from both, then you can uninstall them:

- **ManicTime:** your entire timeline, apps, documents and sites, straight from its database (read-only, never modified).
- **WhatPulse:** the local database (per-key counts, per-app input, network, uptime, three months of click positions) **and your whole online account**: every computer you ever pulsed from, archived PCs included. Lifetime totals WhatPulse no longer keeps per pulse still count toward your all-time numbers.

Each import shows what it found first, backs up Katsudō, runs in one transaction (cancel leaves nothing behind), and can be re-run safely.

## What's inside

| | |
| --- | --- |
| ![Keyboard and mouse heatmaps](docs/screenshots/keyboard-mouse.png) | **Keyboard and mouse heatmaps.** 60%, TKL or full layouts with numpad, ANSI or ISO; instant per-key counts on hover. Where you click and where your pointer travels, drawn over your real monitor layout. Between the two, how the work is split over your hands and fingers. |
| ![Rhythm mode](docs/screenshots/rhythm.png) | **Rhythm mode.** Every osu!, Quaver, Etterna, StepMania (and 35+ more) session kept second by second: true peak keys per second, streams of 10+ a second, personal bests per game. The live counter is exact at 1,000 presses a second. |
| ![Controller](docs/screenshots/controller.png) | **Controllers.** Presses per button and per game, drawn on an Xbox or PlayStation controller; any other by button number. Playing with a controller counts as being here, and one that Steam doubles counts once. |
| ![Uptime](docs/screenshots/uptime.png) | **Uptime and days in a row.** How long the PC has been on, the longest and shortest uptime, and how many days in a row you used it. Shutdown and hibernation end an uptime, with Fast Startup too; time asleep isn't counted. |
| ![Year in review](docs/screenshots/year-in-review.png) | **Year in review.** A Spotify-Wrapped-style set of cards for any year: hours, top apps and sites, keys, your peak hour, rhythm games, vs last year. Hide anything, save as images. |
| ![Compare periods](docs/screenshots/compare.png) | **Compare periods.** This week vs last, this month vs a year ago, or any two ranges: totals or per day, day by day, hour of day, apps and sites. |
| ![Command palette](docs/screenshots/palette.png) | **Ctrl K everything.** Jump anywhere, switch era, or search every app, window and site in your whole history, with total time, first and last seen and busiest days, in milliseconds. |
| ![Flow](docs/screenshots/flow.png) | **Flow and tags.** Deep-work stretches found for you (one task, no long breaks or switching), with your best hours and longest sessions. Tag time by app, window or site with rules that re-tag your whole history in seconds; export to CSV. |
| <img src="docs/screenshots/receipt.png" alt="Daily receipt" width="220"> | **Daily receipt.** Any day as a thermal-paper slip: itemised by app with keys per minute, departments from your tags, time in flow, input totals and a barcode that really scans. Print it (80 mm receipt printers too) or save it as an image. Switch to Week for the weekly statement: a line per day, the items of the week and how it compares with the week before. |
| ![Timeline](docs/screenshots/timeline.png) | **Timeline.** Activity, apps, documents, tags, flow and keys per hour for any day, ManicTime style. |
| ![Stream overlay](docs/screenshots/overlay.png) | **Stream overlay for OBS.** Keys per second and a key viewer with rising trails, in any era, from a local page. |

**Goals and limits** are there if you want them, off until you turn them on in Settings: a daily target or cap for an app or a tag (at least 2 h of writing, at most 1 h of a game), a meter for each on Today, and a small note when one is reached.

**English, Deutsch, Español, Русский, 中文, 日本語 and 한국어.** In the language of Windows, or the one you choose in Settings.

## Sixteen eras (and a Mixtape)

From 1645 to somewhere else. Every era is a full theme with its own type, art, animated welcome and kanji. Switching era plays a piece of the one you pick: a CRT power-off into Phosphor, a pixel dissolve into Arcade, a VHS tracking roll into Synthwave, a Windows 95 window zooming open into Beige Box. Animations are CSS-only, pause when the window is hidden and respect Windows reduced motion; Mixtape picks a different era each day, Shuffle a new one every time you open Katsudō, and Day and night keeps one era for the day and another for the night, changing by the clock.

| 1977 Phosphor | 1984 Arcade | 1986 Synthwave |
| --- | --- | --- |
| ![Phosphor](docs/screenshots/today-phosphor.png) | ![Arcade](docs/screenshots/today-arcade.png) | ![Synthwave](docs/screenshots/today-synthwave.png) |
| **1996 Beige Box** | **Night shift** | **Paper** |
| ![Beige Box](docs/screenshots/today-beige.png) | ![Night shift](docs/screenshots/today-dark.png) | ![Paper](docs/screenshots/today-light.png) |

**The other ten:** 1645 Ronin, 1830 Ukiyo-e, 1889 Steampunk, 1958 Ramen shop, 1995 Anime, 2077 Cyberpunk, 2350 Starship, ???? Signal, and Vapor by day and by night.

![The other ten eras: Ronin, Ukiyo-e, Steampunk, Ramen shop, Anime, Cyberpunk, Starship, Signal, Vapor and Vapor night](docs/screenshots/eras-new.png)

| Welcome: Synthwave | Welcome: Arcade | Welcome: Phosphor |
| --- | --- | --- |
| ![](docs/screenshots/welcome-synthwave.png) | ![](docs/screenshots/welcome-arcade.png) | ![](docs/screenshots/welcome-phosphor.png) |

The installer is its own little app that picks a random era each time it runs.

## Light by design

Rust and Tauri, using the WebView already built into Windows instead of shipping a browser: about 9 MB to download. In the tray Katsudō uses about 35 MB of memory and around 0.05% CPU, and its keyboard and mouse hooks count each event in about 18 ns. The window's WebView takes a few hundred MB while it's open; a minute after you close it to the tray, Katsudō unloads it completely (and started at sign-in it never loads it until you open the window). Background threads mostly sleep when you're not typing.

## Install

**[Download the latest Katsudo-Setup.exe](https://github.com/invictus-1/katsudo/releases/latest)** (Windows 10 and 11, about 9 MB), or build it yourself (below). It installs per user (no admin prompt), can start with Windows, and upgrades in place without losing a count. Uninstall keeps your history unless you choose to remove it. If your PC is missing WebView2, Setup offers to get it from Microsoft. It isn't code-signed yet, so SmartScreen will warn the first time (More info → Run anyway).

### Try it with demo data

```bash
python scripts/demo-data.py demo/katsudo.db
```

Then start Katsudō with `KATSUDO_DATA_DIR=demo` and `KATSUDO_DEMO=1`: it shows the made-up history and records nothing.

## Part of the 生活 Suite

<a href="https://github.com/invictus-1/Seikatsu/releases/latest"><img src="https://raw.githubusercontent.com/invictus-1/Seikatsu/main/docs/banner.svg" width="100%" alt="Seikatsu: one home for the whole suite"></a>

Katsudō is one of the apps in the 生活 Suite. [**Seikatsu**](https://github.com/invictus-1/Seikatsu/releases/latest) is the hub: pick the apps you want, install them together, and update them all from one window. [See the whole suite](https://github.com/invictus-1/Seikatsu).

## Build

Prerequisites: Node 20.19 or a supported version from 22.12 onwards, Rust (stable, MSVC) and the Visual Studio C++ build tools. WebView2 ships with Windows 10 and 11.

```bash
npm install
```

```bash
npx tauri dev
```

```bash
npm run setup
```

`npm run setup` builds Katsudō and then the installer around it into `release/`. Move `dist` and `installer/dist` from an earlier build away first: it won't start while they're there.

Useful switches: `KATSUDO_DATA_DIR=<folder>` runs a separate copy on its own data; `katsudo --settings` opens Settings; `Katsudo-Setup-<version>.exe --update` updates an installed Katsudō without a window or a question; `katsudo selftest` checks the input counter under load; `katsudo import <manictime|whatpulse> <source> <katsudo.db>` imports from the command line.

## Roadmap

The plan lives inside the app (Roadmap in the sidebar), where you can star what you want next. Everything on it shipped with 1.0: timeline and input tracking, imports from ManicTime, WhatPulse and your other PCs, flow detection, tags and rules, the year in review, compare, rhythm mode, the stream overlay, break nudges, the daily receipt, hand and finger balance, sixteen eras and more. 1.5 added goals and limits, the weekly statement and the Day and night era. Ideas are welcome as issues.

## Layout

| Path | What |
| --- | --- |
| `src-tauri/src/` | Rust: tracker, input hooks, SQLite schema and queries, importers, backups, rhythm sessions, overlay server, search and year/compare rollups. |
| `src/` | React UI: views, eras (art, welcomes, styles), live counters. |
| `design/` | The design system: tokens for every era, components. `npm run ds` regenerates `src/ds/`. |
| `installer/` | Katsudō Setup, the era-styled installer and uninstaller. |
| `scripts/` | Design-system sync, kanji font subsetting, demo data. |

## Licence

Katsudō is free software under the [GPLv3](LICENSE) with [additional terms](ADDITIONAL-TERMS.md): use it, change it and share it, but keep the credits, share your source, and don't pass it off as yours. Parts made by others keep their own licences, listed in [THIRD_PARTY.md](THIRD_PARTY.md). If you paid someone for Katsudō, the money didn't go to the people who made it: the official copy is here.
