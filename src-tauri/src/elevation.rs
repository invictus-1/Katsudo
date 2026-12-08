//! What needs administrator rights, and getting along with a Katsudō that has them.
//!
//! Katsudō runs without. The one thing that needs them is the counter for apps run as administrator
//! (counter.rs): adding it to Program Files and to sign-in, and taking it away again. Windows asks
//! for each. The choice lives in HKCU\Software\Katsudo, where the installer sees it too.
//!
//! You can still start Katsudō itself as administrator by hand; then it sees everything itself.

#[cfg(windows)]
mod imp {
    use std::path::PathBuf;
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, LocalFree, ERROR_ACCESS_DENIED, HANDLE, HLOCAL, LPARAM, WAIT_OBJECT_0, WPARAM};
    use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetExitCodeProcess, OpenMutexW, OpenProcessToken, WaitForSingleObject, MUTEX_ALL_ACCESS};
    use windows::Win32::UI::Shell::{
        FOLDERID_ProgramFiles, SHGetKnownFolderPath, ShellExecuteExW, KF_FLAG_DEFAULT, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, ChangeWindowMessageFilterEx, FindWindowW, GetWindowThreadProcessId, SendMessageTimeoutW,
        MSGFLT_ALLOW, SMTO_NORMAL, SW_HIDE, WM_COPYDATA,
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

    /// Run this exe elevated and wait for its answer. None if Windows refused or you said no.
    fn run_elevated(args: &str) -> Option<u32> {
        let exe = std::env::current_exe().ok()?;
        let (exe, args) = (HSTRING::from(exe.as_os_str()), HSTRING::from(args));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS,
            lpVerb: windows::core::w!("runas"),
            lpFile: PCWSTR(exe.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        unsafe {
            ShellExecuteExW(&mut info).ok()?;
            let mut code = 1u32;
            if WaitForSingleObject(info.hProcess, 60_000) == WAIT_OBJECT_0 {
                let _ = GetExitCodeProcess(info.hProcess, &mut code);
            }
            let _ = CloseHandle(info.hProcess);
            Some(code)
        }
    }

    /// Open a file or link through Explorer, which runs without admin rights, so nothing an
    /// elevated copy opens (a browser, most of all) inherits them.
    pub fn open_unelevated(target: &str) -> bool {
        let explorer = crate::win::system_dir().with_file_name("explorer.exe");
        std::process::Command::new(explorer).arg(target).spawn().is_ok()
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
        std::process::Command::new(crate::win::system_dir().join("schtasks.exe"))
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .is_ok_and(|o| o.status.success())
    }

    /// One sign-in task per Windows account (tasks are machine-wide).
    fn counter_task(sid: &str) -> String {
        format!("Katsudo-counter-{sid}")
    }

    /// Up to 1.6 "run as administrator" started all of Katsudō that way at sign-in, from your user
    /// folder, where any program could have put another katsudo.exe in its place.
    fn old_task(sid: &str) -> String {
        format!("Katsudo-{sid}")
    }

    /// Where the counter lives, one per Windows account. Asked of Windows itself: the environment
    /// is something your other programs can change.
    fn counter_dir(sid: &str) -> Option<PathBuf> {
        unsafe {
            let p = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None).ok()?;
            let dir = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            Some(PathBuf::from(dir?).join("Katsudo Counter").join(sid))
        }
    }

    /// Put the counter in Program Files, have it start at sign-in, and start it. Needs admin.
    fn install_counter(sid: &str) -> Option<()> {
        remove_counter(sid);
        let dir = counter_dir(sid)?;
        let exe = dir.join("katsudo-counter.exe");
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::copy(std::env::current_exe().ok()?, &exe).ok()?;
        let name = counter_task(sid);
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let xml = format!(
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
  <Actions Context="Author"><Exec><Command>{}</Command><Arguments>{COUNTER_ARG}</Arguments></Exec></Actions>
</Task>"#,
            esc(&exe.to_string_lossy())
        );
        // UTF-16 with a byte-order mark. Beside the counter, where no ordinary program can change it.
        let file = dir.join("task.xml");
        let bytes: Vec<u8> = [0xFEFFu16].into_iter().chain(xml.encode_utf16()).flat_map(u16::to_le_bytes).collect();
        std::fs::write(&file, bytes).ok()?;
        let ok = schtasks(&["/Create", "/TN", &name, "/XML", &file.to_string_lossy(), "/F"]);
        let _ = std::fs::remove_file(&file);
        if !ok {
            remove_counter(sid);
            return None;
        }
        schtasks(&["/Run", "/TN", &name]);
        Some(())
    }

    /// Stop the counter and take it away, along with the old sign-in task. Needs admin. False if
    /// something would still start at sign-in.
    fn remove_counter(sid: &str) -> bool {
        let mut gone = true;
        for name in [counter_task(sid), old_task(sid)] {
            if schtasks(&["/Query", "/TN", &name]) {
                // The old task may be what started this very copy: that one isn't ended.
                if name == counter_task(sid) {
                    schtasks(&["/End", "/TN", &name]);
                }
                gone &= schtasks(&["/Delete", "/TN", &name, "/F"]);
            }
        }
        if let Some(dir) = counter_dir(sid) {
            let exe = dir.join("katsudo-counter.exe");
            // Windows needs a moment to let go of an exe that just ended.
            for _ in 0..30 {
                if !exe.exists() || std::fs::remove_file(&exe).is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            let _ = std::fs::remove_dir(&dir);
            let _ = dir.parent().map(std::fs::remove_dir); // only if no other account uses it
        }
        gone
    }

    pub const COUNTER_ARG: &str = "counter";
    const ADD_ARG: &str = "counter-add";
    const REMOVE_ARG: &str = "counter-remove";
    /// For the uninstaller: take the counter away, if there is one. Windows asks.
    const OFF_ARG: &str = "counter-off";
    /// The process's answer when another account's password was given: a counter started by that
    /// account's rights wouldn't see your windows.
    const OTHER_ACCOUNT: u32 = 3;

    /// `katsudo counter…`: the counter itself, or an elevated copy that adds or removes it.
    /// None for any other start.
    pub fn counter_command(args: &[String]) -> Option<i32> {
        match args.get(1)?.as_str() {
            COUNTER_ARG => crate::counter::run(),
            how @ (ADD_ARG | REMOVE_ARG) => {
                let Some(sid) = user_sid().filter(|s| args.get(2) == Some(s)) else { return Some(OTHER_ACCOUNT as i32) };
                let ok = if how == ADD_ARG { install_counter(&sid).is_some() } else { remove_counter(&sid) };
                return Some(!ok as i32);
            }
            OFF_ARG => return Some(((wanted() || outdated()) && set_counter(false).is_err()) as i32),
            _ => return None,
        }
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

    /// Add or remove the counter. Windows asks first, unless this copy is elevated already.
    pub fn set_counter(on: bool) -> Result<(), String> {
        let sid = user_sid().ok_or("Couldn't read your Windows account.")?;
        crate::counter::unlink();
        match run_elevated(&format!("{} {sid}", if on { ADD_ARG } else { REMOVE_ARG })) {
            Some(0) => {}
            Some(OTHER_ACCOUNT) => return Err("This only works in a Windows account that is an administrator itself, so nothing changed.".into()),
            Some(_) => return Err(if on { "Windows didn't accept the counter, so it's off." } else { "Windows didn't remove the counter's sign-in task." }.into()),
            None => return Err("Windows didn't give its OK, so nothing changed.".into()),
        }
        if let Some(k) = key() {
            let _ = if on { k.set_value("Counter", &1u32) } else { k.delete_value("Counter") };
            let _ = k.delete_value("RunAsAdmin");
            let _ = k.delete_value("AdminTask");
        }
        Ok(())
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
