//! What needs administrator rights, and getting along with a Katsudō that has them.
//!
//! Katsudō runs without, and never asks for them. The counter for apps run as administrator
//! (counter.rs) does need them: Setup adds it to Program Files and to sign-in, and takes it away
//! again. Windows asks for each. The choice lives in HKCU\Software\Katsudo, where both see it.
//!
//! You can still start Katsudō itself as administrator by hand; then it sees everything itself.

#[cfg(windows)]
mod imp {
    use crate::problem_list::Problem;
    use crate::problems::Detail;
    use crate::trouble::{note, quietly};
    use crate::words::tr;
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, LocalFree, ERROR_ACCESS_DENIED, HANDLE, HLOCAL, LPARAM, WPARAM};
    use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenMutexW, OpenProcessToken, MUTEX_ALL_ACCESS};
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, ChangeWindowMessageFilterEx, FindWindowW, GetWindowThreadProcessId, SendMessageTimeoutW,
        MSGFLT_ALLOW, SMTO_NORMAL, WM_COPYDATA,
    };

    const KEY: &str = r"Software\Katsudo";
    /// The single-instance plugin's names, from the bundle identifier (tauri.conf.json).
    const IDENT: &str = "app.katsudo.desktop";
    /// The lock a running Katsudō holds.
    pub const LOCK: &str = "app.katsudo.desktop-sim";
    /// The plugin's payload tag: cwd and arguments separated by NUL.
    const COPYDATA_NUL: usize = 1543;

    fn key() -> Option<RegKey> {
        RegKey::predef(HKEY_CURRENT_USER).create_subkey(KEY).ok().map(|(k, _)| k)
    }

    /// Whether this process runs with admin rights.
    pub fn is_elevated() -> bool {
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut e = TOKEN_ELEVATION::default();
            let mut len = 0u32;
            let ok = GetTokenInformation(token, TokenElevation, Some(&mut e as *mut _ as _), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut len).is_ok();
            let _ = CloseHandle(token);
            ok && e.TokenIsElevated != 0
        }
    }

    pub enum Instance {
        None,
        /// Running, and this process can reach its lock: the single-instance plugin handles it.
        Reachable,
        /// Running, but this process may not open its lock (an elevated copy's can refuse):
        /// the plugin would wrongly start a second tracker, so the request is passed on by hand.
        Elevated,
    }

    /// Whether another copy is running, asking for the same access the plugin's lock needs.
    pub fn instance() -> Instance {
        unsafe {
            match OpenMutexW(MUTEX_ALL_ACCESS, false, &HSTRING::from(LOCK)) {
                Ok(h) => {
                    let _ = CloseHandle(h);
                    Instance::Reachable
                }
                Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => Instance::Elevated,
                Err(_) => Instance::None,
            }
        }
    }

    fn instance_window() -> Option<windows::Win32::Foundation::HWND> {
        unsafe {
            let w = FindWindowW(&HSTRING::from(format!("{IDENT}-sic")), &HSTRING::from(format!("{IDENT}-siw"))).ok()?;
            (!w.0.is_null()).then_some(w)
        }
    }

    /// In an elevated copy: let copies started without admin rights hand it their arguments
    /// (opening the window, `--quit` from the installer). Windows blocks that message by default.
    pub fn allow_forwarding() {
        if let Some(w) = instance_window() {
            unsafe {
                let _ = ChangeWindowMessageFilterEx(w, WM_COPYDATA, MSGFLT_ALLOW, None);
            }
        }
    }

    /// Pass this launch's arguments to the elevated copy, as the plugin would.
    pub fn forward() {
        let Some(w) = instance_window() else { return };
        let mut data = std::env::current_dir().unwrap_or_default().to_string_lossy().into_owned();
        for arg in std::env::args_os() {
            data.push('\0');
            data.push_str(&arg.to_string_lossy());
        }
        let cds = COPYDATASTRUCT { dwData: COPYDATA_NUL, cbData: data.len() as u32, lpData: data.as_ptr() as _ };
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(w, Some(&mut pid));
            if pid != 0 {
                let _ = AllowSetForegroundWindow(pid);
            }
            SendMessageTimeoutW(w, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize), SMTO_NORMAL, 10_000, None);
        }
    }

    /// Open a file or link through Explorer, which runs without admin rights, so nothing an
    /// elevated copy opens (a browser, most of all) inherits them.
    pub fn open_unelevated(target: &str) -> bool {
        let explorer = crate::win::system_dir().with_file_name("explorer.exe");
        quietly(|| std::process::Command::new(explorer).arg(target).spawn()).is_ok()
    }

    pub fn user_sid() -> Option<String> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
            let mut buf = vec![0u8; 256];
            let mut len = 0u32;
            let ok = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr() as _), buf.len() as u32, &mut len).is_ok();
            let _ = CloseHandle(token);
            if !ok {
                return None;
            }
            let user = &*(buf.as_ptr() as *const TOKEN_USER);
            let mut s = PWSTR::null();
            ConvertSidToStringSidW(user.User.Sid, &mut s).ok()?;
            let out = s.to_string().ok();
            let _ = LocalFree(HLOCAL(s.0 as _));
            out
        }
    }

    fn schtasks(args: &[&str]) -> bool {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        quietly(|| std::process::Command::new(crate::win::system_dir().join("schtasks.exe")).args(args).creation_flags(CREATE_NO_WINDOW).output())
            .is_ok_and(|o| o.status.success())
    }

    /// One sign-in task per Windows account (tasks are machine-wide).
    fn counter_task(sid: &str) -> String {
        format!("Katsudo-counter-{sid}")
    }

    pub const COUNTER_ARG: &str = "counter";

    /// `katsudo counter`: the counter itself, started by its sign-in task. None for any other start.
    pub fn counter_command(args: &[String]) -> Option<i32> {
        if args.get(1)? != COUNTER_ARG {
            return None;
        }
        crate::counter::run();
        Some(0)
    }

    /// The setting. "RunAsAdmin" is how it was kept up to 1.6.
    pub fn wanted() -> bool {
        key().is_some_and(|k| ["Counter", "RunAsAdmin"].iter().any(|n| k.get_value::<u32, _>(n).is_ok_and(|v| v != 0)))
    }

    /// Still set up the old way.
    pub fn outdated() -> bool {
        key().is_some_and(|k| k.get_value::<u32, _>("RunAsAdmin").is_ok_and(|v| v != 0) || k.get_value::<String, _>("AdminTask").is_ok())
    }

    /// Add or remove the counter: the Setup beside Katsudō does it, and Windows asks first. The
    /// answers are its counter.rs's.
    pub fn set_counter(on: bool) -> Result<(), String> {
        let setup = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("uninstall.exe");
        crate::counter::unlink();
        let how = quietly(|| std::process::Command::new(setup).args(["--counter", if on { "on" } else { "off" }]).status());
        match &how {
            // Done, or answered with no: nothing went wrong.
            Ok(s) if matches!(s.code(), Some(0 | 2 | 3)) => {}
            Ok(_) => note(Problem::Counter, Detail::None),
            Err(e) => note(Problem::Counter, e),
        }
        match how.map(|s| s.code()) {
            Ok(Some(0)) => Ok(()),
            Ok(Some(2)) => Err(tr("Windows didn't give its OK, so nothing changed.").into()),
            Ok(Some(3)) => Err(tr("This only works in a Windows account that is an administrator itself, so nothing changed.").into()),
            Ok(_) => Err(if on { tr("The counter couldn't be added, so it's off.") } else { tr("The counter's sign-in task couldn't be removed.") }.into()),
            Err(_) => Err(tr("Katsudō's setup isn't beside it any more. Install Katsudō again to change this.").into()),
        }
    }

    /// Up to 1.6 "run as administrator" started all of Katsudō that way at sign-in, from your user
    /// folder, where any program could have put another katsudo.exe in its place. Setup replaces
    /// that. If you told Windows no back then, the old task starts this copy once more: as
    /// administrator, so it can delete the task right here.
    pub fn drop_old_task() {
        let Some(sid) = user_sid() else { return };
        let name = format!("Katsudo-{sid}");
        if schtasks(&["/Query", "/TN", &name]) && !schtasks(&["/Delete", "/TN", &name, "/F"]) {
            return;
        }
        if let Some(k) = key() {
            let _ = k.delete_value("RunAsAdmin");
            let _ = k.delete_value("AdminTask");
        }
    }

    /// Keep in touch with the counter: started late, or again, it is found within seconds.
    pub fn watch_counter() {
        std::thread::spawn(|| {
            let mut tried = false;
            loop {
                if wanted() && !outdated() && !crate::counter::link() && !tried {
                    // It should have started at sign-in. Your own task may be started by you.
                    tried = true;
                    if let Some(sid) = user_sid() {
                        schtasks(&["/Run", "/TN", &counter_task(&sid)]);
                    }
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        });
    }

    /// Security for something this process makes, kept for as long as it runs.
    pub fn security(sddl: &str) -> Option<SECURITY_ATTRIBUTES> {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(sddl), SDDL_REVISION_1, &mut sd, None).ok()? };
        Some(SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() })
    }

    /// For the installer's quit event when this copy is elevated: the installer, which runs
    /// without admin rights, may signal it (and do nothing else), which Windows otherwise blocks.
    pub fn quit_event_attributes() -> Option<SECURITY_ATTRIBUTES> {
        if !is_elevated() {
            return None;
        }
        // SYSTEM and admins: all; signed-in users: signal and wait; medium integrity may signal.
        security("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x00100002;;;IU)S:(ML;;NW;;;ME)")
    }
}

#[cfg(windows)]
pub use imp::*;
