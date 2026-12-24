//! Search across your whole history for the command palette: apps, window titles, documents
//! and sites, from Katsudō's own tracking and every import. Time per thing per day is kept in
//! a rollup (ref_day), so totals, first and last seen and busiest days come back instantly
//! instead of scanning millions of segments. The rollup catches up incrementally and rebuilds
//! itself after an import replaces data. A day's time is counted the way the timeline shows
//! it: where two sources cover the same minutes, they count once.

use crate::db::{self, LANE_APP, LANE_DOC};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

static BUILDING: AtomicBool = AtomicBool::new(false);

/// Bumped when the rollup's meaning changes, so an older one is worked out again.
/// 2: overlapping sources count once (before, each source's time was added up).
const VERSION: i64 = 2;

fn meta(conn: &Connection, key: &str) -> i64 {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get::<_, String>(0))
        .optional()
        .ok()
        .flatten()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

/// A local day's bounds; on the rare day with no local midnight, the 24 hours around its noon.
fn bounds(day: &str) -> (i64, i64) {
    db::day_bounds(day).unwrap_or_else(|_| {
        let noon = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .ok()
            .and_then(|d| d.and_hms_opt(12, 0, 0))
            .and_then(|d| chrono::TimeZone::from_local_datetime(&chrono::Local, &d).earliest())
            .map(|d| d.timestamp())
            .unwrap_or(0);
        (noon - 43_200, noon + 43_200)
    })
}

/// Bring the rollup up to date. Segments added since last time say which days changed, and
/// each of those days is worked out again from scratch, with the same source precedence the
/// timeline uses, so time two sources both cover is counted once. Everything is worked out
/// again if any segments were removed (an import replaced its earlier data). Reads on its own
/// connection and holds the shared writer only to save.
pub fn refresh(db_path: &Path, write: &Mutex<Connection>) -> Result<()> {
    let _history = crate::backup::HISTORY.read().unwrap_or_else(|e| e.into_inner());
    // Two refreshes from the same starting point would do the same work twice. One at a time.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let read = db::open(db_path)?;
    let mut upto = meta(&read, "ref_day_upto");
    let mut rows = meta(&read, "ref_day_rows");
    let still: i64 = read.query_row("SELECT COUNT(*) FROM segment WHERE id <= ?1", [upto], |r| r.get(0))?;
    let rebuild = still != rows || meta(&read, "ref_day_version") != VERSION;
    if rebuild {
        upto = 0;
        rows = 0;
    }
    let mut touched: BTreeSet<String> = BTreeSet::new();
    let mut title_app: HashMap<i64, i64> = HashMap::new();
    // Local day of a quarter hour (every time zone's offset is a multiple of one), worked out
    // once per quarter hour rather than once per segment.
    let mut days: HashMap<i64, String> = HashMap::new();
    let mut last = upto;
    let mut seen = 0i64;
    {
        let mut stmt = read.prepare("SELECT id, lane, ref, start, app_id FROM segment WHERE id > ?1 ORDER BY id")?;
        let mut q = stmt.query([upto])?;
        while let Some(r) = q.next()? {
            let (id, lane, rf, start): (i64, i64, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
            last = id;
            seen += 1;
            if lane != LANE_APP && lane != LANE_DOC {
                continue;
            }
            let day = days.entry(start.div_euclid(900)).or_insert_with(|| db::local_day_hour(start).0);
            if !touched.contains(day.as_str()) {
                touched.insert(day.clone());
            }
            if lane == LANE_DOC {
                if let Some(app) = r.get::<_, Option<i64>>(4)? {
                    title_app.entry(rf).or_insert(app);
                }
            }
        }
    }
    if seen == 0 && !rebuild {
        return Ok(());
    }
    let mut totals: Vec<(i64, i64, &str, i64)> = Vec::new();
    for day in &touched {
        let (from, to) = bounds(day);
        for lane in [LANE_APP, LANE_DOC] {
            let mut secs: HashMap<i64, i64> = HashMap::new();
            for r in crate::queries::rows(&read, lane, from, to, &[])? {
                *secs.entry(r.ref_id).or_default() += (r.end - r.start).max(0);
            }
            totals.extend(secs.into_iter().filter(|(_, s)| *s > 0).map(|(rf, s)| (lane, rf, day.as_str(), s)));
        }
    }
    let conn = write.lock().unwrap();
    let tx = conn.unchecked_transaction()?;
    if rebuild {
        tx.execute("DELETE FROM ref_day", [])?;
        tx.execute("DELETE FROM title_app", [])?;
        // Days are replaced one at a time from here on.
        tx.execute("CREATE INDEX IF NOT EXISTS ref_day_by_day ON ref_day (day)", [])?;
    } else {
        let mut clear = tx.prepare("DELETE FROM ref_day WHERE day = ?1")?;
        for day in &touched {
            clear.execute([day])?;
        }
    }
    {
        let mut add = tx.prepare("INSERT OR REPLACE INTO ref_day (lane, ref, day, secs) VALUES (?1, ?2, ?3, ?4)")?;
        for (lane, rf, day, s) in &totals {
            add.execute(params![lane, rf, day, s])?;
        }
        let mut app = tx.prepare("INSERT OR IGNORE INTO title_app (title, app_id) VALUES (?1, ?2)")?;
        for (t, a) in &title_app {
            app.execute(params![t, a])?;
        }
    }
    tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('ref_day_upto', ?1)", [last.to_string()])?;
    tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('ref_day_rows', ?1)", [(rows + seen).to_string()])?;
    tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('ref_day_version', ?1)", [VERSION.to_string()])?;
    tx.commit()?;
    Ok(())
}

/// Refresh in the background unless a refresh is already running.
pub fn refresh_soon(db_path: std::path::PathBuf, write: Arc<Mutex<Connection>>) {
    if BUILDING.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new().name("katsudo-search".into()).spawn(move || {
        if let Err(e) = refresh(&db_path, &write) {
            crate::trouble::failed_db(crate::problem_list::Problem::Lists, &e);
        }
        BUILDING.store(false, Ordering::SeqCst);
    });
}

#[derive(Serialize)]
pub struct Hit {
    /// "app" or "title".
    pub kind: &'static str,
    pub id: i64,
    pub name: String,
    /// For a title: the app it was seen in.
    pub app: Option<String>,
    pub secs: i64,
    pub first: Option<String>,
    pub last: Option<String>,
    pub days: i64,
}

#[derive(Serialize)]
pub struct Results {
    pub hits: Vec<Hit>,
    /// False while the rollup is being built: names match, times are not in yet.
    pub ready: bool,
}

/// Every word must appear (in any order), case-insensitive. `%` and `_` are literal.
fn like_terms(q: &str) -> Vec<String> {
    q.split_whitespace()
        .take(6)
        .map(|w| format!("%{}%", w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")))
        .collect()
}

fn stats(conn: &Connection, lane: i64, id: i64) -> Result<(i64, Option<String>, Option<String>, i64)> {
    Ok(conn.prepare_cached("SELECT COALESCE(SUM(secs), 0), MIN(day), MAX(day), COUNT(*) FROM ref_day WHERE lane = ?1 AND ref = ?2")?
        .query_row(params![lane, id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?)
}

pub fn search(conn: &Connection, q: &str) -> Result<Results> {
    let terms = like_terms(q);
    if terms.is_empty() {
        return Ok(Results { hits: Vec::new(), ready: true });
    }
    let cond = |col: &str| terms.iter().enumerate().map(|(i, _)| format!("{col} LIKE ?{} ESCAPE '\\'", i + 1)).collect::<Vec<_>>().join(" AND ");
    let args = rusqlite::params_from_iter(terms.iter());
    let mut apps: Vec<Hit> = Vec::new();
    {
        let sql = format!("SELECT id, name FROM app WHERE {} LIMIT 200", cond("(name || ' ' || key)"));
        let mut stmt = conn.prepare(&sql)?;
        let found: Vec<(i64, String)> = stmt.query_map(args, |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        for (id, name) in found {
            let (secs, first, last, days) = stats(conn, LANE_APP, id)?;
            apps.push(Hit { kind: "app", id, name, app: None, secs, first, last, days });
        }
    }
    let mut titles: Vec<Hit> = Vec::new();
    {
        let sql = format!(
            "SELECT t.id, t.text, a.name FROM title t LEFT JOIN title_app ta ON ta.title = t.id LEFT JOIN app a ON a.id = ta.app_id WHERE {} LIMIT 400",
            cond("t.text")
        );
        let mut stmt = conn.prepare(&sql)?;
        let found: Vec<(i64, String, Option<String>)> =
            stmt.query_map(rusqlite::params_from_iter(terms.iter()), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        for (id, name, app) in found {
            let (secs, first, last, days) = stats(conn, LANE_DOC, id)?;
            titles.push(Hit { kind: "title", id, name, app, secs, first, last, days });
        }
    }
    apps.sort_by(|a, b| b.secs.cmp(&a.secs));
    titles.sort_by(|a, b| b.secs.cmp(&a.secs));
    apps.truncate(6);
    titles.truncate(14);
    apps.extend(titles);
    Ok(Results { hits: apps, ready: !BUILDING.load(Ordering::SeqCst) })
}

#[derive(Serialize)]
pub struct Detail {
    pub secs: i64,
    pub first: Option<String>,
    pub last: Option<String>,
    pub days: i64,
    /// The days with the most time, most first.
    pub busiest: Vec<(String, i64)>,
    /// Time per year, oldest first.
    pub years: Vec<(String, i64)>,
}

pub fn detail(conn: &Connection, kind: &str, id: i64) -> Result<Detail> {
    let lane = if kind == "app" { LANE_APP } else { LANE_DOC };
    let (secs, first, last, days) = stats(conn, lane, id)?;
    let busiest = conn
        .prepare("SELECT day, secs FROM ref_day WHERE lane = ?1 AND ref = ?2 ORDER BY secs DESC LIMIT 8")?
        .query_map(params![lane, id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let years = conn
        .prepare("SELECT substr(day, 1, 4) y, SUM(secs) FROM ref_day WHERE lane = ?1 AND ref = ?2 GROUP BY y ORDER BY y")?
        .query_map(params![lane, id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Detail { secs, first, last, days, busiest, years })
}

#[cfg(test)]
mod tests {
    use super::{like_terms, refresh};
    use crate::db;
    use std::sync::Mutex;

    /// Two sources covering the same minutes count once, and catching up never adds a day twice.
    #[test]
    fn rollup_counts_overlapping_sources_once() {
        let path = std::env::temp_dir().join(format!("katsudo-rollup-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let conn = db::open(&path).unwrap();
        db::migrate(&conn).unwrap();
        let noon = db::day_bounds("2024-03-05").unwrap().0 + 12 * 3600;
        conn.execute_batch(&format!(
            "INSERT INTO source (id, kind, label, created_at) VALUES (2, 'manictime', 'ManicTime', 0);
             INSERT INTO app (id, key, name) VALUES (10, 'editor.exe', 'Editor');
             INSERT INTO segment (lane, start, end, ref, app_id, source) VALUES
               (1, {noon}, {noon} + 3600, 10, NULL, 1),
               (1, {noon} + 1800, {noon} + 5400, 10, NULL, 2);"
        ))
        .unwrap();
        let write = Mutex::new(conn);
        let secs = |w: &Mutex<rusqlite::Connection>| -> i64 {
            w.lock().unwrap().query_row("SELECT COALESCE(SUM(secs), 0) FROM ref_day WHERE lane = 1 AND ref = 10", [], |r| r.get(0)).unwrap()
        };
        refresh(&path, &write).unwrap();
        // 12:00 to 13:30 once, not an hour from each source.
        assert_eq!(secs(&write), 5400);
        refresh(&path, &write).unwrap();
        assert_eq!(secs(&write), 5400);
        write.lock().unwrap().execute(&format!("INSERT INTO segment (lane, start, end, ref, app_id, source) VALUES (1, {noon} + 7200, {noon} + 7500, 10, NULL, 1)"), []).unwrap();
        refresh(&path, &write).unwrap();
        assert_eq!(secs(&write), 5700);
        drop(write);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
    }

    /// The same import again, with as many rows but on another day. SQLite gives the numbers of the rows that went to
    /// the new ones, so counting them showed no difference and the old day stayed in the totals.
    #[test]
    fn an_import_done_again_leaves_no_old_day_in_the_totals() {
        let path = std::env::temp_dir().join(format!("katsudo-again-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let conn = db::open(&path).unwrap();
        db::migrate(&conn).unwrap();
        conn.execute("INSERT INTO app (id, key, name) VALUES (10, 'editor.exe', 'Editor')", []).unwrap();
        let write = Mutex::new(conn);
        let import = |day: &str| {
            let noon = db::day_bounds(day).unwrap().0 + 12 * 3600;
            let conn = write.lock().unwrap();
            let source = crate::import::replace_source(&conn, "manictime", "ManicTime", "made up").unwrap();
            conn.execute("INSERT INTO segment (lane, start, end, ref, source) VALUES (1, ?1, ?1 + 600, 10, ?2)", [noon, source]).unwrap();
        };
        let days = || -> Vec<String> { write.lock().unwrap().prepare("SELECT day FROM ref_day").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap() };
        import("2024-03-05");
        refresh(&path, &write).unwrap();
        assert_eq!(days(), ["2024-03-05"]);
        import("2024-03-09");
        refresh(&path, &write).unwrap();
        assert_eq!(days(), ["2024-03-09"]);
        drop(write);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
    }

    #[test]
    fn terms_escape_wildcards() {
        assert_eq!(like_terms("  war  frame "), vec!["%war%", "%frame%"]);
        assert_eq!(like_terms("100%_done"), vec!["%100\\%\\_done%"]);
        assert!(like_terms("   ").is_empty());
    }
}
