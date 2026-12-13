//! The native tracker. A one-second loop that follows the foreground app and window,
//! notices idle time, and every few seconds writes closed segments and input counts.
//!
//! Open segments live in memory (and are shown live through `Control::live`); they are
//! cut every five minutes and at local midnight, so a crash loses at most a few minutes
//! and every stored segment belongs to exactly one local day.

use crate::db::{self, LANE_ACTIVITY, LANE_APP, LANE_DOC, NATIVE_SOURCE};
use crate::{hooks, keys, win};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TICK: Duration = Duration::from_secs(1);
const FLUSH_EVERY: i64 = 10;
const CUT_EVERY: i64 = 300;
/// One pixel at 96 DPI, in metres. Pointer travel is approximate by nature.
const METRES_PER_PX: f64 = 0.0254 / 96.0;

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct Seg {
    pub lane: i64,
    pub start: i64,
    pub end: i64,
    #[serde(rename = "ref")]
    pub ref_id: i64,
    pub app_id: Option<i64>,
}

#[derive(Clone, Default, Serialize)]
pub struct Live {
    pub open: Vec<Seg>,
    pub app_name: Option<String>,
    pub title: Option<String>,
    pub active: bool,
}

pub struct Control {
    /// Unix seconds until which tracking is paused; 0 = running, i64::MAX = until resumed.
    pub paused_until: AtomicI64,
    pub idle_threshold_secs: AtomicU64,
    pub track_titles: AtomicBool,
    pub track_input: AtomicBool,
    /// A call (microphone or camera in use) or a video keeps you present while you don't type.
    pub presence_aware: AtomicBool,
    pub live: Mutex<Live>,
    /// Set to ask the tracker for a final flush; it sets `flushed` when done and stops.
    pub quit: AtomicBool,
    pub flushed: AtomicBool,
    /// Counts restores. The database under the tracker was replaced: ids it remembers are stale.
    pub restored: AtomicU64,
}

impl Control {
    pub fn from_settings(conn: &Connection) -> Self {
        let idle_min = db::get_setting(conn, "idle_minutes").and_then(|v| v.parse().ok()).unwrap_or(5u64);
        Control {
            paused_until: AtomicI64::new(0),
            idle_threshold_secs: AtomicU64::new(idle_min * 60),
            track_titles: AtomicBool::new(db::get_bool(conn, "track_titles", true)),
            track_input: AtomicBool::new(db::get_bool(conn, "track_input", true)),
            presence_aware: AtomicBool::new(db::get_bool(conn, "presence_aware", true)),
            live: Mutex::new(Live::default()),
            quit: AtomicBool::new(false),
            flushed: AtomicBool::new(false),
            restored: AtomicU64::new(0),
        }
    }

    pub fn is_paused(&self, now: i64) -> bool {
        self.paused_until.load(Ordering::Relaxed) > now
    }
}

#[derive(Default)]
struct Pending {
    segs: Vec<Seg>,
    counts: hooks::Counts,
    net: HashMap<(String, i64), (u64, u64)>,
    uptime: HashMap<(String, i64), i64>,
}

struct State {
    activity: Option<Seg>,
    app: Option<Seg>,
    doc: Option<Seg>,
    app_ids: HashMap<String, (i64, String)>,
    title_ids: HashMap<String, i64>,
    pending: Pending,
    last_net: win::NetTotals,
}

impl State {
    fn close(&mut self, which: i64, at: i64) {
        let slot = match which {
            LANE_ACTIVITY => &mut self.activity,
            LANE_APP => &mut self.app,
            _ => &mut self.doc,
        };
        if let Some(mut s) = slot.take() {
            s.end = at.max(s.start);
            push_split(&mut self.pending.segs, s);
        }
    }

    fn close_all(&mut self, at: i64) {
        for lane in [LANE_ACTIVITY, LANE_APP, LANE_DOC] {
            self.close(lane, at);
        }
    }

    /// Keep `lane` open on `ref_id`, closing whatever else was open there.
    fn ensure(&mut self, lane: i64, ref_id: i64, app_id: Option<i64>, at: i64) {
        let current = match lane {
            LANE_ACTIVITY => self.activity,
            LANE_APP => self.app,
            _ => self.doc,
        };
        if matches!(current, Some(s) if s.ref_id == ref_id && s.app_id == app_id) {
            return;
        }
        self.close(lane, at);
        let seg = Some(Seg { lane, start: at, end: at, ref_id, app_id });
        match lane {
            LANE_ACTIVITY => self.activity = seg,
            LANE_APP => self.app = seg,
            _ => self.doc = seg,
        }
    }

    /// Store what is open so far and carry on from `at`. While you may be on your way to
    /// being away, `at` is the last input rather than now: if the away threshold is reached,
    /// the time since then still gets taken back, as it would have been without the cut.
    fn cut_long(&mut self, now: i64, at: i64) {
        let today_start = db::day_bounds(&db::today()).map(|b| b.0).unwrap_or(0);
        for slot in [&mut self.activity, &mut self.app, &mut self.doc] {
            if let Some(s) = slot {
                if (now - s.start >= CUT_EVERY || s.start < today_start) && at > s.start {
                    let mut closed = *s;
                    closed.end = at;
                    push_split(&mut self.pending.segs, closed);
                    s.start = at;
                }
            }
        }
    }
}

/// Bytes received and sent since `last`, which is brought up to date. Each interface is compared
/// with itself, so one that goes away for a while and comes back isn't counted twice. One never
/// seen before starts from here; one whose counter went back started over.
fn net_since(last: &mut win::NetTotals, now: win::NetTotals) -> (u64, u64) {
    let more = |now: u64, before: u64| if now >= before { now - before } else { now };
    let (mut down, mut up) = (0, 0);
    for (id, (d, u)) in now {
        if let Some((d0, u0)) = last.insert(id, (d, u)) {
            down += more(d, d0);
            up += more(u, u0);
        }
    }
    (down, up)
}

/// Push a closed segment, split at local midnights; drop zero-length pieces.
pub fn push_split(out: &mut Vec<Seg>, seg: Seg) {
    let mut s = seg;
    while s.end > s.start {
        let day_end = db::next_local_midnight(s.start);
        if s.end <= day_end {
            out.push(s);
            break;
        }
        out.push(Seg { end: day_end, ..s });
        s.start = day_end;
    }
}

pub fn start(write: Arc<Mutex<Connection>>, control: Arc<Control>) {
    std::thread::Builder::new()
        .name("katsudo-tracker".into())
        .spawn(move || run(write, control))
        .expect("spawn tracker");
}

fn run(write: Arc<Mutex<Connection>>, control: Arc<Control>) {
    let mut st = State {
        activity: None,
        app: None,
        doc: None,
        app_ids: HashMap::new(),
        title_ids: HashMap::new(),
        pending: Pending::default(),
        last_net: win::net_totals().unwrap_or_default(),
    };
    let mut last_tick = db::now_secs();
    let mut last_flush = last_tick;
    // Since when saving has failed, if it does.
    let mut failing = None;
    // Calls and videos: last checked, the answer, and the last moment one kept you present.
    let (mut presence_checked, mut presence, mut present_until) = (0i64, false, 0i64);

    let mut watch = hooks::Watch::default();
    let mut restored = control.restored.load(Ordering::SeqCst);
    loop {
        std::thread::sleep(TICK);
        let now = db::now_secs();
        let gap = now - last_tick;
        last_tick = now;

        // A backup was restored: app and title ids may mean something else now. Start over.
        let r = control.restored.load(Ordering::SeqCst);
        if r != restored {
            restored = r;
            st.app_ids.clear();
            if let Ok(mut ids) = hooks::APP_IDS.lock() {
                *ids = None;
            }
            st.title_ids.clear();
            (st.activity, st.app, st.doc) = (None, None, None);
            st.pending.segs.clear();
        }

        let paused = control.is_paused(now);
        if !paused && control.paused_until.load(Ordering::Relaxed) != 0 {
            control.paused_until.store(0, Ordering::Relaxed);
        }
        hooks::ENABLED.store(!paused && control.track_input.load(Ordering::Relaxed), Ordering::Relaxed);

        // Windows quietly drops a hook that once answered too slowly: set them again.
        if win::last_input().is_some_and(|at| watch.tick(at, hooks::SEEN_KEYS.load(Ordering::Relaxed), hooks::SEEN_MOUSE.load(Ordering::Relaxed))) {
            hooks::renew();
        }

        // A long gap means the machine slept: end everything where the gap began.
        if gap > 30 {
            st.close_all(now - gap + 1);
        } else if gap < 0 {
            // The clock was set back: end everything at the last moment known, and start from now.
            st.close_all(now - gap);
            (last_flush, presence_checked, present_until) = (last_flush.min(now), 0, present_until.min(now));
        }

        let mut app_name = None;
        let mut title_text = None;
        let mut active = false;
        let mut game = 0i64;
        if paused {
            st.close_all(now);
        } else {
            let idle = win::idle_secs();
            let threshold = control.idle_threshold_secs.load(Ordering::Relaxed);
            // Past the away threshold, a call or a video still counts as being here. Only
            // checked then, every few seconds.
            if idle >= threshold && control.presence_aware.load(Ordering::Relaxed) {
                if now - presence_checked >= 5 {
                    presence_checked = now;
                    presence = win::mic_or_camera_in_use() || win::display_kept_on();
                }
                if presence {
                    present_until = now;
                }
            } else {
                presence = false;
            }
            active = idle < threshold || presence;
            if active {
                st.ensure(LANE_ACTIVITY, 1, None, now);
                match win::foreground() {
                    Some(fg) => {
                        let key = db::app_key_from_path(&fg.exe_path);
                        if let Some((app_id, name)) = resolve_app(&write, &mut st, &key, &fg.exe_path) {
                            hooks::CURRENT_APP.store(app_id, Ordering::Relaxed);
                            if crate::counter::linked() {
                                if let Ok(mut ids) = hooks::APP_IDS.lock() {
                                    ids.get_or_insert_default().insert(fg.exe_path.clone(), app_id);
                                }
                            }
                            if crate::rhythm::is_game(&key) {
                                game = app_id;
                            }
                            st.ensure(LANE_APP, app_id, None, now);
                            app_name = Some(name);
                            let title = fg.title.trim().to_string();
                            if control.track_titles.load(Ordering::Relaxed) && !title.is_empty() {
                                match resolve_title(&write, &mut st, &title) {
                                    Some(tid) => st.ensure(LANE_DOC, tid, Some(app_id), now),
                                    // Couldn't be looked up: don't credit this time to the last title.
                                    None => st.close(LANE_DOC, now),
                                }
                                title_text = Some(title);
                            } else {
                                st.close(LANE_DOC, now);
                            }
                        } else {
                            // The app couldn't be looked up: don't credit this time or input to the last one.
                            hooks::CURRENT_APP.store(0, Ordering::Relaxed);
                            st.close(LANE_APP, now);
                            st.close(LANE_DOC, now);
                        }
                    }
                    None => {
                        hooks::CURRENT_APP.store(0, Ordering::Relaxed);
                        st.close(LANE_APP, now);
                        st.close(LANE_DOC, now);
                    }
                }
            } else {
                // Idle: the away period began when input stopped, or when the call or video ended.
                let away_from = (now - idle as i64).max(present_until).max(st.activity.map(|s| s.start).unwrap_or(0));
                if matches!(st.activity, Some(s) if s.ref_id == 1) {
                    st.close(LANE_APP, away_from);
                    st.close(LANE_DOC, away_from);
                    st.ensure(LANE_ACTIVITY, 0, None, away_from);
                } else {
                    st.ensure(LANE_ACTIVITY, 0, None, now);
                }
            }
            // Active on input alone: cut where input stopped. Kept present by a call or a video,
            // or already away: cut now.
            let cut_at = if active && idle < threshold { now - idle as i64 } else { now };
            st.cut_long(now, cut_at);
            let (day, hour) = db::local_day_hour(now);
            *st.pending.uptime.entry((day, hour)).or_default() += gap.clamp(0, 5) * 1000;
        }

        crate::rhythm::IN_GAME.store(game, Ordering::Relaxed);
        if let Ok(mut live) = control.live.lock() {
            live.open = [st.activity, st.app, st.doc]
                .into_iter()
                .flatten()
                .map(|s| Seg { end: now, ..s })
                .collect();
            live.app_name = app_name;
            live.title = title_text;
            live.active = active;
        }

        // On quit, close everything and write it all before the process ends.
        let quitting = control.quit.load(Ordering::SeqCst);
        if quitting {
            st.close_all(now);
        }
        if quitting || now - last_flush >= FLUSH_EVERY {
            last_flush = now;
            st.pending.counts.merge(hooks::take());
            if let Some(totals) = win::net_totals() {
                let (down, up) = net_since(&mut st.last_net, totals);
                // Paused means nothing is recorded, network use included.
                if !paused {
                    let e = st.pending.net.entry(db::local_day_hour(now)).or_default();
                    e.0 += down;
                    e.1 += up;
                }
            }
            let guard = if quitting { write.lock().ok() } else { write.try_lock().ok() };
            if let Some(conn) = guard {
                // Seqlock: readers of "database + unflushed" retry while this is odd.
                hooks::FLUSH_SEQ.fetch_add(1, Ordering::SeqCst);
                match flush(&conn, &st.pending, now) {
                    Ok(()) => {
                        let (k, c) = st.pending.counts.per_app.values().fold((0, 0), |(k, c), a| (k + a.keys, c + a.clicks));
                        hooks::UNFLUSHED_KEYS.fetch_sub(k as i64, Ordering::SeqCst);
                        hooks::UNFLUSHED_CLICKS.fetch_sub(c as i64, Ordering::SeqCst);
                        st.pending = Pending::default();
                        failing = None;
                    }
                    // Kept, and tried again. An import holds the database for a while, which is no problem.
                    Err(e) => {
                        let since = *failing.get_or_insert(now);
                        if quitting || now - since >= 300 {
                            crate::trouble::unsaved(&e);
                        }
                    }
                }
                hooks::FLUSH_SEQ.fetch_add(1, Ordering::SeqCst);
            }
            if quitting {
                control.flushed.store(true, Ordering::SeqCst);
                return;
            }
        }
    }
}

fn resolve_app(write: &Mutex<Connection>, st: &mut State, key: &str, path: &str) -> Option<(i64, String)> {
    if let Some(v) = st.app_ids.get(key) {
        return Some(v.clone());
    }
    let conn = write.lock().ok()?;
    let name = win::app_display_name(path).unwrap_or_else(|| {
        let stem = key.trim_end_matches(".exe");
        let mut c = stem.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    });
    let id = db::upsert_app(&conn, key, &name, Some(path)).ok()?;
    let stored: String = conn.query_row("SELECT name FROM app WHERE id = ?1", [id], |r| r.get(0)).ok()?;
    st.app_ids.insert(key.to_string(), (id, stored.clone()));
    Some((id, stored))
}

fn resolve_title(write: &Mutex<Connection>, st: &mut State, title: &str) -> Option<i64> {
    if let Some(id) = st.title_ids.get(title) {
        return Some(*id);
    }
    let conn = write.lock().ok()?;
    let id = db::upsert_title(&conn, title).ok()?;
    if st.title_ids.len() > 5000 {
        st.title_ids.clear();
    }
    st.title_ids.insert(title.to_string(), id);
    Some(id)
}

fn flush(conn: &Connection, p: &Pending, now: i64) -> anyhow::Result<()> {
    let tx = conn.unchecked_transaction()?;
    {
        let mut seg = tx.prepare_cached(
            "INSERT INTO segment (lane, start, end, ref, app_id, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for s in &p.segs {
            seg.execute(params![s.lane, s.start, s.end, s.ref_id, s.app_id, NATIVE_SOURCE])?;
        }
        let (day, hour) = db::local_day_hour(now);
        let mut input = tx.prepare_cached(
            "INSERT INTO input_hour (day, hour, source, app_id, keys, clicks, scrolls, distance_m)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (day, hour, source, app_id) DO UPDATE SET
               keys = keys + excluded.keys, clicks = clicks + excluded.clicks,
               scrolls = scrolls + excluded.scrolls, distance_m = distance_m + excluded.distance_m",
        )?;
        for (app, c) in &p.counts.per_app {
            input.execute(params![
                day,
                hour,
                NATIVE_SOURCE,
                app,
                c.keys as i64,
                c.clicks as i64,
                c.scrolls as i64,
                c.distance_px * METRES_PER_PX
            ])?;
        }
        let mut key = tx.prepare_cached(
            "INSERT INTO key_day (day, source, key, count) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (day, source, key) DO UPDATE SET count = count + excluded.count",
        )?;
        for (vk, n) in &p.counts.per_key {
            key.execute(params![day, NATIVE_SOURCE, keys::from_vk(*vk), *n as i64])?;
        }
        let mut app_key = tx.prepare_cached(
            "INSERT INTO key_app_day (day, app_id, key, count) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (day, app_id, key) DO UPDATE SET count = count + excluded.count",
        )?;
        for ((app, vk), n) in &p.counts.per_app_key {
            let name = keys::from_vk(*vk);
            if *app != 0 && !name.is_empty() {
                app_key.execute(params![day, app, name, *n as i64])?;
            }
        }
        if !p.counts.per_cell.is_empty() {
            let mut cell = tx.prepare_cached(
                "INSERT INTO mouse_cell (day, source, x, y, clicks, moves) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (day, source, x, y) DO UPDATE SET clicks = clicks + excluded.clicks, moves = moves + excluded.moves",
            )?;
            for ((x, y), c) in &p.counts.per_cell {
                cell.execute(params![day, NATIVE_SOURCE, x, y, c.clicks as i64, c.moves as i64])?;
            }
            let screens = win::screens();
            if !screens.is_empty() {
                tx.execute(
                    "INSERT INTO mouse_layout (day, screens) VALUES (?1, ?2) ON CONFLICT (day) DO UPDATE SET screens = excluded.screens",
                    params![day, serde_json::to_string(&screens)?],
                )?;
            }
        }
        let mut net = tx.prepare_cached(
            "INSERT INTO net_hour (day, hour, source, download, upload) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (day, hour, source) DO UPDATE SET
               download = download + excluded.download, upload = upload + excluded.upload",
        )?;
        for ((d, h), (down, up)) in &p.net {
            net.execute(params![d, h, NATIVE_SOURCE, *down as i64, *up as i64])?;
        }
        let mut up = tx.prepare_cached(
            "INSERT INTO uptime_hour (day, hour, source, ms) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (day, hour, source) DO UPDATE SET ms = ms + excluded.ms",
        )?;
        for ((d, h), ms) in &p.uptime {
            up.execute(params![d, h, NATIVE_SOURCE, ms])?;
        }
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_returning_adapter_is_not_counted_twice() {
        let of = |v: &[(u64, u64, u64)]| v.iter().map(|(id, d, u)| (*id, (*d, *u))).collect::<win::NetTotals>();
        let mut last = of(&[(1, 1000, 100), (2, 5000, 500)]);
        assert_eq!(net_since(&mut last, of(&[(1, 1100, 110), (2, 5000, 500)])), (100, 10));
        assert_eq!(net_since(&mut last, of(&[(1, 1200, 120)])), (100, 10), "adapter 2 went away");
        assert_eq!(net_since(&mut last, of(&[(1, 1200, 120), (2, 5050, 505)])), (50, 5), "and came back");
        assert_eq!(net_since(&mut last, of(&[(1, 30, 3), (2, 5050, 505)])), (30, 3), "adapter 1 started over");
        assert_eq!(net_since(&mut last, of(&[(3, 9000, 900)])), (0, 0), "a new one starts from here");
    }
}
