//! Backups: compact, verified snapshots of the database in `<data>/backups/`.
//!
//! A snapshot is written with `VACUUM INTO` on its own connection (so tracking and the UI
//! keep running), then reopened read-only and checked with `PRAGMA quick_check`. The log
//! lives in `backups/index.json`, outside the database, so a restore can't rewrite it.

use crate::problem_list::Problem;
use crate::trouble;
use anyhow::{anyhow, Result};
use chrono::{Datelike, Local, TimeZone};
use rusqlite::{Connection, OpenFlags, MAIN_DB};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackupInfo {
    pub file: String,
    pub created_at: i64,
    pub size: u64,
    pub verified: bool,
    pub kind: String,
    pub note: Option<String>,
}

pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("backups")
}

fn index_path(data_dir: &Path) -> PathBuf {
    dir(data_dir).join("index.json")
}

/// One snapshot at a time: two would each write the log without the other's entry.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

pub fn list(data_dir: &Path) -> Vec<BackupInfo> {
    load(data_dir).unwrap_or_default()
}

/// The log, newest first. No log at all is an empty one; one that can't be read is an error, so
/// it is never mistaken for empty and written over.
fn load(data_dir: &Path) -> Result<Vec<BackupInfo>> {
    let mut items: Vec<BackupInfo> = match std::fs::read(index_path(data_dir)) {
        Ok(b) => serde_json::from_slice(&b)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    items.retain(|b| dir(data_dir).join(&b.file).exists());
    items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(items)
}

/// When and why a snapshot was taken, from its name.
fn named(file: &str) -> Option<(i64, &'static str)> {
    let stem = file.strip_prefix("katsudo-")?.strip_suffix(".db")?;
    let kind = ["nightly", "manual", "pre-import", "pre-restore", "pre-sync"].into_iter().find(|k| stem.ends_with(&format!("-{k}")))?;
    let at = chrono::NaiveDateTime::parse_from_str(stem.get(..15)?, "%Y%m%d-%H%M%S").ok()?;
    Some((Local.from_local_datetime(&at).earliest()?.timestamp(), kind))
}

/// If the log is missing or damaged, make it again from the snapshots in the folder, checking
/// each one, so they can still be restored. Their names say when and why they were taken.
pub fn recover(data_dir: &Path) -> Result<()> {
    let damaged = match std::fs::read(index_path(data_dir)) {
        Ok(b) => serde_json::from_slice::<Vec<BackupInfo>>(&b).is_err(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    if !damaged || !dir(data_dir).is_dir() {
        return Ok(());
    }
    let mut items = Vec::new();
    for entry in std::fs::read_dir(dir(data_dir))?.flatten() {
        let file = entry.file_name().to_string_lossy().into_owned();
        let Some((at, kind)) = named(&file) else { continue };
        let check = verify(&entry.path());
        items.push(BackupInfo {
            created_at: at,
            size: entry.metadata().map(|m| m.len()).unwrap_or(0),
            verified: check.is_ok(),
            kind: kind.to_string(),
            note: check.err().map(|e| e.to_string()),
            file,
        });
    }
    items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    if items.is_empty() && !index_path(data_dir).exists() {
        return Ok(());
    }
    save_index(data_dir, &items)
}

fn save_index(data_dir: &Path, items: &[BackupInfo]) -> Result<()> {
    let tmp = index_path(data_dir).with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(items)?)?;
    std::fs::rename(tmp, index_path(data_dir))?;
    Ok(())
}

/// A compact copy of the database at `dest`. Nothing is left behind if it fails.
fn copy_to(db_path: &Path, dest: &Path) -> Result<()> {
    let _ = std::fs::remove_file(dest);
    let src = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    src.busy_timeout(Duration::from_secs(30))?;
    if let Err(e) = src.execute("VACUUM INTO ?1", [dest.to_string_lossy()]) {
        let _ = std::fs::remove_file(dest);
        return Err(e.into());
    }
    Ok(())
}

/// A checked copy of the database at `dest`, written beside it first and moved into place, so
/// a sync tool never picks up half a file.
pub fn export_to(db_path: &Path, dest: &Path) -> Result<()> {
    let tmp = dest.with_extension("partial");
    copy_to(db_path, &tmp)?;
    let done = verify(&tmp).and_then(|_| Ok(std::fs::rename(&tmp, dest)?));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Snapshot the database at `db_path`. `kind` is "nightly", "manual", "pre-import", "pre-restore"
/// or "pre-sync".
pub fn run(db_path: &Path, data_dir: &Path, kind: &str) -> Result<BackupInfo> {
    run_keeping(db_path, data_dir, kind, None).inspect_err(|e| trouble::failed_db(Problem::Backup, e))
}

/// As `run`, but the snapshot named `protect` survives the pruning that follows.
fn run_keeping(db_path: &Path, data_dir: &Path, kind: &str, protect: Option<&str>) -> Result<BackupInfo> {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::create_dir_all(dir(data_dir))?;
    recover(data_dir)?;
    let mut items = load(data_dir)?;
    let now = Local::now();
    // Two snapshots in one second get different names; VACUUM INTO refuses an existing file.
    let mut file = format!("katsudo-{}-{kind}.db", now.format("%Y%m%d-%H%M%S"));
    let mut n = 1;
    while dir(data_dir).join(&file).exists() {
        n += 1;
        file = format!("katsudo-{}-{n}-{kind}.db", now.format("%Y%m%d-%H%M%S"));
    }
    let path = dir(data_dir).join(&file);

    // Written under another name first, so a snapshot cut short never looks like a whole one.
    let partial = dir(data_dir).join("snapshot.partial");
    copy_to(db_path, &partial)?;
    std::fs::rename(&partial, &path)?;

    let (verified, note) = match verify(&path) {
        Ok(()) => (true, None),
        Err(e) => {
            trouble::failed(Problem::BackupCheck, &e);
            (false, Some(e.to_string()))
        }
    };
    let info = BackupInfo {
        file,
        created_at: now.timestamp(),
        size: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
        verified,
        kind: kind.to_string(),
        note,
    };
    items.insert(0, info.clone());
    let items = prune(data_dir, items, protect);
    save_index(data_dir, &items)?;
    Ok(info)
}

fn verify(path: &Path) -> Result<()> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if check != "ok" {
        return Err(anyhow!("integrity check: {check}"));
    }
    let sources: i64 = conn.query_row("SELECT COUNT(*) FROM source", [], |r| r.get(0))?;
    if sources == 0 {
        return Err(anyhow!("the snapshot has no sources table rows"));
    }
    Ok(())
}

/// Keep the newest snapshot per day for 14 days and per week for 8 weeks, plus the
/// three newest safety snapshots (pre-import, pre-restore) and the newest one taken before a
/// sync, which happens every few hours and must not push the others out. Of those that failed
/// their check only the newest stays, and never in a good one's place. Delete the rest.
fn prune(data_dir: &Path, items: Vec<BackupInfo>, protect: Option<&str>) -> Vec<BackupInfo> {
    let mut keep = Vec::new();
    let (mut days, mut weeks) = (HashSet::new(), HashSet::new());
    let (mut safety, mut sync, mut weekly, mut failed) = (0, 0, 0, 0);
    for b in items {
        let dt = Local.timestamp_opt(b.created_at, 0).single().unwrap_or_else(Local::now);
        let day = dt.date_naive();
        let week = (dt.iso_week().year(), dt.iso_week().week());
        let keep_it = if protect == Some(b.file.as_str()) {
            true
        } else if !b.verified {
            failed += 1;
            failed <= 1
        } else if b.kind == "pre-sync" {
            sync += 1;
            sync <= 1
        } else if b.kind.starts_with("pre-") {
            safety += 1;
            safety <= 3
        } else if days.len() < 14 && days.insert(day) {
            weeks.insert(week);
            true
        } else if weekly < 8 && weeks.insert(week) {
            weekly += 1;
            true
        } else {
            false
        };
        if keep_it {
            keep.push(b);
        } else {
            let _ = std::fs::remove_file(dir(data_dir).join(&b.file));
        }
    }
    keep
}

/// `katsudo.db-wal` for `katsudo.db`: the newest changes, which SQLite keeps beside the database.
fn wal(db: &Path) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push("-wal");
    name.into()
}

/// A free name beside the database for a damaged one. Nothing ever deletes these: they may hold hours
/// that no snapshot has.
fn damaged_name(data_dir: &Path) -> PathBuf {
    let stem = format!("katsudo-damaged-{}", Local::now().format("%Y%m%d-%H%M%S"));
    (1..).map(|n| data_dir.join(if n == 1 { format!("{stem}.db") } else { format!("{stem}-{n}.db") })).find(|p| !p.exists()).expect("a free name")
}

/// A damaged database copied as it is, while it's open. SQLite can't make a snapshot of one.
fn copy_damaged(db_path: &Path, data_dir: &Path) -> Result<PathBuf> {
    let kept = damaged_name(data_dir);
    let copied = std::fs::copy(db_path, &kept).and_then(|_| if std::fs::metadata(wal(db_path)).is_ok_and(|m| m.len() > 0) { std::fs::copy(wal(db_path), wal(&kept)).map(|_| ()) } else { Ok(()) });
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&kept);
        let _ = std::fs::remove_file(wal(&kept));
        let text = format!("The database is damaged. Katsudō keeps a copy of it before it restores, and that copy couldn't be made, so nothing was changed. Check that the disk isn't full. ({e})");
        return Err(anyhow::Error::from(e).context(text));
    }
    Ok(kept)
}

/// The newest snapshot that passes its check now, for a database that can't be opened: its file and when
/// it was taken. From the folder itself, since the list may be damaged too. One taken before a restore
/// holds what someone chose to go back from, so it comes last.
pub fn newest_good(data_dir: &Path) -> Option<(String, i64)> {
    let mut all: Vec<_> = std::fs::read_dir(dir(data_dir)).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter_map(|f| named(&f).map(|(at, kind)| (kind == "pre-restore", std::cmp::Reverse(at), f))).collect();
    all.sort();
    all.into_iter().find(|(_, _, f)| verify(&dir(data_dir).join(f)).is_ok()).map(|(_, at, f)| (f, at.0))
}

/// Nothing where the database should be. Opening it would start a new, empty history.
pub fn missing(db_path: &Path) -> bool {
    match std::fs::metadata(db_path) {
        Ok(m) => m.len() == 0,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Puts a snapshot in the place of a database that can't be opened, and that nothing has open. The
/// damaged file stays beside it under another name, which is the answer.
pub fn replace_damaged(db_path: &Path, data_dir: &Path, file: &str) -> Result<PathBuf> {
    // Whole and checked before anything of the old one moves.
    let new = data_dir.join("katsudo.restoring");
    let ready = || -> Result<()> {
        std::fs::copy(dir(data_dir).join(file), &new)?;
        let mut mark = std::fs::metadata(&new)?.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        mark.set_readonly(false);
        std::fs::set_permissions(&new, mark)?;
        std::fs::OpenOptions::new().write(true).open(&new)?.sync_all()?;
        verify(&new)
    };
    let done = ready().and_then(|_| swap(db_path, &new, &damaged_name(data_dir)));
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    done
}

/// `new` becomes the database, and what was there becomes `kept`, with its newest changes. All or nothing.
fn swap(db_path: &Path, new: &Path, kept: &Path) -> Result<PathBuf> {
    // A second name for the same file needs no reading, which a failing disk may refuse, and leaves no
    // moment without a database. Some drives can't do it: then it gets the other name.
    let linked = std::fs::hard_link(db_path, kept).is_ok();
    let (mut moved, mut moved_wal) = (false, false);
    let mut steps = || -> std::io::Result<()> {
        // Before the new one is there: these changes must never be applied to it.
        if wal(db_path).exists() {
            std::fs::rename(wal(db_path), wal(kept))?;
            moved_wal = true;
        }
        if !linked && db_path.exists() {
            std::fs::rename(db_path, kept)?;
            moved = true;
        }
        std::fs::rename(new, db_path)
    };
    if let Err(e) = steps() {
        let back = !moved || std::fs::rename(kept, db_path).is_ok();
        let back = back && (!moved_wal || std::fs::rename(wal(kept), wal(db_path)).is_ok());
        if back && linked {
            let _ = std::fs::remove_file(kept); // the second name only
        }
        return Err(e.into());
    }
    Ok(kept.into())
}

/// Replace the live database with a snapshot. A pre-restore snapshot is taken first. Of a damaged
/// database that isn't possible: then the file is copied as it is, and the answer is the copy.
pub fn restore(write: &mut Connection, db_path: &Path, data_dir: &Path, file: &str) -> Result<Option<PathBuf>> {
    if file.contains(['/', '\\']) || !file.ends_with(".db") {
        return Err(anyhow!("not a backup file name: {file}"));
    }
    let path = dir(data_dir).join(file);
    verify(&path)?;
    let damaged = match run_keeping(db_path, data_dir, "pre-restore", Some(file)) {
        Ok(b) => !b.verified, // SQLite can copy some damaged files without noticing, and leave things out
        Err(e) if crate::db::damaged(&e) => true,
        Err(e) if crate::db::unreadable(&e) => return Err(e.context("A part of the database can't be read, so nothing was changed. The disk may be failing")),
        Err(e) => return Err(e),
    };
    // Opening a missing file would create an empty one and restore that: look again.
    if !path.is_file() {
        return Err(anyhow!("the snapshot {file} is no longer there"));
    }
    verify(&path)?;
    let mut kept = None;
    if damaged {
        trouble::note(Problem::Damaged, crate::problems::Detail::None);
        kept = Some(copy_damaged(db_path, data_dir)?);
    }
    let done = write.restore(MAIN_DB, &path, None::<fn(rusqlite::backup::Progress)>).map_err(anyhow::Error::from).and_then(|_| {
        write.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        // An older snapshot may predate columns this version reads.
        crate::db::migrate(write)?;
        if damaged { verify(db_path) } else { Ok(()) }
    });
    match (done, kept) {
        (Ok(()), kept) => Ok(kept),
        (Err(e), Some(copy)) if crate::db::busy(&e) && std::fs::metadata(&copy).is_ok_and(|c| std::fs::metadata(db_path).is_ok_and(|d| d.len() == c.len())) && verify(db_path).is_err() => {
            // Still the damaged one, so this copy is of no use, and every try would leave another.
            let _ = std::fs::remove_file(&copy);
            let _ = std::fs::remove_file(wal(&copy));
            Err(e.context("Katsudō is still using its database, so nothing was changed. Wait for an import or a sync to finish, then try again"))
        }
        (Err(e), Some(copy)) => {
            let text = format!("The backup couldn't be restored completely. The damaged database is kept as {}. ({e})", copy.file_name().unwrap_or_default().to_string_lossy());
            Err(e.context(text))
        }
        (Err(e), None) => Err(e),
    }
}

/// Once a day (when enabled), take the nightly snapshot.
pub fn start_scheduler(db_path: PathBuf, data_dir: PathBuf, read: Arc<Mutex<Connection>>) {
    std::thread::Builder::new()
        .name("katsudo-backup".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_secs(60));
            {
                let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
                if let Err(e) = recover(&data_dir) {
                    trouble::failed(Problem::BackupList, &e);
                }
            }
            let enabled = read.lock().map(|c| crate::db::get_bool(&c, "nightly_backup", true)).unwrap_or(true);
            let last = list(&data_dir)
                .into_iter()
                .filter(|b| b.kind == "nightly" || b.kind == "manual")
                .map(|b| b.created_at)
                .max()
                .unwrap_or(0);
            if enabled && crate::db::now_secs() - last > 23 * 3600 {
                let _ = run(&db_path, &data_dir, "nightly"); // a failure is noted there
                std::thread::sleep(Duration::from_secs(600));
            }
        })
        .expect("spawn backup scheduler");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> (std::path::PathBuf, std::path::PathBuf, Connection) {
        let data = std::env::temp_dir().join(format!("katsudo-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).unwrap();
        let db_path = data.join("katsudo.db");
        let conn = crate::db::open(&db_path).unwrap();
        crate::db::migrate(&conn).unwrap();
        (data, db_path, conn)
    }

    /// Restoring the oldest safety snapshot used to prune it first (the snapshot taken before
    /// the restore made one too many), and an empty file was then restored over everything.
    #[test]
    fn restoring_the_oldest_safety_snapshot_keeps_it_and_the_data() {
        let (data, db_path, mut conn) = scratch("restore");
        conn.execute("INSERT INTO meta (key, value) VALUES ('marker', 'first')", []).unwrap();
        let oldest = run(&db_path, &data, "pre-import").unwrap();
        conn.execute("UPDATE meta SET value = 'later' WHERE key = 'marker'", []).unwrap();
        // The same second, the same kind: each still gets a file of its own.
        run(&db_path, &data, "pre-import").unwrap();
        run(&db_path, &data, "pre-import").unwrap();
        restore(&mut conn, &db_path, &data, &oldest.file).unwrap();
        let marker: String = conn.query_row("SELECT value FROM meta WHERE key = 'marker'", [], |r| r.get(0)).unwrap();
        assert_eq!(marker, "first");
        assert!(dir(&data).join(&oldest.file).exists());
        drop(conn);
        let _ = std::fs::remove_dir_all(&data);
    }

    fn marker(conn: &Connection) -> String {
        conn.query_row("SELECT value FROM meta WHERE key = 'marker'", [], |r| r.get(0)).unwrap()
    }

    /// Writes over a page of the file, as a failing disk would.
    fn break_page(db_path: &Path, page: u64) {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::OpenOptions::new().write(true).open(db_path).unwrap();
        f.seek(SeekFrom::Start((page - 1) * 4096)).unwrap();
        f.write_all(&[0xde; 4096]).unwrap();
    }

    fn kept_files(data: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(data).unwrap().flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().contains("katsudo-damaged-")).collect()
    }

    /// The safety snapshot of a damaged database fails, and that used to stop the restore.
    #[test]
    fn a_damaged_database_can_be_restored() {
        let (data, db_path, mut conn) = scratch("damaged");
        conn.execute_batch("CREATE TABLE filler (x TEXT); WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 3000) INSERT INTO filler SELECT hex(randomblob(100)) FROM n; INSERT INTO meta (key, value) VALUES ('marker', 'good');").unwrap();
        let good = run(&db_path, &data, "manual").unwrap();
        conn.execute("UPDATE meta SET value = 'later' WHERE key = 'marker'", []).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        let page: u32 = conn.query_row("SELECT rootpage FROM sqlite_master WHERE name = 'filler'", [], |r| r.get(0)).unwrap();
        drop(conn);
        break_page(&db_path, page.into());
        conn = crate::db::open(&db_path).unwrap();
        assert!(crate::db::damaged(&run(&db_path, &data, "manual").unwrap_err()));
        let before = std::fs::read(&db_path).unwrap();
        let kept = restore(&mut conn, &db_path, &data, &good.file).unwrap().expect("a copy of the damaged file");
        assert_eq!(marker(&conn), "good");
        assert_eq!(std::fs::read(&kept).unwrap(), before);
        // All is well again, and the next restore takes a normal snapshot first.
        let next = run(&db_path, &data, "manual").unwrap();
        assert!(restore(&mut conn, &db_path, &data, &next.file).unwrap().is_none());
        assert_eq!(kept_files(&data).len(), 1);
        drop(conn);
        let _ = std::fs::remove_dir_all(&data);
    }

    /// A file that SQLite can't open at all is put aside, with its newest changes, for the newest good snapshot.
    #[test]
    fn a_database_that_does_not_open_is_replaced() {
        let (data, db_path, conn) = scratch("replace");
        conn.execute("INSERT INTO meta (key, value) VALUES ('marker', 'older')", []).unwrap();
        run(&db_path, &data, "nightly").unwrap();
        conn.execute("UPDATE meta SET value = 'good' WHERE key = 'marker'", []).unwrap();
        let good = run(&db_path, &data, "pre-sync").unwrap();
        conn.execute("UPDATE meta SET value = 'left' WHERE key = 'marker'", []).unwrap();
        run(&db_path, &data, "pre-restore").unwrap();
        drop(conn);
        // A newer snapshot that is damaged itself, though its line says it's fine.
        let mut items = list(&data);
        let mut bad = good.clone();
        bad.file = "katsudo-20990101-000000-manual.db".into();
        bad.created_at += 100;
        std::fs::write(dir(&data).join(&bad.file), b"not a database").unwrap();
        items.insert(0, bad);
        save_index(&data, &items).unwrap();

        break_page(&db_path, 1);
        std::fs::write(wal(&db_path), b"changes").unwrap();
        let before = std::fs::read(&db_path).unwrap();
        let found = newest_good(&data).unwrap();
        // The same second: the one taken before a restore must not win.
        assert!(!found.0.contains("pre-restore"));
        // Nor does it take the list to find one.
        std::fs::write(index_path(&data), b"[]").unwrap();
        assert!(newest_good(&data).is_some());
        let mut mark = std::fs::metadata(dir(&data).join(&good.file)).unwrap().permissions();
        mark.set_readonly(true);
        std::fs::set_permissions(dir(&data).join(&good.file), mark.clone()).unwrap();
        let kept = replace_damaged(&db_path, &data, &good.file).unwrap();
        assert_eq!(std::fs::read(&kept).unwrap(), before);
        assert_eq!(std::fs::read(wal(&kept)).unwrap(), b"changes");
        assert!(!wal(&db_path).exists() && !data.join("katsudo.restoring").exists());
        let conn = crate::db::open(&db_path).unwrap();
        crate::db::migrate(&conn).unwrap();
        assert_eq!(marker(&conn), "good");
        drop(conn);
        // No database at all, only its newest changes: the same.
        std::fs::remove_file(&db_path).unwrap();
        std::fs::write(wal(&db_path), b"changes").unwrap();
        let kept = replace_damaged(&db_path, &data, &good.file).unwrap();
        assert!(!kept.exists() && wal(&kept).exists() && !wal(&db_path).exists());
        verify(&db_path).unwrap();
        #[allow(clippy::permissions_set_readonly_false)]
        mark.set_readonly(false);
        let _ = std::fs::set_permissions(dir(&data).join(&good.file), mark);
        let _ = std::fs::remove_dir_all(&data);
    }

    /// Some damage isn't noticed while the safety snapshot is made, only when it's checked.
    #[test]
    fn a_safety_snapshot_that_fails_its_check_is_not_enough() {
        let (data, db_path, mut conn) = scratch("unnoticed");
        let good = run(&db_path, &data, "manual").unwrap();
        // What the check looks for and copying doesn't: a table without its rows.
        conn.execute("DELETE FROM source", []).unwrap();
        let kept = restore(&mut conn, &db_path, &data, &good.file).unwrap();
        assert!(kept.is_some_and(|k| k.exists()));
        verify(&db_path).unwrap();
        drop(conn);
        let _ = std::fs::remove_dir_all(&data);
    }

    /// Each try that can't start yet takes its own copy away again.
    #[test]
    fn a_busy_database_leaves_no_copies() {
        let (data, db_path, mut conn) = scratch("busy");
        conn.execute_batch("CREATE TABLE filler (x TEXT); WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 3000) INSERT INTO filler SELECT hex(randomblob(100)) FROM n;").unwrap();
        let good = run(&db_path, &data, "manual").unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
        let page: u32 = conn.query_row("SELECT rootpage FROM sqlite_master WHERE name = 'filler'", [], |r| r.get(0)).unwrap();
        drop(conn);
        break_page(&db_path, page.into());
        conn = crate::db::open(&db_path).unwrap();
        let import = crate::db::open(&db_path).unwrap();
        import.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(restore(&mut conn, &db_path, &data, &good.file).unwrap_err().to_string().contains("try again"));
        assert!(kept_files(&data).is_empty());
        import.execute_batch("ROLLBACK").unwrap();
        assert!(restore(&mut conn, &db_path, &data, &good.file).unwrap().is_some());
        drop((conn, import));
        let _ = std::fs::remove_dir_all(&data);
    }

    /// Whatever stops it, the damaged database is where it was, with its changes.
    #[test]
    fn a_replacement_that_fails_changes_nothing() {
        use std::os::windows::fs::OpenOptionsExt;
        let (data, db_path, conn) = scratch("replace-fails");
        let good = run(&db_path, &data, "manual").unwrap();
        drop(conn);
        break_page(&db_path, 1);
        std::fs::write(wal(&db_path), b"changes").unwrap();
        let before = std::fs::read(&db_path).unwrap();
        let same = || {
            assert_eq!(std::fs::read(&db_path).unwrap(), before);
            assert_eq!(std::fs::read(wal(&db_path)).unwrap(), b"changes");
            assert!(kept_files(&data).is_empty() && !data.join("katsudo.restoring").exists());
        };
        assert!(replace_damaged(&db_path, &data, "katsudo-none.db").is_err());
        same();
        std::fs::write(dir(&data).join("broken.db"), b"not a database").unwrap();
        assert!(replace_damaged(&db_path, &data, "broken.db").is_err());
        same();
        // Another program holds it: reading and writing allowed, as SQLite does, but not replacing.
        let held = std::fs::OpenOptions::new().read(true).share_mode(3).open(&db_path).unwrap();
        assert!(replace_damaged(&db_path, &data, &good.file).is_err());
        same();
        drop(held);
        replace_damaged(&db_path, &data, &good.file).unwrap();
        let _ = std::fs::remove_dir_all(&data);
    }

    /// A damaged log is made again from the files, and a snapshot that fails its check never
    /// takes a good one's place.
    #[test]
    fn a_lost_log_comes_back_and_bad_snapshots_push_nothing_out() {
        let (data, db_path, conn) = scratch("recover");
        let good = run(&db_path, &data, "manual").unwrap();
        std::fs::write(dir(&data).join("katsudo-20260101-120000-nightly.db"), b"not a database").unwrap();
        std::fs::write(index_path(&data), b"{ half a fi").unwrap();
        assert!(list(&data).is_empty());
        recover(&data).unwrap();
        let items = list(&data);
        assert_eq!(items.iter().map(|b| (b.kind.as_str(), b.verified)).collect::<Vec<_>>(), [("manual", true), ("nightly", false)]);
        assert_eq!(items[0].created_at, good.created_at);
        let bad = |n: i64| BackupInfo { file: format!("bad{n}.db"), created_at: good.created_at + n, size: 0, verified: false, kind: "nightly".into(), note: None };
        let kept = prune(&data, vec![bad(2), bad(1), good.clone()], None);
        assert_eq!(kept.iter().map(|b| b.file.as_str()).collect::<Vec<_>>(), ["bad2.db", good.file.as_str()]);
        drop(conn);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn sync_snapshots_do_not_push_out_safety_ones() {
        let (data, db_path, conn) = scratch("prune");
        run(&db_path, &data, "pre-import").unwrap();
        run(&db_path, &data, "pre-restore").unwrap();
        for _ in 0..4 {
            run(&db_path, &data, "pre-sync").unwrap();
        }
        let kinds: Vec<String> = list(&data).into_iter().map(|b| b.kind).collect();
        assert_eq!(kinds.iter().filter(|k| *k == "pre-sync").count(), 1);
        assert_eq!(kinds.iter().filter(|k| *k == "pre-import" || *k == "pre-restore").count(), 2);
        drop(conn);
        let _ = std::fs::remove_dir_all(&data);
    }
}
