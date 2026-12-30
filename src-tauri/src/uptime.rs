//! When this PC was on: every start since Windows' own log began, how long it stayed on, and how
//! many days in a row it was used.
//!
//! The time since boot alone doesn't say it: with Fast Startup, Shut down only hibernates Windows'
//! core, and that clock runs on for weeks. Windows' System log says what kind each start was, so an
//! uptime here ends with a shutdown, a restart or hibernation, whichever way Windows did it. Sleep
//! doesn't end one, but the time asleep isn't counted as on.
//!
//! The log keeps a few weeks. What it says is copied into the database, so it stays.

use crate::db;
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How a start came about, as Windows counts them.
pub const FULL: i64 = 0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    /// Windows started: 0 from nothing, 1 after a Fast Startup shutdown, 2 out of hibernation.
    Start(i64),
    /// Shut down or restarted, properly.
    Off,
    /// Going to sleep or into hibernation.
    Sleep,
    Wake,
    /// Awake again, from Modern Standby. The clock is right already.
    WakeNow,
    /// Windows' own summary after waking: when it woke.
    Woke(i64),
    /// The clock was set, from and to.
    Clock(i64, i64),
    /// After a crash or a power cut: when Windows was last known to be on.
    LastAlive(i64),
}

#[derive(Clone, Copy, Debug)]
pub struct Event {
    pub at: i64,
    pub what: What,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Boot {
    pub start: i64,
    /// None while it lasts.
    pub end: Option<i64>,
    pub kind: i64,
    /// It ended without a word, so `end` is only the last sign of life.
    pub cut: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Told {
    pub boots: Vec<Boot>,
    /// Asleep from, to.
    pub naps: Vec<(i64, i64)>,
    /// When the uptime before the first start here ended, and whether that is only the last sign of life.
    pub before: Option<(i64, bool)>,
}

#[derive(Default)]
struct Reader {
    told: Told,
    off: Option<i64>,
    asleep: Option<i64>,
    /// Woken, as of the clock that may still be the old one.
    waking: Option<i64>,
    /// The newest boot came out of hibernation, and its time isn't known for sure yet.
    starting: bool,
    /// The last sign of life before a start that isn't in the log yet.
    alive: Option<i64>,
    last: i64,
}

impl Reader {
    /// Awake again at `at`: that ends a nap, or it is when the newest boot began.
    fn awake(&mut self, at: i64) {
        if self.starting {
            if let Some(b) = self.told.boots.last_mut() {
                b.start = at;
            }
        } else if let Some(from) = self.asleep {
            if at > from {
                self.told.naps.push((from, at));
            }
        }
        (self.starting, self.asleep, self.waking) = (false, None, None);
    }

    /// Nothing said when exactly it woke: the wake's own time has to do.
    fn settle(&mut self) {
        match self.waking {
            Some(at) => self.awake(at),
            None if self.starting => self.starting = false,
            None => {}
        }
    }

    fn start(&mut self, at: i64, kind: i64) {
        // Waking from hibernation can be written down as a wake first, and only then as a start.
        if kind != FULL && self.asleep.is_none() {
            if let Some(&(from, to)) = self.told.naps.last().filter(|(from, to)| at >= *from && at <= to + 120) {
                self.told.naps.pop();
                self.close(from, false);
                self.told.boots.push(Boot { start: to, end: None, kind, cut: false });
                self.off = None;
                return;
            }
        }
        if kind == FULL {
            // Off while it slept, or woken and gone again before anything told the time.
            if self.asleep.is_none() || self.waking.is_some() {
                self.settle();
            }
        }
        let (end, cut) = match self.off.or(self.asleep) {
            Some(end) => (end, false),
            None => (self.alive.unwrap_or(self.last), true),
        };
        if end > 0 {
            self.close(end, cut);
        }
        self.told.boots.push(Boot { start: at, end: None, kind, cut: false });
        (self.off, self.asleep, self.waking, self.alive) = (None, None, None, None);
        self.starting = kind != FULL;
    }

    fn close(&mut self, end: i64, cut: bool) {
        match self.told.boots.last_mut() {
            Some(b) => (b.end, b.cut) = (Some(end.max(b.start)), cut),
            None => self.told.before = Some((end, cut)),
        }
    }

    fn take(&mut self, e: Event) {
        match e.what {
            What::Start(kind) => self.start(e.at, kind),
            What::Off => {
                self.settle();
                self.off = Some(e.at);
            }
            What::Sleep => {
                self.settle();
                self.asleep.get_or_insert(e.at);
            }
            What::Wake => self.waking = Some(e.at),
            What::WakeNow => self.awake(e.at),
            What::Woke(at) if self.asleep.is_some() || self.starting => self.awake(at),
            // Waking sets the clock right. Any other small correction says nothing.
            What::Clock(from, to) if to > from && (self.waking.is_some() || self.starting) => self.awake(to),
            // Said by the start after it, which can be in the log already or only come after this.
            What::LastAlive(at) => {
                match self.told.boots.as_mut_slice() {
                    [.., b, next] if at < next.start => {
                        if b.cut && at > b.start {
                            b.end = b.end.max(Some(at));
                        }
                    }
                    [first] if at < first.start => {
                        if self.told.before.is_none_or(|(end, cut)| cut && end < at) {
                            self.told.before = Some((at, true));
                        }
                    }
                    _ => self.alive = Some(at),
                }
                // Written by the next start: nothing about the one before.
                return;
            }
            What::Woke(_) | What::Clock(..) => {}
        }
        self.last = self.last.max(match e.what { What::Clock(_, to) => to, _ => e.at });
    }
}

/// What the log says, from its events in the order they were written. Their times can't order them:
/// right after waking Windows still writes the time it fell asleep.
pub fn read(events: &[Event]) -> Told {
    let mut r = Reader::default();
    for e in events {
        r.take(*e);
    }
    if r.starting && r.waking.is_none() {
        // The newest start's time will be in the log in a moment. Until then it isn't told, or it would be told twice.
        r.told.boots.pop();
    }
    r.settle();
    r.told
}

// ---- Windows' log -----------------------------------------------------------------

/// The text between two marks.
fn between<'a>(xml: &'a str, from: &str, to: &str) -> Option<&'a str> {
    let at = xml.find(from)? + from.len();
    let rest = &xml[at..];
    Some(&rest[..rest.find(to)?])
}

fn data<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    between(xml, &format!("<Data Name='{name}'>"), "<")
}

fn time(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text).ok().map(|t| t.timestamp())
}

/// The second of the two times in event 6008's bytes: eight 16-bit numbers in UTC.
fn alive(hex: &str) -> Option<i64> {
    let word = |i: usize| -> Option<u32> {
        let b = |j: usize| u32::from_str_radix(hex.get(j * 2..j * 2 + 2)?, 16).ok();
        Some(b(16 + i * 2)? | b(17 + i * 2)? << 8)
    };
    let day = chrono::NaiveDate::from_ymd_opt(word(0)? as i32, word(1)?, word(3)?)?;
    Some(day.and_hms_opt(word(4)?, word(5)?, word(6)?)?.and_utc().timestamp())
}

/// One event of the log, if it says something about the PC being on.
pub fn event(xml: &str) -> Option<Event> {
    let provider = between(xml, "<Provider Name='", "'")?;
    let id: u32 = between(&xml[xml.find("<EventID")?..], ">", "<")?.parse().ok()?;
    let at = time(between(xml, "SystemTime='", "'")?)?;
    let what = match (provider.trim_start_matches("Microsoft-Windows-"), id) {
        ("Kernel-Boot", 27) => {
            let kind = data(xml, "BootType")?;
            What::Start(match kind.strip_prefix("0x") {
                Some(hex) => i64::from_str_radix(hex, 16).ok()?,
                None => kind.parse().ok()?,
            })
        }
        ("Kernel-General", 13) => What::Off,
        ("Kernel-General", 1) => What::Clock(time(data(xml, "OldTime")?)?, time(data(xml, "NewTime")?)?),
        ("Kernel-Power", 42) | ("Kernel-Power", 506) => What::Sleep,
        ("Kernel-Power", 107) => What::Wake,
        ("Kernel-Power", 507) => What::WakeNow,
        ("Power-Troubleshooter", 1) => What::Woke(time(data(xml, "WakeTime")?)?),
        ("EventLog", 6008) => What::LastAlive(alive(between(xml, "<Binary>", "<")?)?),
        _ => return None,
    };
    Some(Event { at, what })
}

#[cfg(windows)]
fn log(since: i64) -> Result<Vec<Event>> {
    use windows::core::{w, HSTRING};
    use windows::Win32::System::EventLog::{EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtRender, EvtRenderEventXml, EVT_HANDLE};
    struct Handle(EVT_HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { let _ = EvtClose(self.0); }
        }
    }
    let of = |provider: &str, ids: &str| format!("(Provider[@Name='{provider}'] and ({ids}))");
    let which = [
        of("Microsoft-Windows-Kernel-Boot", "EventID=27"),
        of("Microsoft-Windows-Kernel-General", "EventID=1 or EventID=13"),
        of("Microsoft-Windows-Kernel-Power", "EventID=42 or EventID=107 or EventID=506 or EventID=507"),
        of("Microsoft-Windows-Power-Troubleshooter", "EventID=1"),
        of("EventLog", "EventID=6008"),
    ].join(" or ");
    let from = chrono::DateTime::from_timestamp(since.max(0), 0).unwrap_or_default().format("%Y-%m-%dT%H:%M:%S.000Z");
    let query = HSTRING::from(format!("*[System[({which}) and TimeCreated[@SystemTime>='{from}']]]"));
    let mut out = Vec::new();
    unsafe {
        let found = Handle(EvtQuery(None, w!("System"), &query, EvtQueryChannelPath.0)?);
        let mut text = vec![0u16; 8192];
        loop {
            let (mut some, mut n) = ([0isize; 64], 0u32);
            // It fails when there is no more.
            if EvtNext(found.0, &mut some, 2000, 0, &mut n).is_err() || n == 0 {
                break;
            }
            for h in &some[..n as usize] {
                let e = Handle(EVT_HANDLE(*h));
                let (mut used, mut props) = (0u32, 0u32);
                let mut render = |text: &mut Vec<u16>| EvtRender(None, e.0, EvtRenderEventXml.0, (text.len() * 2) as u32, Some(text.as_mut_ptr().cast()), &mut used, &mut props);
                let mut done = render(&mut text).is_ok();
                if !done && text.len() < 1 << 20 {
                    text.resize(text.len() * 8, 0);
                    done = render(&mut text).is_ok();
                }
                if done {
                    out.extend(event(String::from_utf16_lossy(&text[..used as usize / 2]).trim_end_matches('\0')));
                }
            }
        }
    }
    Ok(out)
}

#[cfg(not(windows))]
fn log(_since: i64) -> Result<Vec<Event>> { Ok(Vec::new()) }

// ---- the database -------------------------------------------------------------------

/// Put what the log said into the database. The same log can be read as often as you like.
pub fn store(conn: &Connection, told: &Told, booted: Option<i64>, now: i64) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    for (i, b) in told.boots.iter().enumerate() {
        // The tracker may have seen the PC on for longer than the log did.
        let end = match (b.end, b.cut) {
            (Some(end), true) => {
                let seen: Option<i64> = tx.query_row("SELECT seen FROM boot WHERE start = ?1", [b.start], |r| r.get(0)).optional()?.flatten();
                let next = told.boots.get(i + 1).map_or(now, |n| n.start);
                Some(seen.filter(|s| *s < next).map_or(end, |s| s.max(end)))
            }
            (end, _) => end,
        };
        // An earlier look without the log had only the time since boot to go by.
        tx.execute("DELETE FROM boot WHERE kind IS NULL AND start <> ?1 AND ABS(start - ?1) <= 120", [b.start])?;
        tx.execute(
            "INSERT INTO boot (start, end, kind) VALUES (?1, ?2, ?3)
             ON CONFLICT (start) DO UPDATE SET end = COALESCE(excluded.end, end), kind = excluded.kind",
            params![b.start, end, b.kind],
        )?;
    }
    for (from, to) in &told.naps {
        tx.execute("INSERT OR REPLACE INTO nap (start, end) VALUES (?1, ?2)", [from, to])?;
    }
    // The time since boot is always there. A full start later than the newest one known was missed.
    if let Some(at) = booted {
        let newest: Option<i64> = tx.query_row("SELECT MAX(start) FROM boot", [], |r| r.get(0))?;
        if newest.is_none_or(|s| s < at - 120) {
            tx.execute("INSERT OR IGNORE INTO boot (start) VALUES (?1)", [at])?;
        }
    }
    // Whatever was still open before the newest one has ended.
    tx.execute(
        "UPDATE boot SET end = MAX(start, MIN(
            CASE WHEN ?1 > start AND NOT ?2 THEN ?1 ELSE MAX(COALESCE(?1, 0), COALESCE(seen, start)) END,
            (SELECT MIN(n.start) FROM boot n WHERE n.start > boot.start)))
         WHERE end IS NULL AND start < (SELECT MAX(start) FROM boot)",
        params![told.before.map(|b| b.0), told.before.is_some_and(|b| b.1)],
    )?;
    tx.commit()?;
    Ok(())
}

/// The PC is on: for when it goes off without a word. Only ever changes the newest start.
pub fn still_on(conn: &Connection, now: i64) -> Result<()> {
    conn.prepare_cached("UPDATE boot SET seen = ?1 WHERE end IS NULL AND start = (SELECT MAX(start) FROM boot) AND start <= ?1")?.execute([now])?;
    Ok(())
}

/// Since when the PC is on, and how long of that it slept.
pub fn on_since(conn: &Connection, now: i64) -> Result<Option<(i64, i64)>> {
    Ok(conn
        .prepare_cached(
            "SELECT b.start, (SELECT COALESCE(SUM(MAX(0, MIN(n.end, ?1) - MAX(n.start, b.start))), 0) FROM nap n WHERE n.end > b.start)
             FROM boot b WHERE b.end IS NULL ORDER BY b.start DESC LIMIT 1",
        )?
        .query_row([now], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?)
}

static LOOKED: AtomicI64 = AtomicI64::new(0);

/// Bring the database up to what Windows' log says now, unless that was done a moment ago.
pub fn sync(write: &Mutex<Connection>) -> Result<()> {
    let now = db::now_secs();
    if (0..60).contains(&(now - LOOKED.load(Ordering::SeqCst))) {
        return Ok(());
    }
    // From the newest start on, and a little before it.
    let since: Option<i64> = {
        let conn = write.lock().unwrap_or_else(|e| e.into_inner());
        conn.query_row("SELECT MAX(start) FROM boot WHERE kind IS NOT NULL", [], |r| r.get(0))?
    };
    let told = match since {
        // The start itself has to be in it, with what came right before.
        Some(s) => read(&log(s - 86_400).unwrap_or_default()),
        None => read(&log(0).unwrap_or_default()),
    };
    let conn = write.lock().unwrap_or_else(|e| e.into_inner());
    store(&conn, &told, crate::win::booted_at(), now)?;
    LOOKED.store(now, Ordering::SeqCst);
    Ok(())
}

/// At the start, and now and then: Windows' log forgets after a few weeks.
pub fn start(write: Arc<Mutex<Connection>>) {
    let _ = std::thread::Builder::new().name("katsudo-uptime".into()).spawn(move || loop {
        let _ = sync(&write);
        std::thread::sleep(Duration::from_secs(6 * 3600));
    });
}

// ---- for the page -----------------------------------------------------------------------

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Run {
    pub start: i64,
    /// None: it is on now.
    pub end: Option<i64>,
    /// Without the time asleep.
    pub on_secs: i64,
    pub asleep_secs: i64,
    /// None: Windows' log didn't say.
    pub kind: Option<i64>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
pub struct Streak {
    pub days: i64,
    pub from: Option<String>,
    pub to: Option<String>,
}

#[derive(Serialize)]
pub struct Uptime {
    pub now: Option<Run>,
    pub longest: Option<Run>,
    /// Of those that are over.
    pub shortest: Option<Run>,
    /// Newest first.
    pub runs: Vec<Run>,
    pub starts: i64,
    pub streak: Streak,
    pub best: Streak,
    /// A WhatPulse account is part of it: what it counted between two pulses is spread over the days between them.
    pub spread: bool,
}

/// Days in a row, now and the most ever, from days in order. A day that has only begun doesn't end one.
pub fn streaks(days: &[String], today: &str) -> (Streak, Streak) {
    let (mut best, mut run) = (Streak::default(), Streak::default());
    for day in days {
        let next = run.to.as_deref().and_then(|d| db::shift_day(d, 1).ok());
        if next.as_deref() != Some(day) {
            run = Streak { days: 0, from: Some(day.clone()), to: None };
        }
        run.days += 1;
        run.to = Some(day.clone());
        if run.days >= best.days {
            best = run.clone();
        }
    }
    let going = run.to.as_deref().is_some_and(|d| d == today || db::shift_day(d, 1).is_ok_and(|n| n == today));
    (if going { run } else { Streak::default() }, best)
}

/// Every day a PC of yours was on, in order.
fn days_on(conn: &Connection, now: i64) -> Result<Vec<String>> {
    let mut days: std::collections::BTreeSet<String> = conn
        .prepare("SELECT DISTINCT day FROM uptime_hour WHERE ms > 0 UNION SELECT DISTINCT day FROM input_hour WHERE keys + clicks + scrolls > 0")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    // From the first second to the last, over any midnights between.
    let mut spans: Vec<(i64, i64)> = conn
        .prepare("SELECT start, COALESCE(end, ?1) FROM boot")?
        .query_map([now], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    spans.extend(conn
        .prepare("SELECT start, end - 1 FROM segment WHERE lane = ?1 AND ref = 1 ORDER BY start")?
        .query_map([db::LANE_ACTIVITY], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?);
    let naps = naps(conn)?;
    let mut known = 0;
    for (from, to) in spans {
        let mut at = from;
        while at <= to {
            let next = db::next_local_midnight(at);
            // Stored timelines are long and in order: a day already there needs no second look.
            if !(known - 82_800..known).contains(&at) {
                let end = to.min(next - 1);
                if !naps.iter().any(|(a, b)| *a <= at && *b > end) {
                    days.insert(db::local_day_hour(at).0);
                    known = next;
                }
            }
            if next == i64::MAX { break }
            at = next;
        }
    }
    Ok(days.into_iter().collect())
}

fn naps(conn: &Connection) -> Result<Vec<(i64, i64)>> {
    Ok(conn.prepare("SELECT start, end FROM nap ORDER BY start")?.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
}

pub fn view(conn: &Connection, now: i64) -> Result<Uptime> {
    let naps = naps(conn)?;
    let runs: Vec<Run> = conn
        .prepare("SELECT start, end, kind FROM boot ORDER BY start DESC")?
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<i64>>(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .map(|(start, end, kind)| {
            let to = end.unwrap_or(now).max(start);
            let asleep_secs: i64 = naps.iter().map(|(a, b)| (to.min(*b) - start.max(*a)).max(0)).sum();
            Run { start, end, on_secs: to - start - asleep_secs, asleep_secs, kind }
        })
        .collect();
    let (streak, best) = streaks(&days_on(conn, now)?, &db::local_day_hour(now).0);
    Ok(Uptime {
        now: runs.first().filter(|r| r.end.is_none()).cloned(),
        longest: runs.iter().max_by_key(|r| r.on_secs).cloned(),
        shortest: runs.iter().filter(|r| r.end.is_some()).min_by_key(|r| r.on_secs).cloned(),
        starts: runs.len() as i64,
        runs: runs.into_iter().take(60).collect(),
        streak,
        best,
        spread: conn.prepare("SELECT 1 FROM source WHERE kind = ?1")?.exists(["whatpulse-account"])?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use What::*;

    /// From a real log: Windows wrote the last sign of life down before its start once, and after it the next time.
    #[test]
    fn two_power_cuts_one_after_the_other() {
        let t = told(&[(100, Start(0)), (5000, Clock(4990, 5000)), (7213, LastAlive(6435)), (7201, Start(0)), (8000, Start(0)), (8012, LastAlive(7213)), (9000, Off)]);
        assert_eq!(t.boots, [
            Boot { start: 100, end: Some(6435), kind: 0, cut: true },
            Boot { start: 7201, end: Some(7213), kind: 0, cut: true },
            Boot { start: 8000, end: None, kind: 0, cut: false },
        ]);
        assert_eq!(told(&[(100, Start(0)), (112, LastAlive(50))]).before, Some((50, true)));
        assert_eq!(told(&[(112, LastAlive(50)), (100, Start(0))]).before, Some((50, true)));
    }

    /// What this PC's own log says, to compare with the event viewer: `cargo test this_pc -- --ignored --nocapture`.
    /// Only read, and only times are printed.
    #[test]
    #[ignore]
    fn this_pc() {
        let when = |at: i64| chrono::DateTime::from_timestamp(at, 0).unwrap().with_timezone(&chrono::Local).format("%m-%d %H:%M:%S").to_string();
        let started = std::time::Instant::now();
        let events = log(0).unwrap();
        println!("{} events in {:?}", events.len(), started.elapsed());
        let told = read(&events);
        for b in &told.boots {
            println!("boot  {} to {} kind {}{}", when(b.start), b.end.map_or("now".into(), when), b.kind, if b.cut { ", cut off" } else { "" });
        }
        for (a, b) in &told.naps {
            println!("asleep {} to {}", when(*a), when(*b));
        }
        assert!(told.boots.windows(2).all(|w| w[0].end.is_some_and(|end| end <= w[1].start)), "one after another");
    }

    fn told(events: &[(i64, What)]) -> Told {
        read(&events.iter().map(|(at, what)| Event { at: *at, what: *what }).collect::<Vec<_>>())
    }
    fn boot(start: i64, end: i64, kind: i64) -> Boot {
        Boot { start, end: Some(end), kind, cut: false }
    }
    fn open(start: i64, kind: i64) -> Boot {
        Boot { start, end: None, kind, cut: false }
    }
    fn memory() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        db::migrate(&conn).unwrap();
        conn
    }

    #[test]
    fn restarts_and_shutdowns() {
        let t = told(&[(900, Off), (1000, Start(0)), (5000, Off), (5100, Start(0))]);
        assert_eq!(t, Told { boots: vec![boot(1000, 5000, 0), open(5100, 0)], naps: vec![], before: Some((900, false)) });
    }

    /// As this PC's log had it: the wake is written with the time it fell asleep, and the clock put right after it.
    #[test]
    fn sleep_does_not_end_an_uptime() {
        let t = told(&[(1000, Start(0)), (2000, Sleep), (2010, Wake), (9000, Clock(2010, 9000)), (9006, Woke(9002)), (9500, Clock(9500, 9501)), (9900, Off)]);
        assert_eq!(t.boots, [open(1000, 0)]);
        assert_eq!(t.naps, [(2000, 9000)]);
        let c = memory();
        assert_eq!(on_since(&c, 9500).unwrap(), None);
        store(&c, &t, None, 9500).unwrap();
        assert_eq!(on_since(&c, 9500).unwrap(), Some((1000, 7000)));
        // Without the clock's line, the summary; without both, the wake's own time.
        assert_eq!(told(&[(1000, Start(0)), (2000, Sleep), (2010, Wake), (9006, Woke(9002))]).naps, [(2000, 9002)]);
        assert_eq!(told(&[(1000, Start(0)), (2000, Sleep), (2010, Wake)]).naps, [(2000, 2010)]);
        // Modern Standby.
        assert_eq!(told(&[(1000, Start(0)), (2000, Sleep), (8000, WakeNow)]).naps, [(2000, 8000)]);
        // A clock put right at any other time says nothing.
        assert_eq!(told(&[(1000, Start(0)), (2000, Clock(2000, 2050))]).naps, []);
    }

    /// Fast Startup and hibernation end one, however Windows words it, and in either order.
    #[test]
    fn fast_startup_and_hibernation_end_an_uptime() {
        for kind in [1, 2] {
            let want = vec![boot(1000, 2000, 0), open(9000, kind)];
            for order in [
                vec![(1000, Start(0)), (2000, Sleep), (2005, Start(kind)), (2006, Wake), (9000, Clock(2006, 9000)), (9010, Woke(9002))],
                vec![(1000, Start(0)), (2000, Sleep), (2005, Wake), (2006, Start(kind)), (9000, Clock(2006, 9000)), (9010, Woke(9002))],
                vec![(1000, Start(0)), (2000, Sleep), (2005, Wake), (9000, Clock(2006, 9000)), (9001, Start(kind)), (9010, Woke(9002))],
            ] {
                let t = told(&order);
                assert_eq!((t.boots, t.naps), (want.clone(), vec![]), "{order:?}");
            }
            // Its time isn't there yet: said later, never twice.
            let t = told(&[(1000, Start(0)), (2000, Sleep), (2005, Start(kind))]);
            assert_eq!(t.boots, [boot(1000, 2000, 0)]);
        }
        // Slept first, then hibernated on its own, and only that ends it.
        let t = told(&[(1000, Start(0)), (2000, Sleep), (3000, WakeNow), (4000, Sleep), (4100, Start(2)), (9000, Woke(9000)), (9900, Sleep), (9905, Wake), (9950, Clock(9905, 9950))]);
        assert_eq!((t.boots, t.naps), (vec![boot(1000, 4000, 0), open(9000, 2)], vec![(2000, 3000), (9900, 9950)]));
    }

    #[test]
    fn a_power_cut_ends_at_the_last_sign_of_life() {
        let t = told(&[(1000, Start(0)), (1500, Clock(1500, 1501)), (9000, Start(0)), (9012, LastAlive(7000))]);
        assert_eq!(t.boots, [Boot { start: 1000, end: Some(7000), kind: 0, cut: true }, open(9000, 0)]);
        // While asleep: it was on until then.
        assert_eq!(told(&[(1000, Start(0)), (2000, Sleep), (9000, Start(0)), (9012, LastAlive(1900))]).boots, [boot(1000, 2000, 0), open(9000, 0)]);

        // The tracker saw it on for longer. A second look changes nothing.
        let c = memory();
        store(&c, &told(&[(1000, Start(0))]), None, 1100).unwrap();
        still_on(&c, 8000).unwrap();
        for _ in 0..2 {
            store(&c, &t, Some(9000), 9100).unwrap();
            let v = view(&c, 10_000).unwrap();
            assert_eq!(v.runs.iter().map(|r| (r.start, r.end, r.on_secs)).collect::<Vec<_>>(), [(9000, None, 1000), (1000, Some(8000), 7000)]);
        }
    }

    /// The log forgets, the database doesn't.
    #[test]
    fn a_forgotten_log_loses_nothing() {
        let c = memory();
        store(&c, &told(&[(1000, Start(0)), (2000, Sleep), (2010, Wake), (4000, Woke(4000))]), Some(1000), 5000).unwrap();
        still_on(&c, 90_000).unwrap();
        // Only the end is still in it.
        store(&c, &told(&[(100_000, Off), (100_100, Start(0))]), Some(100_100), 100_200).unwrap();
        let v = view(&c, 100_200).unwrap();
        assert_eq!(v.runs[1], Run { start: 1000, end: Some(100_000), on_secs: 97_000, asleep_secs: 2000, kind: Some(0) });
        assert_eq!((v.now.unwrap().start, v.longest.unwrap().start, v.shortest.unwrap().start, v.starts), (100_100, 1000, 1000, 2));
        // The log can't be read at all: the time since boot says when, and the tracker how long the last one was.
        still_on(&c, 100_900).unwrap();
        store(&c, &Told::default(), Some(200_000), 200_500).unwrap();
        store(&c, &Told::default(), Some(200_002), 200_600).unwrap();
        let v = view(&c, 201_000).unwrap();
        assert_eq!(v.runs.iter().map(|r| (r.start, r.end, r.kind)).collect::<Vec<_>>(), [(200_000, None, None), (100_100, Some(100_900), Some(0)), (1000, Some(100_000), Some(0))]);
        // And when it can be read again, the same start isn't there twice.
        store(&c, &told(&[(200_001, Start(0))]), Some(200_002), 201_000).unwrap();
        assert_eq!(view(&c, 201_000).unwrap().starts, 3);
        // Fast Startup: the time since boot is older than the newest start, and rightly ignored.
        store(&c, &told(&[(300_000, Sleep), (300_001, Start(1)), (310_000, Woke(310_000))]), Some(200_002), 311_000).unwrap();
        let v = view(&c, 311_000).unwrap();
        assert_eq!((v.now.as_ref().unwrap().start, v.now.unwrap().kind, v.runs[1].end), (310_000, Some(1), Some(300_000)));
    }

    #[test]
    fn days_in_a_row() {
        let d = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let days = d(&["2026-02-26", "2026-02-27", "2026-02-28", "2026-03-01", "2026-03-04", "2026-03-05"]);
        let (now, best) = streaks(&days, "2026-03-05");
        assert_eq!((now.days, now.from.as_deref()), (2, Some("2026-03-04")));
        assert_eq!((best.days, best.from.as_deref(), best.to.as_deref()), (4, Some("2026-02-26"), Some("2026-03-01")));
        assert_eq!(streaks(&days, "2026-03-06").0.days, 2, "today has only begun");
        assert_eq!(streaks(&days, "2026-03-07").0, Streak::default());
        assert_eq!(streaks(&[], "2026-03-07"), Default::default());
    }

    /// From every kind of history: hours, input, an activity lane, and an uptime over midnight.
    #[test]
    fn a_day_counts_whatever_recorded_it() {
        let c = memory();
        let day = |d: &str| db::day_bounds(d).unwrap().0;
        c.execute("INSERT INTO uptime_hour (day, hour, source, ms) VALUES ('2026-05-01', 9, 1, 1000), ('2026-05-09', 9, 1, 0)", []).unwrap();
        c.execute("INSERT INTO input_hour (day, hour, source, app_id, keys) VALUES ('2026-05-02', 9, 1, 0, 5)", []).unwrap();
        for (d, away) in [("2026-05-03", 1), ("2026-05-10", 0)] {
            c.execute("INSERT INTO segment (lane, start, end, ref, source) VALUES (0, ?1, ?2, ?3, 1)", [day(d) + 100, day(d) + 200, away]).unwrap();
        }
        // On from the 4th to the 7th, asleep for all of the 6th.
        c.execute("INSERT INTO boot (start, end, kind) VALUES (?1, ?2, 0)", [day("2026-05-04") + 50_000, day("2026-05-07") + 10]).unwrap();
        c.execute("INSERT INTO nap (start, end) VALUES (?1, ?2)", [day("2026-05-05") + 80_000, day("2026-05-07") + 5]).unwrap();
        assert_eq!(days_on(&c, day("2026-05-20")).unwrap(), ["2026-05-01", "2026-05-02", "2026-05-03", "2026-05-04", "2026-05-05", "2026-05-07"]);
    }

    #[test]
    fn events_as_windows_writes_them() {
        let xml = |provider: &str, id: u32, at: &str, rest: &str| format!(
            "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='{provider}' Guid='{{0}}'/><EventID Qualifiers='32768'>{id}</EventID><Version>0</Version><TimeCreated SystemTime='{at}'/><EventRecordID>7</EventRecordID><Computer>Made up</Computer></System>{rest}</Event>");
        let at = time("2026-12-27T16:00:19Z").unwrap();
        let one = |p: &str, id: u32, rest: &str| event(&xml(p, id, "2026-12-27T16:00:19.5000000Z", rest)).map(|e| (e.at, e.what));
        assert_eq!(one("Microsoft-Windows-Kernel-Boot", 27, "<EventData><Data Name='BootType'>1</Data></EventData>"), Some((at, Start(1))));
        assert_eq!(one("Microsoft-Windows-Kernel-Boot", 27, "<EventData><Data Name='BootType'>0x2</Data></EventData>"), Some((at, Start(2))));
        assert_eq!(one("Microsoft-Windows-Kernel-General", 13, ""), Some((at, Off)));
        assert_eq!(one("Microsoft-Windows-Kernel-General", 1, "<EventData><Data Name='NewTime'>2026-12-27T16:00:30.5000000Z</Data><Data Name='OldTime'>2026-12-27T16:00:19.7575995Z</Data></EventData>"), Some((at, Clock(at, at + 11))));
        assert_eq!(one("Microsoft-Windows-Power-Troubleshooter", 1, "<EventData><Data Name='SleepTime'>2026-12-26T01:15:49.6262899Z</Data><Data Name='WakeTime'>2026-12-27T16:00:19.6441350Z</Data></EventData>"), Some((at, Woke(at))));
        assert_eq!(one("EventLog", 6008, "<EventData><Data>8:10:35</Data><Binary>EA070C0000001B0008000A0023006400EA070C0000001B000F000A0023006400600900003C000000</Binary></EventData>"),
            Some((at, LastAlive(time("2026-12-27T15:10:35Z").unwrap()))));
        assert_eq!(one("EventLog", 6008, "<EventData><Binary>EA07</Binary></EventData>"), None);
        // Another program's event with the same number.
        assert_eq!(one("e2fnexpress", 27, ""), None);
        assert!(event("<Event>").is_none());
    }
}
