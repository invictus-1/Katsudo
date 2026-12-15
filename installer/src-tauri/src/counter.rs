//! The counter for apps run as administrator: a copy of Katsudō in Program Files that a sign-in
//! task starts as administrator (see the app's counter.rs for what it does and doesn't do).
//!
//! Only Setup adds and removes it, and Windows asks for each. Katsudō itself never asks for
//! administrator rights: its settings switch starts the Setup that sits beside it as
//! `uninstall.exe`, with `--counter on` or `--counter off`.
//!
//! What goes into Program Files is the copy packed inside this Setup, not the katsudo.exe in your
//! user folder, which any of your programs could have changed.

use std::path::PathBuf;
use windows::core::{w, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL, WAIT_OBJECT_0};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::System::Threading::{GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject};
use windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

use crate::{app_key, reg};

/// Raise it when the counter in Program Files has to be replaced: when the app's `MAGIC` changes,
/// or for a fix in the counter itself. 1.7.0's is 1. Otherwise an update leaves it alone, and
/// Windows has nothing to ask.
const FORMAT: u32 = 1;

const ADD_ARG: &str = "--counter-add";
const REMOVE_ARG: &str = "--counter-remove";

/// How it went, also as the exit code of `--counter on|off`. The app's elevation.rs knows these.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Outcome {
    Done = 0,
    Failed = 1,
    /// You said no, or Windows did.
    Refused = 2,
    /// Another account's password was given: a counter with that account's rights wouldn't see
    /// your windows.
    OtherAccount = 3,
}

// ---- what is there ----------------------------------------------------------------------

/// The setting. "RunAsAdmin" is how it was kept up to 1.6.
pub fn wanted() -> bool {
    ["Counter", "RunAsAdmin"].iter().any(|n| reg::get_u32(app_key(), n).is_some_and(|v| v != 0))
}

/// Up to 1.6, "run as administrator" started all of Katsudō that way at sign-in, from your user
/// folder, where any program could have put another katsudo.exe in its place.
fn old_way(sid: &str) -> bool {
    reg::get_u32(app_key(), "RunAsAdmin").is_some_and(|v| v != 0) || reg::get(app_key(), "AdminTask").is_some() || has_task(&old_task(sid))
}

fn exe(sid: &str) -> Option<PathBuf> {
    // Asked of Windows itself: the environment is something your other programs can change.
    Some(crate::known_folder(&FOLDERID_ProgramFiles)?.join("Katsudo Counter").join(sid).join("katsudo-counter.exe"))
}

/// Whether something has to be added or taken away for `on` to be true. If not, Windows isn't asked.
pub fn needs_change(on: bool) -> bool {
    let Some(sid) = user_sid() else { return true };
    let (file, task) = (exe(&sid).is_some_and(|e| e.is_file()), has_task(&task(&sid)));
    old_way(&sid) || if on { !(file && task) || reg::get_u32(app_key(), "CounterFormat").unwrap_or(1) != FORMAT } else { file || task }
}

// ---- without administrator rights ---------------------------------------------------------

/// Add or remove the counter and keep the choice. Windows asks first.
pub fn set(on: bool) -> Outcome {
    if needs_change(on) {
        let Some(sid) = user_sid() else { return Outcome::Failed };
        let how = run_elevated(&format!("{} {sid}", if on { ADD_ARG } else { REMOVE_ARG }));
        if how != Outcome::Done {
            return how;
        }
    }
    for old in ["RunAsAdmin", "AdminTask"] {
        reg::delete_value(app_key(), old);
    }
    if on {
        let kept = reg::set_u32(app_key(), "Counter", 1).and_then(|_| reg::set_u32(app_key(), "CounterFormat", FORMAT));
        if kept.is_err() {
            return Outcome::Failed;
        }
    } else {
        reg::delete_value(app_key(), "Counter");
        reg::delete_value(app_key(), "CounterFormat");
    }
    Outcome::Done
}

/// Run this Setup as administrator for its one step, and wait for its answer.
fn run_elevated(args: &str) -> Outcome {
    let Ok(me) = std::env::current_exe() else { return Outcome::Failed };
    let (me, args) = (HSTRING::from(me.as_os_str()), HSTRING::from(args));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        // If it fails, we say so ourselves.
        fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(me.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if crate::quietly(|| ShellExecuteExW(&mut info)).is_err() {
            return Outcome::Refused;
        }
        let mut code = 1u32;
        if WaitForSingleObject(info.hProcess, 60_000) == WAIT_OBJECT_0 {
            let _ = GetExitCodeProcess(info.hProcess, &mut code);
        }
        let _ = CloseHandle(info.hProcess);
        match code {
            0 => Outcome::Done,
            3 => Outcome::OtherAccount,
            _ => Outcome::Failed,
        }
    }
}

// ---- as administrator ---------------------------------------------------------------------

/// `--counter on|off` (asks Windows), or the step that runs as administrator. None for any other
/// start. Neither opens a window.
pub fn command(args: &[String]) -> Option<i32> {
    let what = args.get(2).map(String::as_str);
    let how = match args.get(1)?.as_str() {
        "--counter" => match what {
            Some("on") => set(true),
            Some("off") => set(false),
            _ => Outcome::Failed,
        },
        step @ (ADD_ARG | REMOVE_ARG) => match user_sid().filter(|s| what == Some(s)) {
            None => Outcome::OtherAccount,
            Some(sid) => {
                let ok = if step == ADD_ARG { add(&sid).is_some() } else { remove(&sid) };
                if ok { Outcome::Done } else { Outcome::Failed }
            }
        },
        _ => return None,
    };
    Some(how as i32)
}

/// One sign-in task per Windows account (tasks are machine-wide).
fn task(sid: &str) -> String {
    format!("Katsudo-counter-{sid}")
}

fn old_task(sid: &str) -> String {
    format!("Katsudo-{sid}")
}

fn has_task(name: &str) -> bool {
    schtasks(&["/Query", "/TN", name])
}

/// Put the counter in Program Files, have it start at sign-in, and start it.
fn add(sid: &str) -> Option<()> {
    remove(sid);
    let exe = exe(sid)?;
    let dir = exe.parent()?;
    std::fs::create_dir_all(dir).ok()?;
    std::fs::write(&exe, miniz_oxide::inflate::decompress_to_vec(crate::PAYLOAD).ok()?).ok()?;
    // UTF-16 with a byte-order mark. Beside the counter, where no ordinary program can change it.
    let file = dir.join("task.xml");
    let bytes: Vec<u8> = [0xFEFFu16].into_iter().chain(task_xml(sid, &exe.to_string_lossy()).encode_utf16()).flat_map(u16::to_le_bytes).collect();
    std::fs::write(&file, bytes).ok()?;
    let ok = schtasks(&["/Create", "/TN", &task(sid), "/XML", &file.to_string_lossy(), "/F"]);
    let _ = std::fs::remove_file(&file);
    if !ok {
        remove(sid);
        return None;
    }
    schtasks(&["/Run", "/TN", &task(sid)]);
    Some(())
}

/// Stop the counter and take it away, along with the sign-in task from 1.6 and older. False if
/// something would still start at sign-in.
fn remove(sid: &str) -> bool {
    let mut gone = true;
    for name in [task(sid), old_task(sid)] {
        if has_task(&name) {
            schtasks(&["/End", "/TN", &name]);
            gone &= schtasks(&["/Delete", "/TN", &name, "/F"]);
        }
    }
    if let Some(exe) = exe(sid) {
        // Windows needs a moment to let go of an exe that just ended.
        for _ in 0..30 {
            if !exe.exists() || std::fs::remove_file(&exe).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        // Only if empty: another account may have a counter too.
        for dir in exe.ancestors().skip(1).take(2) {
            let _ = std::fs::remove_dir(dir);
        }
    }
    gone
}

fn task_xml(sid: &str, exe: &str) -> String {
    let exe = exe.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Counts keys and clicks for Katsudō in apps that run as administrator. Katsudō's settings turn it off.</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{sid}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{exe}</Command><Arguments>counter</Arguments></Exec></Actions>
</Task>"#
    )
}

fn schtasks(args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    crate::quietly(|| std::process::Command::new(crate::system_dir().join("schtasks.exe")).args(args).creation_flags(CREATE_NO_WINDOW).output())
        .is_ok_and(|o| o.status.success())
}

fn user_sid() -> Option<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        // u64s, so the TOKEN_USER in it is aligned.
        let mut buf = [0u64; 32];
        let mut len = 0u32;
        let ok = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr() as _), std::mem::size_of_val(&buf) as u32, &mut len).is_ok();
        let _ = CloseHandle(token);
        if !ok {
            return None;
        }
        let mut s = PWSTR::null();
        ConvertSidToStringSidW((*(buf.as_ptr() as *const TOKEN_USER)).User.Sid, &mut s).ok()?;
        let out = s.to_string().ok();
        let _ = LocalFree(HLOCAL(s.0 as _));
        out
    }
}
