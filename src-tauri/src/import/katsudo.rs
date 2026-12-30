//! Another PC's Katsudō: its own history (its tracking, and what it imported for itself) comes
//! in as a device of its own, so its days add to this PC's instead of competing with them.
//! Importing the same PC again replaces what came from it before. App and window ids are
//! matched by name. Its tags and rules aren't copied (this PC's apply to everything), nor its
//! pointer heatmap (other monitors) or per-app key counts.

use super::{fmt_count, stat, Ctx, ScanResult, Stat};
use crate::words::{fill, key, tr};
use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;

pub const KIND: &str = "katsudo";

/// A database's own identity: (device id, computer name).
pub fn identity(conn: &Connection) -> (String, String) {
    let meta = |k: &str| conn.query_row("SELECT value FROM meta WHERE key = ?1", [k], |r| r.get::<_, String>(0)).optional().ok().flatten();
    let id = meta("device_id").unwrap_or_else(|| {
        // Before 1.0 there was no id: the database's creation time stands in for one.
        let born: i64 = conn.query_row("SELECT created_at FROM source WHERE id = 1", [], |r| r.get(0)).unwrap_or(0);
        format!("legacy-{born}")
    });
    (id, meta("device_name").unwrap_or_else(|| "Another PC".into()))
}

/// The other database's sources that describe that PC itself.
fn own_sources(src: &Connection) -> Result<Vec<(i64, String, String)>> {
    let has_device = src.prepare("SELECT 1 FROM pragma_table_info('source') WHERE name = 'device'")?.exists([])?;
    let sql = if has_device {
        "SELECT id, kind, label FROM source WHERE device = 'this-pc' ORDER BY id"
    } else {
        "SELECT id, kind, label FROM source ORDER BY id"
    };
    Ok(src.prepare(sql)?.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?)
}

fn in_list(ids: &[i64]) -> String {
    ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",")
}

pub fn scan(src: &Connection, ours: &Connection, path: &str) -> Result<ScanResult> {
    if !super::has_table(src, "segment") || !super::has_table(src, "input_hour") {
        return Err(anyhow!(tr("That isn't a Katsudō database.")));
    }
    let (id, name) = identity(src);
    if id == identity(ours).0 {
        return Err(anyhow!(tr("That's this PC's own database: export it on your other PC and import that file here.")));
    }
    let own = own_sources(src)?;
    let ids = in_list(&own.iter().map(|s| s.0).collect::<Vec<_>>());
    let (first, last): (Option<String>, Option<String>) = src.query_row(
        &format!("SELECT MIN(d), MAX(d) FROM (SELECT MIN(day) AS d FROM input_hour WHERE source IN ({ids}) UNION ALL SELECT MAX(day) FROM input_hour WHERE source IN ({ids})
                  UNION ALL SELECT date(MIN(start), 'unixepoch', 'localtime') FROM segment WHERE source IN ({ids}) UNION ALL SELECT date(MAX(start), 'unixepoch', 'localtime') FROM segment WHERE source IN ({ids}))"),
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let days: i64 = src.query_row(&format!("SELECT COUNT(DISTINCT day) FROM input_hour WHERE source IN ({ids})"), [], |r| r.get(0))?;
    let keys: i64 = src.query_row(&format!("SELECT COALESCE(SUM(keys), 0) FROM input_hour WHERE source IN ({ids})"), [], |r| r.get(0))?;
    let active: i64 = src.query_row(&format!("SELECT COALESCE(SUM(end - start), 0) FROM segment WHERE lane = 0 AND ref = 1 AND source IN ({ids})"), [], |r| r.get(0))?;
    let before: Option<i64> = ours
        .query_row("SELECT MAX(created_at) FROM source WHERE device = ?1", [format!("pc:{id}")], |r| r.get(0))
        .optional()?
        .flatten();
    Ok(ScanResult {
        kind: KIND.into(),
        path: path.into(),
        first_day: first,
        last_day: last,
        days,
        stats: vec![
            stat(key("PC"), &name),
            stat(key("Active time"), format!("{} h", fmt_count(active / 3600))),
            stat(key("Keys"), fmt_count(keys)),
            stat(key("Sources"), own.iter().map(|s| s.2.clone()).collect::<Vec<_>>().join(", ")),
        ],
        notes: vec![fill("{name}'s history comes in as its own PC: its keys, clicks and network add to this PC's, and time spent on both at once counts once.", &[("name", &name)])],
        overlap_days: 0,
        previous_import: before,
    })
}

/// Copy rows from `src` to `tx`, `batch` at a time, reporting progress.
fn copy(src: &Connection, select: &str, ctx: &Ctx, phase: &str, mut each: impl FnMut(&rusqlite::Row) -> Result<()>) -> Result<u64> {
    let mut stmt = src.prepare(select)?;
    let mut rows = stmt.query([])?;
    let mut n = 0u64;
    while let Some(r) = rows.next()? {
        each(r)?;
        n += 1;
        if n % 50_000 == 0 {
            ctx.report(phase, n, 0)?;
        }
    }
    Ok(n)
}

/// The same PC may already be here from a WhatPulse account, as a computer of the same name.
/// That is one PC, not two: put the account's rows on this device, where this fuller history
/// stands on the days both cover. Returns how many of the account's days gave way.
fn join_account(tx: &Connection, device: &str, name: &str) -> Result<i64> {
    tx.execute(
        "UPDATE source SET device = ?1 WHERE kind = ?2 AND device LIKE 'whatpulse:%' AND lower(label) = lower(?3)",
        params![device, super::whatpulse_api::KIND, format!("WhatPulse · {name}")],
    )?;
    super::whatpulse_api::yield_days(tx)
}

pub fn import(src: &Connection, tx: &Connection, ctx: &Ctx, path: &str) -> Result<Vec<Stat>> {
    let mut stats = copy_pc(src, tx, ctx, path)?;
    let (id, name) = identity(src);
    let replaced = join_account(tx, &format!("pc:{id}"), &name)?;
    if replaced > 0 {
        stats.push(stat(key("WhatPulse account days it replaces"), fmt_count(replaced)));
    }
    Ok(stats)
}

// A sync file is a full snapshot. Only resolve names actually referenced by
// this PC's own rows. An unrelated third PC may also be in that snapshot.
fn names_for(src: &Connection, ids: &str) -> Result<(String, String)> {
    let mut apps = format!("SELECT id, key, name, path FROM app WHERE id IN (
        SELECT ref FROM segment WHERE lane = 1 AND source IN ({ids})
        UNION SELECT app_id FROM segment WHERE app_id IS NOT NULL AND source IN ({ids})
        UNION SELECT app_id FROM input_hour WHERE source IN ({ids})");
    if super::has_table(src, "rhythm_session") {
        apps.push_str(" UNION SELECT app_id FROM rhythm_session");
        if src.prepare("SELECT 1 FROM pragma_table_info('rhythm_session') WHERE name = 'source'")?.exists([])? {
            apps.push_str(" WHERE source = 1");
        }
    }
    apps.push(')');
    let titles = format!("SELECT id, text FROM title WHERE id IN (
        SELECT ref FROM segment WHERE lane IN (2, 3) AND source IN ({ids}))");
    Ok((apps, titles))
}

#[test]
fn another_pcs_private_labels_do_not_follow_an_import() -> Result<()> {
    let c = Connection::open_in_memory()?;
    crate::db::migrate(&c)?;
    c.execute_batch("INSERT INTO title VALUES (1,'day'),(2,'not shared'),(3,'tag'),(4,'unused');
        INSERT INTO app VALUES (1,'a','A',NULL),(2,'b','B',NULL),(3,'c','C',NULL);
        INSERT INTO segment (lane,start,end,ref,app_id,source) VALUES
        (1,1,2,1,NULL,1),(2,1,2,1,3,1),(2,2,3,2,2,2),(3,2,3,3,NULL,1);")?;
    let (apps, titles) = names_for(&c, "1")?;
    for sql in [apps, titles] {
        let mut rows = c.prepare(&sql)?.query_map([], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        rows.sort();
        assert_eq!(rows, [1, 3]);
    }
    Ok(())
}

fn copy_pc(src: &Connection, tx: &Connection, ctx: &Ctx, path: &str) -> Result<Vec<Stat>> {
    let (id, name) = identity(src);
    if id == identity(tx).0 {
        return Err(anyhow!(tr("That's this PC's own database.")));
    }
    let device = format!("pc:{id}");
    // Replace what came from this PC's own Katsudō before (a WhatPulse account's rows for the
    // same PC are a different import, and stay).
    let old: Vec<i64> = tx.prepare("SELECT id FROM source WHERE device = ?1 AND kind = ?2")?.query_map(params![device, KIND], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    for s in &old {
        for table in ["segment", "input_hour", "key_day", "net_hour", "uptime_hour", "undated", "mouse_cell", "rhythm_session", "pad_day"] {
            tx.execute(&format!("DELETE FROM {table} WHERE source = ?1"), [s])?;
        }
        tx.execute("DELETE FROM source WHERE id = ?1", [s])?;
        crate::db::mark_titles_stale(tx)?;
    }

    // Its sources, as sources of that device here.
    let mut sources: HashMap<i64, i64> = HashMap::new();
    for (sid, _kind, label) in own_sources(src)? {
        tx.execute(
            "INSERT INTO source (kind, label, path, created_at, device) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![KIND, format!("{name} · {label}"), path, crate::db::now_secs(), device],
        )?;
        sources.insert(sid, tx.last_insert_rowid());
    }
    if sources.is_empty() {
        return Err(anyhow!(tr("That database has no history of its own.")));
    }
    let ids = in_list(&sources.keys().copied().collect::<Vec<_>>());

    let (app_names, title_names) = names_for(src, &ids)?;
    // Apps and window titles, matched by key and text.
    ctx.report(tr("Matching apps"), 0, 1)?;
    let mut apps: HashMap<i64, i64> = HashMap::new();
    {
        let mut ins = tx.prepare("INSERT OR IGNORE INTO app (key, name, path) VALUES (?1, ?2, ?3)")?;
        let mut get = tx.prepare("SELECT id FROM app WHERE key = ?1")?;
        copy(src, &app_names, ctx, tr("Matching apps"), |r| {
            let key: String = r.get(1)?;
            ins.execute(params![key, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?])?;
            apps.insert(r.get(0)?, get.query_row([&key], |x| x.get(0))?);
            Ok(())
        })?;
    }
    let mut titles: HashMap<i64, i64> = HashMap::new();
    {
        let mut ins = tx.prepare("INSERT OR IGNORE INTO title (text) VALUES (?1)")?;
        let mut get = tx.prepare("SELECT id FROM title WHERE text = ?1")?;
        copy(src, &title_names, ctx, tr("Matching windows"), |r| {
            let text: String = r.get(1)?;
            ins.execute([&text])?;
            titles.insert(r.get(0)?, get.query_row([&text], |x| x.get(0))?);
            Ok(())
        })?;
    }
    let app = |id: i64| apps.get(&id).copied().unwrap_or(0);

    // The timeline.
    let segments = {
        let mut ins = tx.prepare("INSERT INTO segment (lane, start, end, ref, app_id, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
        copy(src, &format!("SELECT lane, start, end, ref, app_id, source FROM segment WHERE source IN ({ids})"), ctx, tr("Timeline"), |r| {
            let lane: i64 = r.get(0)?;
            let rf: i64 = r.get(3)?;
            let rf = match lane {
                crate::db::LANE_APP => app(rf),
                crate::db::LANE_DOC | crate::db::LANE_TAG => titles.get(&rf).copied().unwrap_or(0),
                _ => rf,
            };
            let app_id: Option<i64> = r.get::<_, Option<i64>>(4)?.map(app);
            ins.execute(params![lane, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, rf, app_id, sources[&r.get::<_, i64>(5)?]])?;
            Ok(())
        })?
    };
    // Input, network and uptime per hour, keys per day.
    let mut keys = 0i64;
    {
        let mut ins = tx.prepare("INSERT OR REPLACE INTO input_hour (day, hour, source, app_id, keys, clicks, scrolls, distance_m) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")?;
        copy(src, &format!("SELECT day, hour, source, app_id, keys, clicks, scrolls, distance_m FROM input_hour WHERE source IN ({ids})"), ctx, tr("Keys and clicks"), |r| {
            let k: i64 = r.get(4)?;
            keys += k;
            let a: i64 = r.get(3)?;
            ins.execute(params![r.get::<_, String>(0)?, r.get::<_, i64>(1)?, sources[&r.get::<_, i64>(2)?], if a == 0 { 0 } else { app(a) }, k,
                r.get::<_, i64>(5)?, r.get::<_, i64>(6)?, r.get::<_, f64>(7)?])?;
            Ok(())
        })?;
        let mut ins = tx.prepare("INSERT OR REPLACE INTO key_day (day, source, key, count) VALUES (?1, ?2, ?3, ?4)")?;
        copy(src, &format!("SELECT day, source, key, count FROM key_day WHERE source IN ({ids})"), ctx, tr("Keys"), |r| {
            ins.execute(params![r.get::<_, String>(0)?, sources[&r.get::<_, i64>(1)?], r.get::<_, String>(2)?, r.get::<_, i64>(3)?])?;
            Ok(())
        })?;
        for table in ["net_hour", "uptime_hour"] {
            let cols = if table == "net_hour" { "download, upload" } else { "ms" };
            let n = if table == "net_hour" { 2 } else { 1 };
            let mut ins = tx.prepare(&format!("INSERT OR REPLACE INTO {table} (day, hour, source, {cols}) VALUES (?1, ?2, ?3, ?4{})", if n == 2 { ", ?5" } else { "" }))?;
            copy(src, &format!("SELECT day, hour, source, {cols} FROM {table} WHERE source IN ({ids})"), ctx, tr("Network and uptime"), |r| {
                let (day, hour, s): (String, i64, i64) = (r.get(0)?, r.get(1)?, sources[&r.get::<_, i64>(2)?]);
                if n == 2 {
                    ins.execute(params![day, hour, s, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?])?;
                } else {
                    ins.execute(params![day, hour, s, r.get::<_, i64>(3)?])?;
                }
                Ok(())
            })?;
        }
        // An older Katsudō there doesn't have controllers yet.
        if super::has_table(src, "pad_day") {
            let mut ins = tx.prepare("INSERT INTO pad_day (day, source, app_id, kind, button, count) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                ON CONFLICT (day, source, app_id, kind, button) DO UPDATE SET count = count + excluded.count")?;
            copy(src, &format!("SELECT day, source, app_id, kind, button, count FROM pad_day WHERE source IN ({ids})"), ctx, tr("Controllers"), |r| {
                let a: i64 = r.get(2)?;
                ins.execute(params![r.get::<_, String>(0)?, sources[&r.get::<_, i64>(1)?], if a == 0 { 0 } else { app(a) }, r.get::<_, i64>(3)?, r.get::<_, String>(4)?, r.get::<_, i64>(5)?])?;
                Ok(())
            })?;
        }
        if super::has_table(src, "undated") {
            let mut ins = tx.prepare("INSERT OR REPLACE INTO undated (source, keys, clicks, scrolls, distance_m, download, upload, uptime_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")?;
            copy(src, &format!("SELECT source, keys, clicks, scrolls, distance_m, download, upload, uptime_ms FROM undated WHERE source IN ({ids})"), ctx, tr("Lifetime totals"), |r| {
                ins.execute(params![sources[&r.get::<_, i64>(0)?], r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?, r.get::<_, f64>(4)?,
                    r.get::<_, i64>(5)?, r.get::<_, i64>(6)?, r.get::<_, i64>(7)?])?;
                Ok(())
            })?;
        }
    }
    // Rhythm sessions (Katsudō's own tracking on that PC).
    let mut sessions = 0;
    if super::has_table(src, "rhythm_session") {
        let native = sources.get(&crate::db::NATIVE_SOURCE).copied();
        if let Some(native) = native {
            let mut ins = tx.prepare("INSERT INTO rhythm_session (app_id, start, end, keys, peak_kps, best_stream, streams, series, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)")?;
            let own_only = if src.prepare("SELECT 1 FROM pragma_table_info('rhythm_session') WHERE name = 'source'")?.exists([])? { " WHERE source = 1" } else { "" };
            sessions = copy(src, &format!("SELECT app_id, start, end, keys, peak_kps, best_stream, streams, series FROM rhythm_session{own_only}"), ctx, tr("Rhythm sessions"), |r| {
                ins.execute(params![app(r.get(0)?), r.get::<_, f64>(1)?, r.get::<_, f64>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?, r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?, r.get::<_, Vec<u8>>(7)?, native])?;
                Ok(())
            })?;
        }
    }
    Ok(vec![
        stat(key("PC"), &name),
        stat(key("Timeline segments"), fmt_count(segments as i64)),
        stat(key("Keys"), fmt_count(keys)),
        stat(key("Rhythm sessions"), fmt_count(sessions as i64)),
    ])
}
