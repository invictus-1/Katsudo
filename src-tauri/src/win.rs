//! Thin wrappers over the Win32 calls the tracker needs.

#[derive(Debug, Clone, PartialEq)]
pub struct Foreground {
    pub exe_path: String,
    pub title: String,
    /// The window itself, or the one a dialog belongs to, and its process.
    pub window: (isize, u32),
}

/// Bytes received and sent, per network interface.
pub type NetTotals = std::collections::HashMap<u64, (u64, u64)>;

/// One monitor, in virtual-desktop pixels (the same coordinates the mouse hook reports).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Screen {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub primary: bool,
}

#[cfg(windows)]
mod imp {
    use super::{Foreground, NetTotals, Screen};
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};

    /// The monitors as they are arranged now, in physical pixels like the mouse hook's
    /// coordinates, whatever the calling thread's DPI awareness (the command line has none).
    pub fn screens() -> Vec<Screen> {
        use windows::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
            let out = &mut *(data.0 as *mut Vec<Screen>);
            let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(m, &mut info).as_bool() {
                let r = info.rcMonitor;
                out.push(Screen { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top, primary: info.dwFlags & 1 != 0 });
            }
            BOOL(1)
        }
        let mut out: Vec<Screen> = Vec::new();
        unsafe {
            let before = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let _ = EnumDisplayMonitors(HDC::default(), None, Some(each), LPARAM(&mut out as *mut Vec<Screen> as isize));
            if !before.0.is_null() {
                SetThreadDpiAwarenessContext(before);
            }
        }
        out
    }

    /// When Windows was last asked to close the window, or 0. Taken as the message arrives: while
    /// Katsudō is busy, Windows hands it a later start before that message.
    static ASKED_TO_CLOSE: AtomicU32 = AtomicU32::new(0);

    /// Windows' clock, the one messages have their time from.
    pub fn ticks() -> u32 {
        unsafe { GetTickCount() }
    }

    /// When the close that is handled right now was asked for. Asked once each time. Without
    /// Windows' message, it's now.
    pub fn close_asked() -> u32 {
        match ASKED_TO_CLOSE.swap(0, Ordering::SeqCst) {
            0 => ticks(),
            at => at,
        }
    }

    /// Any change in Windows' settings makes the window library put its own light or dark on the
    /// title bar, mostly without an event. `paint` runs right after. Call on the main thread.
    /// Also notes when the window was asked to close, and keeps Alt from opening the window's hidden menu.
    pub fn keep_title_bar(hwnd: *mut std::ffi::c_void, paint: fn(*mut std::ffi::c_void)) {
        use windows::Win32::Foundation::{LRESULT, WPARAM};
        use windows::Win32::UI::{
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::{GetMessageTime, InSendMessage, SC_KEYMENU, WM_CLOSE, WM_SETTINGCHANGE, WM_SYSCOMMAND},
        };
        unsafe extern "system" fn after(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, paint: usize) -> LRESULT {
            if msg == WM_CLOSE {
                // What another program sends, and waits for, has no time of its own.
                let at = if InSendMessage().as_bool() { ticks() } else { GetMessageTime() as u32 };
                ASKED_TO_CLOSE.store(at, Ordering::SeqCst);
            }
            // Alt or F10 alone would open a menu nobody sees: the page then waits for it, and the next key is lost.
            // Alt+Space, which has the space with it, still opens the one to move the window with.
            if msg == WM_SYSCOMMAND && w.0 & 0xFFF0 == SC_KEYMENU as usize && l.0 == 0 {
                return LRESULT(0);
            }
            let done = DefSubclassProc(h, msg, w, l);
            if msg == WM_SETTINGCHANGE {
                let paint: fn(*mut std::ffi::c_void) = std::mem::transmute(paint);
                paint(h.0);
            }
            done
        }
        let _ = unsafe { SetWindowSubclass(HWND(hwnd), Some(after), 1, paint as usize) };
    }

    /// Give a window's title bar a colour (0xRRGGBB), with light or dark buttons to match.
    /// Windows 10 only knows light and dark.
    pub fn title_bar(hwnd: *mut std::ffi::c_void, rgb: u32) {
        use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
        let [_, r, g, b] = rgb.to_be_bytes();
        let dark = (r as u32 * 299 + g as u32 * 587 + b as u32 * 114 < 128_000) as u32;
        let bgr = u32::from_be_bytes([0, b, g, r]);
        for (what, value) in [(DWMWA_USE_IMMERSIVE_DARK_MODE, dark), (DWMWA_CAPTION_COLOR, bgr)] {
            let _ = unsafe { DwmSetWindowAttribute(HWND(hwnd), what, &value as *const u32 as _, 4) };
        }
    }

    use windows::core::{HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, GetAncestor, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId, GA_ROOTOWNER};

    /// Windows' System32 folder, asked of Windows itself: a program started by bare name, or
    /// through a variable, could be another one, and Katsudō may be running as administrator.
    pub fn system_dir() -> std::path::PathBuf {
        use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
        let mut buf = [0u16; 260];
        let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
        if n == 0 || n > buf.len() {
            return r"C:\Windows\System32".into();
        }
        String::from_utf16_lossy(&buf[..n]).into()
    }

    /// A plain message, for when there is no window to say it in.
    pub fn alert(text: &str) {
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_SETFOREGROUND};
        unsafe {
            MessageBoxW(None, &HSTRING::from(text), windows::core::w!("Katsudō"), MB_ICONWARNING | MB_SETFOREGROUND);
        }
    }

    /// A question with yes and no, for when there is no window to ask it in.
    pub fn ask(text: &str) -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONWARNING, MB_SETFOREGROUND, MB_YESNO};
        unsafe { MessageBoxW(None, &HSTRING::from(text), windows::core::w!("Katsudō"), MB_YESNO | MB_ICONWARNING | MB_SETFOREGROUND) == IDYES }
    }

    /// Brings that question to the front, if it's there.
    pub fn show_question() {
        use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow};
        unsafe {
            if let Ok(w) = FindWindowW(windows::core::w!("#32770"), windows::core::w!("Katsudō")) {
                let _ = SetForegroundWindow(w);
            }
        }
    }

    fn exe_of(pid: u32) -> Option<String> {
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut path = [0u16; 1024];
            let mut len = path.len() as u32;
            let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len);
            let _ = CloseHandle(process);
            ok.ok()?;
            Some(String::from_utf16_lossy(&path[..len as usize]))
        }
    }

    /// Store apps (Settings, Calculator, many games) sit in a frame that belongs to Windows'
    /// ApplicationFrameHost. The app itself is the process behind a window inside that frame.
    fn framed_app(frame: HWND, host: u32) -> Option<u32> {
        unsafe extern "system" fn each(w: HWND, data: LPARAM) -> BOOL {
            let found = &mut *(data.0 as *mut (u32, u32));
            let mut pid = 0u32;
            GetWindowThreadProcessId(w, Some(&mut pid));
            if pid != 0 && pid != found.0 {
                found.1 = pid;
            }
            BOOL((found.1 == 0) as i32)
        }
        let mut found = (host, 0u32);
        unsafe {
            let _ = EnumChildWindows(frame, Some(each), LPARAM(&mut found as *mut (u32, u32) as isize));
        }
        (found.1 != 0).then_some(found.1)
    }

    pub fn title_of(hwnd: HWND) -> String {
        let mut buf = [0u16; 512];
        let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    pub fn foreground() -> Option<Foreground> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.0.is_null() {
                return None;
            }
            let title = title_of(hwnd);
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 {
                return None;
            }
            let mut exe_path = exe_of(pid)?;
            if exe_path.to_lowercase().ends_with(r"\applicationframehost.exe") {
                if let Some(app) = framed_app(hwnd, pid).and_then(exe_of) {
                    exe_path = app;
                }
            }
            let owner = GetAncestor(hwnd, GA_ROOTOWNER);
            let window = if owner.0.is_null() { hwnd } else { owner };
            Some(Foreground { exe_path, title, window: (window.0 as isize, pid) })
        }
    }

    /// Windows' own answer to "is now a bad time for a notification": a fullscreen app or game,
    /// or presentation mode.
    pub fn fullscreen_busy() -> bool {
        use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN};
        unsafe { SHQueryUserNotificationState().is_ok_and(|s| s == QUNS_BUSY || s == QUNS_RUNNING_D3D_FULL_SCREEN || s == QUNS_PRESENTATION_MODE) }
    }

    /// When Windows last started (Unix seconds): now minus the milliseconds since boot, which
    /// include time asleep. With Fast Startup, Shut down hibernates the kernel, so only a
    /// restart starts this again.
    pub fn booted_at() -> Option<i64> {
        use windows::Win32::System::SystemInformation::GetTickCount64;
        let up = unsafe { GetTickCount64() } / 1000;
        Some(crate::db::now_secs() - up as i64)
    }

    /// The programs of the browsers Windows lists as installed, for this account and for everyone.
    pub fn installed_browsers() -> Vec<String> {
        use winreg::{enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE}, RegKey};
        let mut found = vec![];
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            let Ok(list) = RegKey::predef(root).open_subkey(r"SOFTWARE\Clients\StartMenuInternet") else { continue };
            for name in list.enum_keys().flatten() {
                let Ok(command) = list.open_subkey(format!(r"{name}\shell\open\command")).and_then(|k| k.get_value::<String, _>("")) else { continue };
                found.push(crate::db::app_key_from_path(program_of(&command)));
            }
        }
        found
    }

    /// The program in a command line, with or without quotes around it.
    fn program_of(command: &str) -> &str {
        let command = command.trim();
        match command.strip_prefix('"') {
            Some(rest) => rest.split('"').next().unwrap_or(rest),
            None => command.to_ascii_lowercase().find(".exe").map_or(command, |i| &command[..i + 4]),
        }
    }

    #[test]
    fn the_program_in_a_command_line() {
        for (command, program) in [
            (r#""C:\Program Files\Mozilla Firefox\firefox.exe""#, r"C:\Program Files\Mozilla Firefox\firefox.exe"),
            (r#""C:\A b\chrome.exe" --single-argument %1"#, r"C:\A b\chrome.exe"),
            (r"C:\A b\Opera.EXE -x", r"C:\A b\Opera.EXE"),
            ("", ""),
        ] {
            assert_eq!(program_of(command), program);
        }
    }

    /// Is any app using the microphone or the camera right now? Windows' privacy settings keep
    /// a record per app (the one behind the mic icon in the taskbar): in use while it has a
    /// start time and no stop time.
    pub fn mic_or_camera_in_use() -> bool {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let in_use = |key: &RegKey| -> bool {
            let start: u64 = key.get_value("LastUsedTimeStart").unwrap_or(0);
            let stop: u64 = key.get_value("LastUsedTimeStop").unwrap_or(1);
            start != 0 && stop == 0
        };
        let base = RegKey::predef(HKEY_CURRENT_USER);
        for device in ["microphone", "webcam"] {
            let Ok(store) = base.open_subkey(format!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\{device}")) else { continue };
            for name in store.enum_keys().flatten() {
                let Ok(app) = store.open_subkey(&name) else { continue };
                if name == "NonPackaged" {
                    if app.enum_keys().flatten().any(|n| app.open_subkey(&n).is_ok_and(|k| in_use(&k))) {
                        return true;
                    }
                } else if in_use(&app) {
                    return true;
                }
            }
        }
        false
    }

    /// Is something keeping the display on (a video playing, a presentation)?
    pub fn display_kept_on() -> bool {
        use windows::Win32::System::Power::{CallNtPowerInformation, SystemExecutionState, ES_DISPLAY_REQUIRED};
        let mut state: u32 = 0;
        let ok = unsafe {
            CallNtPowerInformation(SystemExecutionState, None, 0, Some(&mut state as *mut u32 as *mut _), std::mem::size_of::<u32>() as u32)
        };
        ok.is_ok() && state & ES_DISPLAY_REQUIRED.0 != 0
    }

    /// The keyboard layout in front: for each physical key (by scan code), the virtual key and
    /// the character it types; and whether the layout is US English.
    pub fn key_layout(scans: &[u32]) -> (Vec<(u32, u32, Option<char>)>, bool) {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, MapVirtualKeyExW, MAPVK_VK_TO_CHAR, MAPVK_VSC_TO_VK_EX};
        use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
        unsafe {
            let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
            let hkl = GetKeyboardLayout(thread);
            let out = scans
                .iter()
                .map(|&scan| {
                    let vk = MapVirtualKeyExW(scan, MAPVK_VSC_TO_VK_EX, hkl);
                    let ch = MapVirtualKeyExW(vk, MAPVK_VK_TO_CHAR, hkl) & 0x7fff_ffff;
                    (scan, vk, char::from_u32(ch).filter(|c| !c.is_control()))
                })
                .collect();
            (out, (hkl.0 as usize & 0xffff) == 0x0409)
        }
    }

    /// When the last keyboard or mouse input anywhere in the session was, on Windows' own
    /// millisecond clock.
    pub fn last_input() -> Option<u32> {
        let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        unsafe { GetLastInputInfo(&mut info) }.as_bool().then_some(info.dwTime)
    }

    /// Seconds since the last keyboard or mouse input anywhere in the session.
    pub fn idle_secs() -> u64 {
        last_input().map_or(0, |at| (unsafe { GetTickCount() }.wrapping_sub(at) / 1000) as u64)
    }

    /// The FileDescription from an executable's version resource ("Google Chrome").
    pub fn app_display_name(exe_path: &str) -> Option<String> {
        unsafe {
            let path = HSTRING::from(exe_path);
            let size = GetFileVersionInfoSizeW(&path, None);
            if size == 0 {
                return None;
            }
            let mut data = vec![0u8; size as usize];
            GetFileVersionInfoW(&path, 0, size, data.as_mut_ptr() as _).ok()?;
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            let translation = HSTRING::from("\\VarFileInfo\\Translation");
            if !VerQueryValueW(data.as_ptr() as _, PCWSTR(translation.as_ptr()), &mut ptr, &mut len).as_bool() || len < 4 {
                return None;
            }
            let lang = *(ptr as *const u16);
            let codepage = *(ptr as *const u16).add(1);
            let key = HSTRING::from(format!("\\StringFileInfo\\{lang:04x}{codepage:04x}\\FileDescription"));
            if !VerQueryValueW(data.as_ptr() as _, PCWSTR(key.as_ptr()), &mut ptr, &mut len).as_bool() || len == 0 {
                return None;
            }
            let s = std::slice::from_raw_parts(ptr as *const u16, len as usize);
            let name = String::from_utf16_lossy(s).trim_end_matches('\0').trim().to_string();
            (!name.is_empty()).then_some(name)
        }
    }

    /// Bytes received and sent by each hardware network interface since it started.
    pub fn net_totals() -> Option<NetTotals> {
        unsafe {
            let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
            if GetIfTable2(&mut table).is_err() || table.is_null() {
                return None;
            }
            let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
            let mut out = NetTotals::new();
            for row in rows {
                let hardware = row.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
                const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
                if hardware && row.Type != IF_TYPE_SOFTWARE_LOOPBACK {
                    out.insert(row.InterfaceLuid.Value, (row.InOctets, row.OutOctets));
                }
            }
            FreeMibTable(table as _);
            Some(out)
        }
    }
}

#[cfg(windows)]
pub use imp::*;

#[cfg(not(windows))]
pub fn foreground() -> Option<Foreground> { None }
#[cfg(not(windows))]
pub fn installed_browsers() -> Vec<String> { vec![] }
#[cfg(not(windows))]
pub fn idle_secs() -> u64 { 0 }
#[cfg(not(windows))]
pub fn app_display_name(_: &str) -> Option<String> { None }
#[cfg(not(windows))]
pub fn net_totals() -> Option<NetTotals> { None }
#[cfg(not(windows))]
pub fn screens() -> Vec<Screen> { Vec::new() }
#[cfg(not(windows))]
pub fn fullscreen_busy() -> bool { false }
#[cfg(not(windows))]
pub fn booted_at() -> Option<i64> { None }
#[cfg(not(windows))]
pub fn mic_or_camera_in_use() -> bool { false }
#[cfg(not(windows))]
pub fn key_layout(_: &[u32]) -> (Vec<(u32, u32, Option<char>)>, bool) { (Vec::new(), true) }
#[cfg(not(windows))]
pub fn display_kept_on() -> bool { false }
