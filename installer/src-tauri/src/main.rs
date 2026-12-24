#![cfg_attr(all(not(test), not(debug_assertions)), windows_subsystem = "windows")]
//! Katsudō Setup: a per-user installer and uninstaller with an era-styled interface.
//!
//! Install: unpack the embedded app into `%LOCALAPPDATA%\Katsudo`, copy this program beside it
//! as `uninstall.exe`, add shortcuts, register in Apps & Features, and record the first-run
//! choices (start with Windows, the era to keep) in `HKCU\Software\Katsudo` for the app.
//! Update: `--update` does the same over an existing Katsudō, with the choices it has and without
//! a window.
//! Uninstall: the same program with `--uninstall`, run from a temporary copy so it can remove
//! its own folder.

mod alt;
mod counter;
mod webview2;
#[path = "../../../src-tauri/src/words.rs"]
mod words;

use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use words::{fill, key, tr};

static PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/katsudo.exe.deflate"));
/// The licence texts, for the `licences` folder beside the app.
static LICENCES: [(&str, &[u8]); 3] = [
    ("Katsudo.txt", include_bytes!(concat!(env!("OUT_DIR"), "/license.deflate"))),
    ("Katsudo additional terms.md", include_bytes!(concat!(env!("OUT_DIR"), "/terms.deflate"))),
    ("libraries.txt", include_bytes!(concat!(env!("OUT_DIR"), "/libraries.deflate"))),
];
const VERSION: &str = env!("KATSUDO_VERSION");
const APP_SIZE: &str = env!("KATSUDO_SIZE");
const APP_EXE: &str = "katsudo.exe";

/// Whether this setup gave its own window a browser folder in `%TEMP%` (see `main`). Katsudō started from here must
/// not inherit it: it would keep that run's page storage there (the welcome, the keyboard layout, "later" for an
/// update) and lose it at its next start.
static OWN_WEBVIEW_FOLDER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Katsudō was opened by hand while an update without a window swapped its file, and had to close again.
static OPENED_MEANWHILE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Katsudō itself, to start from the setup, with its own browser folder.
fn app_command(exe: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(exe);
    if OWN_WEBVIEW_FOLDER.load(std::sync::atomic::Ordering::Relaxed) {
        cmd.env_remove("WEBVIEW2_USER_DATA_FOLDER");
    }
    cmd
}
const UNINSTALL_EXE: &str = "uninstall.exe";
const RUN_VALUE: &str = "Katsudo";

/// KATSUDO_SETUP_TEST=1 sends every registry write under HKCU\Software\KatsudoSetupTest and
/// every shortcut into KATSUDO_SETUP_TEST_DIR, so the full flow can be exercised without
/// touching a real installation.
fn test_mode() -> bool {
    std::env::var("KATSUDO_SETUP_TEST").is_ok_and(|v| v == "1")
}
fn uninstall_key() -> &'static str {
    if test_mode() { r"Software\KatsudoSetupTest\Uninstall" } else { r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Katsudo" }
}
fn app_key() -> &'static str {
    if test_mode() { r"Software\KatsudoSetupTest\App" } else { r"Software\Katsudo" }
}
fn run_key() -> &'static str {
    if test_mode() { r"Software\KatsudoSetupTest\Run" } else { r"Software\Microsoft\Windows\CurrentVersion\Run" }
}
const ERAS: [&str; 5] = ["phosphor", "arcade", "synthwave", "beige", "dark"];

#[derive(Serialize)]
struct Info {
    mode: &'static str,
    version: &'static str,
    era: String,
    dir: String,
    existing_version: Option<String>,
    running: bool,
    size_mb: f64,
    /// How things are now, so an update keeps them. A first install starts with Windows.
    autostart: bool,
    desktop: bool,
    /// Count in apps run as administrator.
    counter: bool,
}

#[derive(Deserialize)]
struct Options {
    dir: String,
    autostart: bool,
    desktop: bool,
    counter: bool,
    keep_era: bool,
    era: String,
}

#[derive(Clone, Serialize)]
struct Step {
    pct: f64,
    log: String,
}

struct Launch {
    mode: &'static str,
    era: String,
    dir: PathBuf,
}

/// No `app`: a quiet update, which has no window to tell.
/// `detail` may name a file or a folder: the window shows it, the log never gets it.
fn emit(app: Option<&AppHandle>, pct: f64, step: &'static str, detail: impl std::fmt::Display) {
    write_log(step, None);
    if let Some(app) = app {
        let _ = app.emit("setup-step", Step { pct, log: format!("{} {detail}", tr(step)).trim_end().to_string() });
    }
}

/// The steps of this run, and Windows' number for what failed, go to %TEMP%\katsudo-setup.log. Only words from this
/// source: a folder's name can hold the person's. Each run begins a new file, which also takes away what 1.7.3 and
/// older wrote. A file or link someone else put there is replaced, never written to.
fn write_log(step: &'static str, number: Option<i32>) {
    use std::{fs::{self, File}, io::Write, sync::{Mutex, PoisonError}};
    static LOG: Mutex<Option<File>> = Mutex::new(None);
    let mut log = LOG.lock().unwrap_or_else(PoisonError::into_inner);
    if log.is_none() {
        let path = std::env::temp_dir().join("katsudo-setup.log");
        let _ = fs::remove_file(&path);
        *log = fs::OpenOptions::new().write(true).create_new(true).open(&path).ok();
        if let Some(f) = log.as_mut() {
            let _ = writeln!(f, "Katsudō Setup {VERSION}");
        }
    }
    if let Some(f) = log.as_mut() {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let _ = match number {
            Some(n) => writeln!(f, "[{at}] {step}, Windows error {n}"),
            None => writeln!(f, "[{at}] {step}"),
        };
    }
}

/// Windows' own number for what went wrong, without its text.
fn error_number(e: &anyhow::Error) -> Option<i32> {
    e.chain().find_map(|c| c.downcast_ref::<std::io::Error>().and_then(|e| e.raw_os_error()).or_else(|| c.downcast_ref::<windows::core::Error>().map(|e| e.code().0)))
}

/// Whether this runs with an administrator's rights. Katsudō Setup never asks for them, but someone can start it that way.
fn admin() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return removal_needs_guards(None);
        }
        let mut e = TOKEN_ELEVATION::default();
        let mut len = 0;
        let read = GetTokenInformation(token, TokenElevation, Some(std::ptr::addr_of_mut!(e).cast()),
            std::mem::size_of_val(&e) as u32, &mut len);
        let _ = CloseHandle(token);
        removal_needs_guards(read.ok().map(|_| e.TokenIsElevated != 0))
    }
}

fn removal_needs_guards(elevated: Option<bool>) -> bool {
    // Unknown rights must never relax the uninstaller's path checks.
    elevated.unwrap_or(true)
}

#[test]
fn an_unknown_token_keeps_the_stricter_removal_checks() {
    assert!(removal_needs_guards(None));
    assert!(removal_needs_guards(Some(true)));
    assert!(!removal_needs_guards(Some(false)));
}

/// Only use ordinary drive paths with no parent or alias components.
/// Check every existing ancestor, including the ones above the app directory.
fn direct(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    use std::path::{Component, Prefix};
    if !path.is_absolute() || !matches!(path.components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_))) {
        return false;
    }
    if path.to_string_lossy().split(['/', '\\']).skip(1)
        .any(|s| s.ends_with([' ', '.']) || s.contains(':')) {
        return false;
    }
    path.ancestors().all(|p| match std::fs::symlink_metadata(p) {
        Ok(m) => m.file_attributes() & 0x400 == 0 && (p == path || m.is_dir()),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    })
}

fn no_links(dir: &Path, file: &Path) -> bool {
    file.starts_with(dir) && file.parent().is_some_and(direct)
}

fn installed_at(dir: &Path) -> bool {
    dir.file_name().is_some() && direct(dir) &&
        reg::get(uninstall_key(), "InstallLocation").is_some_and(|s| Path::new(&s) == dir)
}

#[test]
fn refuse_parent_components_and_virtual_destinations() {
    assert!(!direct(Path::new(r"X:\Sample\..\Folder")));
    assert!(!direct(Path::new(r"X:\Folder.\file")));
    assert!(!direct(Path::new(r"X:\Folder\file:stream")));
    assert!(!direct(Path::new(r"folder\file")));
    assert!(!direct(Path::new(r"\\example\share\file")));
}

/// Publish a complete new file. Writing through an existing name could
/// change another file linked to it, including an old staging file.
fn put_file(path: &Path, mut input: impl std::io::Read) -> anyhow::Result<()> {
    if !direct(path) { anyhow::bail!(tr("Choose a folder without links.")); }
    let parent = path.parent().context(tr("Missing install folder"))?;
    let tick = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    let tmp = parent.join(format!("katsudo-{}-{tick}.new", std::process::id()));
    let mut out = std::fs::File::create_new(&tmp)?;
    let done = std::io::copy(&mut input, &mut out).and_then(|_| out.sync_all());
    drop(out);
    let done = done.and_then(|_| std::fs::rename(&tmp, path));
    if done.is_err() {
        // Its own file, made just above: left here, it would also keep the folder after an uninstall.
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(done?)
}

#[cfg(test)]
#[test]
fn a_failed_replacement_leaves_no_copy() {
    let dir = std::env::temp_dir().join(format!("katsudo-put-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let target = dir.join("katsudo.exe");
    put_file(&target, &b"old"[..]).unwrap();
    // Open without sharing, as a program that is running just then.
    let held = { use std::os::windows::fs::OpenOptionsExt; std::fs::OpenOptions::new().read(true).share_mode(1).open(&target).unwrap() };
    assert!(put_file(&target, &b"new"[..]).is_err());
    drop(held);
    assert_eq!(std::fs::read(&target).unwrap(), b"old");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    put_file(&target, &b"new"[..]).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"new");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Never follow a redirected data folder, regardless of the account.
/// A link at Problems itself can be removed without touching the target.
fn forget_problems(data: &Path, admin: bool) -> bool {
    const FILES: [&str; 3] = ["problems.txt", "problems.tmp", "open.txt"];
    let dir = data.join("Problems");
    if !no_links(data, &dir) { return false; }
    let gone = || FILES.iter().all(|f| std::fs::symlink_metadata(dir.join(f))
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound));
    if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_symlink()) {
        return std::fs::remove_dir(&dir).or_else(|_| std::fs::remove_file(&dir)).is_ok();
    }
    if !direct(&dir) || (admin && FILES.iter().any(|f| !direct(&dir.join(f)))) {
        return false;
    }
    // Another program may be reading one of them, so this is tried for a moment.
    for wait in [0, 250, 250, 500] {
        std::thread::sleep(Duration::from_millis(wait));
        for f in FILES {
            let _ = std::fs::remove_file(dir.join(f));
        }
        if std::fs::remove_dir(&dir).is_ok() || !dir.exists() {
            return true;
        }
    }
    gone()
}

/// Runs `start`, which starts a program. If that program's file is damaged, Windows would show a box of its own and
/// hold Setup up until someone closes it. This way the start just fails.
fn quietly<T>(start: impl FnOnce() -> T) -> T {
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

#[test]
fn a_counter_launch_only_changes_error_mode_during_the_call() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetThreadErrorMode() -> u32;
    }
    let read = || unsafe { GetThreadErrorMode() };
    let original = read();
    assert_eq!(quietly(read) & 0x8001, 0x8001);
    assert_eq!(read(), original);
}

/// An install folder must be a plain absolute path on a drive (the folder picker can hand
/// back virtual locations like "This PC" or a library, which Windows can't create files in).
fn check_dir(dir: &str) -> anyhow::Result<PathBuf> {
    let d = dir.trim().trim_matches('"');
    let p = PathBuf::from(d);
    let bad = d.chars().skip(2).any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*' | ':')) || d.starts_with("::");
    if d.is_empty() || p.file_name().is_none() || !direct(&p) || bad {
        anyhow::bail!(fill("Katsudō can't be installed in \"{folder}\". Pick a normal folder on a drive, for example {example}.", &[("folder", &d), ("example", &default_dir().display())]));
    }
    Ok(p)
}

fn default_dir() -> PathBuf {
    if test_mode() {
        if let Ok(dir) = std::env::var("KATSUDO_SETUP_TEST_DIR") {
            return PathBuf::from(dir).join("Katsudo");
        }
    }
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("Katsudo")
}

/// Where Katsudō keeps its things: the database and backups, then the window's own files and the list of problems.
fn data_dirs() -> Vec<PathBuf> {
    let bases = if test_mode() {
        // Never your real data.
        let Some(dir) = std::env::var_os("KATSUDO_SETUP_TEST_DIR").map(PathBuf::from) else { return vec![] };
        vec![dir.join("roaming"), dir.join("local")]
    } else {
        ["APPDATA", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect()
    };
    bases.into_iter().filter(|b| b.is_absolute()).map(|b| b.join("app.katsudo.desktop")).collect()
}

// ---- registry ---------------------------------------------------------------------

#[cfg(windows)]
mod reg {
    use winreg::{enums::*, RegKey};
    fn hkcu() -> RegKey {
        RegKey::predef(HKEY_CURRENT_USER)
    }
    pub fn get(path: &str, name: &str) -> Option<String> {
        hkcu().open_subkey(path).ok()?.get_value::<String, _>(name).ok()
    }
    pub fn set_str(path: &str, name: &str, value: &str) -> std::io::Result<()> {
        hkcu().create_subkey(path)?.0.set_value(name, &value)
    }
    pub fn get_u32(path: &str, name: &str) -> Option<u32> {
        hkcu().open_subkey(path).ok()?.get_value::<u32, _>(name).ok()
    }
    pub fn set_u32(path: &str, name: &str, value: u32) -> std::io::Result<()> {
        hkcu().create_subkey(path)?.0.set_value(name, &value)
    }
    pub fn delete_value(path: &str, name: &str) {
        if let Ok(k) = hkcu().open_subkey_with_flags(path, KEY_SET_VALUE) {
            let _ = k.delete_value(name);
        }
    }
    pub fn delete_tree(path: &str) {
        let _ = hkcu().delete_subkey_all(path);
    }
}

// ---- processes ----------------------------------------------------------------------

/// Process ids whose executable is `exe` (case-insensitive).
#[cfg(windows)]
fn running(exe: &Path) -> Vec<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    let want = exe.to_string_lossy().to_lowercase();
    let mut out = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let name = String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)]);
            if name.eq_ignore_ascii_case(APP_EXE) {
                if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID) {
                    let mut buf = [0u16; 1024];
                    let mut len = buf.len() as u32;
                    if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok()
                        && String::from_utf16_lossy(&buf[..len as usize]).to_lowercase() == want
                    {
                        out.push(e.th32ProcessID);
                    }
                    let _ = CloseHandle(h);
                }
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

#[cfg(windows)]
fn terminate(pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let _ = TerminateProcess(h, 0);
            let _ = CloseHandle(h);
        }
    }
}

/// Whether this Katsudō's window is open, rather than in the tray or minimized.
#[cfg(windows)]
fn has_window(pid: u32) -> bool {
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowThreadProcessId, IsIconic, IsWindowVisible};
    let mut last = HWND::default();
    unsafe {
        while let Ok(h) = FindWindowExW(HWND::default(), last, PCWSTR::null(), w!("Katsudō")) {
            let mut owner = 0;
            GetWindowThreadProcessId(h, Some(&mut owner));
            if owner == pid && IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() {
                return true;
            }
            last = h;
        }
    }
    false
}

/// Same name as the app's `quit_event_name`: FNV-1a of the lower-cased exe path.
fn quit_event_name(exe: &Path) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in exe.to_string_lossy().to_lowercase().bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    format!("Local\\KatsudoQuit-{h:016x}")
}

/// Signal the running copy's quit event; false if it has none (versions before 0.3).
#[cfg(windows)]
fn signal_quit(exe: &Path) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};
    unsafe {
        match OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(quit_event_name(exe))) {
            Ok(h) => {
                let ok = SetEvent(h).is_ok();
                let _ = CloseHandle(h);
                ok
            }
            Err(_) => false,
        }
    }
}

/// Ask a running Katsudō to save and quit (its quit event, else `--quit` through its
/// single-instance lock); versions that ignore both are stopped after a few seconds.
fn stop_app(app: Option<&AppHandle>, dir: &Path, pct: f64) {
    let exe = dir.join(APP_EXE);
    if running(&exe).is_empty() {
        return;
    }
    emit(app, pct, key("asking Katsudō to save and close"), "");
    if !signal_quit(&exe) {
        let _ = quietly(|| app_command(&exe).arg("--quit").spawn());
    }
    let started = Instant::now();
    while !running(&exe).is_empty() && started.elapsed() < Duration::from_secs(6) {
        std::thread::sleep(Duration::from_millis(150));
    }
    for pid in running(&exe) {
        emit(app, pct, key("an older version did not close by itself; stopping it"), "");
        terminate(pid);
    }
    std::thread::sleep(Duration::from_millis(300));
}

// ---- shortcuts ------------------------------------------------------------------------

#[cfg(windows)]
fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

fn test_shortcuts(sub: &str) -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var("KATSUDO_SETUP_TEST_DIR").ok()?).join(sub);
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn programs_dir() -> Option<PathBuf> {
    if test_mode() {
        return test_shortcuts("programs");
    }
    known_folder(&windows::Win32::UI::Shell::FOLDERID_Programs)
}

fn desktop_dir() -> Option<PathBuf> {
    if test_mode() {
        return test_shortcuts("desktop");
    }
    known_folder(&windows::Win32::UI::Shell::FOLDERID_Desktop)
}

#[cfg(windows)]
fn shortcut(lnk: &Path, target: &Path, description: &str) -> anyhow::Result<()> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(target.as_os_str()))?;
        if let Some(dir) = target.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str()))?;
        }
        link.SetDescription(&HSTRING::from(description))?;
        link.SetIconLocation(&HSTRING::from(target.as_os_str()), 0)?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(lnk.as_os_str()), true)?;
    }
    Ok(())
}

/// Every shortcut name this or the earlier NSIS installer may have made.
fn shortcut_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in [programs_dir(), desktop_dir()].into_iter().flatten() {
        out.push(dir.join("Katsudō.lnk"));
        out.push(dir.join("Katsudo.lnk"));
    }
    out
}

// ---- commands -----------------------------------------------------------------------

/// The texts of the page's language. It asks before it shows anything.
#[tauri::command]
fn words() -> tauri::ipc::Response {
    tauri::ipc::Response::new(words::json(words::lang()))
}

#[tauri::command]
fn info(launch: tauri::State<Launch>) -> Info {
    look(&launch)
}

fn look(launch: &Launch) -> Info {
    let existing_dir = reg::get(uninstall_key(), "InstallLocation").map(PathBuf::from);
    let dir = if launch.mode == "uninstall" { launch.dir.clone() } else { existing_dir.unwrap_or_else(default_dir) };
    let installed = dir.join(APP_EXE).is_file();
    Info {
        mode: launch.mode,
        version: VERSION,
        era: launch.era.clone(),
        existing_version: if installed { Some(reg::get(uninstall_key(), "DisplayVersion").unwrap_or_else(|| tr("an earlier version").into())) } else { None },
        running: !running(&dir.join(APP_EXE)).is_empty(),
        autostart: !installed
            || reg::get(run_key(), RUN_VALUE).is_some()
            // Up to 1.6, "run as administrator" started it from a sign-in task instead.
            || (reg::get_u32(app_key(), "RunAsAdmin").is_some_and(|v| v != 0) && reg::get(app_key(), "AdminTask").is_some()),
        desktop: installed && desktop_dir().is_some_and(|d| d.join("Katsudō.lnk").exists() || d.join("Katsudo.lnk").exists()),
        counter: counter::wanted(),
        dir: dir.to_string_lossy().into_owned(),
        size_mb: APP_SIZE.parse::<f64>().unwrap_or(0.0) / 1e6,
    }
}

#[tauri::command]
async fn install(app: AppHandle, opts: Options) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        write_log("install", None);
        do_install(Some(&app), &opts).map_err(|e| {
            write_log("FAILED", error_number(&e));
            format!("{e:#}")
        })
    })
        .await
        .map_err(|e| e.to_string())?
}

/// Installs Katsudō. The answer is something to tell you at the end, or nothing.
fn do_install(app: Option<&AppHandle>, o: &Options) -> anyhow::Result<String> {
    let dir = check_dir(&o.dir)?;
    emit(app, 0.04, key("target"), dir.display());
    stop_app(app, &dir, 0.08);

    emit(app, 0.15, key("unpacking katsudo.exe"), format!("({:.1} MB)", APP_SIZE.parse::<f64>().unwrap_or(0.0) / 1e6));
    std::fs::create_dir_all(&dir).with_context(|| fill("Couldn\'t create {path}", &[("path", &dir.display())]))?;
    let exe = dir.join(APP_EXE);
    let bytes = miniz_oxide::inflate::decompress_to_vec(PAYLOAD).map_err(|e| anyhow::anyhow!("{} ({e:?})", tr("The installer is damaged.")))?;
    put_program(app, &dir, &bytes)?;
    emit(app, 0.45, key("katsudo.exe written"), "");

    let me = std::env::current_exe()?;
    let uninstaller = dir.join(UNINSTALL_EXE);
    if me != uninstaller {
        put_file(&uninstaller, std::fs::File::open(&me)?).with_context(|| fill("Couldn\'t write {path}", &[("path", &uninstaller.display())]))?;
    }
    emit(app, 0.55, key("uninstall.exe written"), "");
    let licences = dir.join("licences");
    if !direct(&licences) { anyhow::bail!(tr("The licence folder is redirected.")); }
    std::fs::create_dir_all(&licences).with_context(|| fill("Couldn\'t create {path}", &[("path", &licences.display())]))?;
    for (name, packed) in LICENCES {
        let text = miniz_oxide::inflate::decompress_to_vec(packed).map_err(|e| anyhow::anyhow!("{} ({e:?})", tr("The installer is damaged.")))?;
        put_file(&licences.join(name), &text[..]).with_context(|| fill("Couldn't write {path}", &[("path", name)]))?;
    }

    for old in shortcut_paths().into_iter().filter(|p| direct(p)) {
        let _ = std::fs::remove_file(old);
    }
    if let Some(programs) = programs_dir().filter(|d| direct(&d.join("Katsudō.lnk"))) {
        shortcut(&programs.join("Katsudō.lnk"), &exe, tr("Katsudō activity tracker")).with_context(|| fill("Couldn't add the Start menu shortcut in {path}", &[("path", &programs.display())]))?;
        emit(app, 0.65, key("start menu shortcut added"), "");
    }
    if o.desktop {
        if let Some(desktop) = desktop_dir().filter(|d| direct(&d.join("Katsudō.lnk"))) {
            shortcut(&desktop.join("Katsudō.lnk"), &exe, tr("Katsudō activity tracker")).with_context(|| fill("Couldn't add the desktop shortcut in {path}", &[("path", &desktop.display())]))?;
            emit(app, 0.7, key("desktop shortcut added"), "");
        }
    }

    let quoted = |p: &Path| format!("\"{}\"", p.display());
    reg::set_str(uninstall_key(), "DisplayName", "Katsudō").context(tr("Couldn't register Katsudō with Windows"))?;
    reg::set_str(uninstall_key(), "DisplayVersion", VERSION).context(tr("Couldn't register Katsudō with Windows"))?;
    reg::set_str(uninstall_key(), "Publisher", "Katsudō").context(tr("Couldn't register Katsudō with Windows"))?;
    reg::set_str(uninstall_key(), "DisplayIcon", &exe.to_string_lossy()).context(tr("Couldn't register Katsudō with Windows"))?;
    reg::set_str(uninstall_key(), "InstallLocation", &dir.to_string_lossy()).context(tr("Couldn't register Katsudō with Windows"))?;
    reg::set_str(uninstall_key(), "UninstallString", &format!("{} --uninstall", quoted(&uninstaller))).context(tr("Couldn't register Katsudō with Windows"))?;
    // Versions before 1.6 promised a silent uninstall there never was.
    reg::delete_value(uninstall_key(), "QuietUninstallString");
    reg::set_u32(uninstall_key(), "EstimatedSize", (bytes.len() as u64 / 1024 + 4096) as u32).context(tr("Couldn't register Katsudō with Windows"))?;
    reg::set_u32(uninstall_key(), "NoModify", 1).context(tr("Couldn't register Katsudō with Windows"))?;
    reg::set_u32(uninstall_key(), "NoRepair", 1).context(tr("Couldn't register Katsudō with Windows"))?;
    emit(app, 0.8, key("registered in apps & features"), "");

    reg::set_str(app_key(), "InstallDir", &dir.to_string_lossy()).context(tr("Couldn't register Katsudō with Windows"))?;
    reg::set_str(app_key(), "Version", VERSION).context(tr("Couldn't register Katsudō with Windows"))?;
    reg::set_u32(app_key(), "InstallerAutostart", o.autostart as u32).context(tr("Couldn't register Katsudō with Windows"))?;
    if o.keep_era && ERAS.contains(&o.era.as_str()) {
        reg::set_str(app_key(), "InitialTheme", &o.era).context(tr("Couldn't register Katsudō with Windows"))?;
    } else {
        reg::delete_value(app_key(), "InitialTheme");
    }
    if o.autostart {
        reg::set_str(run_key(), RUN_VALUE, &format!("{} --minimized", quoted(&exe))).context(tr("Couldn't register Katsudō with Windows"))?;
        emit(app, 0.9, key("starts with windows"), "");
    } else {
        reg::delete_value(run_key(), RUN_VALUE);
        emit(app, 0.9, key("will not start with windows"), "");
    }
    // Windows would ask about the counter. A quiet update leaves it as it is.
    let note = if app.is_some() { set_counter(app, o.counter) } else { "" };
    emit(app, 1.0, key("done"), "");
    Ok(note.into())
}

/// Swaps the program's file. Someone can open Katsudō in the moment between closing it and this: then it's closed once more.
fn put_program(app: Option<&AppHandle>, dir: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let exe = dir.join(APP_EXE);
    let mut put = put_file(&exe, bytes);
    if put.is_err() && !running(&exe).is_empty() {
        OPENED_MEANWHILE.store(true, std::sync::atomic::Ordering::Relaxed);
        stop_app(app, dir, 0.3);
        put = put_file(&exe, bytes);
    }
    put.with_context(|| fill("Couldn't replace {path} (is an old Katsudō still running?)", &[("path", &exe.display())]))
}

/// `--update`: the new version over the Katsudō that is here, with the choices it has. Nothing is
/// asked or shown, and it comes back if it was running. The answer is the exit code; None if
/// there is no Katsudō to update.
fn quiet_update(launch: &Launch) -> Option<i32> {
    let now = look(launch);
    now.existing_version.as_ref()?;
    let dir = PathBuf::from(&now.dir);
    if !installed_at(&dir) || !direct(&dir.join(APP_EXE)) { return Some(1); }
    let exe = dir.join(APP_EXE);
    let was = running(&exe);
    let open = was.iter().any(|&pid| has_window(pid));
    // An era picked when it was installed still waits for Katsudō's first start.
    let era = reg::get(app_key(), "InitialTheme");
    let opts = Options {
        dir: now.dir,
        autostart: now.autostart,
        desktop: now.desktop,
        counter: now.counter,
        keep_era: era.is_some(),
        era: era.unwrap_or_default(),
    };
    write_log("quiet update", None);
    let done = do_install(None, &opts);
    if let Err(e) = &done {
        write_log("FAILED", error_number(e));
    }
    // Also after a failure: then it is the old one.
    let opened = OPENED_MEANWHILE.load(std::sync::atomic::Ordering::Relaxed);
    if (opened || !was.is_empty()) && running(&exe).is_empty() {
        let mut app = app_command(&exe);
        if !open && !opened {
            app.arg("--minimized");
        }
        if let Err(e) = quietly(|| app.current_dir(&dir).spawn()) {
            write_log("Katsudō didn't start again", e.raw_os_error());
            return Some(1);
        }
    }
    Some(done.is_err() as i32)
}

fn log_counter(on: bool, how: counter::Outcome) {
    use counter::Outcome::*;
    write_log(if on { "adding the counter" } else { "removing the counter" }, None);
    write_log(match how { Done => "done", Failed => "that failed", Refused | OtherAccount => "nothing changed" }, None);
}

/// Last of all, so Katsudō is installed whatever you answer Windows.
fn set_counter(app: Option<&AppHandle>, on: bool) -> &'static str {
    if test_mode() {
        return "";
    }
    if counter::needs_change(on) {
        emit(app, 0.94, key("windows asks about the counter for administrator apps"), "");
    }
    let how = counter::set(on);
    log_counter(on, how);
    match (how, on) {
        (counter::Outcome::Done, _) => "",
        (counter::Outcome::OtherAccount, true) => tr("Apps run as administrator aren't counted: that only works in a Windows account that is an administrator itself."),
        (_, true) => tr("Apps run as administrator aren't counted: the counter couldn't be added. Settings in Katsudō can try again."),
        (_, false) => tr("The counter for apps run as administrator couldn't be removed. Settings in Katsudō can try again."),
    }
}

#[tauri::command]
fn launch_app(app: AppHandle, dir: String) {
    if let Some(exe) = installed_program(&dir) {
        let _ = quietly(|| app_command(&exe).spawn());
    }
    app.exit(0);
}

/// The program in the folder as it was typed, read as the installation read it: Explorer copies a path with quotes.
fn installed_program(dir: &str) -> Option<PathBuf> {
    let dir = check_dir(dir).ok()?;
    let exe = dir.join(APP_EXE);
    (installed_at(&dir) && direct(&exe)).then_some(exe)
}

/// Windows holds on to files for a moment after a program closes: keep trying for about five seconds.
fn patiently(mut f: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    for _ in 0..20 {
        if f().is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    f()
}

#[tauri::command]
async fn uninstall(app: AppHandle, remove_data: bool) -> Result<String, String> {
    let dir = app.state::<Launch>().dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        write_log("uninstall", None);
        do_uninstall(Some(&app), &dir, remove_data).map_err(|e| {
            write_log("FAILED", error_number(&e));
            format!("{e:#}")
        })
    })
        .await
        .map_err(|e| e.to_string())?
}

/// Removes Katsudō. The answer is what had to stay, to tell you at the end, or nothing.
fn do_uninstall(app: Option<&AppHandle>, dir: &Path, remove_data: bool) -> anyhow::Result<String> {
    let (admin, data, mut left) = (admin(), data_dirs(), Vec::<String>::new());
    if !removal_root(dir) || data.len() != 2 || data.iter().any(|d| !removal_root(d)) {
        anyhow::bail!(tr("The program or data folder is linked or unreadable. Nothing was removed."));
    }
    if !installed_at(dir) || !direct(&dir.join(APP_EXE)) || !direct(&dir.join(UNINSTALL_EXE))
        || !dir.join(UNINSTALL_EXE).is_file() || data.iter().any(|p| !p.parent().is_some_and(direct)) {
        anyhow::bail!(tr("The registered installation or data folder couldn't be confirmed. Nothing was removed."));
    }
    stop_app(app, dir, 0.1);
    // The list of problems is no history worth keeping, and nothing would empty it any more.
    let forgotten = data.iter().all(|d| forget_problems(d, admin));
    for lnk in shortcut_paths().into_iter().filter(|p| direct(p)) {
        if std::fs::remove_file(&lnk).is_ok() {
            emit(app, 0.3, key("removed"), lnk.file_name().unwrap_or_default().to_string_lossy());
        }
    }
    reg::delete_value(run_key(), RUN_VALUE);
    if !test_mode() {
        reg::delete_value(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run", RUN_VALUE);
        if counter::needs_change(false) {
            emit(app, 0.4, key("windows asks about removing the counter"), "");
            log_counter(false, counter::set(false));
        }
    }
    // Where Windows doesn't let programs start from Temp, this is the uninstaller in the folder itself, and it can't
    // delete the file it runs from.
    let me = std::env::current_exe().ok();
    for name in [APP_EXE, UNINSTALL_EXE] {
        let file = dir.join(name);
        if me.as_ref().is_some_and(|me| me.to_string_lossy().eq_ignore_ascii_case(&file.to_string_lossy())) {
            left.push(fill("Only the uninstaller is left in {path}. You can delete that folder yourself.", &[("path", &dir.display())]));
            continue;
        }
        patiently(|| if file.exists() { std::fs::remove_file(&file) } else { Ok(()) })
            .with_context(|| fill("{path} couldn't be deleted. Katsudō is still in Windows' list of apps, so you can try again", &[("path", &file.display())]))?;
    }
    // After the files: while one of them can't be deleted, Katsudō stays in Windows' list and can be removed again.
    reg::delete_tree(uninstall_key());
    reg::delete_tree(app_key());
    emit(app, 0.5, key("removed from apps & features and sign-in"), "");
    let licences = dir.join("licences");
    for (name, _) in LICENCES {
        if no_links(dir, &licences.join(name)) {
            let _ = std::fs::remove_file(licences.join(name));
        }
    }
    let _ = std::fs::remove_dir(&licences);
    let _ = std::fs::remove_dir(dir);
    emit(app, 0.7, key("removed"), dir.display());
    let mut linked = false;
    if remove_data {
        for data in data.iter().filter(|d| d.exists()) {
            // Of a link only the link goes, so what it leads to is still there.
            if std::fs::symlink_metadata(data).is_ok_and(|m| m.is_symlink()) {
                linked = true;
                left.push(fill("{path} was only a link to another folder. The link is gone, but what it led to is still there.", &[("path", &data.display())]));
            } else {
                // Someone keeps the backups on another drive, for example.
                for inside in std::fs::read_dir(data).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|k| k.is_symlink())) {
                    left.push(fill("{path} was only a link. The link is gone, but what it led to is still there.", &[("path", &inside.path().display())]));
                }
            }
            std::fs::remove_dir_all(data).with_context(|| fill("Couldn't delete {path}", &[("path", &data.display())]))?;
            emit(app, 0.9, key("deleted"), data.display());
        }
    } else {
        emit(app, 0.9, key("kept your database and backups"), "");
    }
    if !forgotten && (linked || !remove_data) {
        left.push(tr("The list of problems Katsudō kept (the file problems.txt) couldn't be deleted. It holds no names, only what went wrong and when.").into());
    }
    emit(app, 1.0, key("done"), "");
    Ok(left.join(words::gap()))
}

/// Windows' System32 folder, asked of Windows itself: a program started by bare name could be
/// another one in the folder this runs from, and some of these run as administrator.
fn system_dir() -> PathBuf {
    let mut buf = [0u16; 260];
    let n = unsafe { windows::Win32::System::SystemInformation::GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if n == 0 || n > buf.len() {
        return r"C:\Windows\System32".into();
    }
    String::from_utf16_lossy(&buf[..n]).into()
}

#[tauri::command]
fn quit(app: AppHandle) {
    app.exit(0);
}

// ---- start -------------------------------------------------------------------------------

/// The uninstaller can't delete itself while running from the install folder, so it hands
/// over to a copy in %TEMP%.
fn relaunch_from_temp(dir: &Path) -> bool {
    let me = match std::env::current_exe() {
        Ok(p) => p,
        Err(_) => return false,
    };
    let temp = std::env::temp_dir().join(format!("katsudo-uninstall-{}.exe", std::process::id()));
    if !direct(&temp) { return false; }
    let Ok(mut output) = std::fs::File::create_new(&temp) else { return false };
    let Ok(mut source) = std::fs::File::open(&me) else { return false };
    if std::io::copy(&mut source, &mut output).is_err() || output.sync_all().is_err() { return false; }
    drop(output);
    let mut args: Vec<String> = std::env::args().skip(1).filter(|a| a != "--uninstall").collect();
    args.extend(["--uninstall".into(), "--from-temp".into(), "--dir".into(), dir.to_string_lossy().into_owned()]);
    quietly(|| std::process::Command::new(&temp).args(args).spawn()).is_ok()
}

/// A new folder in `temp` for the browser of the setup's own window. Takes away what earlier setups left there.
fn browser_folder(temp: &Path) -> PathBuf {
    const NAME: &str = "katsudo-setup-webview";
    for old in std::fs::read_dir(temp).into_iter().flatten().flatten() {
        let name = old.file_name().to_string_lossy().into_owned();
        // One that isn't an hour old can belong to a setup that is open right now.
        let done = || old.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age > Duration::from_secs(3600)));
        if name == NAME || (name.strip_prefix(NAME).and_then(|n| n.strip_prefix('-')).is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit() || b == b'-')) && done()) {
            let _ = forget_folder(&old.path());
        }
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    temp.join(format!("{NAME}-{}-{stamp}", std::process::id()))
}

/// Deletes a folder of the setup's own with everything in it. One that is a link loses only the link.
fn forget_folder(dir: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(m) if m.is_symlink() => std::fs::remove_dir(dir),
        Ok(_) => std::fs::remove_dir_all(dir),
    }
}

/// The copy can't be deleted while it runs, but it can get the name that Seikatsu looks for among
/// the temporary files. Windows' own cleaning takes it too.
fn step_aside() {
    if let Ok(me) = std::env::current_exe() {
        let _ = std::fs::rename(me, std::env::temp_dir().join(format!("katsudo-uninstalled-{}.tmp", std::process::id())));
    }
}

fn main() {
    // Setup usually runs from Downloads, where anything could sit beside it, and a DLL with the
    // right name would otherwise be loaded ahead of the real one. From here on, DLLs come from
    // System32 only (the /DEPENDENTLOADFLAG in build.rs covers the imports loaded before main).
    unsafe {
        use windows::Win32::System::LibraryLoader::{SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32};
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
    let args: Vec<String> = std::env::args().collect();
    // First of all: one of these runs as administrator, and does nothing but its one thing.
    if let Some(code) = counter::command(&args) {
        std::process::exit(code);
    }
    // Setup speaks the language of Windows.
    words::speak(None);
    let arg_after = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    let me = std::env::current_exe().unwrap_or_default();
    let named_uninstall = me.file_name().map(|n| n.eq_ignore_ascii_case(UNINSTALL_EXE)).unwrap_or(false);
    let uninstalling = args.iter().any(|a| a == "--uninstall") || named_uninstall;
    let from_temp = args.iter().any(|a| a == "--from-temp");
    let dir = arg_after("--dir").map(PathBuf::from).unwrap_or_else(|| {
        if named_uninstall { me.parent().map(Path::to_path_buf).unwrap_or_else(default_dir) } else { default_dir() }
    });
    if uninstalling && !from_temp && relaunch_from_temp(&dir) {
        return;
    }

    // A random era every run (or --era for a specific one).
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    let era = arg_after("--era").filter(|e| ERAS.contains(&e.as_str())).unwrap_or_else(|| ERAS[(nanos as usize / 7) % ERAS.len()].to_string());

    let launch = Launch { mode: if uninstalling { "uninstall" } else { "install" }, era, dir };
    if !uninstalling && args.iter().any(|a| a == "--update") {
        if let Some(code) = quiet_update(&launch) {
            std::process::exit(code);
        }
    }

    if !webview2::ensure(tr("Katsudō Setup||a window's title"), false) {
        std::process::exit(1);
    }

    // Keep the setup window's browser profile out of the app's folders.
    if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", browser_folder(&std::env::temp_dir()));
        OWN_WEBVIEW_FOLDER.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(launch)
        .invoke_handler(tauri::generate_handler![words, info, install, launch_app, uninstall, quit])
        .setup(|app| {
            app.webview_windows().values().for_each(alt::opens_no_menu);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while starting Katsudō Setup")
        .run(move |_app, event| {
            if let tauri::RunEvent::Exit = event {
                if from_temp {
                    step_aside();
                }
                // Its browser needs a moment to let go. What stays is taken away by the next setup.
                if OWN_WEBVIEW_FOLDER.load(std::sync::atomic::Ordering::Relaxed) {
                    if let Some(own) = std::env::var_os("WEBVIEW2_USER_DATA_FOLDER") {
                        let _ = patiently(|| forget_folder(Path::new(&own)));
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Katsudō started from the setup keeps its own browser folder, not the setup's in %TEMP%.
    #[test]
    fn katsudo_never_gets_the_setups_browser_folder() {
        use std::ffi::OsStr;
        let exe = Path::new("katsudo.exe");
        let gets = |cmd: &std::process::Command| cmd.get_envs().find(|(k, _)| *k == OsStr::new("WEBVIEW2_USER_DATA_FOLDER")).map(|(_, v)| v.is_none());
        assert_eq!(gets(&app_command(exe)), None, "the setup's own folder isn't set, so nothing changes");
        OWN_WEBVIEW_FOLDER.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(gets(&app_command(exe)), Some(true), "set by the setup: removed for Katsudō");
        OWN_WEBVIEW_FOLDER.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    #[test]
    fn the_setups_browser_folder_leaves_nothing_behind() {
        let temp = std::env::temp_dir().join(format!("katsudo-browser-{}", std::process::id()));
        let other = temp.join("theirs");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("keep.txt"), "x").unwrap();
        let old = temp.join("katsudo-setup-webview");
        fs::create_dir_all(old.join("Default")).unwrap();
        fs::write(old.join("Default/state"), "x").unwrap();
        let open_now = temp.join("katsudo-setup-webview-12-34");
        fs::create_dir_all(&open_now).unwrap();
        fs::create_dir_all(temp.join("katsudo-setup-webview-mine")).unwrap();
        let new = browser_folder(&temp);
        assert!(!old.exists() && !new.exists() && new != open_now);
        assert!(open_now.exists() && temp.join("katsudo-setup-webview-mine").exists());
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&old).arg(&other).output().unwrap().status.success());
        browser_folder(&temp);
        assert!(fs::symlink_metadata(&old).is_err() && other.join("keep.txt").exists(), "only the link goes");
        fs::remove_dir_all(&temp).unwrap();
    }

    fn own_folder(name: &str) -> PathBuf {
        let temp = std::env::temp_dir().canonicalize().unwrap().to_string_lossy().trim_start_matches(r"\\?\").to_owned();
        let dir = Path::new(&temp).join(format!("katsudo-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// While a program file can't be deleted, Katsudō stays in Windows' list, and removing it works the next time.
    #[test]
    fn an_uninstall_that_fails_can_be_repeated() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = own_folder("again");
        std::env::set_var("KATSUDO_SETUP_TEST", "1");
        std::env::set_var("KATSUDO_SETUP_TEST_DIR", &root);
        let dir = root.join("Katsudo");
        fs::create_dir_all(&dir).unwrap();
        for name in [APP_EXE, UNINSTALL_EXE] {
            fs::write(dir.join(name), "sample").unwrap();
        }
        reg::set_str(uninstall_key(), "InstallLocation", &dir.to_string_lossy()).unwrap();
        // The setup's last button starts what was installed, also from a folder pasted with quotes.
        assert_eq!(installed_program(&format!("\"{}\"", dir.display())), Some(dir.join(APP_EXE)));
        assert_eq!(installed_program(&root.display().to_string()), None);
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(dir.join(APP_EXE)).unwrap();
        assert!(do_uninstall(None, &dir, false).is_err());
        assert!(installed_at(&dir), "Windows' list still has it");
        drop(held);
        assert_eq!(do_uninstall(None, &dir, false).unwrap(), "");
        assert!(!installed_at(&dir) && !dir.exists());
        reg::delete_tree(r"Software\KatsudoSetupTest");
        std::env::remove_var("KATSUDO_SETUP_TEST");
        std::env::remove_var("KATSUDO_SETUP_TEST_DIR");
        let _ = fs::remove_dir_all(&root);
    }

    /// Opened by hand just when an update swaps the file, Katsudō made the update fail. A harmless program of Windows stands in for it.
    #[test]
    fn a_program_opened_during_the_swap_is_closed_and_replaced() {
        let dir = own_folder("meanwhile");
        let exe = dir.join(APP_EXE);
        fs::copy(system_dir().join("ping.exe"), &exe).unwrap();
        use std::os::windows::process::CommandExt;
        let mut open = std::process::Command::new(&exe).creation_flags(0x0800_0000).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let put = put_program(None, &dir, b"new");
        let _ = open.kill();
        let _ = open.wait();
        put.unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        assert!(OPENED_MEANWHILE.load(std::sync::atomic::Ordering::Relaxed), "so it's opened again at the end");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A link in place of Katsudō's data folder, or of the list's own, leads somewhere else.
    #[test]
    fn removing_the_problems_never_empties_another_folder() {
        let root = std::env::temp_dir().join(format!("katsudo-links-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (data, other) = (root.join("data"), root.join("other"));
        let link = |at: &Path, to: &Path| assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap().status.success());
        let fill = |dir: &Path| {
            fs::create_dir_all(dir.join("Problems")).unwrap();
            for f in ["problems.txt", "open.txt"] {
                fs::write(dir.join("Problems").join(f), "x").unwrap();
            }
        };
        // As it is on every PC: the list goes, the settings stay.
        fill(&data);
        fs::write(data.join("settings"), "x").unwrap();
        assert!(forget_problems(&data, true));
        assert!(!data.join("Problems").exists() && data.join("settings").exists());
        fs::remove_dir_all(&data).unwrap();
        // The data folder is a link: an administrator's rights aren't used behind it.
        fill(&other);
        fs::write(other.join("Problems/theirs.txt"), "x").unwrap();
        link(&data, &other);
        assert!(fs::symlink_metadata(&data).unwrap().is_symlink());
        assert!(!forget_problems(&data, true), "it says the list is still there");
        assert!(other.join("Problems/problems.txt").exists());
        // Ordinary removal must not touch a redirected data folder either.
        assert!(!forget_problems(&data, false));
        assert!(other.join("Problems/problems.txt").exists() && other.join("Problems/theirs.txt").exists());
        // Not keeping the settings takes the link away, not what it leads to.
        fs::remove_dir_all(&data).unwrap();
        assert!(fs::symlink_metadata(&data).is_err() && other.join("Problems/theirs.txt").exists());
        // The list's own folder is a link: only the link goes, with or without administrator rights.
        fill(&other);
        fs::create_dir_all(&data).unwrap();
        for admin in [true, false] {
            link(&data.join("Problems"), &other.join("Problems"));
            assert!(forget_problems(&data, admin));
            assert!(fs::symlink_metadata(data.join("Problems")).is_err());
            assert!(other.join("Problems/problems.txt").exists() && other.join("Problems/open.txt").exists());
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_damaged_program_only_fails_to_start() {
        let file = std::env::temp_dir().join(format!("katsudo-damaged-{}.exe", std::process::id()));
        fs::write(&file, b"MZ, and then nothing that could run").unwrap();
        let started = quietly(|| std::process::Command::new(&file).spawn().map(drop));
        fs::remove_file(&file).unwrap();
        assert!(started.is_err());
    }

    #[test]
    fn an_error_gives_its_number_only() {
        let e = anyhow::Error::from(std::io::Error::from_raw_os_error(5)).context("writing C:\\Users\\Someone");
        assert_eq!(error_number(&e), Some(5));
        assert_eq!(error_number(&anyhow::anyhow!("no number")), None);
    }
}

/// Check before closing the app, changing registration or removing any shortcuts.
/// A missing leaf is normal. An unreadable or redirected ancestor is not.
fn removal_root(root: &std::path::Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    removal_chain(root, |p| match std::fs::symlink_metadata(p) {
        Ok(m) => m.is_dir() && m.file_attributes() & 0x400 == 0,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    })
}
fn removal_chain(root: &std::path::Path, check: impl FnMut(&std::path::Path) -> bool) -> bool {
    use std::path::{Component, Prefix};
    root.is_absolute() && matches!(root.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        && root.file_name().is_some()
        && !root.to_string_lossy().split(['/', '\\']).skip(1).any(|s| s.contains(':') || s.ends_with([' ', '.']))
        && root.ancestors().collect::<Vec<_>>().into_iter().rev().all(check)
}

#[test]
fn both_modes_stop_before_a_linked_root() {
    use std::path::Path;
    let root = Path::new(r"Q:\Sample\Books\Local");
    assert!(removal_chain(root, |_| true));
    for denied in root.ancestors() {
        let mut reached = false;
        assert!(!removal_chain(root, |p| {
            assert!(!reached);
            reached = p == denied;
            !reached
        }));
        assert!(reached);
    }
    for bad in [r"relative", r"Q:\Sample\..\Local", r"Q:\Sample. \Local", r"Q:\", r"\\server\share\App"] {
        assert!(!removal_chain(Path::new(bad), |_| true));
    }
}
