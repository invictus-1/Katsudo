//! Counting in apps that run as administrator. Windows shows an ordinary app no input that goes to
//! an administrator's window, so a game that runs that way (many with anti-cheat) counts nothing.
//!
//! Katsudō itself never needs administrator rights for this. With the setting on, a copy of this
//! exe sits in Program Files, where ordinary programs can't change it, and a sign-in task starts it
//! as administrator with the argument `counter`. It does one thing: it counts the input Katsudō
//! can't see, into memory that Katsudō can read.
//!
//! Every program of yours could read that memory too, so:
//! - the counter takes no orders and reads nothing from it. It only writes numbers there;
//! - it says at once that a key was pressed (any program can see that much), but which keys only
//!   in heaps of at least `HEAP` presses, a minute or more apart. A password typed into an
//!   administrator's window can't be read off that.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use crate::hooks::{self, CellCounts, CELL_PX};

const MAGIC: u32 = 0x4b54_4331;
const HEAP: u32 = 200;
const HEAP_SECS: u64 = 60;
const APPS: usize = 64;
const KEYS: usize = 512;
const PATH: usize = 512;
/// The heatmap's squares, from -8192 to 8191 pixels across and -4096 to 4095 down.
const COLS: i32 = 512;
const ROWS: i32 = 256;

#[repr(C)]
struct App {
    /// Set last, once `path` is there.
    named: AtomicU32,
    path: [AtomicU32; PATH],
    /// Presses, at once.
    keys: AtomicU32,
    /// Heaps given out so far, and their presses per key.
    heaps: AtomicU32,
    per_key: [AtomicU32; KEYS],
}

#[repr(C)]
struct Cell {
    clicks: AtomicU32,
    moves: AtomicU32,
}

/// What the counter shares. Everything only ever goes up; all zeros is a fresh one.
#[repr(C)]
pub struct Board {
    magic: AtomicU32,
    clicks: AtomicU32,
    scrolls: AtomicU32,
    /// Hundredths of a pixel.
    distance: AtomicU64,
    apps: [App; APPS],
    cells: [Cell; (COLS * ROWS) as usize],
}

impl Board {
    fn cell(&self, x: i32, y: i32) -> Option<&Cell> {
        let (c, r) = (x.div_euclid(CELL_PX) + COLS / 2, y.div_euclid(CELL_PX) + ROWS / 2);
        ((0..COLS).contains(&c) && (0..ROWS).contains(&r)).then(|| &self.cells[(r * COLS + c) as usize])
    }
}

/// The counter's side: what it has seen and not given out yet.
struct Writer {
    paths: Vec<String>,
    held_back: Vec<([u32; KEYS], u32, u64)>,
    at: Option<(i32, i32)>,
}

impl Writer {
    const fn new() -> Self {
        Writer { paths: Vec::new(), held_back: Vec::new(), at: None }
    }

    /// The place of the app at `path`. None once there are more than `APPS` of them.
    fn app(&mut self, b: &Board, path: &str, now: u64) -> Option<usize> {
        if let Some(i) = self.paths.iter().position(|p| p == path) {
            return Some(i);
        }
        let i = self.paths.len();
        let slot = b.apps.get(i)?;
        for (to, c) in slot.path[..PATH - 1].iter().zip(path.encode_utf16()) {
            to.store(c as u32, Relaxed);
        }
        slot.named.store(1, std::sync::atomic::Ordering::Release);
        self.paths.push(path.into());
        self.held_back.push(([0; KEYS], 0, now));
        Some(i)
    }

    fn key(&mut self, b: &Board, app: usize, key: u32, now: u64) {
        b.apps[app].keys.fetch_add(1, Relaxed);
        let (keys, n, since) = &mut self.held_back[app];
        keys[key as usize % KEYS] += 1;
        *n += 1;
        if *n >= HEAP && now.saturating_sub(*since) >= HEAP_SECS {
            for (to, n) in b.apps[app].per_key.iter().zip(keys.iter_mut()) {
                to.fetch_add(std::mem::take(n), Relaxed);
            }
            b.apps[app].heaps.fetch_add(1, std::sync::atomic::Ordering::Release);
            (*n, *since) = (0, now);
        }
    }

    fn click(&mut self, b: &Board, x: i32, y: i32) {
        b.clicks.fetch_add(1, Relaxed);
        if let Some(c) = b.cell(x, y) {
            c.clicks.fetch_add(1, Relaxed);
        }
    }

    fn moved(&mut self, b: &Board, to: (i32, i32), hidden: bool) {
        let Some(from) = self.at.replace(to) else { return };
        let d = hooks::distance(from, to);
        if !hidden || d >= hooks::TELEPORT_PX {
            return;
        }
        b.distance.fetch_add((d * 100.0) as u64, Relaxed);
        if hooks::cell_of(from.0, from.1) != hooks::cell_of(to.0, to.1) {
            if let Some(c) = b.cell(to.0, to.1) {
                c.moves.fetch_add(1, Relaxed);
            }
        }
    }
}

/// Katsudō's side: what it has already taken from the board.
struct Reader {
    clicks: u32,
    scrolls: u32,
    distance: u64,
    apps: Vec<Seen>,
    cells: Vec<(u32, u32)>,
}

struct Seen {
    keys: u32,
    heaps: u32,
    per_key: [u32; KEYS],
    /// Some of the next heap was typed while nothing was to be counted, so it isn't used.
    skip: bool,
}

/// What's new since the last look.
#[derive(Default)]
struct News {
    keys: u32,
    clicks: u32,
    scrolls: u32,
    distance_px: f64,
    heaps: Vec<(String, Vec<(u32, u32)>)>,
    cells: Vec<((i32, i32), CellCounts)>,
}

impl Reader {
    /// Starts from what is there: only what comes next counts.
    fn new(b: &Board) -> Self {
        let mut r = Reader {
            clicks: 0,
            scrolls: 0,
            distance: 0,
            apps: (0..APPS).map(|_| Seen { keys: 0, heaps: 0, per_key: [0; KEYS], skip: false }).collect(),
            cells: vec![(0, 0); (COLS * ROWS) as usize],
        };
        r.look(b, false, true);
        // Presses from before are in the next heap too.
        for (seen, app) in r.apps.iter_mut().zip(&b.apps) {
            seen.skip = app.keys.load(Relaxed) != app.per_key.iter().fold(0, |n: u32, k| n.wrapping_add(k.load(Relaxed)));
        }
        r
    }

    /// `count` off: take note of it all and report nothing. The squares are many, so only now and then.
    fn look(&mut self, b: &Board, count: bool, squares: bool) -> News {
        let step = |seen: &mut u32, now: &AtomicU32| {
            let now = now.load(Relaxed);
            now.wrapping_sub(std::mem::replace(seen, now))
        };
        let mut news = News { clicks: step(&mut self.clicks, &b.clicks), scrolls: step(&mut self.scrolls, &b.scrolls), ..Default::default() };
        let d = b.distance.load(Relaxed);
        news.distance_px = d.wrapping_sub(std::mem::replace(&mut self.distance, d)) as f64 / 100.0;
        for (seen, app) in self.apps.iter_mut().zip(&b.apps) {
            if app.named.load(std::sync::atomic::Ordering::Acquire) == 0 {
                break;
            }
            let heaps = app.heaps.load(std::sync::atomic::Ordering::Acquire);
            let typed = step(&mut seen.keys, &app.keys);
            news.keys += typed;
            seen.skip |= !count && typed > 0;
            if heaps != std::mem::replace(&mut seen.heaps, heaps) {
                let keys: Vec<_> = (0..KEYS).map(|i| (i as u32, step(&mut seen.per_key[i], &app.per_key[i]))).filter(|k| k.1 > 0).collect();
                // A hidden interval can finish one batch and start a second.
                // Discard the new partial batch too when it is published later.
                let skip = std::mem::take(&mut seen.skip);
                if !count {
                    seen.skip = seen.keys != seen.per_key.iter().fold(0u32, |a, n| a.wrapping_add(*n));
                }
                if count && !skip {
                    let path: Vec<u16> = app.path.iter().map(|c| c.load(Relaxed) as u16).take_while(|c| *c != 0).collect();
                    news.heaps.push((String::from_utf16_lossy(&path), keys));
                }
            }
        }
        if squares || !count {
            for (i, (seen, cell)) in self.cells.iter_mut().zip(&b.cells).enumerate() {
                let (clicks, moves) = (step(&mut seen.0, &cell.clicks), step(&mut seen.1, &cell.moves));
                if clicks | moves != 0 {
                    let at = (i as i32 % COLS - COLS / 2, i as i32 / COLS - ROWS / 2);
                    news.cells.push((at, CellCounts { clicks: clicks as u64, moves: moves as u64 }));
                }
            }
        }
        if count { news } else { News::default() }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicIsize};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, POINT, WPARAM};
    use windows::Win32::Security::{GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel, TOKEN_MANDATORY_LABEL, TOKEN_QUERY};
    use windows::Win32::System::Memory::{CreateFileMappingW, MapViewOfFile, OpenFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, PAGE_READWRITE};
    use windows::Win32::System::Threading::{
        OpenMutexW, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, SYNCHRONIZATION_SYNCHRONIZE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetForegroundWindow, GetWindowThreadProcessId, WindowFromPoint, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, LLMHF_INJECTED,
        MSLLHOOKSTRUCT, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN,
        WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN,
    };

    fn board_name(sid: &str) -> HSTRING {
        HSTRING::from(format!("Local\\KatsudoCounter-{sid}"))
    }

    static BOARD: AtomicIsize = AtomicIsize::new(0);
    static WRITER: Mutex<Writer> = Mutex::new(Writer::new());
    /// Made-up input counts too. Only in test builds: a setting anyone could reach has no place here.
    static COUNT_INJECTED: AtomicBool = AtomicBool::new(false);

    fn board() -> Option<&'static Board> {
        let p = BOARD.load(Relaxed) as *const Board;
        (!p.is_null()).then(|| unsafe { &*p })
    }

    fn now() -> u64 {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_secs()
    }

    /// The exe behind a window whose input Windows hides from ordinary apps.
    fn hidden_exe(pid: u32) -> Option<String> {
        const HIGH: u32 = 0x3000;
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut token = HANDLE::default();
            let mut level = HIGH; // not even an administrator may ask: more protected still
            if OpenProcessToken(process, TOKEN_QUERY, &mut token).is_ok() {
                let mut buf = [0u64; 16];
                let mut len = 0u32;
                if GetTokenInformation(token, TokenIntegrityLevel, Some(buf.as_mut_ptr() as _), std::mem::size_of_val(&buf) as u32, &mut len).is_ok() {
                    let sid = (*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL)).Label.Sid;
                    level = *GetSidSubAuthority(sid, (*GetSidSubAuthorityCount(sid)).saturating_sub(1) as u32);
                }
                let _ = CloseHandle(token);
            }
            let mut path = [0u16; PATH];
            let mut len = path.len() as u32;
            let named = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len).is_ok();
            let _ = CloseHandle(process);
            (level >= HIGH && named).then(|| String::from_utf16_lossy(&path[..len as usize]))
        }
    }

    /// Remembers the last window's answer, so it is only looked up when that changes.
    struct Last {
        window: isize,
        pid: u32,
        exe: Option<String>,
    }

    impl Last {
        const fn new() -> Self {
            Last { window: 0, pid: 0, exe: None }
        }

        fn ask(&mut self, w: HWND) -> Option<&str> {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(w, Some(&mut pid)) };
            if (w.0 as isize, pid) != (self.window, self.pid) {
                (self.window, self.pid) = (w.0 as isize, pid);
                self.exe = if pid == 0 { None } else { hidden_exe(pid) };
            }
            self.exe.as_deref()
        }
    }

    // Both hooks run on one thread, so these locks never wait.
    static FRONT: Mutex<Last> = Mutex::new(Last::new());
    static UNDER: Mutex<Last> = Mutex::new(Last::new());

    unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        hooks::SEEN_KEYS.fetch_add(1, Relaxed);
        if code >= 0 {
            let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            let vk = kb.vkCode & 0xff;
            match wparam.0 as u32 {
                _ if hooks::is_altgr_ctrl(kb.vkCode, kb.scanCode) => {}
                WM_KEYUP | WM_SYSKEYUP => hooks::released(vk),
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    let made_up = kb.flags.0 & LLKHF_INJECTED.0 != 0 && !COUNT_INJECTED.load(Relaxed);
                    if hooks::is_press(vk, kb.time) && !made_up {
                        if let (Some(b), Ok(mut front), Ok(mut w)) = (board(), FRONT.lock(), WRITER.lock()) {
                            if let Some(app) = front.ask(GetForegroundWindow()).and_then(|exe| w.app(b, exe, now())) {
                                w.key(b, app, hooks::key_id(vk, kb.flags.0 & LLKHF_EXTENDED.0 != 0), now());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }

    unsafe extern "system" fn mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        hooks::SEEN_MOUSE.fetch_add(1, Relaxed);
        if code >= 0 {
            let m = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            if m.flags & LLMHF_INJECTED == 0 || COUNT_INJECTED.load(Relaxed) {
                if let (Some(b), Ok(mut under), Ok(mut w)) = (board(), UNDER.lock(), WRITER.lock()) {
                    let hidden = under.ask(WindowFromPoint(POINT { x: m.pt.x, y: m.pt.y })).is_some();
                    match wparam.0 as u32 {
                        WM_MOUSEMOVE => w.moved(b, (m.pt.x, m.pt.y), hidden),
                        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN if hidden => w.click(b, m.pt.x, m.pt.y),
                        WM_MOUSEWHEEL | WM_MOUSEHWHEEL if hidden => {
                            b.scrolls.fetch_add(1, Relaxed);
                        }
                        _ => {}
                    }
                }
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }

    /// `katsudo-counter.exe counter`: runs until you sign out. It only listens while Katsudō is open.
    pub fn run() {
        if cfg!(debug_assertions) {
            COUNT_INJECTED.store(std::env::var_os("KATSUDO_COUNT_INJECTED").is_some(), Relaxed);
        }
        unsafe {
            use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); // real pixels on every screen
        }
        let Some(sid) = crate::elevation::user_sid() else { return };
        // You may read it, administrators may change it, and nothing below them may, owner or not.
        let Some(attrs) = crate::elevation::security(&format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GR;;;{sid})S:(ML;;NW;;;HI)")) else { return };
        unsafe {
            let size = std::mem::size_of::<Board>();
            let Ok(section) = CreateFileMappingW(INVALID_HANDLE_VALUE, Some(&attrs), PAGE_READWRITE, 0, size as u32, &board_name(&sid)) else { return };
            // Another counter, or someone else's memory under our name.
            if GetLastError() == ERROR_ALREADY_EXISTS {
                return;
            }
            let view = MapViewOfFile(section, FILE_MAP_WRITE, 0, 0, size);
            if view.Value.is_null() {
                return;
            }
            BOARD.store(view.Value as isize, Relaxed);
            (*(view.Value as *const Board)).magic.store(MAGIC, std::sync::atomic::Ordering::Release);
        }
        let mut watch = hooks::Watch::default();
        let mut listening = false;
        loop {
            let open = katsudo_open();
            if open && !listening {
                hooks::start_with(Some(keyboard), Some(mouse));
            } else if !open && listening {
                hooks::stop();
            } else if open && crate::win::last_input().is_some_and(|at| watch.tick(at, hooks::SEEN_KEYS.load(Relaxed), hooks::SEEN_MOUSE.load(Relaxed))) {
                hooks::renew();
            }
            listening = open;
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    fn katsudo_open() -> bool {
        unsafe {
            match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &HSTRING::from(crate::elevation::LOCK)) {
                Ok(h) => {
                    let _ = CloseHandle(h);
                    true
                }
                Err(_) => false,
            }
        }
    }

    struct Link {
        board: &'static Board,
        reader: Reader,
        squares_at: Instant,
    }

    static LINK: Mutex<Option<Link>> = Mutex::new(None);
    static LINKED: AtomicBool = AtomicBool::new(false);

    /// Whether the counter is there.
    pub fn linked() -> bool {
        LINKED.load(Relaxed)
    }

    /// Let go of the counter, which is being taken away.
    pub fn unlink() {
        if let Ok(mut l) = LINK.lock() {
            *l = None;
            LINKED.store(false, Relaxed);
        }
    }

    /// Look for the counter, or whether it is still there. Its memory stays mapped for good; a new
    /// counter makes a new one.
    pub fn link() -> bool {
        let Some(sid) = crate::elevation::user_sid() else { return false };
        unsafe {
            let Ok(section) = OpenFileMappingW(FILE_MAP_READ.0, false, &board_name(&sid)) else {
                unlink();
                return false;
            };
            if linked() {
                let _ = CloseHandle(section);
                return true;
            }
            let view = MapViewOfFile(section, FILE_MAP_READ, 0, 0, std::mem::size_of::<Board>());
            let _ = CloseHandle(section);
            if view.Value.is_null() {
                return false;
            }
            let board = &*(view.Value as *const Board);
            if board.magic.load(std::sync::atomic::Ordering::Acquire) != MAGIC {
                let _ = windows::Win32::System::Memory::UnmapViewOfFile(view);
                return false;
            }
            if let Ok(mut l) = LINK.lock() {
                *l = Some(Link { board, reader: Reader::new(board), squares_at: Instant::now() });
                LINKED.store(true, Relaxed);
            }
        }
        true
    }

    /// Add what the counter has seen since last time to Katsudō's own counts.
    pub fn pump() {
        if !linked() {
            return;
        }
        let Ok(mut l) = LINK.lock() else { return };
        let Some(l) = l.as_mut() else { return };
        let squares = l.squares_at.elapsed() >= Duration::from_secs(5);
        if squares {
            l.squares_at = Instant::now();
        }
        let n = l.reader.look(l.board, hooks::ENABLED.load(Relaxed), squares);
        hooks::add(n.keys, n.clicks, n.scrolls, n.distance_px, &n.heaps, &n.cells);
    }
}

#[cfg(windows)]
pub use imp::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn board() -> Box<Board> {
        // Safety: all zeros is a valid, fresh board.
        unsafe { Box::from_raw(std::alloc::alloc_zeroed(std::alloc::Layout::new::<Board>()) as *mut Board) }
    }

    #[test]
    fn keys_come_in_heaps_only() {
        let (b, mut w) = (board(), Writer::new());
        let mut r = Reader::new(&b);
        let game = w.app(&b, r"C:\Games\遊び.exe", 0).unwrap();
        // A password in an administrator's window: how many presses shows, which ones doesn't.
        for k in [0x48, 0x55, 0x4e] {
            w.key(&b, game, k, 100);
        }
        let n = r.look(&b, true, true);
        assert_eq!((n.keys, n.heaps.len()), (3, 0));
        // Enough of them, and a minute since the start.
        (3..HEAP).for_each(|_| w.key(&b, game, 0x41, 101));
        assert_eq!(r.look(&b, true, true).heaps.len(), 1);
        // Plenty of presses, but too soon after the last heap.
        (0..HEAP * 2).for_each(|_| w.key(&b, game, 0x41, 120));
        let n = r.look(&b, true, true);
        assert_eq!((n.keys, n.heaps.len()), (HEAP * 2, 0));
        w.key(&b, game, 0x42, 161);
        let n = r.look(&b, true, true);
        assert_eq!(n.heaps, [(r"C:\Games\遊び.exe".to_string(), vec![(0x41, HEAP * 2), (0x42, 1)])]);
        assert_eq!(r.look(&b, true, true).keys, 0);
    }

    #[test]
    fn nothing_from_a_pause_or_before() {
        let (b, mut w) = (board(), Writer::new());
        let game = w.app(&b, "a", 0).unwrap();
        (0..50).for_each(|_| w.key(&b, game, 0x41, 70));
        // Katsudō starts in the middle of a heap: that heap isn't used.
        let mut r = Reader::new(&b);
        (50..HEAP).for_each(|_| w.key(&b, game, 0x42, 70));
        let n = r.look(&b, true, true);
        assert_eq!((n.keys, n.heaps.len()), (HEAP - 50, 0));
        // The next one is, and the one with a pause in it isn't.
        (0..HEAP).for_each(|_| w.key(&b, game, 0x43, 140));
        assert_eq!(r.look(&b, true, true).heaps.len(), 1);
        (0..10).for_each(|_| w.key(&b, game, 0x44, 210));
        assert_eq!(r.look(&b, false, true).keys, 0);
        (10..HEAP).for_each(|_| w.key(&b, game, 0x44, 210));
        let n = r.look(&b, true, true);
        assert_eq!((n.keys, n.heaps.len()), (HEAP - 10, 0));
    }

    #[test]
    fn private_tail_of_a_second_heap_is_not_published() {
        let (b, mut w) = (board(), Writer::new());
        let mut r = Reader::new(&b);
        let app = w.app(&b, "browser", 0).unwrap();
        (0..HEAP).for_each(|_| w.key(&b, app, 0x41, 100));
        w.key(&b, app, 0x42, 101);
        assert!(r.look(&b, false, false).heaps.is_empty());
        (1..HEAP).for_each(|_| w.key(&b, app, 0x43, 200));
        assert!(r.look(&b, true, false).heaps.is_empty());
        (0..HEAP).for_each(|_| w.key(&b, app, 0x44, 300));
        assert_eq!(r.look(&b, true, false).heaps.len(), 1);
    }

    #[test]
    fn hidden_mouse_cells_cannot_surface_after_counting_resumes() {
        let (b, mut w) = (board(), Writer::new());
        let mut r = Reader::new(&b);
        w.click(&b, 50, 50);
        let hidden = r.look(&b, false, false);
        assert_eq!((hidden.clicks, hidden.cells.len()), (0, 0));
        let visible = r.look(&b, true, true);
        assert_eq!((visible.clicks, visible.cells.len()), (0, 0));
    }

    #[test]
    fn mouse_on_every_screen() {
        let (b, mut w) = (board(), Writer::new());
        let mut r = Reader::new(&b);
        w.moved(&b, (-100, -50), true);
        w.moved(&b, (-40, -50), true);
        w.moved(&b, (0, -50), false); // over an ordinary window: Katsudō sees that itself
        w.moved(&b, (9000, 0), true); // a jump
        w.click(&b, -1, -1);
        w.click(&b, 99_999, 0); // further than the map goes: still a click
        let n = r.look(&b, true, true);
        assert_eq!((n.clicks, n.distance_px), (2, 60.0));
        let mut cells: Vec<_> = n.cells.iter().map(|(at, c)| (*at, c.clicks, c.moves)).collect();
        cells.sort();
        assert_eq!(cells, [((-2, -2), 0, 1), ((-1, -1), 1, 0)]);
    }
}
