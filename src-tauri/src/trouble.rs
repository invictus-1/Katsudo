//! The problem log's place in Katsudō: where it is, what may be noted, and what the Problems panel shows.

use crate::problem_list::Problem;
use crate::problems::{self, Detail};
use serde::Serialize;
use std::panic::Location;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use tauri::Manager;

/// The last run ended without closing, and nobody was told yet.
static CRASHED: AtomicBool = AtomicBool::new(false);
static KEPT: AtomicBool = AtomicBool::new(false);

/// Call in the app's setup, in the copy that keeps running, before anything that can fail.
pub fn start(app: &tauri::App) {
    let Some(dir) = folder(app) else { return };
    CRASHED.store(problems::start(&dir), SeqCst);
    KEPT.store(true, SeqCst);
}

/// Where the list is. Nowhere if Katsudō runs as administrator: someone else could lead it to a folder
/// only administrators may write to.
fn folder(app: &tauri::App) -> Option<PathBuf> {
    #[cfg(windows)]
    if windows::raised() {
        return None;
    }
    // A test or portable copy keeps its own list, never the installed copy's. Nothing stops two of
    // them from running on one folder, and only the first may write there.
    if let Some(dir) = std::env::var_os("KATSUDO_DATA_DIR") {
        let dir = PathBuf::from(dir);
        std::fs::create_dir_all(&dir).ok()?;
        #[cfg(windows)]
        if !windows::first_in(&dir) {
            return None;
        }
        return Some(dir.join("Problems"));
    }
    app.path().app_local_data_dir().ok().map(|d| d.join("Problems"))
}

/// For how many days the same problem isn't noted again. Katsudō starts with Windows and runs all day: a
/// line or a count for every time something in the background fails would tell when this PC was on.
fn quiet_days(problem: Problem) -> i64 {
    use Problem::*;
    match problem {
        // Only when someone does something.
        Import | ImportWeb | ImportDates | Export | RemovePc | Restore | Counter | Autostart | UpdateInstall | UpdateRefused => 1,
        _ => 7,
    }
}

/// Notes a problem, unless the list has the same one from the last days, with the place that called this.
#[track_caller]
pub fn note(problem: Problem, detail: impl Into<Detail>) {
    let (detail, at) = (detail.into(), Location::caller());
    let spot = format!("{} {}", at.file().rsplit(['/', '\\']).next().unwrap_or_default(), at.line());
    let number = match detail {
        Detail::None => String::new(),
        Detail::System(n) => format!("Windows error {n}"),
        Detail::Http(n) => format!("web answer {n}"),
        Detail::Files(n) => format!("files: {n}"),
        Detail::Page(l, c) => format!("page {l}:{c}"),
    };
    let today = chrono::Local::now().date_naive();
    let recent = |when: &str| when.get(..10).and_then(|d| d.parse::<chrono::NaiveDate>().ok()).is_some_and(|d| (today - d).num_days().abs() < quiet_days(problem));
    // The list itself remembers, also after a restart, and an emptied one notes it again.
    let known = problems::list().iter().any(|p| p.code == problem as u16 && p.detail == number && p.spot == spot && p.version == env!("CARGO_PKG_VERSION") && recent(&p.when));
    if !known {
        problems::note(problem, detail);
    }
}

/// An error whose text is for the person in front of the screen, and what the log may know about it.
#[derive(Debug)]
pub struct Told {
    text: String,
    /// None: nothing. It isn't a problem of Katsudō's, or it was noted already.
    detail: Option<Detail>,
}
impl std::fmt::Display for Told {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}
impl std::error::Error for Told {}

/// An error that isn't noted: something typed wrong, a cancelled import, or noted already.
pub fn unnoted(text: impl Into<String>) -> anyhow::Error {
    Told { text: text.into(), detail: None }.into()
}

/// An error from the web, with its number for the log.
pub fn web(text: String, e: &ureq::Error) -> anyhow::Error {
    let detail = match e {
        ureq::Error::Status(code, _) => Detail::Http(*code),
        ureq::Error::Transport(t) => number(t),
    };
    Told { text, detail: Some(detail) }.into()
}

/// Windows' own number somewhere in an error. Never its text, which can hold a folder, a PC's name or an address.
fn number(e: &(dyn std::error::Error + 'static)) -> Detail {
    let mut next = Some(e);
    while let Some(e) = next {
        if let Some(Told { detail: Some(d), .. }) = e.downcast_ref() {
            return *d;
        }
        if let Some(e) = e.downcast_ref::<std::io::Error>() {
            let d = Detail::from(e);
            if d != Detail::None {
                return d;
            }
        }
        next = e.source();
    }
    Detail::None
}

/// Notes a problem with the number its error has, if any. Nothing for an error that says it isn't one.
#[track_caller]
pub fn failed(problem: Problem, e: &anyhow::Error) {
    if !e.chain().any(|c| matches!(c.downcast_ref(), Some(Told { detail: None, .. }))) {
        note(problem, number(e.as_ref()));
    }
}

/// The same for Katsudō's own database, and why it failed if SQLite says so.
#[track_caller]
pub fn failed_db(problem: Problem, e: &anyhow::Error) {
    use rusqlite::ErrorCode::*;
    failed(problem, e);
    let why = e.chain().find_map(|c| c.downcast_ref::<rusqlite::Error>()?.sqlite_error_code());
    match why {
        Some(DatabaseBusy | DatabaseLocked) => note(Problem::Busy, Detail::None),
        Some(DiskFull) => note(Problem::Full, Detail::None),
        Some(DatabaseCorrupt | NotADatabase) => note(Problem::Damaged, Detail::None),
        Some(CannotOpen | ReadOnly | PermissionDenied | SystemIoFailure) => note(Problem::Denied, Detail::None),
        _ => {}
    }
}

/// Something counted couldn't be saved. From here for all of them, so that the place doesn't tell a
/// game's session from a day's keys.
pub fn unsaved(e: &anyhow::Error) {
    failed_db(Problem::Save, e);
}

/// An import from a website failed. From here, so that the place doesn't tell which one. Only what is the
/// website's or the connection's fault: another answer can mean a name typed wrong.
pub fn no_import_web(e: &ureq::Error) {
    if !matches!(e, ureq::Error::Status(..500, _)) {
        failed(Problem::ImportWeb, &web(String::new(), e));
    }
}

/// Some entries of an import had a date that can't be read.
pub fn no_import_dates() {
    note(Problem::ImportDates, Detail::None);
}

/// A window couldn't be opened. From here for all of them: a break note tells of a long stretch at the PC.
pub fn no_window() {
    note(Problem::Window, Detail::None);
}

/// Something done again and again in the background is worth a line when it fails twice in a row. The
/// first time may be Wi-Fi or a network drive that comes a little after Windows does, and a line each
/// time would tell when this PC is switched on.
#[derive(Default)]
pub struct Twice(bool);
impl Twice {
    /// Say how it went. True if it's worth noting.
    pub fn failed(&mut self, failed: bool) -> bool {
        std::mem::replace(&mut self.0, failed) && failed
    }
}

/// Up to 1.7 an import from WhatPulse's website left a log with the account's name and its PCs' names.
pub fn forget_old_log() {
    let _ = std::fs::remove_file(std::env::temp_dir().join("katsudo-import.log"));
}

// ---- for the window ------------------------------------------------------------------

#[derive(Serialize)]
pub struct ProblemDto {
    when: String,
    version: String,
    place: &'static str,
    what: &'static str,
    fix: &'static str,
    code: u16,
    detail: String,
    spot: String,
    times: u32,
}

#[derive(Serialize)]
pub struct ProblemsDto {
    on: bool,
    /// False: this copy keeps no list (it runs as administrator, or another one has the folder).
    kept: bool,
    list: Vec<ProblemDto>,
    /// Exactly what "Copy report" copies.
    report: String,
}

#[tauri::command]
pub fn problem_log() -> ProblemsDto {
    // The list first: it reads the file again if that failed before, and so decides what is on.
    let list = problems::list()
        .into_iter()
        .map(|p| ProblemDto { when: p.when, version: p.version, place: p.place, what: p.what, fix: p.fix, code: p.code, detail: p.detail, spot: p.spot, times: p.times })
        .collect();
    ProblemsDto { on: problems::is_on(), kept: KEPT.load(SeqCst), list, report: problems::report() }
}

#[tauri::command]
pub fn clear_problems() -> bool {
    problems::clear()
}

#[tauri::command]
pub fn record_problems(on: bool) -> bool {
    problems::set_on(on)
}

/// Whether the last run ended without closing. Says yes once.
#[tauri::command]
pub fn ended_badly() -> bool {
    CRASHED.swap(false, SeqCst)
}

/// Something failed in the page itself. It can only say where: a line and a column.
#[tauri::command]
pub fn page_problem(line: u32, column: u32) {
    note(Problem::Page, Detail::Page(line, column));
}

/// A page couldn't get its data. Not which page, or which day was asked for.
#[tauri::command]
pub fn read_problem() {
    note(Problem::Read, Detail::None);
}

// ---- Windows -------------------------------------------------------------------------

/// Runs `start`, which starts a program. If that program's file is damaged, Windows would show a box of
/// its own and hold Katsudō up until someone closes it. This way the start just fails.
pub fn quietly<T>(start: impl FnOnce() -> T) -> T {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn SetThreadErrorMode(mode: u32, before: *mut u32) -> i32;
        }
        const FAIL_CRITICAL_ERRORS: u32 = 0x0001;
        const NO_OPEN_FILE_ERROR_BOX: u32 = 0x8000;
        let mut before = 0;
        let set = unsafe { SetThreadErrorMode(FAIL_CRITICAL_ERRORS | NO_OPEN_FILE_ERROR_BOX, &mut before) } != 0;
        let result = start();
        if set {
            unsafe { SetThreadErrorMode(before, std::ptr::null_mut()) };
        }
        result
    }
    #[cfg(not(windows))]
    start()
}

/// Windows' number from one of its errors: 5 rather than 0x80070005.
#[cfg(windows)]
pub fn code(e: &::windows::core::Error) -> Detail {
    let n = e.code().0;
    Detail::System(if n as u32 >> 16 == 0x8007 { n & 0xFFFF } else { n })
}

#[cfg(windows)]
mod windows {
    use std::path::Path;
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TokenElevationType, TokenElevationTypeFull, TOKEN_ELEVATION_TYPE, TOKEN_QUERY};
    use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, OpenProcessToken};

    /// Whether someone chose "Run as administrator". Not where Windows gives every program those rights.
    pub fn raised() -> bool {
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return true;
            }
            let (mut kind, mut len) = (TOKEN_ELEVATION_TYPE::default(), 0u32);
            let asked = GetTokenInformation(token, TokenElevationType, Some((&raw mut kind).cast()), 4, &mut len);
            let _ = CloseHandle(token);
            asked.is_err() || kind == TokenElevationTypeFull
        }
    }

    /// Whether this is the only copy running on that folder. The name is held until the process ends.
    pub fn first_in(dir: &Path) -> bool {
        let whole = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.into());
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in whole.to_string_lossy().to_lowercase().bytes() {
            h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
        unsafe { CreateMutexW(None, false, &HSTRING::from(format!("Local\\KatsudoProblems-{h:016x}"))).is_ok() && GetLastError() != ERROR_ALREADY_EXISTS }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[test]
    fn failed_transfers_only_note_a_code_once_a_day() {
        for problem in [Problem::Export, Problem::RemovePc] {
            assert_eq!(quiet_days(problem), 1);
            let failed = anyhow::anyhow!("Sample PC and private title");
            assert_eq!(number(failed.as_ref()), Detail::None);
        }
    }

    #[test]
    fn an_error_gives_its_number_only() {
        let io = || std::io::Error::from_raw_os_error(5);
        assert_eq!(number(&io()), Detail::System(5));
        let wrapped: anyhow::Error = Err::<(), _>(io()).context("opening C:\\Users\\Hanako\\diary.db").unwrap_err();
        assert_eq!(number(wrapped.as_ref()), Detail::System(5));
        assert_eq!(number(anyhow::anyhow!("no folder \\\\HANAKO-PC\\share").as_ref()), Detail::None);
        assert_eq!(number(Told { text: "hanako".into(), detail: Some(Detail::Http(503)) }.into_error().as_ref()), Detail::Http(503));
    }

    impl Told {
        fn into_error(self) -> anyhow::Error {
            self.into()
        }
    }

    #[test]
    fn only_the_second_failure_in_a_row_counts() {
        let mut t = Twice::default();
        assert_eq!([true, false, true, true, true, false].map(|f| t.failed(f)), [false, false, false, true, true, false]);
    }

    #[test]
    fn a_damaged_program_fails_without_a_box() {
        let dir = std::env::temp_dir().join(format!("katsudo-trouble-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("damaged.exe");
        std::fs::write(&exe, b"MZ, but no program").unwrap();
        assert!(quietly(|| std::process::Command::new(&exe).spawn()).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
