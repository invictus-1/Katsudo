#![cfg_attr(all(not(test), not(debug_assertions)), windows_subsystem = "windows")]

mod backup;
mod breaks;
mod compare;
mod counter;
mod db;
mod elevation;
mod flow;
mod goals;
mod hooks;
mod import;
mod keys;
mod queries;
mod overlay;
mod pads;
mod private;
mod problem_list;
mod problems;
mod rhythm;
mod search;
mod session;
mod tags;
mod wrapped;
mod tracker;
mod uptime;
mod trouble;
mod updates;
mod win;
mod words;

use problem_list::Problem;
use problems::Detail;
use rusqlite::{params, Connection, TransactionBehavior};
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use trouble::note;
use words::{fill, tr};

/// Passed by the autostart entry: start in the tray without showing the window.
const MINIMIZED_ARG: &str = "--minimized";
/// Open the window on the Settings page (the Seikatsu hub's Settings button).
const SETTINGS_ARG: &str = "--settings";
/// Settings was asked for and the page hasn't gone there yet.
static WANT_SETTINGS: AtomicBool = AtomicBool::new(false);

/// Whether the page should go to Settings. The page asks as it loads, and on `katsudo-settings`.
#[tauri::command]
fn take_settings_request() -> bool {
    WANT_SETTINGS.swap(false, Ordering::SeqCst)
}

/// Remember where the main window is. A maximized or minimized window keeps the normal
/// bounds saved before, so un-maximizing later goes back to them.
macro_rules! save_placement {
    ($app:expr, $w:expr) => {{
        let w = $w;
        #[cfg(windows)]
        if let Ok(hwnd) = w.hwnd() {
            let state = $app.state::<AppState>();
            if let Some((p, minimized)) = normal_bounds(hwnd.0) {
                let screen = w.available_monitors().unwrap_or_default().into_iter()
                    .find(|m| Desk::new(m).contains(p)).and_then(|m| m.name().cloned()).unwrap_or_default();
                if let Ok(conn) = state.0.write.lock() {
                    let _ = conn.execute("INSERT OR REPLACE INTO meta (key,value) VALUES
                        ('setting.window',?1), ('setting.window_min',?2), ('setting.window_display',?3),
                        ('setting.title_bar',?4)", params![p.text(), minimized.to_string(), screen,
                            format!("#{:06x}", TITLE_BAR.load(Ordering::Relaxed))]);
                }
            }
        }
    }};
}

struct Inner {
    read: Arc<Mutex<Connection>>,
    write: Arc<Mutex<Connection>>,
    control: Arc<tracker::Control>,
    db_path: PathBuf,
    data_dir: PathBuf,
    import_busy: AtomicBool,
    /// The running import's latest progress, and how the last one ended, so the Import page
    /// can pick both up again after you leave it and come back.
    import_now: Mutex<Option<import::Progress>>,
    import_last: Mutex<Option<ImportOutcome>>,
    /// The private copy made while scanning a database that was in use, reused by the import.
    scan_copy: Mutex<Option<(PathBuf, import::PrivateCopy)>>,
}

impl Inner {
    fn new(write: Connection, db_path: PathBuf, data_dir: PathBuf) -> anyhow::Result<Self> {
        let read = db::open(&db_path)?;
        Ok(Inner {
            control: Arc::new(tracker::Control::from_settings(&read)),
            read: Arc::new(Mutex::new(read)),
            write: Arc::new(Mutex::new(write)),
            db_path,
            data_dir,
            import_busy: AtomicBool::new(false),
            import_now: Mutex::new(None),
            import_last: Mutex::new(None),
            scan_copy: Mutex::new(None),
        })
    }
}

#[derive(Clone)]
struct AppState(Arc<Inner>);

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn live(state: &Inner) -> Vec<tracker::Seg> {
    state.control.live.lock().map(|l| l.open.clone()).unwrap_or_default()
}

// ---- views ---------------------------------------------------------------------

#[tauri::command]
fn get_day(state: State<AppState>, day: String) -> CmdResult<queries::DayView> {
    // Keep the stored flow sessions (the week's sparkline) caught up, at most every five minutes.
    flow::refresh_soon(state.0.db_path.clone(), state.0.write.clone(), 300);
    let conn = state.0.read.lock().map_err(err)?;
    queries::day(&conn, &day, &live(&state.0)).map_err(err)
}

#[tauri::command]
fn get_range(state: State<AppState>, from: String, to: String) -> CmdResult<queries::RangeView> {
    let conn = state.0.read.lock().map_err(err)?;
    queries::range(&conn, &from, &to, &live(&state.0)).map_err(err)
}

#[tauri::command]
fn get_days(state: State<AppState>, from: String, to: String) -> CmdResult<Vec<queries::DaySummary>> {
    let conn = state.0.read.lock().map_err(err)?;
    queries::daily(&conn, &from, &to, &live(&state.0)).map_err(err)
}

#[tauri::command]
fn get_mouse(state: State<AppState>, from: String, to: String) -> CmdResult<queries::MouseMap> {
    let conn = state.0.read.lock().map_err(err)?;
    queries::mouse(&conn, &from, &to).map_err(err)
}

#[tauri::command]
fn get_rhythm(state: State<AppState>) -> CmdResult<rhythm::Overview> {
    let conn = state.0.read.lock().map_err(err)?;
    rhythm::overview(&conn).map_err(err)
}

#[tauri::command]
fn get_rhythm_series(state: State<AppState>, id: i64) -> CmdResult<Vec<u16>> {
    let conn = state.0.read.lock().map_err(err)?;
    rhythm::series(&conn, id).map_err(err)
}

#[tauri::command]
fn get_rhythm_live(state: State<AppState>) -> Option<rhythm::Live> {
    let mut live = rhythm::current()?;
    if let Ok(conn) = state.0.read.lock() {
        live.app = conn.query_row("SELECT name FROM app WHERE id = ?1", [live.app_id], |r| r.get(0)).unwrap_or_default();
    }
    Some(live)
}

#[tauri::command]
fn set_rhythm_game(state: State<AppState>, key: String, game: bool) -> CmdResult<()> {
    let conn = state.0.write.lock().map_err(err)?;
    rhythm::mark(&conn, &key, game).map_err(err)
}

#[tauri::command]
fn get_overlay() -> overlay::Status {
    overlay::status()
}

#[tauri::command]
fn set_overlay(state: State<AppState>, config: overlay::Config) -> CmdResult<overlay::Status> {
    let conn = state.0.write.lock().map_err(err)?;
    overlay::set(&conn, config).map_err(err)?;
    Ok(overlay::status())
}

#[tauri::command]
fn set_overlay_era(era: String) {
    overlay::set_app_era(&era);
}

/// Start bringing the search rollup up to date (the palette calls this as it opens).
#[tauri::command]
fn search_prepare(state: State<AppState>) {
    search::refresh_soon(state.0.db_path.clone(), state.0.write.clone());
}

#[tauri::command]
fn search_history(state: State<AppState>, q: String) -> CmdResult<search::Results> {
    let conn = state.0.read.lock().map_err(err)?;
    search::search(&conn, &q).map_err(err)
}

#[tauri::command]
fn search_detail(state: State<AppState>, kind: String, id: i64) -> CmdResult<search::Detail> {
    let conn = state.0.read.lock().map_err(err)?;
    search::detail(&conn, &kind, id).map_err(err)
}

/// Write a year-in-review card the page rendered (PNG, base64) to the path the user chose.
#[tauri::command]
fn save_png(path: String, data: String) -> CmdResult<()> {
    use base64::Engine as _;
    let path = PathBuf::from(path);
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
        return Err(tr("Images are saved as .png files.").into());
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.as_bytes()).map_err(err)?;
    if !bytes.starts_with(b"\x89PNG") {
        return Err(tr("That isn't a PNG image.").into());
    }
    std::fs::write(&path, bytes).map_err(err)
}

#[tauri::command]
fn get_tags(state: State<AppState>) -> CmdResult<tags::Setup> {
    let conn = state.0.read.lock().map_err(err)?;
    tags::setup(&conn).map_err(err)
}

/// Save every tag and rule, then re-tag history in the background.
#[tauri::command]
fn save_tags(state: State<AppState>, tags: Vec<tags::Tag>, rules: Vec<tags::Rule>) -> CmdResult<tags::Setup> {
    {
        let conn = state.0.write.lock().map_err(err)?;
        tags::save(&conn, &tags, &rules).inspect_err(|e| trouble::failed_db(Problem::Save, e)).map_err(err)?;
    }
    tags::refresh_soon(state.0.db_path.clone(), state.0.write.clone());
    let conn = state.0.read.lock().map_err(err)?;
    tags::setup(&conn).map_err(err)
}

/// Time per tag over a range, with tag totals brought up to date first.
#[tauri::command]
async fn tag_report(state: State<'_, AppState>, from: String, to: String) -> CmdResult<tags::Report> {
    let s = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        search::refresh(&s.db_path, &s.write)?;
        // A re-tag already running in the background will finish the job; the page reloads then.
        if !tags::is_building() {
            tags::refresh(&s.db_path, &s.write)?;
        }
        let conn = db::open(&s.db_path)?;
        tags::report(&conn, &from, &to)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// Flow sessions over a range, with tags and sessions brought up to date first.
#[tauri::command]
async fn flow_report(state: State<'_, AppState>, from: String, to: String) -> CmdResult<flow::Report> {
    let s = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if !tags::is_building() {
            tags::refresh(&s.db_path, &s.write)?;
        }
        flow::refresh(&s.db_path, &s.write)?;
        let conn = db::open(&s.db_path)?;
        flow::report(&conn, &from, &to)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// When this run of Katsudō started: the page loads afresh each time the window is opened, and
/// shows the welcome only once per run.
#[tauri::command]
fn get_launch() -> u64 {
    static LAUNCH: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *LAUNCH.get_or_init(|| db::now_secs() as u64)
}

/// The break nudge the nudge window should show.
#[tauri::command]
fn get_nudge() -> Option<breaks::Nudge> {
    breaks::current_nudge()
}

/// The nudge window's answer: "snooze", "today", or "break" / "ignored".
#[tauri::command]
fn nudge_respond(app: AppHandle, action: String) {
    breaks::respond(&app, &action);
}

/// Show the nudge now, to see what it looks like. Async, so it isn't on the main thread.
#[tauri::command]
async fn nudge_preview(app: AppHandle) {
    breaks::preview(&app);
}

/// Goals and limits, with how far along each is on a day.
#[tauri::command]
fn get_goals(state: State<AppState>, day: String) -> CmdResult<goals::View> {
    let conn = state.0.read.lock().map_err(err)?;
    goals::view(&conn, &day, &live(&state.0)).map_err(err)
}

/// Show a goal note now, to see what it looks like. Async, so it is off the main thread.
#[tauri::command]
async fn goal_preview(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    goals::preview(&app, &state.0.read);
    Ok(())
}

/// "HH:MM" as minutes into the day.
fn clock(s: &str) -> Option<u32> {
    let (h, m) = s.split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Write a CSV the page built (a tag report) to the path the user chose.
#[tauri::command]
fn save_csv(path: String, data: String) -> CmdResult<()> {
    let path = PathBuf::from(path);
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) {
        return Err(tr("Reports are saved as .csv files.").into());
    }
    // A byte-order mark so Excel reads the UTF-8 (app names, kanji) correctly.
    std::fs::write(&path, [b"\xEF\xBB\xBF".as_slice(), data.as_bytes()].concat()).map_err(err)
}

/// Two date ranges side by side, with the search rollup brought up to date first.
#[tauri::command]
async fn get_compare(state: State<'_, AppState>, a_from: String, a_to: String, b_from: String, b_to: String) -> CmdResult<compare::Comparison> {
    let s = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        search::refresh(&s.db_path, &s.write)?;
        if !tags::is_building() {
            tags::refresh(&s.db_path, &s.write)?;
        }
        flow::refresh(&s.db_path, &s.write)?;
        let conn = db::open(&s.db_path)?;
        compare::compare(&conn, (&a_from, &a_to), (&b_from, &b_to))
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// One year's review (this year by default), with the search rollup brought up to date first.
#[tauri::command]
async fn get_wrapped(state: State<'_, AppState>, year: Option<i32>) -> CmdResult<wrapped::Wrapped> {
    let s = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        search::refresh(&s.db_path, &s.write)?;
        let conn = db::open(&s.db_path)?;
        let year = match year {
            Some(y) => y,
            None => wrapped::years(&conn)?.first().copied().unwrap_or_else(|| chrono::Datelike::year(&chrono::Local::now())),
        };
        wrapped::year(&conn, year)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

#[tauri::command]
fn get_app_keys(state: State<AppState>, from: String, to: String) -> CmdResult<Vec<queries::AppKeys>> {
    let conn = state.0.read.lock().map_err(err)?;
    queries::app_keys(&conn, &from, &to).map_err(err)
}

/// Presses per controller button, for each app.
#[tauri::command]
fn get_pads(state: State<AppState>, from: String, to: String) -> CmdResult<Vec<queries::AppPads>> {
    let conn = state.0.read.lock().map_err(err)?;
    queries::app_pads(&conn, &from, &to).map_err(err)
}

/// Every uptime known, and the days in a row.
#[tauri::command]
async fn get_uptime(state: State<'_, AppState>) -> CmdResult<uptime::Uptime> {
    let s = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<uptime::Uptime> {
        // A made-up history says nothing about this PC. An import can hold the database: what is known will do.
        if s.control.running.load(Ordering::SeqCst) {
            let _ = uptime::sync(&s.write);
        }
        let conn = s.read.lock().unwrap_or_else(|e| e.into_inner());
        uptime::view(&conn, db::now_secs())
    })
    .await
    .map_err(err)?
    .map_err(err)
}

#[tauri::command]
fn get_keys(state: State<AppState>, from: String, to: String) -> CmdResult<HashMap<String, i64>> {
    let conn = state.0.read.lock().map_err(err)?;
    queries::key_counts(&conn, &from, &to).map_err(err)
}

#[derive(Serialize)]
struct Live {
    keys_today: i64,
    clicks_today: i64,
    kps: u64,
    peak_kps: u64,
}

/// Today's stored key and click totals. They only change when the tracker stores a batch (the
/// flush counter moves) or, rarely, when an import lands, so between flushes the answer is
/// remembered instead of being asked of the database ten times a second.
fn stored_totals(conn: &Connection, today: &str, seq: u64) -> anyhow::Result<(i64, i64)> {
    static LAST: Mutex<Option<(String, u64, std::time::Instant, (i64, i64))>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((day, at_seq, at, totals)) = last.as_ref() {
        if day == today && *at_seq == seq && at.elapsed() < std::time::Duration::from_secs(3) {
            return Ok(*totals);
        }
    }
    let totals = queries::input_totals(conn, today)?;
    *last = Some((today.to_string(), seq, std::time::Instant::now(), totals));
    Ok(totals)
}

/// Today's exact key and click totals (stored + not yet stored) and keys per second.
/// Cheap enough to poll ten times a second.
#[tauri::command]
fn get_live(state: State<AppState>) -> CmdResult<Live> {
    use hooks::{FLUSH_SEQ, KPS, PEAK_KPS, UNFLUSHED_CLICKS, UNFLUSHED_KEYS};
    let today = db::today();
    let conn = state.0.read.lock().map_err(err)?;
    let mut last = None;
    for _ in 0..8 {
        let seq = FLUSH_SEQ.load(Ordering::SeqCst);
        if seq % 2 == 1 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            continue;
        }
        let (uk, uc) = (UNFLUSHED_KEYS.load(Ordering::SeqCst), UNFLUSHED_CLICKS.load(Ordering::SeqCst));
        let (dk, dc) = stored_totals(&conn, &today, seq).map_err(err)?;
        last = Some((dk + uk, dc + uc));
        if FLUSH_SEQ.load(Ordering::SeqCst) == seq {
            break;
        }
    }
    // A flush that outlasted every try: a figure a few keys out beats a zero on screen.
    let last = match last {
        Some(v) => v,
        None => {
            let (dk, dc) = queries::input_totals(&conn, &today).map_err(err)?;
            (dk + UNFLUSHED_KEYS.load(Ordering::SeqCst), dc + UNFLUSHED_CLICKS.load(Ordering::SeqCst))
        }
    };
    Ok(Live {
        keys_today: last.0,
        clicks_today: last.1,
        kps: KPS.load(Ordering::Relaxed),
        peak_kps: PEAK_KPS.load(Ordering::Relaxed),
    })
}

#[derive(Serialize)]
struct SourceInfo {
    id: i64,
    kind: String,
    label: String,
    path: Option<String>,
    created_at: i64,
    summary: Option<serde_json::Value>,
}

#[derive(Serialize)]
struct Status {
    today: String,
    tracking: bool,
    paused_until: Option<i64>,
    active: bool,
    app_name: Option<String>,
    db_bytes: u64,
    data_dir: String,
    db_path: String,
    first_day: Option<String>,
    undated: queries::Undated,
    last_backup: Option<backup::BackupInfo>,
    sources: Vec<SourceInfo>,
    version: String,
    /// When Windows last started (Unix seconds).
    /// When the PC came on, and how long it has slept since.
    booted_at: Option<i64>,
    asleep_secs: i64,
    /// A newer version a check found.
    update: Option<String>,
}

#[tauri::command]
fn get_status(app: AppHandle, state: State<AppState>) -> CmdResult<Status> {
    let s = &state.0;
    let now = db::now_secs();
    let paused = s.control.is_paused(now);
    let (active, app_name) = s.control.live.lock().map(|l| (l.active, l.app_name.clone())).unwrap_or_default();
    let size = |p: PathBuf| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let db_bytes = size(s.db_path.clone()) + size(PathBuf::from(format!("{}-wal", s.db_path.display())));
    let conn = s.read.lock().map_err(err)?;
    let sources = conn
        .prepare("SELECT id, kind, label, path, created_at, summary FROM source ORDER BY id")
        .and_then(|mut st| {
            st.query_map([], |r| {
                Ok(SourceInfo {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    label: r.get(2)?,
                    path: r.get(3)?,
                    created_at: r.get(4)?,
                    summary: r.get::<_, Option<String>>(5)?.and_then(|j| serde_json::from_str(&j).ok()),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        })
        .map_err(err)?;
    let on = uptime::on_since(&conn, db::now_secs()).map_err(err)?;
    Ok(Status {
        today: db::today(),
        tracking: !paused,
        paused_until: paused.then(|| s.control.paused_until.load(Ordering::Relaxed)),
        active,
        app_name,
        db_bytes,
        data_dir: s.data_dir.to_string_lossy().into_owned(),
        db_path: s.db_path.to_string_lossy().into_owned(),
        first_day: queries::first_day(&conn),
        undated: queries::undated(&conn),
        last_backup: backup::list(&s.data_dir).into_iter().find(|b| !b.kind.starts_with("synced")),
        sources,
        version: app.package_info().version.to_string(),
        booted_at: on.map(|o| o.0).or_else(win::booted_at),
        asleep_secs: on.map_or(0, |o| o.1),
        update: updates::AVAILABLE.lock().unwrap().clone(),
    })
}

// ---- tracking and settings -------------------------------------------------------

/// `minutes`: None resumes; Some(0) pauses until resumed.
#[tauri::command]
fn set_paused(state: State<AppState>, minutes: Option<i64>) {
    let until = match minutes {
        None => 0,
        Some(0) => i64::MAX,
        Some(m) => db::now_secs() + m * 60,
    };
    state.0.control.paused_until.store(until, Ordering::Relaxed);
}

#[derive(Serialize)]
struct Settings {
    /// Chosen in Settings, or "" for the one of Windows.
    language: &'static str,
    idle_minutes: u64,
    track_titles: bool,
    skip_private: bool,
    browsers: Vec<Browser>,
    private_seconds: i64,
    track_input: bool,
    presence_aware: bool,
    update_auto: bool,
    nightly_backup: bool,
    theme: String,
    ui_scale: u32,
    welcome: bool,
    motion: bool,
    roadmap: String,
    flow_minutes: i64,
    break_nudges: bool,
    break_minutes: i64,
    /// Finger maps (JSON): preset, mouse hand, per-app presets, per-key fingers.
    hands: String,
    /// Goals and limits: on at all, notes above the tray, and the list (JSON, goals.rs).
    goals_on: bool,
    goal_notes: bool,
    goals: String,
    /// The "Day and night" era: the two eras and when each begins ("HH:MM").
    theme_day: String,
    theme_night: String,
    day_at: String,
    night_at: String,
}

/// The language chosen in Settings. None is the one of Windows, and so is anything Katsudō doesn't speak.
fn chosen_language(conn: &Connection) -> Option<words::Lang> {
    db::get_setting(conn, "language").and_then(|v| words::Lang::from_tag(&v))
}

/// How a date and time is written in a message box.
fn date_format() -> &'static str {
    use words::Lang::*;
    match words::lang() {
        En => "%-d %B %Y, %H:%M",
        De => "%-d.%-m.%Y, %H:%M",
        Es => "%-d/%-m/%Y, %H:%M",
        Ru => "%d.%m.%Y, %H:%M",
        Zh | Ja => "%Y年%-m月%-d日 %H:%M",
        Ko => "%Y년 %-m월 %-d일 %H:%M",
    }
}

/// The texts of the page's language. It asks before it shows anything.
#[tauri::command]
fn words() -> tauri::ipc::Response {
    tauri::ipc::Response::new(words::json(words::lang()))
}

/// The tray's menu, to be named again in another language.
struct TrayItems([MenuItem<tauri::Wry>; 4]);

fn name_tray(app: &AppHandle) {
    if let Some(items) = app.try_state::<TrayItems>() {
        let names = [tr("Open Katsudō"), tr("Pause tracking for 1 hour"), tr("Resume tracking"), tr("Quit")];
        for (item, name) in items.0.iter().zip(names) {
            let _ = item.set_text(name);
        }
    }
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(tr("Katsudō: tracking")));
    }
}

#[tauri::command]
fn get_settings(state: State<AppState>) -> CmdResult<Settings> {
    let conn = state.0.read.lock().map_err(err)?;
    Ok(Settings {
        language: chosen_language(&conn).map_or("", words::Lang::tag),
        idle_minutes: db::get_setting(&conn, "idle_minutes").and_then(|v| v.parse().ok()).unwrap_or(5),
        track_titles: db::get_bool(&conn, "track_titles", true),
        skip_private: tracker::skip_private(&conn),
        browsers: browsers(&conn),
        private_seconds: tracker::private_total(&conn),
        track_input: db::get_bool(&conn, "track_input", true),
        presence_aware: db::get_bool(&conn, "presence_aware", true),
        update_auto: update_auto(&conn),
        nightly_backup: db::get_bool(&conn, "nightly_backup", true),
        theme: db::get_setting(&conn, "theme").unwrap_or_else(|| "dark".into()),
        ui_scale: db::get_setting(&conn, "ui_scale").and_then(|v| v.parse().ok()).unwrap_or(100),
        welcome: db::get_bool(&conn, "welcome", true),
        motion: db::get_bool(&conn, "motion", true),
        roadmap: db::get_setting(&conn, "roadmap").unwrap_or_else(|| "{}".into()),
        flow_minutes: flow::min_secs(&conn) / 60,
        break_nudges: db::get_bool(&conn, "break_nudges", false),
        break_minutes: breaks::minutes(&conn),
        hands: db::get_setting(&conn, "hands").unwrap_or_else(|| "{}".into()),
        goals_on: goals::enabled(&conn),
        goal_notes: db::get_bool(&conn, "goal_notes", true),
        goals: serde_json::to_string(&goals::list(&conn)).map_err(err)?,
        theme_day: db::get_setting(&conn, "theme_day").unwrap_or_else(|| "light".into()),
        theme_night: db::get_setting(&conn, "theme_night").unwrap_or_else(|| "dark".into()),
        day_at: db::get_setting(&conn, "day_at").filter(|v| clock(v).is_some()).unwrap_or_else(|| "07:00".into()),
        night_at: db::get_setting(&conn, "night_at").filter(|v| clock(v).is_some()).unwrap_or_else(|| "19:00".into()),
    })
}

/// One of the browsers on this PC, for the list of those that are never recorded.
#[derive(Debug, Serialize)]
struct Browser {
    key: &'static str,
    name: &'static str,
    never: bool,
}

/// The browsers in the history, those Windows knows as installed, and those already on the list.
fn browsers(conn: &Connection) -> Vec<Browser> {
    let never = tracker::never_record(conn);
    let installed = if std::env::var_os("KATSUDO_DATA_DIR").is_none() { win::installed_browsers() } else { vec![] };
    let seen = |key: &str| conn.query_row("SELECT 1 FROM app WHERE key = ?1", [key], |_| Ok(())).is_ok();
    tracker::BROWSERS.iter()
        .filter(|(key, _)| never.contains(*key) || installed.iter().any(|k| k == key) || seen(key))
        .map(|&(key, name)| Browser { key, name, never: never.contains(key) })
        .collect()
}

/// Saved first: if that is refused, everything stays as it was. No row of the history is touched.
fn save_never(conn: &Connection, c: &tracker::Control, value: &str) -> anyhow::Result<()> {
    let list = tracker::never_list(value)?;
    db::set_setting(conn, "never_record", value)?;
    *c.never_record.lock().unwrap_or_else(|e| e.into_inner()) = list;
    Ok(())
}

#[test]
fn browsers_that_are_never_recorded_are_chosen_and_saved() -> anyhow::Result<()> {
    let conn = Connection::open_in_memory()?;
    db::migrate(&conn)?;
    let control = tracker::Control::from_settings(&conn);
    assert!(control.never_record.lock().unwrap().is_empty(), "off unless chosen");
    conn.execute_batch("INSERT INTO app (id, key, name) VALUES (1, 'opera.exe', 'Opera Internet Browser'), (2, 'editor.exe', 'Editor');
        INSERT INTO segment (lane, start, end, ref, source) VALUES (1, 100, 200, 1, 1);")?;
    save_never(&conn, &control, r#"["opera.exe","zen.exe"]"#)?;
    let shown = browsers(&conn);
    assert!(["opera.exe", "zen.exe"].iter().all(|k| shown.iter().any(|b| b.key == *k && b.never)), "{shown:?}");
    assert!(!shown.iter().any(|b| b.key == "editor.exe"));
    // What was recorded before stays.
    assert_eq!(conn.query_row("SELECT COUNT(*) FROM segment WHERE ref = 1", [], |r| r.get::<_, i64>(0))?, 1);
    // Not for other apps, and not half.
    for wrong in [r#"["editor.exe"]"#, r#"["opera.exe","editor.exe"]"#, "opera.exe", ""] {
        assert!(save_never(&conn, &control, wrong).is_err());
    }
    conn.execute_batch("PRAGMA query_only = ON;")?;
    assert!(save_never(&conn, &control, "[]").is_err(), "a refused save doesn't start recording");
    assert_eq!(control.never_record.lock().unwrap().len(), 2);
    assert_eq!(tracker::never_record(&conn).len(), 2, "and it's the same after a start");
    Ok(())
}

fn save_tracking(conn: &Connection, c: &tracker::Control, key: &str, value: &str) -> anyhow::Result<()> {
    let flag = match key {
        "track_titles" => &c.track_titles,
        "skip_private" => &c.skip_private,
        "track_input" => &c.track_input,
        _ => anyhow::bail!(tr("Unknown recording preference.")),
    };
    if !matches!(value, "true" | "false") { anyhow::bail!(tr("Choose on or off.")); }
    db::set_setting(conn, key, value)?;
    flag.store(value == "true", Ordering::SeqCst);
    Ok(())
}

#[test]
fn the_chosen_language_is_kept_and_a_damaged_one_is_that_of_windows() -> anyhow::Result<()> {
    let conn = Connection::open_in_memory()?;
    db::migrate(&conn)?;
    assert_eq!(chosen_language(&conn), None);
    for l in words::Lang::ALL {
        db::set_setting(&conn, "language", l.tag())?;
        assert_eq!(chosen_language(&conn), Some(l));
        words::speak(chosen_language(&conn));
        assert_eq!(words::lang(), l);
    }
    for damaged in ["", "xx", "\u{fffd}\0", "germ", "7"] {
        db::set_setting(&conn, "language", damaged)?;
        assert_eq!(chosen_language(&conn), None, "{damaged:?}");
    }
    Ok(())
}

#[test]
fn a_refused_change_cannot_silently_turn_recording_on() -> anyhow::Result<()> {
    let conn = Connection::open_in_memory()?;
    db::migrate(&conn)?;
    let control = tracker::Control::from_settings(&conn);
    save_tracking(&conn, &control, "track_titles", "false")?;
    conn.execute_batch("PRAGMA query_only = ON;")?;
    assert!(save_tracking(&conn, &control, "skip_private", "false").is_err());
    assert!(control.skip_private.load(Ordering::SeqCst));
    assert!(save_tracking(&conn, &control, "track_titles", "true").is_err());
    assert!(!control.track_titles.load(Ordering::SeqCst));
    assert!(!db::get_bool(&conn, "track_titles", true));
    Ok(())
}

#[tauri::command]
fn set_setting(app: AppHandle, state: State<AppState>, key: String, value: String) -> CmdResult<()> {
    let c = &state.0.control;
    match key.as_str() {
        "language" => {
            if !value.is_empty() && !words::Lang::ALL.iter().any(|l| l.tag() == value) {
                return Err(format!("unknown language {value}"));
            }
            let conn = state.0.write.lock().map_err(err)?;
            db::set_setting(&conn, &key, &value).inspect_err(|e| trouble::failed_db(Problem::Save, e)).map_err(err)?;
            drop(conn);
            words::speak(words::Lang::from_tag(&value));
            name_tray(&app);
            return Ok(());
        }
        "idle_minutes" => {
            let m: u64 = value.parse().map_err(err)?;
            c.idle_threshold_secs.store(m.clamp(1, 60) * 60, Ordering::Relaxed);
        }
        "track_titles" | "track_input" | "skip_private" => {
            let conn = state.0.write.lock().map_err(err)?;
            return save_tracking(&conn, c, &key, &value).inspect_err(|e| trouble::failed_db(Problem::Save, e)).map_err(err);
        }
        "never_record" => {
            let conn = state.0.write.lock().map_err(err)?;
            return save_never(&conn, c, &value).inspect_err(|e| trouble::failed_db(Problem::Save, e)).map_err(err);
        }
        "presence_aware" => c.presence_aware.store(value == "true", Ordering::Relaxed),
        "update_auto" => {
            // Turned off: what the last check found is not brought up again.
            if value != "true" {
                *updates::AVAILABLE.lock().unwrap() = None;
            }
        }
        "flow_minutes" => {
            value.parse::<i64>().ok().filter(|m| (5..=240).contains(m)).ok_or(tr("Flow needs 5 to 240 minutes."))?;
        }
        "break_minutes" => {
            value.parse::<i64>().ok().filter(|m| (15..=240).contains(m)).ok_or(tr("Nudges need 15 to 240 minutes."))?;
        }
        "break_nudges" => {}
        "hands" => {
            serde_json::from_str::<serde_json::Value>(&value).map_err(err)?;
        }
        "sync_dir" => {
            if !value.is_empty() && !std::path::Path::new(&value).is_dir() {
                return Err(tr("That folder doesn't exist.").into());
            }
        }
        "flow_skip" => {
            serde_json::from_str::<Vec<i64>>(&value).map_err(err)?;
        }
        "goals" => {
            goals::parse(&value)?;
        }
        "day_at" | "night_at" => {
            clock(&value).ok_or(tr("That is not a time of day."))?;
        }
        "goals_on" | "goal_notes" | "theme_day" | "theme_night" => {}
        "nightly_backup" | "theme" | "ui_scale" | "welcome" | "motion" | "roadmap" => {}
        _ => return Err(format!("unknown setting {key}")),
    }
    let conn = state.0.write.lock().map_err(err)?;
    db::set_setting(&conn, &key, &value).inspect_err(|e| trouble::failed_db(Problem::Save, e)).map_err(err)
}

#[tauri::command]
fn get_autostart(app: AppHandle) -> CmdResult<bool> {
    app.autolaunch().is_enabled().map_err(err)
}

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> CmdResult<()> {
    let l = app.autolaunch();
    if enabled { l.enable() } else { l.disable() }.inspect_err(|_| note(Problem::Autostart, Detail::None)).map_err(err)
}

/// A copy run from the source tree (target\) or as a test, portable or demo copy, which
/// leaves "start with Windows" alone: that belongs to the installed copy.
fn is_installed_copy() -> bool {
    !["KATSUDO_DATA_DIR", "KATSUDO_SETUP_TEST", "KATSUDO_DEMO"].iter().any(|v| std::env::var_os(v).is_some())
        && !cfg!(debug_assertions)
        && std::env::current_exe().is_ok_and(|p| !p.components().any(|c| c.as_os_str().eq_ignore_ascii_case("target")))
}

#[derive(Serialize)]
struct Admin {
    /// The setting.
    wanted: bool,
    /// Whether input in apps run as administrator is being counted.
    working: bool,
}

#[tauri::command]
fn get_admin() -> Admin {
    Admin { wanted: elevation::wanted(), working: counter::linked() || elevation::is_elevated() }
}

/// Add or remove the counter for apps run as administrator. Setup does it, and Windows asks first.
/// Async so waiting for that doesn't hold the window's thread.
#[tauri::command]
async fn set_admin(enabled: bool) -> CmdResult<()> {
    if !is_installed_copy() {
        return Err(tr("Only an installed Katsudō can change this.").into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        elevation::set_counter(enabled)?;
        // Give it a moment to start, so the page shows it working.
        if enabled && !elevation::is_elevated() {
            (0..25).any(|_| counter::link() || { std::thread::sleep(std::time::Duration::from_millis(200)); false });
        }
        Ok(())
    })
    .await
    .map_err(err)?
}

/// Open a web page in your browser. An elevated copy goes through Explorer, so the browser
/// doesn't run as administrator too.
#[tauri::command]
fn open_link(url: String) -> CmdResult<()> {
    if !url.starts_with("https://") {
        return Err(tr("Only web links open from here.").into());
    }
    if elevation::is_elevated() {
        return if elevation::open_unelevated(&url) { Ok(()) } else { Err(tr("Couldn't open the link.").into()) };
    }
    tauri_plugin_opener::open_url(&url, None::<&str>).map_err(err)
}

/// Whether a "start with Windows" entry under our name exists but launches another file.
fn autostart_points_elsewhere(name: &str) -> bool {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let Ok(exe) = std::env::current_exe() else { return false };
    let run = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run");
    match run.and_then(|k| k.get_value::<String, _>(name)) {
        Ok(cmd) => !cmd.to_lowercase().contains(&exe.to_string_lossy().to_lowercase()),
        Err(_) => false,
    }
}

/// Turn "start with Windows" on once, on the first run of an installed copy. Builds run
/// from the source tree (target\) never register themselves.
fn default_autostart(app: &AppHandle, write: &Mutex<Connection>) {
    // Test, portable and demo copies (and anything a test installer starts) never touch
    // autostart: it is one entry per user, and it belongs to the installed copy.
    if ["KATSUDO_DATA_DIR", "KATSUDO_SETUP_TEST", "KATSUDO_DEMO"].iter().any(|v| std::env::var_os(v).is_some()) {
        return;
    }
    let installed = is_installed_copy();
    // An entry left pointing at a moved or removed copy is rewritten to point at this one, but
    // only then: security tools can roll back startup-entry writes by unsigned programs, so
    // rewriting it on every launch would only invite that.
    if installed && autostart_points_elsewhere(&app.package_info().name) {
        let _ = app.autolaunch().enable();
    }
    let Ok(conn) = write.lock() else { return };
    if db::get_setting(&conn, "autostart_initialized").is_some() {
        return;
    }
    // The bespoke installer asks; its answer (and the era it showed, if kept) wins.
    let (installer_autostart, installer_theme) = installer_choices();
    if let Some(theme) = installer_theme {
        if db::get_setting(&conn, "theme").is_none() {
            let _ = db::set_setting(&conn, "theme", &theme);
        }
    }
    if installer_autostart.is_some() {
        let _ = db::set_setting(&conn, "autostart_initialized", "true");
        return;
    }
    if installed {
        if app.autolaunch().enable().is_err() {
            note(Problem::Autostart, Detail::None);
        }
    }
    let _ = db::set_setting(&conn, "autostart_initialized", "true");
}

// ---- import --------------------------------------------------------------------

#[tauri::command]
fn import_detect() -> Vec<(String, String)> {
    import::default_paths()
}

fn resolve_import_path(kind: &str, path: &str) -> PathBuf {
    let p = PathBuf::from(if cfg!(windows) { path.replace('/', "\\") } else { path.to_string() });
    match kind {
        import::manictime::KIND => import::manictime::resolve(&p),
        import::katsudo::KIND => p,
        _ if p.is_dir() => p.join("whatpulse.db"),
        _ => p,
    }
}

/// Open the source, reusing the private copy a scan made when there is one.
fn open_import_source(s: &Inner, file: &PathBuf) -> anyhow::Result<Connection> {
    let mut cached = s.scan_copy.lock().unwrap();
    if let Some((src, copy)) = cached.as_ref() {
        if src == file {
            return copy.open();
        }
    }
    let (conn, copy) = import::open_source(file, &s.data_dir.join("tmp"))?;
    *cached = copy.map(|copy| (file.clone(), copy));
    Ok(conn)
}

#[tauri::command]
async fn import_scan(state: State<'_, AppState>, kind: String, path: String) -> CmdResult<import::ScanResult> {
    let s = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let file = resolve_import_path(&kind, &path);
        let src = open_import_source(&s, &file)?;
        let ours = db::open(&s.db_path)?;
        let shown = file.to_string_lossy().into_owned();
        match kind.as_str() {
            import::manictime::KIND => import::manictime::scan(&src, &ours, &shown),
            import::whatpulse::KIND => import::whatpulse::scan(&src, &ours, &shown),
            import::katsudo::KIND => import::katsudo::scan(&src, &ours, &shown),
            _ => Err(anyhow::anyhow!("unknown source {kind}")),
        }
    })
    .await
    .map_err(err)?
    .map_err(err)
}

#[derive(Clone, Serialize)]
struct ImportOutcome {
    kind: String,
    result: Option<Vec<import::Stat>>,
    error: Option<String>,
}

#[derive(Serialize)]
struct ImportStatus {
    running: Option<import::Progress>,
    last: Option<ImportOutcome>,
}

// Keep a running transfer on one side of a restore. A sync chooses its folder
// before opening the database, and imports have their own write connection.
static TRANSFER: std::sync::RwLock<()> = std::sync::RwLock::new(());

fn transfer() -> anyhow::Result<std::sync::RwLockReadGuard<'static, ()>> {
    TRANSFER.try_read().map_err(|_| anyhow::anyhow!(tr("A restore is in progress. Try again when it finishes.")))
}

#[test]
fn restore_cannot_change_the_database_under_a_sync() {
    let sync = transfer().unwrap();
    assert!(TRANSFER.try_write().is_err());
    drop(sync);
    let restore = TRANSFER.try_write().unwrap();
    assert!(transfer().is_err());
    drop(restore);
    assert!(transfer().is_ok());
}

/// One import at a time. Progress goes out as `import-progress` and is kept for
/// `import_status`; the outcome goes out as `import-finished` and is kept too.
fn run_import_job(
    app: &AppHandle,
    s: &Inner,
    kind: &str,
    job: impl FnOnce(&import::Ctx) -> anyhow::Result<Vec<import::Stat>>,
    cleanup: impl FnOnce(),
) -> anyhow::Result<Vec<import::Stat>> {
    let _transfer = transfer()?;
    if s.import_busy.swap(true, Ordering::SeqCst) {
        return Err(anyhow::anyhow!(tr("Another import is running.")));
    }
    s.control.import_cancel.store(false, Ordering::SeqCst);
    // In this order: Katsudō sets the first before it stops the import.
    if s.control.quit.load(Ordering::SeqCst) {
        s.control.import_cancel.store(true, Ordering::SeqCst);
    }
    *s.import_now.lock().unwrap() = Some(import::Progress { kind: kind.into(), phase: tr("Starting").into(), done: 0, total: 0 });
    let emit = |p: import::Progress| {
        *s.import_now.lock().unwrap() = Some(p.clone());
        let _ = app.emit("import-progress", p);
    };
    let ctx = import::Ctx { kind, cancel: &s.control.import_cancel, progress: &emit };
    let result = job(&ctx).inspect_err(|e| {
        // Stopped because Katsudō ends: no problem to be noted.
        if !s.control.quit.load(Ordering::SeqCst) {
            trouble::failed(Problem::Import, e);
        }
    });
    *s.control.importing.lock().unwrap() = None;
    cleanup();
    let outcome = ImportOutcome {
        kind: kind.into(),
        result: result.as_ref().ok().cloned(),
        error: result.as_ref().err().map(|e| format!("{e:#}")),
    };
    *s.import_now.lock().unwrap() = None;
    *s.import_last.lock().unwrap() = Some(outcome.clone());
    s.import_busy.store(false, Ordering::SeqCst);
    let _ = app.emit("import-finished", outcome);
    // Imports replace segments: bring search and tags up to date in the background.
    search::refresh_soon(s.db_path.clone(), s.write.clone());
    tags::refresh_soon(s.db_path.clone(), s.write.clone());
    result
}

/// The database for an import to write into. It has a connection of its own, which Katsudō can interrupt when it ends.
fn import_database(s: &Inner) -> anyhow::Result<Connection> {
    let conn = db::open(&s.db_path)?;
    conn.busy_timeout(std::time::Duration::from_secs(30))?;
    *s.control.importing.lock().unwrap() = Some(conn.get_interrupt_handle());
    Ok(conn)
}

// ---- keyboard layouts ----------------------------------------------------------------

#[derive(Serialize)]
struct KeyLayout {
    /// US English (else an ISO board is likely).
    us: bool,
    /// Position (the key's id on a US board) -> the key id it types here and its legend,
    /// only where either differs.
    keys: HashMap<String, (String, String)>,
}

/// Physical positions by their US key id and scan code.
const POSITIONS: [(&str, u32); 48] = [
    ("`", 0x29), ("1", 0x02), ("2", 0x03), ("3", 0x04), ("4", 0x05), ("5", 0x06), ("6", 0x07), ("7", 0x08), ("8", 0x09), ("9", 0x0a), ("0", 0x0b), ("-", 0x0c), ("=", 0x0d),
    ("q", 0x10), ("w", 0x11), ("e", 0x12), ("r", 0x13), ("t", 0x14), ("y", 0x15), ("u", 0x16), ("i", 0x17), ("o", 0x18), ("p", 0x19), ("[", 0x1a), ("]", 0x1b), ("\\", 0x2b),
    ("a", 0x1e), ("s", 0x1f), ("d", 0x20), ("f", 0x21), ("g", 0x22), ("h", 0x23), ("j", 0x24), ("k", 0x25), ("l", 0x26), (";", 0x27), ("'", 0x28),
    ("z", 0x2c), ("x", 0x2d), ("c", 0x2e), ("v", 0x2f), ("b", 0x30), ("n", 0x31), ("m", 0x32), (",", 0x33), (".", 0x34), ("/", 0x35), ("intl", 0x56),
];

/// What each key on the board types under the keyboard layout in use.
#[tauri::command]
fn get_key_layout() -> KeyLayout {
    let scans: Vec<u32> = POSITIONS.iter().map(|p| p.1).collect();
    let (found, us) = win::key_layout(&scans);
    let mut keys = HashMap::new();
    for ((pos, _), (_, vk, ch)) in POSITIONS.iter().zip(found) {
        let id = keys::from_vk(vk);
        if id.is_empty() {
            continue;
        }
        let legend = ch.map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| id.to_uppercase());
        let default = if *pos == "intl" { String::new() } else { pos.to_uppercase() };
        if id != *pos || legend != default {
            keys.insert(pos.to_string(), (id.to_string(), legend));
        }
    }
    KeyLayout { us, keys }
}

// ---- updates -----------------------------------------------------------------------

/// Ask GitHub which release is newest: "Check for updates" in Settings.
#[tauri::command]
async fn check_update() -> CmdResult<updates::Update> {
    tauri::async_runtime::spawn_blocking(updates::check).await.map_err(err)?.inspect_err(|e| trouble::failed(Problem::UpdateCheck, e)).map_err(err)
}

/// Download the newest installer, check its signature, start it.
#[tauri::command]
async fn install_update(state: State<'_, AppState>) -> CmdResult<()> {
    let s = state.0.clone();
    let keep = move |name: &str| {
        if let Ok(c) = s.write.lock() {
            let _ = db::set_setting(&c, "update_setup", name);
        }
    };
    let tmp = state.0.data_dir.join("tmp");
    tauri::async_runtime::spawn_blocking(move || updates::install(&tmp, keep)).await.map_err(err)?.inspect_err(|e| trouble::failed(Problem::UpdateInstall, e)).map_err(err)
}

/// Whether Katsudō looks for a new version by itself. On unless turned off; an answer given
/// to the earlier "Check once a week" switch still stands.
fn update_auto(conn: &Connection) -> bool {
    db::get_setting(conn, "update_auto").or_else(|| db::get_setting(conn, "update_weekly")).map_or(true, |v| v == "true")
}

/// Unless turned off in Settings: a check a minute after starting, then once a day. What it
/// finds is kept, so the notice is there the next time Katsudō starts without asking again.
fn start_update_checks(read: Arc<Mutex<Connection>>, write: Arc<Mutex<Connection>>, tmp: PathBuf) {
    let _ = std::thread::Builder::new().name("katsudo-updates".into()).spawn(move || {
        {
            let c = read.lock().unwrap();
            if update_auto(&c) {
                let found = db::get_setting(&c, "update_found").filter(|v| updates::later(v, env!("CARGO_PKG_VERSION")));
                if found.is_some() {
                    *updates::AVAILABLE.lock().unwrap() = found;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(60));
        updates::sweep(&tmp);
        let mut again = trouble::Twice::default();
        loop {
            let setup = db::get_setting(&read.lock().unwrap(), "update_setup").filter(|n| !n.is_empty());
            if setup.is_some_and(|name| updates::retire(&tmp, &name)) {
                if let Ok(c) = write.lock() {
                    let _ = db::set_setting(&c, "update_setup", "");
                }
            }
            let (on, last) = {
                let c = read.lock().unwrap();
                (update_auto(&c), db::get_setting(&c, "update_last").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0))
            };
            if on && updates::due(last, db::now_secs()) {
                // Offline or GitHub unreachable: look again next time round, not tomorrow.
                let found = updates::check();
                if again.failed(found.is_err()) {
                    let _ = found.as_ref().inspect_err(|e| trouble::failed(Problem::UpdateCheck, e));
                }
                if let Ok(update) = found {
                    if let Ok(c) = write.lock() {
                        let _ = db::set_setting(&c, "update_last", &db::now_secs().to_string());
                        let _ = db::set_setting(&c, "update_found", if update.newer { &update.latest } else { "" });
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
    });
}

// ---- several PCs -------------------------------------------------------------------

#[derive(Serialize)]
struct Pc {
    /// "this-pc" for this one, "pc:<id>" for the others.
    device: String,
    name: String,
    first_day: Option<String>,
    last_day: Option<String>,
    imported_at: Option<i64>,
}

#[derive(Serialize)]
struct Pcs {
    this: Pc,
    others: Vec<Pc>,
    sync_dir: Option<String>,
    last_sync: Option<i64>,
}

#[tauri::command]
fn get_pcs(state: State<AppState>) -> CmdResult<Pcs> {
    let conn = state.0.read.lock().map_err(err)?;
    let (_, name) = import::katsudo::identity(&conn);
    let range = |device: &str| -> (Option<String>, Option<String>) {
        conn.query_row(
            "SELECT MIN(day), MAX(day) FROM input_hour WHERE source IN (SELECT id FROM source WHERE device = ?1)",
            [device],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or((None, None))
    };
    let (f, l) = range(db::THIS_PC);
    let this = Pc { device: db::THIS_PC.into(), name, first_day: f, last_day: l, imported_at: None };
    let rows: Vec<(String, String, i64)> = conn
        .prepare("SELECT device, MIN(label), MAX(created_at) FROM source WHERE device LIKE 'pc:%' AND kind = 'katsudo' GROUP BY device ORDER BY MAX(created_at) DESC")
        .map_err(err)?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(err)?
        .collect::<rusqlite::Result<_>>()
        .map_err(err)?;
    let others = rows
        .into_iter()
        .map(|(device, label, at)| {
            let (f, l) = range(&device);
            Pc { name: label.split(" · ").next().unwrap_or(&label).to_string(), device, first_day: f, last_day: l, imported_at: Some(at) }
        })
        .collect();
    Ok(Pcs {
        this,
        others,
        sync_dir: db::get_setting(&conn, "sync_dir").filter(|s| !s.is_empty()),
        last_sync: db::get_setting(&conn, "sync_last").and_then(|v| v.parse().ok()),
    })
}

/// This PC's history as one file, to import on another PC.
#[tauri::command]
async fn export_pc(state: State<'_, AppState>, path: String) -> CmdResult<()> {
    let s = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _transfer = transfer()?;
        backup::export_to(&s.db_path, &PathBuf::from(path))
    })
    .await
    .map_err(err)?
    .inspect_err(|e| trouble::failed(Problem::Export, e))
    .map_err(err)
}

/// Forget another PC's history (its file, if any, is left alone).
#[tauri::command]
async fn remove_pc(state: State<'_, AppState>, device: String) -> CmdResult<()> {
    if !device.starts_with("pc:") {
        return Err(tr("Only another PC's history can be removed here.").into());
    }
    let s = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<()> {
        let _transfer = transfer()?;
        backup::run(&s.db_path, &s.data_dir, "pre-import")?;
        {
            let conn = s.write.lock().unwrap();
            let tx = conn.unchecked_transaction()?;
            let ids: Vec<i64> = tx.prepare("SELECT id FROM source WHERE device = ?1 AND kind = ?2")?.query_map(params![device, import::katsudo::KIND], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            for id in ids {
                for table in ["segment", "input_hour", "key_day", "net_hour", "uptime_hour", "undated", "mouse_cell", "rhythm_session", "pad_day"] {
                    tx.execute(&format!("DELETE FROM {table} WHERE source = ?1"), [id])?;
                }
                tx.execute("DELETE FROM source WHERE id = ?1", [id])?;
            }
            // A WhatPulse account's rows for the same PC are a different import: they stay, as a
            // computer of their own again.
            tx.execute("UPDATE source SET device = 'whatpulse:from-' || id WHERE device = ?1", [&device])?;
            db::mark_titles_stale(&tx)?;
            tx.execute("DELETE FROM meta WHERE key = ?1", [format!("sync_seen:{device}")])?;
            tx.commit()?;
        }
        search::refresh_soon(s.db_path.clone(), s.write.clone());
        tags::refresh_soon(s.db_path.clone(), s.write.clone());
        Ok(())
    })
    .await
    .map_err(err)?
    .inspect_err(|e| trouble::failed_db(Problem::RemovePc, e))
    .map_err(err)
}

/// The sync folder: write this PC's file there, then bring in every other PC's file that
/// changed since it was last brought in. Katsudō sends nothing anywhere; whatever keeps the
/// folder in step (OneDrive, a NAS, a USB stick) carries the files.
fn sync_folder(app: &AppHandle, s: &Inner) -> anyhow::Result<Vec<String>> {
    let _transfer = transfer()?;
    let (dir, own) = {
        let conn = s.read.lock().unwrap();
        (db::get_setting(&conn, "sync_dir").filter(|d| !d.is_empty()), import::katsudo::identity(&conn))
    };
    let Some(dir) = dir else { return Ok(Vec::new()) };
    let dir = PathBuf::from(dir);
    if !dir.is_dir() {
        return Err(anyhow::anyhow!(fill("The sync folder {folder} isn't there.", &[("folder", &dir.display())])));
    }
    let safe: String = own.1.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    let mine = dir.join(format!("katsudo-{safe}-{}.db", &own.0[..own.0.len().min(8)]));
    backup::export_synced(&s.db_path, &mine, &s.data_dir)?;
    let mut brought = Vec::new();
    for entry in std::fs::read_dir(&dir)?.flatten() {
        let path = entry.path();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if path == mine || !name.starts_with("katsudo-") || !name.ends_with(".db") {
            continue;
        }
        let modified = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
        let Ok((src, copy)) = import::open_source(&path, &s.data_dir.join("tmp")) else { continue };
        let (id, pc) = import::katsudo::identity(&src);
        if id == own.0 {
            drop(src);
            drop(copy);
            continue;
        }
        let key = format!("sync_seen:pc:{id}");
        let seen: i64 = s.read.lock().unwrap().query_row("SELECT value FROM meta WHERE key = ?1", [&key], |r| r.get::<_, String>(0)).ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        if modified <= seen {
            drop(src);
            drop(copy);
            continue;
        }
        let shown = path.to_string_lossy().into_owned();
        let done = run_import_job(app, s, import::katsudo::KIND, |ctx| {
            ctx.report(tr("Backing up Katsudō first"), 0, 1)?;
            backup::run(&s.db_path, &s.data_dir, "pre-sync")?;
            let mut conn = import_database(s)?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let summary = import::katsudo::import(&src, &tx, ctx, &shown)?;
            tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", params![key, modified.to_string()])?;
            ctx.report(tr("Saving"), 1, 1)?;
            tx.commit()?;
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            Ok(summary)
        }, || {});
        drop(src);
        drop(copy);
        if done.is_ok() {
            brought.push(pc);
        }
    }
    let conn = s.write.lock().unwrap();
    db::set_setting(&conn, "sync_last", &db::now_secs().to_string())?;
    Ok(brought)
}

#[tauri::command]
async fn sync_now(app: AppHandle, state: State<'_, AppState>) -> CmdResult<Vec<String>> {
    let s = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || sync_folder(&app, &s)).await.map_err(err)?.inspect_err(|e| trouble::failed(Problem::Sync, e)).map_err(err)
}

/// With a sync folder set, sync a couple of minutes after starting and then every six hours.
fn start_sync(app: AppHandle) {
    let _ = std::thread::Builder::new().name("katsudo-sync".into()).spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(120));
        let mut again = trouble::Twice::default();
        loop {
            let s = app.state::<AppState>().0.clone();
            let (set, last) = {
                let conn = s.read.lock().unwrap();
                (db::get_setting(&conn, "sync_dir").is_some_and(|d| !d.is_empty()),
                 db::get_setting(&conn, "sync_last").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0))
            };
            if set && db::now_secs() - last >= 6 * 3600 {
                let done = sync_folder(&app, &s);
                if again.failed(done.is_err()) {
                    let _ = done.inspect_err(|e| trouble::failed(Problem::Sync, e));
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(600));
        }
    });
}

#[tauri::command]
fn import_status(state: State<AppState>) -> ImportStatus {
    ImportStatus { running: state.0.import_now.lock().unwrap().clone(), last: state.0.import_last.lock().unwrap().clone() }
}

#[tauri::command]
async fn import_run(app: AppHandle, state: State<'_, AppState>, kind: String, path: String) -> CmdResult<Vec<import::Stat>> {
    let s = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let job_kind = kind.clone();
        run_import_job(&app, &s, &job_kind, |ctx| {
            let file = resolve_import_path(&kind, &path);
            ctx.report(tr("Backing up Katsudō first"), 0, 1)?;
            backup::run(&s.db_path, &s.data_dir, "pre-import")?;
            ctx.report(tr("Opening the source"), 0, 1)?;
            let src = open_import_source(&s, &file)?;
            let mut conn = import_database(&s)?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let shown = file.to_string_lossy().into_owned();
            let summary = match kind.as_str() {
                import::manictime::KIND => import::manictime::import(&src, &tx, ctx, &shown)?,
                import::whatpulse::KIND => import::whatpulse::import(&src, &tx, ctx, &shown)?,
                import::katsudo::KIND => import::katsudo::import(&src, &tx, ctx, &shown)?,
                _ => return Err(anyhow::anyhow!("unknown source {kind}")),
            };
            ctx.report(tr("Saving"), 1, 1)?;
            tx.commit()?;
            // Fold the import's write-ahead log back into the database file.
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            Ok(summary)
        }, || {
            s.scan_copy.lock().unwrap().take();
        })
    })
    .await
    .map_err(err)?
    .map_err(err)
}

/// Look up a WhatPulse account (the key is used for this request only; never stored).
#[tauri::command]
async fn wp_account_scan(state: State<'_, AppState>, user: String, token: String) -> CmdResult<import::whatpulse_api::AccountScan> {
    let s = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let ours = db::open(&s.db_path)?;
        import::whatpulse_api::scan(&ours, &user, &token)
    })
    .await
    .map_err(err)?
    .map_err(err)
}

#[tauri::command]
async fn wp_account_import(
    app: AppHandle,
    state: State<'_, AppState>,
    user: String,
    token: String,
    choices: Vec<import::whatpulse_api::Choice>,
) -> CmdResult<Vec<import::Stat>> {
    let s = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        run_import_job(&app, &s, import::whatpulse_api::KIND, |ctx| {
            ctx.report(tr("Backing up Katsudō first"), 0, 1)?;
            backup::run(&s.db_path, &s.data_dir, "pre-import")?;
            let mut conn = import_database(&s)?;
            let summary = import::whatpulse_api::import(&mut conn, ctx, &user, &token, &choices)?;
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            Ok(summary)
        }, || {})
    })
    .await
    .map_err(err)?
    .map_err(err)
}

#[tauri::command]
fn import_cancel(state: State<AppState>) {
    state.0.control.import_cancel.store(true, Ordering::SeqCst);
}

// ---- backups -------------------------------------------------------------------

#[tauri::command]
fn list_backups(state: State<AppState>) -> Vec<backup::BackupInfo> {
    backup::list(&state.0.data_dir)
}

#[tauri::command]
async fn backup_now(state: State<'_, AppState>) -> CmdResult<backup::BackupInfo> {
    let s = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || backup::run(&s.db_path, &s.data_dir, "manual"))
        .await
        .map_err(err)?
        .map_err(err)
}

/// The answer is the name of the file a damaged database was kept as, if it was damaged.
#[tauri::command]
async fn restore_backup(app: AppHandle, state: State<'_, AppState>, file: String) -> CmdResult<Option<String>> {
    let s = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _exclusive = TRANSFER.try_write().map_err(|_| anyhow::anyhow!(tr("Wait for the current transfer to finish and then restore again.")))?;
        let history = backup::HISTORY.write().unwrap_or_else(|e| e.into_inner());
        let mut conn = s.write.lock().map_err(|e| anyhow::anyhow!(e.to_string()))?;
        let done = backup::restore(&mut conn, &s.db_path, &s.data_dir, &file).inspect_err(|e| trouble::failed(Problem::Restore, e));
        // Whatever happened, the tracker must not trust the ids it remembers.
        s.control.restored.fetch_add(1, Ordering::SeqCst);
        // The snapshot has its own settings: track by those from here on.
        rhythm::load_marks(&conn);
        let fresh = tracker::Control::from_settings(&conn);
        s.control.idle_threshold_secs.store(fresh.idle_threshold_secs.load(Ordering::Relaxed), Ordering::Relaxed);
        s.control.track_titles.store(fresh.track_titles.load(Ordering::Relaxed), Ordering::Relaxed);
        s.control.skip_private.store(fresh.skip_private.load(Ordering::SeqCst), Ordering::SeqCst);
        *s.control.never_record.lock().unwrap_or_else(|e| e.into_inner()) = std::mem::take(&mut *fresh.never_record.lock().unwrap_or_else(|e| e.into_inner()));
        s.control.track_input.store(fresh.track_input.load(Ordering::Relaxed), Ordering::Relaxed);
        s.control.presence_aware.store(fresh.presence_aware.load(Ordering::Relaxed), Ordering::Relaxed);
        words::speak(chosen_language(&conn));
        name_tray(&app);
        drop(conn);
        drop(history);
        if done.is_ok() {
            // Do not skip this work just because an older background job is finishing.
            for rebuild in [search::refresh, tags::refresh, flow::refresh] {
                if let Err(e) = rebuild(&s.db_path, &s.write) {
                    trouble::failed_db(Problem::Lists, &e);
                }
            }
        }
        done.map(|kept| kept.and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned())))
    })
    .await
    .map_err(err)?
    .map_err(err)
}

// ---- app -----------------------------------------------------------------------

/// Katsudō is quitting, and takes a moment to write everything. A start that reaches it now would
/// go with it, so it's kept here and Katsudō opens again for it at the end.
static QUITTING: AtomicBool = AtomicBool::new(false);
/// The setup asked: it replaces the program next, and opens it itself.
static STAY_CLOSED: AtomicBool = AtomicBool::new(false);
static AGAIN: Mutex<Option<Vec<&'static str>>> = Mutex::new(None);

/// What a kept start may ask for. Nothing else is passed on: it can come from a program with fewer
/// rights than this one.
fn kept_start(args: &[String]) -> Option<Vec<&'static str>> {
    let has = |a: &str| args.iter().any(|x| x == a);
    (!has("--quit")).then(|| [SETTINGS_ARG, MINIMIZED_ARG].into_iter().filter(|a| has(a)).collect())
}

/// The last start that opened the window, by Windows' clock. While Katsudō is busy, Windows hands it
/// a start before an earlier close, and that close would put the window away again right after.
#[cfg(windows)]
static OPENED: Mutex<Option<u32>> = Mutex::new(None);

/// Whether the start came with the close or after it, by ten minutes at most: the clock starts over every 49 days,
/// and a start from weeks ago would look like a later one.
#[cfg(windows)]
fn came_after(start: Option<u32>, close: u32) -> bool {
    start.is_some_and(|s| s.wrapping_sub(close) < 600_000)
}

#[cfg(all(test, windows))]
#[test]
fn a_start_before_the_close_stays_closed() {
    assert!(came_after(Some(101), 100) && came_after(Some(100), 100) && came_after(Some(3), u32::MAX));
    assert!(!came_after(Some(100), 101) && !came_after(Some(u32::MAX), 3) && !came_after(None, 100));
    // Open since a month ago.
    assert!(!came_after(Some(0), 30 * 24 * 3_600_000));
}

#[cfg(windows)]
fn stop_taking_starts(app: &AppHandle) {
    use windows::Win32::UI::WindowsAndMessaging::{PeekMessageW, MSG, PM_NOREMOVE};
    // Takes in what is already on its way. A later start opens its own Katsudō.
    let mut msg = MSG::default();
    let _ = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE) };
    if std::env::var_os("KATSUDO_DATA_DIR").is_none() {
        tauri_plugin_single_instance::destroy(app);
    }
}

#[cfg(windows)]
fn open_again() {
    let Some(args) = AGAIN.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    if STAY_CLOSED.load(Ordering::SeqCst) {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    if elevation::is_elevated() {
        // Started by hand it has ordinary rights, and Explorer gives it those.
        let windows = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| "C:\\Windows".into());
        let _ = std::process::Command::new(windows.join("explorer.exe")).arg(exe).spawn();
        return;
    }
    if let Ok(child) = std::process::Command::new(exe).args(args).spawn() {
        let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(child.id()) };
    }
}

#[cfg(test)]
#[test]
fn only_known_words_open_katsudo_again() {
    let a = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(kept_start(&a(&["katsudo.exe"])), Some(vec![]));
    assert_eq!(kept_start(&a(&["katsudo.exe", "import", "C:\\x", SETTINGS_ARG])), Some(vec![SETTINGS_ARG]));
    assert_eq!(kept_start(&a(&["katsudo.exe", MINIMIZED_ARG])), Some(vec![MINIMIZED_ARG]));
    assert_eq!(kept_start(&a(&["katsudo.exe", "--quit"])), None);
}

/// Quit after the tracker has written everything (at most ~3 s). Used by the tray's Quit and
/// by `katsudo.exe --quit`, which the installer sends before replacing the app.
fn graceful_exit(app: &AppHandle) {
    QUITTING.store(true, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window("main") {
        if w.is_visible().unwrap_or(false) {
            save_placement!(app, &w);
        }
    }
    let state = app.state::<AppState>();
    let control = state.0.control.clone();
    let app = app.clone();
    std::thread::spawn(move || {
        control.finish();
        app.exit(0);
    });
}

fn on_run_event(app: &AppHandle, event: tauri::RunEvent) {
    match event {
        // With the window unloaded there may be no window at all: keep running in the tray.
        // Quit (app.exit) passes a code and still exits.
        tauri::RunEvent::ExitRequested { api, code: None, .. } => api.prevent_exit(),
        tauri::RunEvent::Exit => {
            // First, while this is still the only copy: a new one would take a sign that's
            // left for a crash, and this one would take the new one's away.
            problems::finish();
            // Windows shuts down and told the window library before session.rs: the process ends right after this.
            // After Quit everything is written already, and this doesn't wait.
            if let Some(state) = app.try_state::<AppState>() {
                state.0.control.finish();
            }
            #[cfg(windows)]
            stop_taking_starts(app);
            #[cfg(windows)]
            open_again();
        }
        _ => {}
    }
}

/// The window library ends the process itself when Windows shuts down. If it was told before Katsudō's own
/// hidden window, up to five minutes were lost. Runs the real library in a second process, without a window.
#[cfg(all(test, windows))]
#[test]
fn a_shutdown_told_to_the_window_library_first_loses_nothing() {
    use windows::{core::w, Win32::Foundation::{HWND, LPARAM, WPARAM}, Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId, SendMessageW, WM_ENDSESSION}};
    if let Some(dir) = std::env::var_os("KATSUDO_TEST_SHUTDOWN").map(PathBuf::from) {
        let db_path = dir.join("katsudo.db");
        let conn = db::open(&db_path).unwrap();
        db::migrate(&conn).unwrap();
        let inner = Arc::new(Inner::new(conn, db_path.clone(), dir).unwrap());
        tracker::start_with_a_sample(inner.write.clone(), inner.control.clone());
        let mut context = tauri::generate_context!();
        context.config_mut().app.windows.clear();
        let app = tauri::Builder::default().any_thread().manage(AppState(inner)).build(context).unwrap();
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let mut found = HWND::default();
            while let Ok(h) = unsafe { FindWindowExW(None, found, w!("Tao Thread Event Target"), None) } {
                let mut pid = 0;
                unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
                if pid == std::process::id() {
                    unsafe { SendMessageW(h, WM_ENDSESSION, WPARAM(1), LPARAM(0)) };
                }
                found = h;
            }
            std::process::exit(3); // it was never found, or didn't end
        });
        app.run(on_run_event);
        return;
    }
    let dir = std::env::temp_dir().join(format!("katsudo-shutdown-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["a_shutdown_told_to_the_window_library_first_loses_nothing", "--exact"])
        .env("KATSUDO_TEST_SHUTDOWN", &dir).env("KATSUDO_DATA_DIR", &dir)
        .spawn().unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let ended = loop {
        if let Some(s) = child.try_wait().unwrap() { break s; }
        if std::time::Instant::now() > until { let _ = child.kill(); panic!("it didn't end"); }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert_eq!(ended.code(), Some(0));
    let conn = db::open(&dir.join("katsudo.db")).unwrap();
    let got: (i64, i64) = conn.query_row("SELECT (SELECT SUM(end - start) FROM segment), (SELECT SUM(keys) FROM input_hour)", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("nothing was written");
    assert_eq!(got, (200, 7));
    drop(conn);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The installer asks the copy running from a given katsudo.exe to save and quit by signalling
/// a named event derived from that path (the same FNV-1a hash in installer/src-tauri).
fn quit_event_name(exe: &std::path::Path) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in exe.to_string_lossy().to_lowercase().bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    format!("Local\\KatsudoQuit-{h:016x}")
}

#[cfg(windows)]
fn listen_for_quit(app: AppHandle) {
    use windows::core::HSTRING;
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject, INFINITE};
    let Ok(exe) = std::env::current_exe() else { return };
    let name = HSTRING::from(quit_event_name(&exe));
    std::thread::spawn(move || unsafe {
        let attrs = elevation::quit_event_attributes();
        if let Ok(event) = CreateEventW(attrs.as_ref().map(|a| a as *const _), true, false, &name) {
            WaitForSingleObject(event, INFINITE);
            STAY_CLOSED.store(true, Ordering::SeqCst);
            graceful_exit(&app);
        }
    });
}

#[cfg(not(windows))]
fn listen_for_quit(_app: AppHandle) {}

/// First-run choices the installer leaves in HKCU\Software\Katsudo.
fn installer_choices() -> (Option<bool>, Option<String>) {
    #[cfg(windows)]
    {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Software\\Katsudo") {
            let autostart = key.get_value::<u32, _>("InstallerAutostart").ok().map(|v| v != 0);
            let theme = key.get_value::<String, _>("InitialTheme").ok().filter(|t| !t.is_empty());
            return (autostart, theme);
        }
    }
    (None, None)
}

/// Bumped whenever the main window is shown, so an unload scheduled before that is called off.
static SHOWN: AtomicU64 = AtomicU64::new(0);
/// How long the window stays loaded after it goes to the tray: reopening within this is instant.
const UNLOAD_AFTER: std::time::Duration = std::time::Duration::from_secs(60);

/// Show the main window, creating it if it was never made (started in the tray) or was unloaded.
/// Building a webview waits on the main thread, so it is done from a thread of its own.
fn show_main(app: &AppHandle) {
    open_main(app);
}

/// Another program can hide the window behind Tauri's back. Tauri still counts it as shown then, and its show() does nothing.
fn unhide(w: &tauri::WebviewWindow) {
    #[cfg(windows)]
    if let Ok(h) = w.hwnd() {
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::{IsWindowVisible, ShowWindow, SW_SHOW}};
        let h = HWND(h.0);
        unsafe {
            if !IsWindowVisible(h).as_bool() {
                let _ = ShowWindow(h, SW_SHOW);
            }
        }
    }
}

fn open_main(app: &AppHandle) {
    SHOWN.fetch_add(1, Ordering::SeqCst);
    if let Some(w) = app.get_webview_window("main") {
        if !w.is_visible().unwrap_or(true) || w.is_minimized().unwrap_or(false) {
            let _ = w.emit("katsudo-opened", ());
        }
        let shown = w.show().is_ok();
        unhide(&w);
        let _ = w.unminimize();
        let _ = w.set_focus();
        if !shown {
            // Being freed just now (unloaded after a minute in the tray): once it's gone, make a new one.
            let app = app.clone();
            let _ = std::thread::spawn(move || {
                for _ in 0..20 {
                    std::thread::sleep(std::time::Duration::from_millis(150));
                    match app.get_webview_window("main") {
                        None => return open_main(&app),
                        Some(w) if w.show().is_ok() => { unhide(&w); let _ = w.set_focus(); return; }
                        Some(_) => {}
                    }
                }
            });
        }
        return;
    }
    let app = app.clone();
    let _ = std::thread::Builder::new().name("katsudo-window".into()).spawn(move || {
        // One at a time: a second start while the window is still being made would make another beside it.
        static MAKING: Mutex<()> = Mutex::new(());
        let making = MAKING.lock().unwrap_or_else(|e| e.into_inner());
        if app.get_webview_window("main").is_some() {
            drop(making);
            return show_main(&app);
        }
        let Some(config) = app.config().app.windows.iter().find(|w| w.label == "main").cloned() else { return };
        match tauri::WebviewWindowBuilder::from_config(&app, &config).and_then(|b| b.build()) {
            Ok(w) => {
                if let Some(c) = saved_title_bar(&app) {
                    TITLE_BAR.store(c, Ordering::Relaxed);
                }
                paint_title_bar(&w.as_ref().window());
                #[cfg(windows)]
                {
                    let bar = w.clone();
                    let _ = w.run_on_main_thread(move || {
                        if let Ok(h) = bar.hwnd() {
                            win::keep_title_bar(h.0, |h| win::title_bar(h, TITLE_BAR.load(Ordering::Relaxed)));
                        }
                    });
                }
                // Place and show it on the main thread, in one go: placed from another thread, the window
                // could stay hidden while Katsudō ran, and a second start found only the hidden copy.
                let (main, win) = (app.clone(), w.clone());
                let on_main = w.run_on_main_thread(move || {
                    let _ = restore_placement(&main, &win);
                    let _ = win.show();
                    let _ = win.set_focus();
                });
                if on_main.is_err() {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
            }
            Err(_) => trouble::no_window(),
        }
    });
}

/// The main window's last place on screen: its normal (unmaximized) position and size in
/// physical pixels, and whether it was maximized. Saved when it goes to the tray or Katsudō
/// quits or it is left for another window, and put back each time the window is built again.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    max: bool,
}

impl Placement {
    fn parse(v: &str) -> Option<Placement> {
        let p: Vec<&str> = v.split_whitespace().collect();
        let [x, y, w, h, max] = p[..] else { return None };
        Some(Placement { x: x.parse().ok()?, y: y.parse().ok()?, w: w.parse().ok()?, h: h.parse().ok()?, max: max == "1" })
    }
    fn text(&self) -> String {
        format!("{} {} {} {} {}", self.x, self.y, self.w, self.h, self.max as u8)
    }
}

fn saved_placement(app: &AppHandle) -> Option<Placement> {
    let state = app.state::<AppState>();
    let conn = state.0.read.lock().ok()?;
    let v = db::get_setting(&conn, "window")?;
    Placement::parse(&v)
}

struct Desk {
    x: i32, y: i32, w: u32, h: u32, scale: f64,
}

impl Desk {
    fn new(m: &tauri::Monitor) -> Self {
        // WINDOWPLACEMENT uses workspace coordinates, including for left taskbars.
        Self { x: m.position().x, y: m.position().y, w: m.work_area().size.width,
            h: m.work_area().size.height, scale: m.scale_factor() }
    }
    fn contains(&self, p: Placement) -> bool {
        p.w > 0 && p.h > 0 && p.x >= self.x && p.y >= self.y &&
            i64::from(p.x) + i64::from(p.w) <= i64::from(self.x) + i64::from(self.w) &&
            i64::from(p.y) + i64::from(p.h) <= i64::from(self.y) + i64::from(self.h)
    }
    fn fit(&self, mut p: Placement, frame: (u32, u32), center: bool) -> (Placement, f64) {
        let zoom = self.scale.min(self.w.saturating_sub(frame.0) as f64 / 960.)
            .min(self.h.saturating_sub(frame.1) as f64 / 600.);
        let here = self.contains(p) && !center;
        p.w = p.w.max((960. * zoom).ceil() as u32 + frame.0).min(self.w);
        p.h = p.h.max((600. * zoom).ceil() as u32 + frame.1).min(self.h);
        let dx = (self.w - p.w) as i32;
        let dy = (self.h - p.h) as i32;
        p.x = self.x.saturating_add(if here { p.x.saturating_sub(self.x).min(dx) } else { dx / 2 });
        p.y = self.y.saturating_add(if here { p.y.saturating_sub(self.y).min(dy) } else { dy / 2 });
        (p, zoom)
    }
}

#[test]
fn restored_window_fits_the_work_area_and_reads_old_sizes() {
    let left = Desk { x: -1920, y: 0, w: 1920, h: 1040, scale: 1.0 };
    let p = Placement::parse("-1600 40 1280 820 1").unwrap();
    assert_eq!(left.fit(p, (16, 39), false).0, p);
    let main = Desk { x: 0, y: 0, w: 1024, h: 680, scale: 1.5 };
    let (fit, scale) = main.fit(p, (16, 39), true);
    assert!(main.contains(fit) && fit.max && scale < 1.5);
    assert!(!main.contains(Placement { x: i32::MAX, w: u32::MAX, ..p }));
}

#[cfg(windows)]
fn normal_bounds(handle: *mut std::ffi::c_void) -> Option<(Placement, bool)> {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
    let mut native = WINDOWPLACEMENT::default();
    native.length = std::mem::size_of_val(&native) as u32;
    unsafe { GetWindowPlacement(HWND(handle), &mut native) }.ok()?;
    let r = native.rcNormalPosition;
    Some((Placement { x: r.left, y: r.top, w: r.right.checked_sub(r.left)?.try_into().ok()?,
        h: r.bottom.checked_sub(r.top)?.try_into().ok()?,
        max: native.showCmd == SW_SHOWMAXIMIZED.0 as u32 || native.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0 },
        native.showCmd == SW_SHOWMINIMIZED.0 as u32))
}

/// Opens the window where it was, maximized if it was, on a screen that is still there. Never minimized: Katsudō
/// shows its window only when you open it (a start with Windows waits in the tray), so a window quit while
/// minimized opens normally, or maximized if it was maximized before (the suite's rule).
fn restore_placement(app: &AppHandle, w: &tauri::WebviewWindow) -> Option<()> {
    #[cfg(windows)] {
        use windows::Win32::{Foundation::{HWND, RECT}, UI::WindowsAndMessaging::*};
        let old = saved_placement(app);
        let screen = {
            let state = app.state::<AppState>();
            let conn = state.0.read.lock().ok()?;
            db::get_setting(&conn, "window_display")
        };
        let outer = w.outer_size().ok()?;
        let inner = w.inner_size().ok()?;
        let frame = (outer.width.saturating_sub(inner.width), outer.height.saturating_sub(inner.height));
        let mut p = old.unwrap_or(Placement { x: 0, y: 0, w: outer.width, h: outer.height, max: false });
        if screen.is_none() && old.is_some() {
            // Previous versions saved the inner size.
            p.w = p.w.saturating_add(frame.0);
            p.h = p.h.saturating_add(frame.1);
        }
        let here = w.available_monitors().ok()?.into_iter().find(|m| old.is_some() && Desk::new(m).contains(p)
            && screen.as_ref().is_none_or(|name| name.is_empty() || m.name() == Some(name)));
        let center = here.is_none();
        let area = Desk::new(&here.or_else(|| w.primary_monitor().ok().flatten())?);
        let (p, scale) = area.fit(p, frame, center);
        if scale <= 0. { return None; }
        let _ = w.set_min_size(Some(tauri::PhysicalSize::new((960. * scale) as u32, (600. * scale) as u32)));
        if scale < area.scale { let _ = w.set_zoom(scale / area.scale); }
        let mut native = WINDOWPLACEMENT::default();
        native.length = std::mem::size_of_val(&native) as u32;
        native.rcNormalPosition = RECT { left: p.x, top: p.y, right: p.x.checked_add(p.w as i32)?, bottom: p.y.checked_add(p.h as i32)? };
        native.showCmd = (if p.max { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL }).0 as u32;
        unsafe { SetWindowPlacement(HWND(w.hwnd().ok()?.0), &native) }.ok()?;
        let _ = w.set_focus();
        return Some(());
    }
    #[cfg(not(windows))]
    None
}

/// The main window's title bar, 0xRRGGBB: the background of the era showing. Starts as Night
/// shift's and is saved with the window's place, so the next window opens with it.
static TITLE_BAR: AtomicU32 = AtomicU32::new(0x15130f);

fn hex_color(v: &str) -> Option<u32> {
    let hex = v.strip_prefix('#').filter(|h| matches!(h.len(), 3 | 6) && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    // The build shortens #000000 to #000.
    let hex: String = if hex.len() == 3 { hex.chars().flat_map(|c| [c, c]).collect() } else { hex.into() };
    u32::from_str_radix(&hex, 16).ok()
}

fn saved_title_bar(app: &AppHandle) -> Option<u32> {
    let state = app.state::<AppState>();
    let conn = state.0.read.lock().ok()?;
    hex_color(&db::get_setting(&conn, "title_bar")?)
}

fn paint_title_bar(w: &tauri::Window) {
    #[cfg(windows)]
    if let Ok(h) = w.hwnd() {
        win::title_bar(h.0, TITLE_BAR.load(Ordering::Relaxed));
    }
}

/// The page says which background its era has ("#rrggbb").
#[tauri::command]
fn set_title_bar(app: AppHandle, color: String) -> CmdResult<()> {
    TITLE_BAR.store(hex_color(&color).ok_or(tr("That is not a colour."))?, Ordering::Relaxed);
    if let Some(w) = app.get_webview_window("main") {
        paint_title_bar(&w.as_ref().window());
    }
    Ok(())
}

/// Whether the main window was minimized when last seen, to notice it being restored.
static MINIMIZED: AtomicBool = AtomicBool::new(false);

/// The window went to the tray: hide it now, and free its webview (most of Katsudō's memory)
/// if it is still hidden a minute later. Tracking carries on without it.
fn hide_main(window: &tauri::Window) {
    save_placement!(window.app_handle(), window);
    let _ = window.hide();
    let shown = SHOWN.load(Ordering::SeqCst);
    let app = window.app_handle().clone();
    let _ = std::thread::Builder::new().name("katsudo-unload".into()).spawn(move || {
        std::thread::sleep(UNLOAD_AFTER);
        if SHOWN.load(Ordering::SeqCst) != shown {
            return;
        }
        // Decided on the main thread, where showing happens too, so a reopen can't come between.
        let main = app.clone();
        let _ = app.run_on_main_thread(move || {
            if SHOWN.load(Ordering::SeqCst) != shown {
                return;
            }
            if let Some(w) = main.get_webview_window("main") {
                if !w.is_visible().unwrap_or(true) {
                    let _ = w.destroy();
                    // KATSUDO_TEST_REOPEN=<secs> (testing): open the window again that long after.
                    if let Some(secs) = std::env::var("KATSUDO_TEST_REOPEN").ok().and_then(|v| v.parse::<u64>().ok()) {
                        let again = main.clone();
                        let _ = std::thread::spawn(move || {
                            std::thread::sleep(std::time::Duration::from_secs(secs));
                            show_main(&again);
                        });
                    }
                }
            }
        });
    });
}

/// `katsudo import <manictime|whatpulse> <source path> <katsudo.db>`: a headless import,
/// for scripting and for testing importers against real data without the UI.
/// `katsudo wp-account <user> <katsudo.db>`: the WhatPulse account import without the window,
/// with each computer in its suggested role. The key comes from KATSUDO_WP_TOKEN, never argv.
fn cli_wp_account(args: &[String]) -> anyhow::Result<()> {
    let [user, db_file] = args else {
        return Err(anyhow::anyhow!("usage: KATSUDO_WP_TOKEN=... katsudo wp-account <user> <katsudo.db>"));
    };
    let token = std::env::var("KATSUDO_WP_TOKEN").map_err(|_| anyhow::anyhow!("set KATSUDO_WP_TOKEN"))?;
    let mut conn = db::open(&PathBuf::from(db_file))?;
    db::migrate(&conn)?;
    let scan = import::whatpulse_api::scan(&conn, user, &token)?;
    let choices: Vec<_> = scan
        .computers
        .iter()
        .map(|c| import::whatpulse_api::Choice { computer_id: c.id, name: c.name.clone(), role: c.suggested.clone() })
        .collect();
    let cancel = AtomicBool::new(false);
    let progress = |_: import::Progress| {};
    let ctx = import::Ctx { kind: import::whatpulse_api::KIND, cancel: &cancel, progress: &progress };
    let summary = import::whatpulse_api::import(&mut conn, &ctx, user, &token, &choices)?;
    for s in summary {
        println!("{}: {}", s.label, s.value);
    }
    Ok(())
}

fn cli_import(args: &[String]) -> anyhow::Result<()> {
    let [kind, src, db_file] = args else {
        return Err(anyhow::anyhow!("usage: katsudo import <manictime|whatpulse> <source path> <katsudo.db>"));
    };
    let started = std::time::Instant::now();
    let db_path = PathBuf::from(db_file);
    let tmp = db_path.parent().unwrap_or(std::path::Path::new(".")).join("tmp");
    let mut conn = db::open(&db_path)?;
    db::migrate(&conn)?;
    let file = resolve_import_path(kind, src);
    let (source, copy) = import::open_source(&file, &tmp)?;
    println!("opened {} ({}) in {:?}", file.display(), if copy.is_some() { "copy" } else { "read-only" }, started.elapsed());
    let shown = file.to_string_lossy().into_owned();
    let scan = match kind.as_str() {
        import::manictime::KIND => import::manictime::scan(&source, &conn, &shown)?,
        import::katsudo::KIND => import::katsudo::scan(&source, &conn, &shown)?,
        _ => import::whatpulse::scan(&source, &conn, &shown)?,
    };
    println!("scan: {} days {:?}..{:?} overlap {} in {:?}", scan.days, scan.first_day, scan.last_day, scan.overlap_days, started.elapsed());
    for s in &scan.stats {
        println!("  {}: {}", s.label, s.value);
    }
    for n in &scan.notes {
        println!("  note: {n}");
    }
    let cancel = AtomicBool::new(false);
    let last = Mutex::new(String::new());
    let progress = |p: import::Progress| {
        let mut l = last.lock().unwrap();
        if *l != p.phase || p.done % 500_000 == 0 {
            println!("  [{:?}] {} {}/{}", started.elapsed(), p.phase, p.done, p.total);
            *l = p.phase.clone();
        }
    };
    let ctx = import::Ctx { kind, cancel: &cancel, progress: &progress };
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let summary = match kind.as_str() {
        import::manictime::KIND => import::manictime::import(&source, &tx, &ctx, &shown)?,
        import::katsudo::KIND => import::katsudo::import(&source, &tx, &ctx, &shown)?,
        _ => import::whatpulse::import(&source, &tx, &ctx, &shown)?,
    };
    tx.commit()?;
    drop(source);
    drop(copy);
    println!("imported in {:?}", started.elapsed());
    for s in summary {
        println!("  {}: {}", s.label, s.value);
    }
    Ok(())
}

/// Open the database, giving another program that is holding it a few seconds to let go. If it
/// still won't open, say so: a tray app that just isn't there looks like it was never started. If it
/// is damaged or gone, offer the newest good snapshot: the Backups page is out of reach.
fn open_database(path: &std::path::Path, data_dir: &std::path::Path) -> Connection {
    let mut tries = 0;
    // A first start has no snapshots, so there it's just a new database.
    let mut went_back = backup::missing(path) && go_back(path, data_dir, Problem::Damaged, words::key("Katsudō's database is missing or empty, so Katsudō can't start with it."));
    loop {
        match db::open(path).and_then(|c| db::migrate(&c).map(|_| c)) {
            Ok(c) => return c,
            Err(e) if tries < 8 && !db::damaged(&e) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            Err(e) => {
                let (damaged, unreadable) = (db::damaged(&e), db::unreadable(&e));
                if !went_back && (damaged && go_back(path, data_dir, Problem::Damaged, words::key("Katsudō's database is damaged, so Katsudō can't start with it.")) || unreadable && go_back(path, data_dir, Problem::Denied, words::key("Katsudō's database can't be read, so Katsudō can't start with it."))) {
                    went_back = true;
                    tries = 0;
                    continue;
                }
                trouble::failed_db(Problem::Open, &e);
                // Said here, and ended on purpose: not a crash to be told about next time.
                problems::finish();
                let what = why_not_opened(damaged, db::full(&e));
                win::alert(&format!("{}\n\n{what}\n\n{}\n\n({e})", tr("Katsudō couldn't open its database, so it can't start."), fill("Your history is in {folder}", &[("folder", &path.display())])));
                std::process::exit(1);
            }
        }
    }
}

fn why_not_opened(damaged: bool, full: bool) -> &'static str {
    if damaged {
        tr("The file is damaged, and no good backup was found in the backups folder beside it. Nothing was changed, so don't delete anything: someone may still be able to save what is in it.")
    } else if full {
        tr("The disk is full. Make some room on it, then open Katsudō again. Nothing is lost: your history is still there.")
    } else {
        tr("If another program is holding the file, restarting your PC lets go of it. There are backups in the backups folder beside it.")
    }
}

/// A full disk used to be explained as another program holding the file.
#[test]
fn a_full_disk_is_called_a_full_disk() -> anyhow::Result<()> {
    let conn = Connection::open_in_memory()?;
    db::migrate(&conn)?;
    // SQLite's own answer, from a database that may not grow.
    conn.execute_batch("PRAGMA max_page_count = 1; CREATE TABLE more (x);")
        .and_then(|_| conn.execute("INSERT INTO more VALUES (zeroblob(9000000))", []).map(drop))
        .map_err(anyhow::Error::from)
        .map_or_else(|e| {
            assert!(db::full(&e) && !db::damaged(&e), "{e}");
            assert!(why_not_opened(false, db::full(&e)).starts_with("The disk is full."));
        }, |_| panic!("it had room"));
    assert!(why_not_opened(false, false).contains("another program"));
    assert!(why_not_opened(true, false).contains("damaged"));
    Ok(())
}

/// Asks whether to go back to the newest good snapshot. True if that is done, false if there is none.
/// If the answer is no, or it doesn't work, Katsudō says so and ends: nothing has changed.
fn go_back(path: &std::path::Path, data_dir: &std::path::Path, why: Problem, what: &'static str) -> bool {
    let Some((file, taken)) = backup::newest_good(data_dir) else { return false };
    trouble::note(why, problems::Detail::None);
    let taken = chrono::DateTime::from_timestamp(taken, 0).map(|t| t.with_timezone(&chrono::Local).format(date_format()).to_string()).unwrap_or_default();
    let gone = backup::missing(path);
    let stays = if gone { String::new() } else { format!("\n{}", tr("The old file isn't deleted. It stays in the same folder under another name.")) };
    let end = if win::ask(&format!(
        "{}\n\n{}\n\n{}{stays}",
        tr(what),
        fill("There is a good backup from {when}. What was counted after that isn't in it, and your settings go back too, including window titles, private browsing and the sync folder.", &[("when", &taken)]),
        tr("Go back to that backup?")
    )) {
        let Err(e) = backup::replace_damaged(path, data_dir, &file) else { return true };
        trouble::failed(Problem::Restore, &e);
        format!("{}\n\n{}\n\n({e})", tr("The backup couldn't be put in place, so nothing was changed."), tr("Check that the disk isn't full and restart your PC, then open Katsudō again. It will ask once more."))
    } else {
        let over = if gone { format!("\n\n{}", tr("To start over with an empty history instead, move the backups folder somewhere else first.")) } else { String::new() };
        format!("{}{over}\n\n{}", tr("Nothing was changed, and Katsudō closes now. It will ask again the next time you open it."), fill("Everything is in {folder}", &[("folder", &data_dir.display())]))
    };
    problems::finish();
    win::alert(&end);
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // First of all: this runs as administrator, and does nothing but its one thing.
    if let Some(code) = elevation::counter_command(&args) {
        std::process::exit(code);
    }
    if let (Some("bench"), Some(db_file), Some(day)) = (args.get(1).map(String::as_str), args.get(2), args.get(3)) {
        // `katsudo bench <katsudo.db> <day>`: time the UI's queries on a real database.
        let conn = db::open(std::path::Path::new(db_file)).expect("open");
        let t = std::time::Instant::now();
        let v = queries::day(&conn, day, &[]).expect("day");
        println!("day {day}: {:?}, active {}s, {} app segs, {} apps", t.elapsed(), v.totals.active_secs, v.apps_lane.len(), v.apps.len());
        for (from, label) in [(db::shift_day(day, -6).unwrap(), "week"), (db::shift_day(day, -364).unwrap(), "year"), ("2019-01-01".into(), "all")] {
            let t = std::time::Instant::now();
            let r = queries::range(&conn, &from, day, &[]).expect("range");
            let keys: i64 = r.days.iter().map(|d| d.totals.keys).sum();
            println!("range {label}: {:?}, {} days, {} apps, {keys} keys, top {:?}", t.elapsed(), r.days.len(), r.apps.len(), r.apps.first().map(|a| (&a.name, a.seconds)));
            let t = std::time::Instant::now();
            let k = queries::key_counts(&conn, &from, day).expect("keys");
            println!("keys {label}: {:?}, {} distinct, space {:?}", t.elapsed(), k.len(), k.get("space"));
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("tagtest") {
        // `katsudo tagtest <db>`: a few rules, a full re-tag of all history, timed.
        let Some(db_file) = args.get(2) else { std::process::exit(2) };
        let path = PathBuf::from(db_file);
        let conn = db::open(&path).expect("open");
        db::migrate(&conn).expect("migrate");
        let t = |name: &str, color: &str| tags::Tag { id: 0, name: name.into(), color: color.into() };
        let r = |field: &str, op: &str, value: &str, tag_id: i64| tags::Rule { field: field.into(), op: op.into(), value: value.into(), tag_id };
        tags::save(&conn, &[t("Work", "amber"), t("Gaming", "rose"), t("Browsing", "sky")],
            &[r("title", "contains", "github.com", -1), r("app", "contains", "code", -1), r("app", "is", "osu!", -2), r("app", "contains", "brave", -3), r("app", "contains", "chrome", -3)]).expect("save");
        let write = Mutex::new(conn);
        let started = std::time::Instant::now();
        tags::refresh(&path, &write).expect("refresh");
        println!("full re-tag in {:?}", started.elapsed());
        let conn = write.lock().unwrap();
        let rep = tags::report(&conn, "2000-01-01", "2030-12-31").expect("report");
        for (tag, secs) in &rep.totals { println!("tag {tag}: {:.0} h", *secs as f64 / 3600.0); }
        let started = std::time::Instant::now();
        drop(conn);
        tags::refresh(&path, &write).expect("refresh");
        println!("catch-up with nothing new in {:?}", started.elapsed());
        return;
    }
    if args.get(1).map(String::as_str) == Some("updatetest") {
        // `katsudo updatetest <file> <file.sig>`: check a signed file against the built-in key.
        let (Some(f), Some(sig)) = (args.get(2), args.get(3)) else { std::process::exit(2) };
        let data = std::fs::read(f).expect("file");
        let sig = std::fs::read_to_string(sig).expect("sig");
        println!("{}", match updates::verify(&data, &sig) {
            Ok(comment) => match updates::signed_version(&comment) {
                Some(v) => format!("signature OK, signed as version {v}"),
                None => "refused: signed by the key, but not as a Katsudō installer (the file must be named Katsudo-Setup-<version>.exe when it is signed)".to_string(),
            },
            Err(e) => format!("refused: {e}"),
        });
        return;
    }
    if args.get(1).map(String::as_str) == Some("presencetest") {
        // `katsudo presencetest`: what Windows says about calls and videos right now.
        println!("mic or camera in use: {}, display kept on: {}", win::mic_or_camera_in_use(), win::display_kept_on());
        return;
    }
    if args.get(1).map(String::as_str) == Some("flowtest") {
        // `katsudo flowtest <db> [from to]`: rebuild every flow session, timed, then a report.
        let Some(db_file) = args.get(2) else { std::process::exit(2) };
        let path = PathBuf::from(db_file);
        let conn = db::open(&path).expect("open");
        db::migrate(&conn).expect("migrate");
        conn.execute("DELETE FROM meta WHERE key = 'flow_rollup_key'", []).expect("reset");
        let write = Mutex::new(conn);
        tags::refresh(&path, &write).expect("tags");
        let started = std::time::Instant::now();
        flow::refresh(&path, &write).expect("refresh");
        println!("full flow rebuild in {:?}", started.elapsed());
        let conn = write.lock().unwrap();
        let (from, to) = (args.get(3).map_or("2000-01-01", |s| s.as_str()), args.get(4).map_or("2030-12-31", |s| s.as_str()));
        let rep = flow::report(&conn, from, to).expect("report");
        println!("{} sessions, {:.1} h in flow of {:.1} h active, min {} min", rep.count, rep.total as f64 / 3600.0, rep.active as f64 / 3600.0, rep.minutes);
        for t in &rep.tasks { println!("  task {} {}: {:.1} h in {} sessions", t.task, t.label, t.secs as f64 / 3600.0, t.sessions); }
        for l in &rep.longest { println!("  longest {} min: {} ({}), {} breaks", (l.session.end - l.session.start) / 60, l.label, l.app, l.session.breaks); }
        let hours: Vec<i64> = (0..24).map(|h| rep.week_hours.iter().map(|d| d[h]).sum::<i64>() / 3600).collect();
        println!("  hours of day: {hours:?}");
        drop(conn);
        let started = std::time::Instant::now();
        flow::refresh(&path, &write).expect("refresh");
        println!("catch-up with nothing new in {:?}", started.elapsed());
        return;
    }
    if args.get(1).map(String::as_str) == Some("wrapped") {
        // `katsudo wrapped <db> <year>`: the year in review as JSON, timed.
        let (Some(db_file), Some(year)) = (args.get(2), args.get(3).and_then(|y| y.parse().ok())) else {
            eprintln!("usage: katsudo wrapped <katsudo.db> <year>");
            std::process::exit(2);
        };
        let path = PathBuf::from(db_file);
        let conn = db::open(&path).expect("open");
        db::migrate(&conn).expect("migrate");
        rhythm::load_marks(&conn);
        let write = Mutex::new(conn);
        search::refresh(&path, &write).expect("refresh");
        let t = std::time::Instant::now();
        let w = wrapped::year(&write.lock().unwrap(), year).expect("wrapped");
        let mut v = serde_json::to_value(&w).unwrap();
        v["keys"] = serde_json::json!(w.keys.len());
        println!("computed in {:?}\n{}", t.elapsed(), serde_json::to_string_pretty(&v).unwrap());
        return;
    }
    if args.get(1).map(String::as_str) == Some("search") {
        // `katsudo search <db> <words…>`: build or catch up the rollup, then search, timed.
        let Some(db_file) = args.get(2) else {
            eprintln!("usage: katsudo search <katsudo.db> <words>");
            std::process::exit(2);
        };
        let path = PathBuf::from(db_file);
        let conn = db::open(&path).expect("open");
        db::migrate(&conn).expect("migrate");
        let write = Mutex::new(conn);
        let t = std::time::Instant::now();
        search::refresh(&path, &write).expect("refresh");
        println!("rollup up to date in {:?}", t.elapsed());
        let q = args[3..].join(" ");
        let conn = write.lock().unwrap();
        let t = std::time::Instant::now();
        let r = search::search(&conn, &q).expect("search");
        println!("search {q:?}: {} hits in {:?}", r.hits.len(), t.elapsed());
        for h in &r.hits {
            println!("  {:5} {:>8.1} h  {} days  {:?}..{:?}  {}{}", h.kind, h.secs as f64 / 3600.0, h.days, h.first, h.last, h.name,
                h.app.as_ref().map(|a| format!("  [{a}]")).unwrap_or_default());
        }
        if let Some(h) = r.hits.first() {
            let t = std::time::Instant::now();
            let d = search::detail(&conn, h.kind, h.id).expect("detail");
            println!("detail in {:?}: busiest {:?}, years {:?}", t.elapsed(), &d.busiest[..d.busiest.len().min(3)], d.years);
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("rhythmtest") {
        // `katsudo rhythmtest <db>`: play a synthetic chart into a session and print it.
        let Some(db_file) = args.get(2) else {
            eprintln!("usage: katsudo rhythmtest <katsudo.db>");
            std::process::exit(2);
        };
        let conn = db::open(std::path::Path::new(db_file)).expect("open");
        db::migrate(&conn).expect("migrate");
        let app = db::upsert_app(&conn, "osu!.exe", "osu!", None).expect("app");
        let write = Arc::new(Mutex::new(conn));
        hooks::start_kps_sampler();
        rhythm::start(write.clone());
        rhythm::IN_GAME.store(app, Ordering::SeqCst);
        for (rate, secs) in [(6u64, 5u64), (14, 8), (25, 6), (4, 4)] {
            let gap = std::time::Duration::from_micros(1_000_000 / rate);
            let started = std::time::Instant::now();
            let mut next = started;
            while started.elapsed().as_secs() < secs {
                hooks::selftest(1);
                next += gap;
                std::thread::sleep(next.saturating_duration_since(std::time::Instant::now()));
            }
            println!("played {rate} keys/s for {secs} s; live {:?}", rhythm::current().map(|l| (l.keys, l.peak_kps, l.stream, l.best_stream)));
        }
        rhythm::IN_GAME.store(0, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_secs(4));
        let conn = write.lock().unwrap();
        for s in rhythm::overview(&conn).expect("overview").sessions {
            println!(
                "session {} {}: {:.0} s, {} keys, peak {} kps, best stream {} s, {} streams",
                s.id, s.app, s.end - s.start, s.keys, s.peak_kps, s.best_stream, s.streams
            );
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("selftest") {
        // `katsudo selftest`: the input counter under rhythm-game and flat-out load.
        let said = [hooks::selftest(1_000_000), hooks::selftest_held(), hooks::selftest_renew()];
        said.iter().for_each(|s| println!("{s}"));
        if said.iter().any(|s| s.starts_with("FAIL")) {
            std::process::exit(1);
        }
        hooks::start_kps_sampler();
        for (rate, secs) in [(60u64, 3u64), (250, 2), (1000, 2)] {
            hooks::PEAK_KPS.store(0, Ordering::SeqCst);
            let gap = std::time::Duration::from_micros(1_000_000 / rate);
            let started = std::time::Instant::now();
            let mut next = started;
            let mut sent = 0u64;
            while started.elapsed().as_secs() < secs {
                hooks::selftest(1);
                sent += 1;
                next += gap;
                while std::time::Instant::now() < next {
                    std::hint::spin_loop();
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            println!(
                "steady {rate} keys/s for {secs} s: sent {sent}, live keys/s peak {} (window = 1 s, sampled every 20 ms)",
                hooks::PEAK_KPS.load(Ordering::SeqCst)
            );
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("wp-account") {
        if let Err(e) = cli_wp_account(&args[2..]) {
            eprintln!("katsudo: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.get(1).map(String::as_str) == Some("import") {
        if let Err(e) = cli_import(&args[2..]) {
            eprintln!("katsudo: {e}");
            std::process::exit(1);
        }
        return;
    }
    // A portable/test copy keeps its WebView2 profile in its own folder too; two processes
    // can't share one profile, so otherwise it would fail beside an installed copy.
    if let Some(dir) = std::env::var_os("KATSUDO_DATA_DIR") {
        if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
            std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", PathBuf::from(dir).join("webview"));
        }
    }
    // A copy started as administrator is running and Windows won't let this one open its lock, so
    // the plugin would start a second tracker: pass the request on (open the window, or `--quit`)
    // by hand and go. Usually the lock opens and the plugin forwards it.
    if std::env::var_os("KATSUDO_DATA_DIR").is_none() && !elevation::is_elevated() && matches!(elevation::instance(), elevation::Instance::Elevated) {
        elevation::forward();
        return;
    }
    // The window library asks Windows for raw keyboard and mouse input while one of our windows
    // is focused, and Windows then stops calling this process's own low-level hooks: every key
    // and click made in a Katsudō window went uncounted. We never read those events, so don't
    // ask for them.
    let mut builder = tauri::Builder::default().device_event_filter(tauri::DeviceEventFilter::Always);
    // One copy per database: a second launch (or a second autostart) focuses the running
    // copy instead of starting another tracker on the same file. A copy pointed at its own
    // folder with KATSUDO_DATA_DIR (portable or test use) runs on its own. Must come first.
    if std::env::var_os("KATSUDO_DATA_DIR").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // Still asking what to do about a damaged database: that question is all there is to show.
            if app.try_state::<AppState>().is_none() {
                if args.iter().any(|a| a == "--quit") {
                    problems::finish();
                    std::process::exit(0);
                }
                win::show_question();
                return;
            }
            if QUITTING.load(Ordering::SeqCst) {
                *AGAIN.lock().unwrap_or_else(|e| e.into_inner()) = kept_start(&args);
                return;
            }
            if args.iter().any(|a| a == "--quit") {
                graceful_exit(app);
            } else if !args.iter().any(|a| a == MINIMIZED_ARG) {
                // A second sign-in start (a leftover entry beside the admin task) stays quiet.
                let settings = args.iter().any(|a| a == SETTINGS_ARG);
                #[cfg(windows)]
                {
                    *OPENED.lock().unwrap_or_else(|e| e.into_inner()) = Some(win::ticks());
                }
                if settings {
                    WANT_SETTINGS.store(true, Ordering::SeqCst);
                }
                show_main(app);
                if settings {
                    let _ = app.emit("katsudo-settings", ());
                }
            }
        }));
    }
    builder
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec![MINIMIZED_ARG])))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            // `--quit` reaches a running copy through the single-instance plugin; if this is the
            // only copy, there is nothing to quit.
            if std::env::args().any(|a| a == "--quit") {
                std::process::exit(0);
            }
            // KATSUDO_DATA_DIR points the app at another data folder (testing, portable use).
            let data_dir = match std::env::var_os("KATSUDO_DATA_DIR") {
                Some(dir) => PathBuf::from(dir),
                None => app.path().app_data_dir()?,
            };
            trouble::start(app);
            if std::env::var_os("KATSUDO_DATA_DIR").is_none() {
                trouble::forget_old_log();
            }
            std::fs::create_dir_all(&data_dir)?;
            // Old import folders have no proof of ownership. Only this run retires its own copies.
            let db_path = data_dir.join("katsudo.db");
            if elevation::is_elevated() && std::env::var_os("KATSUDO_DATA_DIR").is_none() {
                elevation::allow_forwarding();
            }
            // Before the settings can be read, the language is that of Windows.
            words::speak(None);
            let write = open_database(&db_path, &data_dir);
            words::speak(chosen_language(&write));
            // Nothing is tracking yet, so no title is half way to being stored.
            let _ = db::prune_titles(&write);
            let _ = write.execute_batch("PRAGMA optimize;");
            let inner = Arc::new(Inner::new(write, db_path, data_dir)?);
            let (read, write, control) = (inner.read.clone(), inner.write.clone(), inner.control.clone());

            default_autostart(app.handle(), &write);
            if is_installed_copy() && elevation::is_elevated() && elevation::outdated() {
                std::thread::spawn(elevation::drop_old_task);
            }


            // KATSUDO_DEMO=1 (with KATSUDO_DATA_DIR pointing at scripts/demo-data.py's output) only
            // shows what is there: nothing is recorded, so your own activity never mixes in.
            let demo = std::env::var("KATSUDO_DEMO").is_ok_and(|v| v == "1");
            rhythm::load_marks(&read.lock().unwrap());
            overlay::load(&read.lock().unwrap());
            if !demo {
                if control.skip_private.load(Ordering::SeqCst) || control.never_record.lock().is_ok_and(|l| !l.is_empty()) {
                    hooks::ENABLED.store(false, Ordering::SeqCst);
                }
                hooks::start();
                pads::start();
                uptime::start(write.clone());
                hooks::start_kps_sampler();
                // Started as administrator, Katsudō sees it all itself.
                if std::env::var_os("KATSUDO_DATA_DIR").is_none() && !elevation::is_elevated() {
                    elevation::watch_counter();
                }
                rhythm::start(write.clone());
                overlay::start();
                tracker::start(write.clone(), control.clone());
                session::start(control.clone());
                breaks::start(app.handle().clone(), control.clone(), read.clone());
                goals::start(app.handle().clone(), control.clone(), read.clone());
                backup::start_scheduler(inner.db_path.clone(), inner.data_dir.clone(), read.clone());
            }

            app.manage(AppState(inner));
            listen_for_quit(app.handle().clone());
            // Started at sign-in, the window isn't made at all until it is opened; otherwise show it.
            if !std::env::args().any(|a| a == MINIMIZED_ARG) {
                WANT_SETTINGS.store(std::env::args().any(|a| a == SETTINGS_ARG), Ordering::SeqCst);
                open_main(app.handle());
            }
            // A sync folder, if set, is synced in the background, and the daily update check runs
            // unless turned off (neither in demo mode, which records nothing).
            if !demo {
                start_sync(app.handle().clone());
                let st = app.state::<AppState>();
                start_update_checks(st.0.read.clone(), st.0.write.clone(), st.0.data_dir.join("tmp"));
            }

            let open = MenuItem::with_id(app, "open", tr("Open Katsudō"), true, None::<&str>)?;
            let pause = MenuItem::with_id(app, "pause", tr("Pause tracking for 1 hour"), true, None::<&str>)?;
            let resume = MenuItem::with_id(app, "resume", tr("Resume tracking"), true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", tr("Quit"), true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &pause, &resume, &quit])?;
            app.manage(TrayItems([open, pause, resume, quit]));
            TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().cloned().expect("window icon"))
                .tooltip(tr("Katsudō: tracking"))
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| {
                    let state = app.state::<AppState>();
                    match e.id().as_ref() {
                        "open" => show_main(app),
                        "pause" => state.0.control.paused_until.store(db::now_secs() + 3600, Ordering::Relaxed),
                        "resume" => state.0.control.paused_until.store(0, Ordering::Relaxed),
                        "quit" => graceful_exit(app),
                        _ => {}
                    }
                })
                .on_tray_icon_event(|tray, e| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the main window keeps tracking in the tray; Quit is in the tray menu. Other
            // windows (the break nudge) really close.
            if window.label() != "main" {
                return;
            }
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    // Started again since it was asked to close: the window stays.
                    #[cfg(windows)]
                    if came_after(*OPENED.lock().unwrap_or_else(|e| e.into_inner()), win::close_asked()) {
                        return;
                    }
                    hide_main(window);
                }
                // Restored from the taskbar: opened again.
                WindowEvent::Resized(_) | WindowEvent::Focused(_) => {
                    let min = window.is_minimized().unwrap_or(false);
                    if MINIMIZED.swap(min, Ordering::SeqCst) && !min {
                        let _ = window.emit("katsudo-opened", ());
                    }
                    // Windows ends an open Katsudō at a shutdown without asking, so its place is kept each time it's
                    // left. Not on this thread: saving can wait a moment for an import.
                    if matches!(event, WindowEvent::Focused(false)) {
                        let left = window.clone();
                        let _ = std::thread::Builder::new().name("katsudo-place".into()).spawn(move || {
                            if left.is_visible().unwrap_or(false) {
                                save_placement!(left.app_handle(), &left);
                            }
                        });
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            words,
            get_day,
            get_range,
            get_days,
            get_keys,
            get_mouse,
            search_prepare,
            get_wrapped,
            get_compare,
            get_tags,
            save_tags,
            tag_report,
            flow_report,
            get_app_keys,
            get_pads,
            get_uptime,
            get_launch,
            take_settings_request,
            get_pcs,
            check_update,
            get_key_layout,
            install_update,
            export_pc,
            remove_pc,
            sync_now,
            get_nudge,
            nudge_respond,
            nudge_preview,
            get_goals,
            goal_preview,
            save_csv,
            save_png,
            search_history,
            search_detail,
            get_overlay,
            set_overlay,
            set_overlay_era,
            set_title_bar,
            get_rhythm,
            get_rhythm_series,
            get_rhythm_live,
            set_rhythm_game,
            get_status,
            get_live,
            set_paused,
            get_settings,
            set_setting,
            get_autostart,
            set_autostart,
            get_admin,
            set_admin,
            open_link,
            import_detect,
            import_scan,
            import_run,
            import_cancel,
            import_status,
            wp_account_scan,
            wp_account_import,
            list_backups,
            backup_now,
            restore_backup,
            trouble::problem_log,
            trouble::clear_problems,
            trouble::record_problems,
            trouble::ended_badly,
            trouble::page_problem,
            trouble::read_problem
        ])
        .build(tauri::generate_context!())
        .expect("error while building Katsudō")
        .run(on_run_event);
}
