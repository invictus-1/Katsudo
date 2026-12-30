//! Low-level keyboard and mouse hooks. They only count: presses per virtual key, clicks,
//! scroll notches, pointer travel, and how often the pointer clicks in or passes through each
//! 32-pixel square of the screen. Nothing about order or text is ever kept.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// Counts accumulated since the last `take()`, keyed by the app that was in front.
#[derive(Default, Clone)]
pub struct Counts {
    pub per_app: HashMap<i64, AppCounts>,
    pub per_key: HashMap<u32, u64>,
    /// Presses per key in each app (counts only, never their order), for per-app finger maps.
    pub per_app_key: HashMap<(i64, u32), u64>,
    /// Pointer heatmap: per `CELL_PX` square of the virtual desktop.
    pub per_cell: HashMap<(i32, i32), CellCounts>,
    /// Presses per app, kind of controller and button (pads.rs).
    pub per_pad: HashMap<(i64, u8, u8), u64>,
}

/// Heatmap squares are this many pixels on a side.
pub const CELL_PX: i32 = 32;

#[derive(Default, Clone, Copy)]
pub struct CellCounts {
    pub clicks: u64,
    /// Times the pointer moved into this square: a path, not a dwell time.
    pub moves: u64,
}

pub fn cell_of(x: i32, y: i32) -> (i32, i32) {
    (x.div_euclid(CELL_PX), y.div_euclid(CELL_PX))
}

/// Pointer jumps this far are monitor switches or remote sessions, not travel.
pub const TELEPORT_PX: f64 = 1500.0;

pub fn distance(a: (i32, i32), b: (i32, i32)) -> f64 {
    (((b.0 - a.0) as f64).powi(2) + ((b.1 - a.1) as f64).powi(2)).sqrt()
}

#[derive(Default, Clone, Copy)]
pub struct AppCounts {
    pub keys: u64,
    pub clicks: u64,
    pub scrolls: u64,
    pub distance_px: f64,
}

impl Counts {
    /// Every app id becomes what `to` makes of it.
    pub fn rename_apps(&mut self, to: impl Fn(i64) -> i64) {
        let (per_app, per_app_key) = (std::mem::take(&mut self.per_app), std::mem::take(&mut self.per_app_key));
        for (app, c) in per_app {
            self.merge(Counts { per_app: HashMap::from([(to(app), c)]), ..Default::default() });
        }
        for ((app, key), n) in per_app_key {
            *self.per_app_key.entry((to(app), key)).or_default() += n;
        }
        for ((app, kind, button), n) in std::mem::take(&mut self.per_pad) {
            *self.per_pad.entry((to(app), kind, button)).or_default() += n;
        }
    }

    pub fn merge(&mut self, other: Counts) {
        for (app, c) in other.per_app {
            let e = self.per_app.entry(app).or_default();
            e.keys += c.keys;
            e.clicks += c.clicks;
            e.scrolls += c.scrolls;
            e.distance_px += c.distance_px;
        }
        for (k, n) in other.per_key {
            *self.per_key.entry(k).or_default() += n;
        }
        for (k, n) in other.per_app_key {
            *self.per_app_key.entry(k).or_default() += n;
        }
        for (k, n) in other.per_pad {
            *self.per_pad.entry(k).or_default() += n;
        }
        for (k, c) in other.per_cell {
            let e = self.per_cell.entry(k).or_default();
            e.clicks += c.clicks;
            e.moves += c.moves;
        }
    }
}

/// The app id input is attributed to; the tracker updates it every tick.
pub static CURRENT_APP: AtomicI64 = AtomicI64::new(0);
/// Off while tracking is paused or input tracking is switched off.
pub static ENABLED: AtomicBool = AtomicBool::new(true);

/// Presses since launch. Never reset; the keys-per-second sampler reads it.
pub static KEYS_TOTAL: AtomicU64 = AtomicU64::new(0);
/// Counted but not yet committed to the database. The tracker subtracts what it commits,
/// so "database + unflushed" is always the exact total, live.
pub static UNFLUSHED_KEYS: AtomicI64 = AtomicI64::new(0);
pub static UNFLUSHED_CLICKS: AtomicI64 = AtomicI64::new(0);
/// Seqlock around a flush: odd while a flush is committing. Readers retry if it moved.
pub static FLUSH_SEQ: AtomicU64 = AtomicU64::new(0);

/// Which virtual keys are down right now, and presses per key since launch (wrapping). The
/// stream overlay reads these for the keys you chose to show; nothing else does.
pub static HELD: [AtomicBool; 256] = [const { AtomicBool::new(false) }; 256];
pub static PRESSES: [AtomicU32; 256] = [const { AtomicU32::new(0) }; 256];

/// How often each hook has been called, whatever it was about, so a hook that died is noticed.
pub static SEEN_KEYS: AtomicU32 = AtomicU32::new(0);
pub static SEEN_MOUSE: AtomicU32 = AtomicU32::new(0);

/// Notices hooks Windows has dropped. It does that, without a word, to one that answered too
/// slowly (a PC struggling under a heavy game), and nothing is counted from then on. The sign:
/// second after second with input that neither hook saw. Input to an administrator's window
/// looks the same, so setting the hooks again has to be harmless, and gets rarer while it
/// doesn't help.
#[derive(Default)]
pub struct Watch {
    input: u32,
    keys: u32,
    mouse: u32,
    unseen: u32,
    ticks: u64,
    again_at: u64,
    wait: u64,
}

impl Watch {
    /// Once a second, with the time of Windows' last input and both hooks' call counts. True
    /// when the hooks should be set again.
    pub fn tick(&mut self, input: u32, keys: u32, mouse: u32) -> bool {
        self.ticks += 1;
        let (any, key, moved) = (input != self.input, keys != self.keys, mouse != self.mouse);
        (self.input, self.keys, self.mouse) = (input, keys, mouse);
        if key {
            (self.unseen, self.wait) = (0, 0);
            return false;
        }
        // The mouse still being seen doesn't clear it: the keyboard's hook can go alone.
        if any && !moved {
            self.unseen += 1;
        }
        if self.unseen < 10 || self.ticks < self.again_at {
            return false;
        }
        self.unseen = 0;
        self.wait = (self.wait * 2).clamp(60, 900);
        self.again_at = self.ticks + self.wait;
        true
    }
}

/// Keys in the last second, sampled every 20 ms, and the highest value seen today.
pub static KPS: AtomicU64 = AtomicU64::new(0);
pub static PEAK_KPS: AtomicU64 = AtomicU64::new(0);

/// Sliding one-second window over `KEYS_TOTAL`. Resets the peak at local midnight.
pub fn start_kps_sampler() {
    std::thread::Builder::new()
        .name("katsudo-kps".into())
        .spawn(|| {
            use std::collections::VecDeque;
            use std::time::{Duration, Instant};
            let mut window: VecDeque<(Instant, u64)> = VecDeque::with_capacity(64);
            let mut day = crate::db::today();
            let mut last_total = KEYS_TOTAL.load(Ordering::Relaxed);
            let mut day_checked = Instant::now();
            loop {
                // Every 20 ms while keys are going; four times a second when the keyboard is still.
                crate::counter::pump();
                let still = KPS.load(Ordering::Relaxed) == 0 && KEYS_TOTAL.load(Ordering::Relaxed) == last_total;
                std::thread::sleep(Duration::from_millis(if still { 250 } else { 20 }));
                let now = Instant::now();
                let total = KEYS_TOTAL.load(Ordering::Relaxed);
                last_total = total;
                window.push_back((now, total));
                while window.front().is_some_and(|(t, _)| now.duration_since(*t) > Duration::from_secs(1)) {
                    window.pop_front();
                }
                let oldest = window.front().map(|(_, v)| *v).unwrap_or(total);
                let kps = total - oldest;
                KPS.store(kps, Ordering::Relaxed);
                if now.duration_since(day_checked) >= Duration::from_secs(1) {
                    day_checked = now;
                    let today = crate::db::today();
                    if today != day {
                        day = today;
                        PEAK_KPS.store(0, Ordering::Relaxed);
                    }
                }
                PEAK_KPS.fetch_max(kps, Ordering::Relaxed);
                crate::rhythm::SESSION_PEAK.fetch_max(kps, Ordering::Relaxed);
            }
        })
        .expect("spawn kps sampler");
}

fn counts() -> &'static Mutex<Counts> {
    static C: OnceLock<Mutex<Counts>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Counts::default()))
}

pub fn take() -> Counts {
    std::mem::take(&mut *counts().lock().unwrap())
}

/// Which app id each exe has, as the tracker finds out. Changed along when a backup is restored.
pub static APP_IDS: Mutex<Option<HashMap<String, i64>>> = Mutex::new(None);

/// Add what the counter saw in administrators' windows (counter.rs). Presses per key come later
/// than the presses themselves, by the exe they went to.
pub fn add(keys: u32, clicks: u32, scrolls: u32, distance_px: f64, heaps: &[(String, Vec<(u32, u32)>)], cells: &[((i32, i32), CellCounts)]) {
    if keys | clicks | scrolls == 0 && distance_px == 0.0 && heaps.is_empty() && cells.is_empty() {
        return;
    }
    let Ok(mut c) = counts().lock() else { return };
    KEYS_TOTAL.fetch_add(keys as u64, Ordering::Relaxed);
    UNFLUSHED_KEYS.fetch_add(keys as i64, Ordering::Relaxed);
    UNFLUSHED_CLICKS.fetch_add(clicks as i64, Ordering::Relaxed);
    let a = c.per_app.entry(CURRENT_APP.load(Ordering::Relaxed)).or_default();
    a.keys += keys as u64;
    a.clicks += clicks as u64;
    a.scrolls += scrolls as u64;
    a.distance_px += distance_px;
    for (exe, heap) in heaps {
        let app = APP_IDS.lock().ok().and_then(|ids| ids.as_ref()?.get(exe).copied()).unwrap_or(0);
        for (key, n) in heap {
            *c.per_key.entry(*key).or_default() += *n as u64;
            *c.per_app_key.entry((app, *key)).or_default() += *n as u64;
        }
    }
    for (at, n) in cells {
        let e = c.per_cell.entry(*at).or_default();
        e.clicks += n.clicks;
        e.moves += n.moves;
    }
}

/// When a controller was last used, in milliseconds since `clock()` began. Windows doesn't call that input.
static PAD_AT: AtomicU64 = AtomicU64::new(u64::MAX);

fn clock() -> u64 {
    static BEGAN: OnceLock<std::time::Instant> = OnceLock::new();
    BEGAN.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

/// Seconds since a controller was used; a very long time if none was.
pub fn pad_idle_secs() -> u64 {
    match PAD_AT.load(Ordering::Relaxed) {
        u64::MAX => u64::MAX,
        at => clock().saturating_sub(at) / 1000,
    }
}

/// Buttons of a controller that went down (pads.rs), and whether it is being used at all.
pub fn pad(kind: u8, pressed: &[u8], used: bool) {
    if used {
        PAD_AT.store(clock(), Ordering::Relaxed);
    }
    if pressed.is_empty() || !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    if let Ok(mut c) = counts().lock() {
        let app = CURRENT_APP.load(Ordering::SeqCst); // under the lock: see State::renumber
        for button in pressed {
            *c.per_pad.entry((app, kind, *button)).or_default() += 1;
        }
    }
}

/// The last key to go down, and when (the event's own millisecond clock). Auto-repeat only ever
/// repeats that key, at most a second apart.
static LAST_DOWN_VK: AtomicU32 = AtomicU32::new(u32::MAX);
static LAST_DOWN_AT: AtomicU32 = AtomicU32::new(0);
const REPEAT_GAP_MS: u32 = 1500;

pub fn released(vk: u32) {
    HELD[vk as usize].store(false, Ordering::Relaxed);
}

/// Held keys auto-repeat; count the press, not the repeats. A release can go unseen (it landed in
/// an admin window, or on the lock screen), so a key already marked held is only a repeat if it is
/// still the latest key down.
pub fn is_press(vk: u32, time: u32) -> bool {
    let was_held = HELD[vk as usize].swap(true, Ordering::Relaxed);
    let last_vk = LAST_DOWN_VK.swap(vk, Ordering::Relaxed);
    let gap = time.wrapping_sub(LAST_DOWN_AT.swap(time, Ordering::Relaxed));
    !(was_held && last_vk == vk && gap < REPEAT_GAP_MS)
}

/// On layouts with AltGr, Windows sends a left Ctrl of its own before every right Alt, at each repeat too. Nobody
/// pressed it, and the two taking turns would look like presses for as long as AltGr is held. Its scan code gives it
/// away: 0x1D is the real key's.
pub fn is_altgr_ctrl(vk: u32, scan: u32) -> bool {
    vk == 0xA2 && scan == 0x21D
}

/// The key's number in the counts: its virtual key, numpad twins told apart.
pub fn key_id(vk: u32, extended: bool) -> u32 {
    if crate::keys::numpad_twin(vk, extended) { vk | crate::keys::NUMPAD_FLAG } else { vk }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, HOOKPROC, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, LLMHF_INJECTED, MSG,
        MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL, WINDOWS_HOOK_ID, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_MBUTTONDOWN,
        WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN,
    };

    /// Synthetic (injected) input is ignored unless KATSUDO_COUNT_INJECTED=1, which is for
    /// key remappers that re-inject presses, and for load-testing the counter.
    static COUNT_INJECTED: AtomicBool = AtomicBool::new(false);
    static LAST_POS: Mutex<Option<(i32, i32)>> = Mutex::new(None);

    pub fn reset_mouse_origin() {
        if let Ok(mut previous) = LAST_POS.lock() {
            *previous = None;
        }
    }

    fn with_cell(at: (i32, i32), f: impl FnOnce(&mut CellCounts)) {
        if let Ok(mut c) = counts().lock() {
            f(c.per_cell.entry(at).or_default());
        }
    }

    fn with_app(f: impl FnOnce(&mut AppCounts)) {
        if let Ok(mut c) = counts().lock() {
            let app = CURRENT_APP.load(Ordering::SeqCst); // under the lock: see State::renumber
            f(c.per_app.entry(app).or_default());
        }
    }

    unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        SEEN_KEYS.fetch_add(1, Ordering::Relaxed);
        if code >= 0 {
            let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            let vk = (kb.vkCode & 0xff) as usize;
            let injected = kb.flags.0 & LLKHF_INJECTED.0 != 0 && !COUNT_INJECTED.load(Ordering::Relaxed);
            match wparam.0 as u32 {
                _ if is_altgr_ctrl(kb.vkCode, kb.scanCode) => {}
                // Releases are tracked even while paused, so no key is left marked as held.
                WM_KEYUP | WM_SYSKEYUP => released(vk as u32),
                WM_KEYDOWN | WM_SYSKEYDOWN if ENABLED.load(Ordering::Relaxed) => {
                    if is_press(vk as u32, kb.time) && !injected {
                        PRESSES[vk].fetch_add(1, Ordering::Relaxed);
                        KEYS_TOTAL.fetch_add(1, Ordering::Relaxed);
                        UNFLUSHED_KEYS.fetch_add(1, Ordering::Relaxed);
                        let id = key_id(vk as u32, kb.flags.0 & LLKHF_EXTENDED.0 != 0);
                        if let Ok(mut c) = counts().lock() {
                            let app = CURRENT_APP.load(Ordering::SeqCst); // under the lock: see State::renumber
                            c.per_app.entry(app).or_default().keys += 1;
                            *c.per_key.entry(id).or_default() += 1;
                            *c.per_app_key.entry((app, id)).or_default() += 1;
                        }
                    }
                }
                _ => {}
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }

    unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        SEEN_MOUSE.fetch_add(1, Ordering::Relaxed);
        if code >= 0 && ENABLED.load(Ordering::Relaxed) {
            let m = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            if m.flags & LLMHF_INJECTED == 0 {
                match wparam.0 as u32 {
                    WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
                        UNFLUSHED_CLICKS.fetch_add(1, Ordering::Relaxed);
                        with_app(|a| a.clicks += 1);
                        with_cell(cell_of(m.pt.x, m.pt.y), |c| c.clicks += 1);
                    }
                    WM_MOUSEWHEEL | WM_MOUSEHWHEEL => with_app(|a| a.scrolls += 1),
                    WM_MOUSEMOVE => {
                        let p = (m.pt.x, m.pt.y);
                        let prev = LAST_POS.lock().ok().and_then(|mut l| l.replace(p));
                        if let Some((x, y)) = prev {
                            let d = distance((x, y), p);
                            if d < TELEPORT_PX {
                                with_app(|a| a.distance_px += d);
                            }
                            // Only crossing into another square takes the lock: a handful of
                            // times per sweep, not on every one of a 1000 Hz mouse's reports.
                            let at = cell_of(p.0, p.1);
                            if at != cell_of(x, y) {
                                with_cell(at, |c| c.moves += 1);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        CallNextHookEx(None, code, wparam, lparam)
    }

    static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
    static RENEWED: AtomicU32 = AtomicU32::new(0);

    /// Set a hook, and only then take its predecessor away. This thread answers for both and
    /// answers nothing in between, so no press is missed or counted twice.
    unsafe fn set(slot: &mut Option<HHOOK>, id: WINDOWS_HOOK_ID, f: HOOKPROC) -> bool {
        let hinst: HINSTANCE = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
        match SetWindowsHookExW(id, f, hinst, 0) {
            Ok(h) => {
                if let Some(old) = slot.replace(h) {
                    let _ = UnhookWindowsHookEx(old);
                }
                true
            }
            Err(e) => {
                // With the old one still there nothing is missed. Every key waits for this thread, so another one writes.
                if slot.is_none() {
                    std::thread::spawn(move || crate::trouble::note(crate::problem_list::Problem::Hook, crate::trouble::code(&e)));
                }
                false
            }
        }
    }

    fn tell(message: u32) {
        let thread = HOOK_THREAD.load(Ordering::SeqCst);
        if thread != 0 {
            unsafe {
                let _ = PostThreadMessageW(thread, message, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// Have the hook thread set both hooks again.
    pub fn renew() {
        tell(WM_APP);
    }

    /// End the hook thread. Windows takes its hooks away with it.
    pub fn stop() {
        tell(WM_QUIT);
        HOOK_THREAD.store(0, Ordering::SeqCst);
    }

    pub fn start() {
        COUNT_INJECTED.store(std::env::var("KATSUDO_COUNT_INJECTED").is_ok_and(|v| v == "1"), Ordering::Relaxed);
        start_with(Some(keyboard_proc), Some(mouse_proc));
    }

    pub fn start_with(on_key: HOOKPROC, on_mouse: HOOKPROC) {
        std::thread::Builder::new()
            .name("katsudo-input".into())
            .spawn(move || unsafe {
                // Every key and mouse move waits for this thread, so it goes ahead of a busy game.
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
                let (mut keys, mut mouse) = (None, None);
                set(&mut keys, WH_KEYBOARD_LL, on_key);
                set(&mut mouse, WH_MOUSE_LL, on_mouse);
                HOOK_THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
                // Low-level hooks are called on this thread's message loop.
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    if msg.message == WM_APP && msg.hwnd.0.is_null() {
                        let ok = set(&mut keys, WH_KEYBOARD_LL, on_key) & set(&mut mouse, WH_MOUSE_LL, on_mouse);
                        RENEWED.fetch_add(ok as u32, Ordering::SeqCst);
                    }
                }
            })
            .expect("spawn input thread");
    }

    /// Drive the real keyboard callback with `presses` synthetic down/up pairs across a few
    /// keys, as fast as possible, and check every counter. Returns a report.
    pub fn selftest(presses: u64) -> String {
        let keys = [0x41u32, 0x53, 0x44, 0x46, 0x4a, 0x4b]; // A S D F J K: a 6-key chart
        let (k0, u0) = (KEYS_TOTAL.load(Ordering::SeqCst), UNFLUSHED_KEYS.load(Ordering::SeqCst));
        let _ = take();
        let started = std::time::Instant::now();
        for i in 0..presses {
            let vk = keys[(i % keys.len() as u64) as usize];
            for msg in [WM_KEYDOWN, WM_KEYUP] {
                let ev = KBDLLHOOKSTRUCT { vkCode: vk, ..Default::default() };
                unsafe { keyboard_proc(0, WPARAM(msg as usize), LPARAM(&ev as *const _ as isize)) };
            }
        }
        let elapsed = started.elapsed();
        let counted = take();
        let per_key: u64 = counted.per_key.values().sum();
        let per_app: u64 = counted.per_app.values().map(|a| a.keys).sum();
        let total = KEYS_TOTAL.load(Ordering::SeqCst) - k0;
        let unflushed = UNFLUSHED_KEYS.load(Ordering::SeqCst) - u0;
        let ok = total == presses && unflushed == presses as i64 && per_key == presses && per_app == presses;
        format!(
            "{}: {presses} presses -> total {total}, unflushed {unflushed}, per-key {per_key}, per-app {per_app}; {:.0} ns per event ({:.1}M presses/s)",
            if ok { "PASS" } else { "FAIL" },
            elapsed.as_nanos() as f64 / (presses * 2) as f64,
            presses as f64 / elapsed.as_secs_f64() / 1e6
        )
    }

    /// The real hooks can be set again while they run. Counting is off, so nothing is kept.
    pub fn selftest_renew() -> String {
        let was = ENABLED.swap(false, Ordering::SeqCst);
        start();
        let wait = |done: &dyn Fn() -> bool| (0..100).any(|_| done() || { std::thread::sleep(std::time::Duration::from_millis(20)); false });
        let up = wait(&|| HOOK_THREAD.load(Ordering::SeqCst) != 0);
        renew();
        let ok = up && wait(&|| RENEWED.load(Ordering::SeqCst) == 1);
        ENABLED.store(was, Ordering::SeqCst);
        format!("{}: hooks set again", if ok { "PASS" } else { "FAIL" })
    }

    /// Auto-repeat counts once, and a key whose release went unseen still counts next time.
    pub fn selftest_held() -> String {
        let scanned = |msg: u32, vk: u32, scan: u32, time: u32| {
            let ev = KBDLLHOOKSTRUCT { vkCode: vk, scanCode: scan, time, ..Default::default() };
            unsafe { keyboard_proc(0, WPARAM(msg as usize), LPARAM(&ev as *const _ as isize)) };
        };
        let send = |msg: u32, vk: u32, time: u32| scanned(msg, vk, 0, time);
        let k0 = KEYS_TOTAL.load(Ordering::SeqCst);
        let mut checks = Vec::new();
        let mut expect = |label: &str, want: u64, f: &dyn Fn()| {
            let before = KEYS_TOTAL.load(Ordering::SeqCst);
            f();
            let got = KEYS_TOTAL.load(Ordering::SeqCst) - before;
            checks.push((got == want, format!("{label} {got}/{want}")));
        };
        // Held for a second and a half: the first press only.
        expect("repeat", 1, &|| {
            for i in 0..40 {
                send(WM_KEYDOWN, 0x57, 10_000 + if i == 0 { 0 } else { 500 + i * 33 });
            }
            send(WM_KEYUP, 0x57, 12_000);
        });
        // Win+L: both releases are lost behind the lock screen, then each is pressed again.
        expect("lost release", 4, &|| {
            send(WM_KEYDOWN, 0x5B, 20_000);
            send(WM_KEYDOWN, 0x4C, 20_100);
            send(WM_KEYDOWN, 0x5B, 30_000);
            send(WM_KEYUP, 0x5B, 30_100);
            send(WM_KEYDOWN, 0x4C, 30_200);
            send(WM_KEYUP, 0x4C, 30_300);
        });
        // Released unseen, then the same key again after a pause with nothing in between.
        expect("same key later", 2, &|| {
            send(WM_KEYDOWN, 0x09, 40_000);
            send(WM_KEYDOWN, 0x09, 45_000);
            send(WM_KEYUP, 0x09, 45_100);
        });
        // AltGr held for a second and a half: Windows' own left Ctrl comes with every repeat. One key was pressed.
        expect("AltGr", 1, &|| {
            for i in 0..40 {
                let t = 50_000 + if i == 0 { 0 } else { 500 + i * 33 };
                scanned(WM_KEYDOWN, 0xA2, 0x21D, t);
                scanned(WM_SYSKEYDOWN, 0xA5, 0x38, t);
            }
            scanned(WM_KEYUP, 0xA2, 0x21D, 52_000);
            scanned(WM_KEYUP, 0xA5, 0x38, 52_000);
        });
        // The real left Ctrl counts, and stays held while AltGr comes and goes.
        expect("Ctrl and AltGr", 2, &|| {
            scanned(WM_KEYDOWN, 0xA2, 0x1D, 60_000);
            scanned(WM_KEYDOWN, 0xA2, 0x21D, 60_100);
            scanned(WM_SYSKEYDOWN, 0xA5, 0x38, 60_100);
            scanned(WM_KEYUP, 0xA2, 0x21D, 60_200);
            scanned(WM_KEYUP, 0xA5, 0x38, 60_200);
        });
        let ctrl = HELD[0xA2].load(Ordering::Relaxed);
        released(0xA2);
        checks.push((ctrl, format!("Ctrl still held {ctrl}")));
        let _ = take();
        UNFLUSHED_KEYS.fetch_sub((KEYS_TOTAL.load(Ordering::SeqCst) - k0) as i64, Ordering::SeqCst);
        let ok = checks.iter().all(|(ok, _)| *ok);
        let detail: Vec<_> = checks.into_iter().map(|(_, s)| s).collect();
        format!("{}: held keys: {}", if ok { "PASS" } else { "FAIL" }, detail.join(", "))
    }
}

#[cfg(windows)]
pub use imp::{renew, reset_mouse_origin, selftest, selftest_held, selftest_renew, start, start_with, stop};

#[cfg(not(windows))]
pub fn start() {}

#[cfg(test)]
mod tests {
    use super::Watch;

    #[test]
    fn dropped_hooks_are_noticed() {
        let mut w = Watch::default();
        // A minute of typing and a minute of mouse: both seen, nothing to do.
        assert!(!(1..60).any(|i| w.tick(i, i, 0)));
        assert!(!(60..120).any(|i| w.tick(i, 59, i)));
        // Nobody there for an hour.
        assert!(!(0..3600).any(|_| w.tick(119, 59, 119)));
        // The keyboard's hook is gone: ten seconds of typing nobody saw, the mouse used in between.
        let mut fired = 0;
        for i in 0..40u32 {
            fired += w.tick(200 + i, 59, if i % 2 == 0 { 200 + i } else { 199 + i }) as u32;
        }
        assert_eq!(fired, 1);
        // It didn't help (an administrator's window): tried again, but ever less often.
        let again = (0..3600u32).filter(|i| w.tick(1000 + i, 59, 238)).count();
        assert!((3..=8).contains(&again), "{again}");
        // Seen again: back to normal.
        assert!(!w.tick(9000, 60, 238));
    }
}
