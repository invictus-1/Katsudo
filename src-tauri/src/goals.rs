//! Goals and limits (opt-in, off by default): a daily target ("at least 2 h of Work") or a cap
//! ("at most 1 h of a game") for an app or a tag. Today shows how far along each one is, and a
//! small note above the tray (the break nudge's window) says when one gets there. One note per
//! goal per day; one already past its mark when Katsudō starts, or when it is added or
//! changed, says nothing. A note waits for a call, a game or anything fullscreen to end, and
//! a note about a goal (not a limit) also waits for a flow session to end.

use crate::db::{self, LANE_APP, LANE_DOC};
use crate::tracker::{self, Seg};
use crate::{breaks, flow, queries, tags};
use crate::words::{fill, tr};
use anyhow::Result;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::AppHandle;

/// More than this is a spreadsheet, not a nudge.
pub const MAX: usize = 12;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Goal {
    pub id: i64,
    /// "app" or "tag".
    pub kind: String,
    /// The app's or the tag's id.
    pub target: i64,
    /// "goal" (at least this much a day) or "limit" (at most).
    pub mode: String,
    pub minutes: i64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Progress {
    #[serde(flatten)]
    pub goal: Goal,
    /// The app's or tag's name; empty when it is no longer there.
    pub name: String,
    /// A tag's tone; empty for an app.
    pub color: String,
    /// Seconds so far on the day.
    pub seconds: i64,
}

/// What Today and Settings read.
#[derive(Serialize)]
pub struct View {
    pub on: bool,
    pub goals: Vec<Progress>,
}

/// Read a saved list, refusing anything Katsudō wouldn't have written.
pub fn parse(json: &str) -> Result<Vec<Goal>, String> {
    let goals: Vec<Goal> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if goals.len() > MAX {
        return Err(fill("Up to {n} goals and limits.", &[("n", &MAX)]));
    }
    let ok = |g: &Goal| matches!(g.kind.as_str(), "app" | "tag") && matches!(g.mode.as_str(), "goal" | "limit") && (1..=1440).contains(&g.minutes);
    if !goals.iter().all(ok) {
        return Err(tr("That goal isn't one Katsudō understands.").into());
    }
    Ok(goals)
}

pub fn enabled(conn: &Connection) -> bool {
    db::get_bool(conn, "goals_on", false)
}

pub fn list(conn: &Connection) -> Vec<Goal> {
    db::get_setting(conn, "goals").and_then(|v| parse(&v).ok()).unwrap_or_default()
}

/// How far along each goal is on `day`, counting what the tracker hasn't stored yet.
pub fn progress(conn: &Connection, day: &str, live: &[Seg]) -> Result<Vec<Progress>> {
    let goals = list(conn);
    if goals.is_empty() {
        return Ok(Vec::new());
    }
    let (start, end) = db::day_bounds(day)?;
    let apps = queries::rows(conn, LANE_APP, start, end, live)?;
    let mut by_app: HashMap<i64, i64> = HashMap::new();
    for r in &apps {
        *by_app.entry(r.ref_id).or_insert(0) += r.end - r.start;
    }
    let mut by_tag: HashMap<i64, i64> = HashMap::new();
    let mut named: HashMap<i64, tags::Tag> = HashMap::new();
    if goals.iter().any(|g| g.kind == "tag") {
        named = tags::setup(conn)?.tags.into_iter().map(|t| (t.id, t)).collect();
        let docs = queries::rows(conn, LANE_DOC, start, end, live)?;
        let mut m = tags::Matcher::load(conn)?;
        for p in tags::pieces(conn, &mut m, &apps, &docs) {
            *by_tag.entry(p.ref_id).or_insert(0) += p.end - p.start;
        }
    }
    let mut app_name = conn.prepare_cached("SELECT name FROM app WHERE id = ?1")?;
    let mut out = Vec::with_capacity(goals.len());
    for goal in goals {
        let (name, color, seconds) = if goal.kind == "tag" {
            let tag = named.get(&goal.target);
            (
                tag.map(|t| t.name.clone()).unwrap_or_default(),
                tag.map(|t| t.color.clone()).unwrap_or_default(),
                by_tag.get(&goal.target).copied().unwrap_or(0),
            )
        } else {
            let name = app_name.query_row([goal.target], |r| r.get::<_, String>(0)).unwrap_or_default();
            (name, String::new(), by_app.get(&goal.target).copied().unwrap_or(0))
        };
        out.push(Progress { goal, name, color, seconds });
    }
    Ok(out)
}

pub fn view(conn: &Connection, day: &str, live: &[Seg]) -> Result<View> {
    Ok(View { on: enabled(conn), goals: progress(conn, day, live)? })
}

/// What the watcher remembers between looks.
#[derive(Default)]
pub struct Seen {
    day: String,
    /// Per goal id: the goal as it was (a changed goal starts over), its seconds at the last
    /// look, and whether its note has been given today.
    goals: HashMap<i64, (Goal, i64, bool)>,
}

/// The goals that got to their mark since the last look. One first seen already past its mark
/// (Katsudō just started, or the goal was just added or changed) counts as told.
pub fn decide(seen: &mut Seen, day: &str, progress: &[Progress]) -> Vec<Progress> {
    if seen.day != day {
        *seen = Seen { day: day.to_string(), goals: HashMap::new() };
    }
    seen.goals.retain(|id, _| progress.iter().any(|p| p.goal.id == *id));
    let mut due = Vec::new();
    for p in progress {
        let mark = p.goal.minutes * 60;
        match seen.goals.get_mut(&p.goal.id) {
            Some((goal, last, told)) if *goal == p.goal => {
                if !*told && *last < mark && p.seconds >= mark {
                    *told = true;
                    due.push(p.clone());
                }
                *last = p.seconds;
            }
            _ => {
                seen.goals.insert(p.goal.id, (p.goal.clone(), p.seconds, p.seconds >= mark));
            }
        }
    }
    due
}

fn note(p: &Progress) -> breaks::Nudge {
    breaks::Nudge { kind: p.goal.mode.clone(), name: p.name.clone(), minutes: p.goal.minutes, secs: p.seconds, ..Default::default() }
}

/// Watch today's goals; runs for the life of the app.
pub fn start(app: AppHandle, control: Arc<tracker::Control>, read: Arc<Mutex<Connection>>) {
    let _ = std::thread::Builder::new().name("katsudo-goals".into()).spawn(move || {
        let mut seen = Seen::default();
        let mut waiting: Vec<Progress> = Vec::new();
        let mut waiting_day = String::new();
        loop {
            std::thread::sleep(Duration::from_secs(20));
            let today = db::today();
            if waiting_day != today {
                waiting.clear();
                waiting_day = today.clone();
            }
            let live = control.live.lock().map(|l| l.open.clone()).unwrap_or_default();
            let (notes, now) = match read.lock() {
                Ok(c) if enabled(&c) => (db::get_bool(&c, "goal_notes", true), progress(&c, &today, &live).unwrap_or_default()),
                Ok(_) => {
                    seen = Seen::default();
                    waiting.clear();
                    continue;
                }
                Err(_) => continue,
            };
            waiting.extend(decide(&mut seen, &today, &now));
            // Deleted or switched off since: nothing to say about it any more.
            waiting.retain(|w| notes && !w.name.is_empty() && now.iter().any(|p| p.goal == w.goal));
            if waiting.is_empty() || breaks::showing(&app) || breaks::busy() {
                continue;
            }
            // A limit is worth hearing about now; a goal reached can wait for the flow to end.
            let next = waiting.iter().position(|p| p.goal.mode == "limit").or_else(|| {
                let in_flow = read.lock().ok().and_then(|c| flow::day(&c, &today, &live).ok()).is_some_and(|d| d.now.is_some());
                (!in_flow).then_some(0)
            });
            if let Some(i) = next {
                breaks::show(&app, note(&waiting.remove(i)));
            }
        }
    });
}

/// For Settings' "Show me one": the first goal as it stands, or a made-up one.
pub fn preview(app: &AppHandle, read: &Mutex<Connection>) {
    let first = read.lock().ok().and_then(|c| progress(&c, &db::today(), &[]).ok()).and_then(|p| p.into_iter().find(|p| !p.name.is_empty()));
    let nudge = match first {
        Some(p) => breaks::Nudge { secs: p.seconds.max(p.goal.minutes * 60), ..note(&p) },
        None => breaks::Nudge { kind: "goal".into(), name: "Writing".into(), minutes: 120, secs: 7200, ..Default::default() },
    };
    breaks::show(app, nudge);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(id: i64, mode: &str, minutes: i64, seconds: i64) -> Progress {
        Progress { goal: Goal { id, kind: "app".into(), target: 7, mode: mode.into(), minutes }, name: "Editor".into(), color: String::new(), seconds }
    }

    #[test]
    fn one_note_when_the_mark_is_crossed() {
        let mut seen = Seen::default();
        let day = "2026-11-09";
        assert!(decide(&mut seen, day, &[at(1, "goal", 60, 3000)]).is_empty());
        assert!(decide(&mut seen, day, &[at(1, "goal", 60, 3590)]).is_empty());
        let due = decide(&mut seen, day, &[at(1, "goal", 60, 3610)]);
        assert_eq!(due.len(), 1, "told as it gets there");
        assert!(decide(&mut seen, day, &[at(1, "goal", 60, 5000)]).is_empty(), "and only once");
        // The next day starts over.
        assert!(decide(&mut seen, "2026-11-10", &[at(1, "goal", 60, 10)]).is_empty());
        assert_eq!(decide(&mut seen, "2026-11-10", &[at(1, "goal", 60, 3600)]).len(), 1);
    }

    #[test]
    fn already_past_the_mark_says_nothing() {
        let mut seen = Seen::default();
        let day = "2026-11-09";
        // Katsudō starts in the afternoon with a limit long gone.
        assert!(decide(&mut seen, day, &[at(1, "limit", 30, 4000)]).is_empty());
        assert!(decide(&mut seen, day, &[at(1, "limit", 30, 4100)]).is_empty());
        // The limit is raised above where the day stands: it can be reached again, once.
        assert!(decide(&mut seen, day, &[at(1, "limit", 90, 4200)]).is_empty());
        assert_eq!(decide(&mut seen, day, &[at(1, "limit", 90, 5400)]).len(), 1);
        // A second one added mid-day, already past: silent. Removed ones are forgotten.
        assert!(decide(&mut seen, day, &[at(2, "goal", 10, 900)]).is_empty());
        assert!(!seen.goals.contains_key(&1));
    }

    #[test]
    fn saved_lists_are_checked() {
        assert!(parse(r#"[{"id":1,"kind":"tag","target":3,"mode":"limit","minutes":45}]"#).is_ok());
        assert!(parse(r#"[{"id":1,"kind":"site","target":3,"mode":"limit","minutes":45}]"#).is_err());
        assert!(parse(r#"[{"id":1,"kind":"app","target":3,"mode":"goal","minutes":0}]"#).is_err());
        assert!(parse("{}").is_err());
    }

    #[test]
    fn progress_counts_apps_and_tags() {
        let c = Connection::open_in_memory().unwrap();
        db::migrate(&c).unwrap();
        let day = "2026-11-09";
        let (start, _) = db::day_bounds(day).unwrap();
        c.execute_batch("INSERT INTO app (id, key, name) VALUES (10, 'editor.exe', 'Editor'), (11, 'player.exe', 'Player');").unwrap();
        tags::save(
            &c,
            &[tags::Tag { id: 0, name: "Work".into(), color: "amber".into() }],
            &[tags::Rule { field: "app".into(), op: "is".into(), value: "Editor".into(), tag_id: -1 }],
        )
        .unwrap();
        let work = tags::setup(&c).unwrap().tags[0].id;
        c.execute(
            "INSERT INTO segment (lane, start, end, ref, source) VALUES (?1, ?2, ?3, 10, 1), (?1, ?3, ?4, 11, 1)",
            rusqlite::params![LANE_APP, start + 3600, start + 5400, start + 6000],
        )
        .unwrap();
        let goals = format!(r#"[{{"id":1,"kind":"tag","target":{work},"mode":"goal","minutes":60}},{{"id":2,"kind":"app","target":11,"mode":"limit","minutes":5}},{{"id":3,"kind":"app","target":99,"mode":"limit","minutes":5}}]"#);
        db::set_setting(&c, "goals", &goals).unwrap();
        // The tracker's open segment counts too.
        let live = [Seg { lane: LANE_APP, start: start + 6000, end: start + 6300, ref_id: 10, app_id: None }];
        let p = progress(&c, day, &live).unwrap();
        assert_eq!((p[0].name.as_str(), p[0].color.as_str(), p[0].seconds), ("Work", "amber", 1800 + 300));
        assert_eq!((p[1].name.as_str(), p[1].seconds), ("Player", 600));
        assert_eq!((p[2].name.as_str(), p[2].seconds), ("", 0), "an app that is gone has no name");
        assert!(!view(&c, day, &[]).unwrap().on, "off until switched on");
    }
}
