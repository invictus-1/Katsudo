//! Windows shutting down, restarting or signing out. Nothing asks a tray app to quit then:
//! Windows tells every top-level window the session is ending and stops the process soon
//! after. A window nobody sees listens for that and has the tracker write what it holds, so
//! the last few minutes before a shutdown are kept like any others.

use crate::tracker::Control;
use std::sync::Arc;

#[cfg(windows)]
mod imp {
    use super::Control;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, OnceLock};
    use std::time::Duration;
    use windows::core::w;
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ENDSESSION,
        WM_QUERYENDSESSION, WNDCLASSW,
    };

    static CONTROL: OnceLock<Arc<Control>> = OnceLock::new();

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            // Never the one to hold a shutdown up.
            WM_QUERYENDSESSION => LRESULT(1),
            WM_ENDSESSION => {
                // wparam is 0 when the shutdown was called off after all.
                if wparam.0 != 0 {
                    // First: Windows may end Katsudō any moment now, and that is no crash.
                    crate::problems::finish();
                    if let Some(control) = CONTROL.get() {
                        control.quit.store(true, Ordering::SeqCst);
                        // Windows allows about five seconds; the write takes milliseconds.
                        for _ in 0..60 {
                            if control.flushed.load(Ordering::SeqCst) {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(50));
                        }
                    }
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub fn start(control: Arc<Control>) {
        let _ = CONTROL.set(control);
        let _ = std::thread::Builder::new().name("katsudo-session".into()).spawn(|| unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
            let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hinst, lpszClassName: w!("KatsudoSession"), ..Default::default() };
            if RegisterClassW(&class) == 0 {
                crate::trouble::note(crate::problem_list::Problem::SignOut, &std::io::Error::last_os_error());
                return;
            }
            // A real top-level window, never shown: message-only windows aren't told.
            if let Err(e) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("KatsudoSession"), w!("Katsudo session"), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, hinst, None) {
                crate::trouble::note(crate::problem_list::Problem::SignOut, crate::trouble::code(&e));
                return;
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                DispatchMessageW(&msg);
            }
        });
    }
}

#[cfg(windows)]
pub fn start(control: Arc<Control>) {
    imp::start(control);
}

#[cfg(not(windows))]
pub fn start(_: Arc<Control>) {}
