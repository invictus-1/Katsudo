//! Backups: compact, verified snapshots of the database in `<data>/backups/`.
//!
//! A snapshot is written with `VACUUM INTO` on its own connection (so tracking and the UI
//! keep running), then reopened read-only and checked with `PRAGMA quick_check`. The log
//! lives in `backups/index.json`, outside the database, so a restore can't rewrite it.

use crate::problem_list::Problem;
use crate::trouble;
use crate::words::{fill, tr};
use anyhow::{anyhow, Result};
use chrono::{Datelike, Local, TimeZone};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, MAIN_DB};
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
    items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    // Pruning acts on these names. Never let two rows keep and discard the same file.
    let mut seen = HashSet::new();
    let mut snapshots = Vec::new();
    for item in items {
        if snapshot_name(&item.file).is_some() && seen.insert(item.file.clone()) && dir(data_dir).join(&item.file).exists() {
            snapshots.push(item);
        }
    }
    Ok(snapshots)
}

/// Only names we write, optionally numbered when several are taken in one second.
fn snapshot_name(file: &str) -> Option<(chrono::NaiveDateTime, &'static str)> {
    let stem = file.strip_prefix("katsudo-")?.strip_suffix(".db")?;
    if !stem.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-') {
        return None;
    }
    let at = chrono::NaiveDateTime::parse_from_str(stem.get(..15)?, "%Y%m%d-%H%M%S").ok()?;
    let mut rest = stem.get(15..)?.strip_prefix('-')?;
    if rest.starts_with(|c: char| c.is_ascii_digit()) {
        let (number, kind) = rest.split_once('-')?;
        number.parse::<u32>().ok()?;
        rest = kind;
    }
    let kind = ["nightly", "manual", "pre-import", "pre-restore", "pre-sync", "synced", "synced-again"].into_iter().find(|k| *k == rest)?;
    Some((at, kind))
}

/// When and why a snapshot was taken, from its name.
fn named(file: &str) -> Option<(i64, &'static str)> {
    let (at, kind) = snapshot_name(file)?;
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
    use std::io::Write;
    let mut tmp = Staged::reserve(&dir(data_dir), "partial")?;
    let save = (|| -> Result<()> {
        tmp.owner.write_all(&serde_json::to_vec_pretty(items)?)?;
        tmp.publish(&index_path(data_dir))
    })();
    save.inspect_err(|_| tmp.discard())
}

/// Keep the first handle until publication. A failed attempt can retire only
/// that same file, even if another writer has since replaced its directory entry.
pub(crate) struct Staged {
    pub path: PathBuf,
    pub owner: std::fs::File,
}

impl Staged {
    pub fn reserve(parent: &Path, extension: &str) -> Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for _ in 0..32 {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!("katsudo-{}-{}-{n}.{extension}", std::process::id(), Local::now().timestamp_micros()));
            match std::fs::File::options().read(true).write(true).create_new(true).open(&path) {
                Ok(owner) => return Ok(Self { path, owner }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
        Err(anyhow!(tr("Couldn't reserve a temporary file.")))
    }

    #[cfg(windows)]
    pub fn owns(&self, current: &std::fs::File) -> bool {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};
        fn id(f: &std::fs::File) -> Option<(u32, u32, u32)> {
            let mut info = BY_HANDLE_FILE_INFORMATION::default();
            unsafe { GetFileInformationByHandle(HANDLE(f.as_raw_handle()), &mut info) }.ok()?;
            if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 || info.nNumberOfLinks != 1
                || (info.nFileIndexHigh == 0 && info.nFileIndexLow == 0) {
                return None;
            }
            Some((info.dwVolumeSerialNumber, info.nFileIndexHigh, info.nFileIndexLow))
        }
        id(&self.owner).is_some_and(|expected| id(current) == Some(expected))
    }

    pub fn discard(&self) {
        #[cfg(windows)]
        {
            use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
            use windows::Win32::{Foundation::{BOOLEAN, HANDLE}, Storage::FileSystem::*};
            let Ok(file) = std::fs::File::options()
                .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(&self.path) else { return };
            if self.owns(&file) {
                let disposition = FILE_DISPOSITION_INFO { DeleteFile: BOOLEAN(1) };
                // Act on the checked handle, never reopen by name to remove it.
                let _ = unsafe { SetFileInformationByHandle(HANDLE(file.as_raw_handle()), FileDispositionInfo,
                    std::ptr::addr_of!(disposition).cast(), std::mem::size_of_val(&disposition) as u32) };
            }
        }
    }

    fn publish(&self, dest: &Path) -> Result<()> {
        #[cfg(windows)]
        if !self.owns(&std::fs::File::open(&self.path)?) {
            return Err(anyhow!(tr("The temporary copy changed. Nothing was saved.")));
        }
        self.owner.sync_all()?;
        Ok(std::fs::rename(&self.path, dest)?)
    }
}

#[test]
fn reservations_leave_neighbors_alone() -> Result<()> {
    use std::io::Write;
    let dir = std::env::temp_dir().join(format!("katsudo-neighbors-{}", Local::now().timestamp_micros()));
    std::fs::create_dir(&dir)?;
    let neighbor = dir.join("day.partial");
    std::fs::File::create_new(&neighbor)?.write_all(b"another person's data")?;
    let a = Staged::reserve(&dir, "partial")?;
    let b = Staged::reserve(&dir, "partial")?;
    assert_ne!(a.path, b.path);
    #[cfg(windows)] {
        assert!(a.owns(&std::fs::File::open(&a.path)?));
        assert!(!a.owns(&b.owner));
    }
    let source = dir.join("source.db");
    let conn = crate::db::open(&source)?;
    crate::db::migrate(&conn)?;
    export_to(&source, &dir.join("day.db"))?;
    assert_eq!(std::fs::read(neighbor)?, b"another person's data");
    Ok(())
}

/// What stays free beside a copy, so that recording goes on.
const SPARE: u64 = 50 << 20;

/// Refuses, as SQLite does on a full disk, before anything is written. If Windows doesn't say what is free, it's tried.
fn room_for(needs: u64, free: Option<u64>) -> Result<()> {
    match free {
        Some(free) if free < needs.saturating_add(SPARE) => Err(anyhow::Error::from(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL),
            Some(fill("There isn't enough room on the disk for a copy: it needs {needed} MB, and {free} MB are free.", &[("needed", &((needs + SPARE) >> 20)), ("free", &(free >> 20))])),
        ))),
        _ => Ok(()),
    }
}

#[cfg(windows)]
fn free_space(dir: &Path) -> Option<u64> {
    let mut free = 0u64;
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(&windows::core::HSTRING::from(dir), Some(&mut free), None, None) }.ok()?;
    Some(free)
}
#[cfg(not(windows))]
fn free_space(_: &Path) -> Option<u64> {
    None
}

#[test]
fn a_copy_needs_room_before_it_starts() {
    let short = room_for(200 << 20, Some(220 << 20)).unwrap_err();
    assert!(crate::db::full(&short), "noted as a full disk");
    assert!(short.to_string().contains("needs 250 MB, and 220 MB are free"), "{short}");
    assert!(room_for(200 << 20, Some(250 << 20)).is_ok());
    assert!(room_for(200 << 20, None).is_ok());
    assert!(free_space(&std::env::temp_dir()).is_some_and(|n| n > 0));
}

/// VACUUM INTO accepts a newly reserved empty file. Never clear an existing
/// neighbor of the export, even when it has a .partial extension.
fn copy_to(db_path: &Path, parent: &Path) -> Result<Staged> {
    let src = Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    src.busy_timeout(Duration::from_secs(30))?;
    // The copy is never larger than what is in use now. Without this look a full disk was filled to its last byte
    // every ten minutes, and then nothing recorded could be saved either.
    let needs: i64 = src.query_row("SELECT (page_count - freelist_count) * page_size FROM pragma_page_count, pragma_freelist_count, pragma_page_size", [], |r| r.get(0))?;
    room_for(needs.max(0) as u64, free_space(parent))?;
    let tmp = Staged::reserve(parent, "partial")?;
    src.execute("VACUUM INTO ?1", [tmp.path.to_string_lossy()]).inspect_err(|_| tmp.discard())?;
    Ok(tmp)
}

/// A checked copy of the database at `dest`, written beside it first and moved into place, so
/// a sync tool never picks up half a file.
pub fn export_to(db_path: &Path, dest: &Path) -> Result<()> {
    export_after(db_path, dest, |_| Ok(()))
}

/// As `export_to`; `first` gets the new copy before anything at `dest` is replaced.
fn export_after(db_path: &Path, dest: &Path, first: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let tmp = copy_to(db_path, dest.parent().ok_or_else(|| anyhow!(tr("Choose an export folder.")))?)?;
    verify(&tmp.path).and_then(|_| first(&tmp.path)).and_then(|_| tmp.publish(dest))
        .inspect_err(|_| tmp.discard())
}

// The writer mutex alone only protects the last few milliseconds of a
// recount. A restore must wait for its reads too. Always take HISTORY first.
pub(crate) static HISTORY: std::sync::RwLock<()> = std::sync::RwLock::new(());

#[test]
fn restored_totals_start_over_even_with_identical_segment_ids() -> Result<()> {
    let conn = Connection::open_in_memory()?;
    crate::db::migrate(&conn)?;
    for key in ["tag_rollup_version", "flow_rollup_key", "ref_day_version"] {
        conn.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, '7')", [key])?;
    }
    mark_restored(&conn)?;
    let remaining: i64 = conn.query_row("SELECT COUNT(*) FROM meta WHERE key IN ('tag_rollup_version', 'flow_rollup_key', 'ref_day_version') AND value = '7'", [], |r| r.get(0))?;
    assert_eq!(remaining, 0);
    Ok(())
}

const RESTORED: &str = "restored";

/// Notes in a database that it was just put back from a snapshot, and when. It stays there, and goes
/// along into the sync folder, so the file there tells which restore it was written after.
fn mark_restored(conn: &Connection) -> Result<()> {
    // Force a full rebuild even if the restored snapshot already had stale totals.
    conn.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('tag_rollup_version', '-1')", [])?;
    conn.execute("DELETE FROM meta WHERE key IN ('flow_rollup_key', 'ref_day_version')", [])?;
    conn.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", params![RESTORED, Local::now().timestamp_micros().to_string()])?;
    Ok(())
}

fn restored_at(db: &Path) -> Result<Option<i64>> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let at: Option<String> = conn.query_row("SELECT value FROM meta WHERE key = ?1", [RESTORED], |r| r.get(0)).optional()?;
    Ok(at.and_then(|v| v.parse().ok()))
}

/// Writes this PC's file in the sync folder. If a backup was restored since the one there was written, that
/// one goes to the snapshots first: it can hold hours that nothing else does.
pub fn export_synced(db_path: &Path, dest: &Path, data_dir: &Path) -> Result<()> {
    // "Sync now" and the one every six hours would write the same files.
    static ONE_SYNC: Mutex<()> = Mutex::new(());
    let _guard = ONE_SYNC.lock().unwrap_or_else(|e| e.into_inner());
    export_after(db_path, dest, |new| {
        // Asked of the copy, not of the database: only the copy goes there.
        let Some(restored) = restored_at(new)? else { return Ok(()) };
        let keep = || match dest.try_exists()? && restored_at(dest).ok().flatten() != Some(restored) {
            true => keep_synced(dest, data_dir, restored),
            false => Ok(()),
        };
        keep().map_err(|e: anyhow::Error| {
            let text = fill("After going back to a backup, Katsudō keeps a copy of this PC's file in the sync folder before it writes a new one. That copy couldn't be made, so nothing was synced. Check that the disk isn't full. ({error})", &[("error", &e)]);
            e.context(text)
        })
    })
}

/// A retry may find the same snapshot. Another sync folder can have the same time
/// down to the second and still contain different hours.
fn same_snapshot(a: &Path, mut b: &std::fs::File) -> std::io::Result<bool> {
    use std::io::Read;
    let mut a = std::fs::File::open(a)?;
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut left, mut right) = ([0; 16384], [0; 16384]);
    loop {
        let n = a.read(&mut left)?;
        if n == 0 {
            return Ok(b.read(&mut right)? == 0);
        }
        b.read_exact(&mut right[..n])?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
    }
}

/// Copies a file of the sync folder to the snapshots, dated when it was synced. One that is no good
/// database is left out: there's nothing in it to go back to.
fn keep_synced(synced: &Path, data_dir: &Path, restored: i64) -> Result<()> {
    std::fs::create_dir_all(dir(data_dir))?;
    // The folder may be on a slow network, so this comes before the lock that a restore waits for.
    let mut staged = Staged::reserve(&dir(data_dir), "partial")?;
    let copy = &staged.path;
    let done = std::fs::File::open(synced)
        .and_then(|mut input| std::io::copy(&mut input, &mut staged.owner))
        .map_err(anyhow::Error::from).and_then(|size| {
        match verify(&copy) {
            Err(e) if crate::db::out_of_reach(&e) => return Err(e),
            Err(_) => return Ok(()),
            Ok(()) => {}
        }
        let at: chrono::DateTime<Local> = std::fs::metadata(synced)?.modified()?.into();
        // One written between two restores of the same day has a kind of its own, so it can't push out
        // the one from before the first.
        let kind = if restored_at(&copy)?.is_some_and(|before| restored - before < 24 * 3600 * 1_000_000) { "synced-again" } else { "synced" };
        let mut file = format!("katsudo-{}-{kind}.db", at.format("%Y%m%d-%H%M%S"));
        let mut n = 1;
        let (_guard, mut items) = loop {
            let path = dir(data_dir).join(&file);
            if path.try_exists()? {
                // Keep this one name stable across the comparison and recheck.
                // The potentially large read never holds the backup lock.
                let mut open = std::fs::File::options();
                open.read(true);
                #[cfg(windows)] {
                    use std::os::windows::fs::OpenOptionsExt;
                    open.share_mode(1).custom_flags(0x00200000); // read only, open reparse point
                }
                let candidate = open.open(&path)?;
                if candidate.metadata()?.is_file() && same_snapshot(copy, &candidate)? {
                    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
                    recover(data_dir)?;
                    let mut items = load(data_dir)?;
                    if items.iter().any(|b| b.file == file && b.verified) {
                        return Ok(());
                    }
                    // A previous attempt finished the copy but not the index. Only
                    // adopt an exact match to the verified bytes, never just a name.
                    items.retain(|b| b.file != file);
                    items.push(BackupInfo { file, created_at: at.timestamp(), size, verified: true, kind: kind.into(), note: None });
                    items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
                    return save_index(data_dir, &items);
                }
                n += 1;
                file = format!("katsudo-{}-{n}-{kind}.db", at.format("%Y%m%d-%H%M%S"));
                continue;
            }
            let guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
            recover(data_dir)?;
            if !path.try_exists()? {
                break (guard, load(data_dir)?);
            }
        };
        staged.publish(&dir(data_dir).join(&file))?;
        items.push(BackupInfo { file: file.clone(), created_at: at.timestamp(), size, verified: true, kind: kind.into(), note: None });
        items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        save_index(data_dir, &prune(data_dir, items, Some(&file)))
    });
    staged.discard();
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
    let partial = copy_to(db_path, &dir(data_dir))?;
    partial.publish(&path).inspect_err(|_| partial.discard())?;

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
/// three newest safety snapshots (pre-import, pre-restore), the one from before the first of
/// several restores in a row, the three newest files kept from the sync folder of each kind, and the
/// newest snapshot taken before a sync, which happens every few hours and must not push the others out.
/// Of those that failed their check only the newest stays, and never in a good one's place.
/// Delete the rest.
fn prune(data_dir: &Path, items: Vec<BackupInfo>, protect: Option<&str>) -> Vec<BackupInfo> {
    let first = before_first_restore(&items);
    let mut keep = Vec::new();
    let (mut days, mut weeks) = (HashSet::new(), HashSet::new());
    let (mut safety, mut sync, mut synced, mut again, mut weekly, mut failed) = (0, 0, 0, 0, 0, 0);
    // Reserve the protected sync file's place even if its timestamp sorts it last.
    if let Some(saved) = items.iter().find(|b| Some(b.file.as_str()) == protect && b.verified) {
        synced = i32::from(saved.kind == "synced");
        again = i32::from(saved.kind == "synced-again");
    }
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
        } else if b.kind == "synced" {
            synced += 1;
            synced <= 3
        } else if b.kind == "synced-again" {
            again += 1;
            again <= 3
        } else if b.kind.starts_with("pre-") {
            safety += 1;
            safety <= 3 || first.as_deref() == Some(b.file.as_str())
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

/// Someone looking for the right snapshot restores one after another, and each takes a snapshot first.
/// What they had before the first is the one they may want back: the last of the pre-restore
/// snapshots, newest first, with less than a day between each and the next.
fn before_first_restore(items: &[BackupInfo]) -> Option<String> {
    let mut first: Option<&BackupInfo> = None;
    for b in items.iter().filter(|b| b.kind == "pre-restore" && b.verified) {
        if first.is_some_and(|f| f.created_at - b.created_at > 24 * 3600) {
            break;
        }
        first = Some(b);
    }
    first.map(|b| b.file.clone())
}

/// `katsudo.db-wal` for `katsudo.db`: the newest changes, which SQLite keeps beside the database.
fn wal(db: &Path) -> PathBuf {
    let mut name = db.as_os_str().to_owned();
    name.push("-wal");
    name.into()
}

/// A free name beside the database for a damaged one. Nothing ever deletes these: they may hold hours
/// that no snapshot has.
fn damaged_name(data_dir: &Path) -> Result<PathBuf> {
    unused_pair(data_dir, &format!("katsudo-damaged-{}", Local::now().format("%Y%m%d-%H%M%S")))
}

fn unused_pair(data_dir: &Path, stem: &str) -> Result<PathBuf> {
    for n in 1..=10000 {
        let path = data_dir.join(if n == 1 { format!("{stem}.db") } else { format!("{stem}-{n}.db") });
        if !path.try_exists()? && !wal(&path).try_exists()? {
            return Ok(path);
        }
    }
    Err(anyhow!(tr("Couldn't reserve a place for the damaged database.")))
}

#[test]
fn a_log_without_its_database_still_owns_its_name() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("katsudo-spare-{}", Local::now().timestamp_micros()));
    std::fs::create_dir(&dir)?;
    std::fs::write(dir.join("day.db-wal"), b"uncommitted")?;
    assert_eq!(unused_pair(&dir, "day")?, dir.join("day-2.db"));
    Ok(())
}

/// Never truncate an older recovery file. If a log cannot be inspected, do
/// not proceed as though it were absent.
fn copy_damaged(db_path: &Path, data_dir: &Path) -> Result<PathBuf> {
    fn preserve(from: &Path, to: &Path) -> std::io::Result<()> {
        let mut source = std::fs::File::open(from)?;
        let mut output = std::fs::File::create_new(to)?;
        std::io::copy(&mut source, &mut output)?;
        output.sync_all()
    }
    let kept = damaged_name(data_dir)?;
    let log = wal(db_path);
    let has_log = log.try_exists()? && log.metadata()?.len() > 0;
    let copied = preserve(db_path, &kept).and_then(|_| if has_log { preserve(&log, &wal(&kept)) } else { Ok(()) });
    if let Err(e) = copied {
        let text = fill("Katsudō couldn't finish saving a copy of the damaged database, so it wasn't restored. An incomplete copy may remain. Check that the disk isn't full. ({error})", &[("error", &e)]);
        return Err(anyhow::Error::from(e).context(text));
    }
    Ok(kept)
}

/// The newest snapshot that passes its check now, for a database that can't be opened: its file and when
/// it was taken. From the folder itself, since the list may be damaged too. One from before a restore,
/// of the sync folder too, holds what someone may have chosen to go back from, so it comes last.
pub fn newest_good(data_dir: &Path) -> Option<(String, i64)> {
    let mut all: Vec<_> = std::fs::read_dir(dir(data_dir)).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter_map(|f| named(&f).map(|(at, kind)| (kind == "pre-restore" || kind.starts_with("synced"), std::cmp::Reverse(at), f))).collect();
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

/// A snapshot copied to a file of its own beside the database, whole, checked and marked as restored before
/// anything of the old database changes.
fn made_ready(data_dir: &Path, file: &str) -> Result<Staged> {
    let mut staged = Staged::reserve(data_dir, "restoring")?;
    let new = &staged.path;
    let mut ready = || -> Result<()> {
        std::io::copy(&mut std::fs::File::open(dir(data_dir).join(file))?, &mut staged.owner)?;
        staged.owner.sync_all()?;
        verify(&new)?;
        mark_restored(&Connection::open(&new)?)?;
        std::fs::OpenOptions::new().write(true).open(&new)?.sync_all()?;
        verify(&new)
    };
    ready().inspect_err(|_| staged.discard())?;
    Ok(staged)
}

/// Puts a snapshot in the place of a database that can't be opened, and that nothing has open. The
/// damaged file stays beside it under another name, which is the answer.
pub fn replace_damaged(db_path: &Path, data_dir: &Path, file: &str) -> Result<PathBuf> {
    let new = made_ready(data_dir, file)?;
    damaged_name(data_dir).and_then(|kept| swap(db_path, &new.path, &kept)).inspect_err(|_| new.discard())
}

/// `new` becomes the database, and what was there becomes `kept`, with its newest changes. All or nothing.
fn swap(db_path: &Path, new: &Path, kept: &Path) -> Result<PathBuf> {
    // A second name for the same file needs no reading, which a failing disk may refuse, and leaves no
    // moment without a database. Some drives can't do it: then it gets the other name.
    let linked = std::fs::hard_link(db_path, kept).is_ok();
    let (mut moved, mut moved_wal) = (false, false);
    let mut steps = || -> std::io::Result<()> {
        // Before the new one is there: these changes must never be applied to it.
        if wal(db_path).try_exists()? {
            std::fs::rename(wal(db_path), wal(kept))?;
            moved_wal = true;
        }
        if !linked && db_path.try_exists()? {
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
    if snapshot_name(file).is_none() {
        return Err(anyhow!("not a backup file name: {file}"));
    }
    verify(&dir(data_dir).join(file))?;
    let new = made_ready(data_dir, file)?;
    let done = restore_from(&new.path, write, db_path, data_dir, file);
    new.discard();
    done
}

fn restore_from(new: &Path, write: &mut Connection, db_path: &Path, data_dir: &Path, file: &str) -> Result<Option<PathBuf>> {
    let damaged = match run_keeping(db_path, data_dir, "pre-restore", Some(file)) {
        Ok(b) => !b.verified, // SQLite can copy some damaged files without noticing, and leave things out
        Err(e) if crate::db::damaged(&e) => true,
        Err(e) if crate::db::unreadable(&e) => return Err(e.context(tr("A part of the database can't be read, so nothing was changed. The disk may be failing"))),
        Err(e) => return Err(e),
    };
    // Opening a missing file would create an empty one and restore that: look again.
    verify(new)?;
    let mut kept = None;
    if damaged {
        trouble::note(Problem::Damaged, crate::problems::Detail::None);
        kept = Some(copy_damaged(db_path, data_dir)?);
    }
    let done = write.restore(MAIN_DB, new, None::<fn(rusqlite::backup::Progress)>).map_err(anyhow::Error::from).and_then(|_| {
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
            Err(e.context(tr("Katsudō is still using its database, so nothing was changed. Wait for an import or a sync to finish, then try again")))
        }
        (Err(e), Some(copy)) => {
            let text = fill("The backup couldn't be restored completely. The damaged database is kept as {file}. ({error})", &[("file", &copy.file_name().unwrap_or_default().to_string_lossy()), ("error", &e)]);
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
                // A failure is noted there. Tried again after an hour: a disk that is full or gone stays so for a while.
                let done = run(&db_path, &data_dir, "nightly");
                std::thread::sleep(Duration::from_secs(if done.is_ok() { 600 } else { 3600 }));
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

    #[test]
    fn only_one_index_entry_for_each_snapshot() {
        let (data, db_path, _conn) = scratch("duplicate");
        let good = run(&db_path, &data, "nightly").unwrap();
        let mut other = good.clone();
        other.file = "notes.db".into();
        std::fs::write(dir(&data).join(&other.file), b"notes").unwrap();
        save_index(&data, &[good.clone(), good.clone(), other]).unwrap();
        let entries = load(&data).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].file, good.file);
        assert!(named("katsudo-20261214-101010-notes-manual.db").is_none());
        assert!(named("katsudo-20261214-101010-12-pre-restore.db").is_some());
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

    /// Settings live in the database, so a snapshot brings its own back: what the restore
    /// question now says. Titles on and a sync folder then, titles off and no folder today.
    #[test]
    fn a_restore_brings_back_the_snapshots_privacy_settings() {
        let (data, db_path, mut conn) = scratch("settings");
        crate::db::set_setting(&conn, "track_titles", "true").unwrap();
        crate::db::set_setting(&conn, "sync_dir", "D:\\Made-up share").unwrap();
        crate::db::set_setting(&conn, "never_record", r#"["opera.exe"]"#).unwrap();
        let then = run(&db_path, &data, "manual").unwrap();
        crate::db::set_setting(&conn, "track_titles", "false").unwrap();
        crate::db::set_setting(&conn, "sync_dir", "").unwrap();
        crate::db::set_setting(&conn, "never_record", "[]").unwrap();
        restore(&mut conn, &db_path, &data, &then.file).unwrap();
        assert!(crate::db::get_bool(&conn, "track_titles", false));
        assert_eq!(crate::db::get_setting(&conn, "sync_dir").as_deref(), Some("D:\\Made-up share"));
        // And the recorder, which reads them again after a restore, follows.
        let recorder = crate::tracker::Control::from_settings(&conn);
        assert!(recorder.track_titles.load(std::sync::atomic::Ordering::Relaxed));
        assert!(recorder.never_record.lock().unwrap().contains("opera.exe"));
        drop(conn);
        let _ = std::fs::remove_dir_all(&data);
    }

    /// Trying one snapshot after another used to push out what there was before the first.
    #[test]
    fn many_restores_in_a_row_keep_what_there_was_before_the_first() {
        let (data, db_path, mut conn) = scratch("row");
        let good = run(&db_path, &data, "manual").unwrap();
        conn.execute("INSERT INTO meta (key, value) VALUES ('marker', 'today')", []).unwrap();
        for _ in 0..6 {
            restore(&mut conn, &db_path, &data, &good.file).unwrap();
        }
        let kept: Vec<_> = list(&data).into_iter().filter(|b| b.kind == "pre-restore").collect();
        assert_eq!(kept.len(), 4);
        // The very first is among them, and going back to it brings everything back.
        let has = |b: &&BackupInfo| marker_in(&dir(&data).join(&b.file)).is_some();
        let first = kept.iter().find(has).expect("the first one").file.clone();
        restore(&mut conn, &db_path, &data, &first).unwrap();
        assert_eq!(marker(&conn), "today");
        drop(conn);
        // A restore more than a day later starts a new row.
        let at = |file: &str, hours: i64| BackupInfo { file: file.into(), created_at: good.created_at - hours * 3600, size: 0, verified: true, kind: "pre-restore".into(), note: None };
        assert_eq!(before_first_restore(&[at("c", 0), at("b", 20), at("a", 40), at("old", 70)]).as_deref(), Some("a"));
        let _ = std::fs::remove_dir_all(&data);
    }

    fn marker_in(db: &Path) -> Option<String> {
        let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        conn.query_row("SELECT value FROM meta WHERE key = 'marker'", [], |r| r.get(0)).optional().unwrap()
    }

    #[test]
    fn sync_reclaims_an_unlisted_match_without_touching_a_neighbor() -> Result<()> {
        let data = std::env::temp_dir().join(format!("katsudo-interrupted-{}", Local::now().timestamp_micros()));
        std::fs::create_dir_all(dir(&data))?;
        let db = data.join("library.db");
        let conn = crate::db::open(&db)?;
        crate::db::migrate(&conn)?;
        let from = data.join("source.db");
        export_to(&db, &from)?;
        let at: chrono::DateTime<Local> = from.metadata()?.modified()?.into();
        let prefix = format!("katsudo-{}", at.format("%Y%m%d-%H%M%S"));
        let neighbor = dir(&data).join(format!("{prefix}-synced.db"));
        std::fs::write(&neighbor, b"not a database")?;
        let file = format!("{prefix}-2-synced.db");
        std::fs::copy(&from, dir(&data).join(&file))?;
        save_index(&data, &[])?;
        keep_synced(&from, &data, 1)?;
        let items = load(&data)?;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].file, file);
        assert!(items[0].verified);
        assert_eq!(std::fs::read(neighbor)?, b"not a database");
        Ok(())
    }

    #[test]
    fn sync_keeps_distinct_histories_with_the_same_time() {
        let (data, db_path, conn) = scratch("sync-time");
        let at = std::time::SystemTime::now();
        for marker in ["early", "later"] {
            conn.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('marker', ?1)", [marker]).unwrap();
            let path = data.join(format!("{marker}.db"));
            export_to(&db_path, &path).unwrap();
            std::fs::File::options().write(true).open(&path).unwrap().set_modified(at).unwrap();
            keep_synced(&path, &data, 1).unwrap();
            // Retrying after interruption must not use another retention slot.
            keep_synced(&path, &data, 1).unwrap();
        }
        let items = list(&data);
        assert_eq!(items.len(), 2);
        let mut saved: Vec<_> = items.iter().map(|b| marker_in(&dir(&data).join(&b.file)).unwrap()).collect();
        saved.sort();
        assert_eq!(saved, ["early", "later"]);
    }

    /// After a restore the next sync used to write over the newer file in the sync folder.
    #[test]
    fn the_synced_file_is_kept_after_a_restore() {
        let (data, db_path, mut conn) = scratch("synced");
        let mine = data.join("katsudo-PC-12345678.db");
        let sync = || export_synced(&db_path, &mine, &data).unwrap();
        let of = |kind: &str| list(&data).into_iter().filter(|b| b.kind == kind).collect::<Vec<_>>();
        let synced = || of("synced");
        let good = run(&db_path, &data, "manual").unwrap();
        conn.execute("INSERT INTO meta (key, value) VALUES ('marker', 'newest')", []).unwrap();
        sync();
        sync();
        assert!(synced().is_empty(), "nothing was restored, so nothing is kept");
        restore(&mut conn, &db_path, &data, &good.file).unwrap();
        // It can't be kept: then it isn't written over either.
        let index = std::fs::read(index_path(&data)).unwrap();
        std::fs::remove_file(index_path(&data)).unwrap();
        std::fs::create_dir(index_path(&data)).unwrap();
        assert!(export_synced(&db_path, &mine, &data).unwrap_err().to_string().contains("nothing was synced"));
        assert_eq!(marker_in(&mine).as_deref(), Some("newest"));
        assert!(!mine.with_extension("partial").exists());
        std::fs::remove_dir(index_path(&data)).unwrap();
        std::fs::write(index_path(&data), index).unwrap();

        sync();
        assert_eq!(marker_in(&mine), None);
        sync();
        let kept = synced();
        assert_eq!(kept.len(), 1, "once, and not at every sync from then on");
        assert_eq!(named(&kept[0].file), Some((kept[0].created_at, "synced")));
        restore(&mut conn, &db_path, &data, &kept[0].file).unwrap();
        assert_eq!(marker(&conn), "newest");
        // A file there that is no database has nothing to keep, and stops nothing.
        std::fs::write(&mine, b"half a file").unwrap();
        sync();
        assert_eq!((synced().len(), marker_in(&mine).as_deref()), (1, Some("newest")));

        // Restoring and syncing again and again keeps the one from before the first restore.
        for _ in 0..5 {
            restore(&mut conn, &db_path, &data, &good.file).unwrap();
            sync();
        }
        assert_eq!(marker_in(&dir(&data).join(&synced()[0].file)).as_deref(), Some("newest"));
        assert!((1..=3).contains(&of("synced-again").len()));
        // Another sync folder has its own file, with its own newest hours.
        let other = data.join("katsudo-PC-elsewhere.db");
        std::fs::copy(dir(&data).join(&synced()[0].file), &other).unwrap();
        std::fs::File::options().write(true).open(&other).unwrap().set_modified(std::time::SystemTime::now() + Duration::from_secs(90)).unwrap();
        export_synced(&db_path, &other, &data).unwrap();
        assert_eq!(synced().len(), 2);

        // Put in place of a damaged database: also the first time Katsudō didn't get to open it.
        drop(conn);
        std::fs::copy(dir(&data).join(&synced()[0].file), &mine).unwrap();
        std::fs::File::options().write(true).open(&mine).unwrap().set_modified(std::time::SystemTime::now() + Duration::from_secs(200)).unwrap();
        break_page(&db_path, 1);
        replace_damaged(&db_path, &data, &good.file).unwrap();
        conn = crate::db::open(&db_path).unwrap();
        sync();
        assert_eq!(synced().len(), 3);
        for left in ["backups/snapshot.partial", "backups/synced.partial", "katsudo.restoring"] {
            assert!(!data.join(left).exists(), "{left}");
        }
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
