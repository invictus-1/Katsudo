//! Controllers. Presses per button and per app are counted, like keys: never their order, never
//! where a stick was pushed. Using one also counts as being here: Windows itself doesn't treat
//! it as input, so a long evening with a controller could look like being away.
//!
//! Xbox controllers, and whatever poses as one, are read through XInput. All others say what is
//! pressed in reports of their own (raw input, HID). Both work while a game is in front.
//!
//! One controller can appear twice: Steam and similar programs add a made-up Xbox controller that
//! repeats a real one. `Echoes` finds those, so a press counts once.

use std::collections::{HashMap, VecDeque};

pub const XBOX: u8 = 0;
pub const PLAYSTATION: u8 = 1;
pub const OTHER: u8 = 2;

/// Buttons by where they are, named as on an Xbox controller: `a` is the lowest of the four (Cross).
const NAMES: [&str; 23] = [
    "a", "b", "x", "y", "lb", "rb", "lt", "rt", "back", "start", "ls", "rs", "up", "down", "left", "right",
    "guide", "touch", "mute", "p1", "p2", "p3", "p4",
];
const A: u8 = 0;
const B: u8 = 1;
const X: u8 = 2;
const Y: u8 = 3;
const LB: u8 = 4;
const RB: u8 = 5;
const LT: u8 = 6;
const RT: u8 = 7;
const BACK: u8 = 8;
const START: u8 = 9;
const LS: u8 = 10;
const RS: u8 = 11;
const UP: u8 = 12;
const DOWN: u8 = 13;
const LEFT: u8 = 14;
const RIGHT: u8 = 15;
const GUIDE: u8 = 16;
const TOUCH: u8 = 17;
const MUTE: u8 = 18;
const P1: u8 = 19;
/// Button 1 of a controller whose layout Katsudō doesn't know. 32 of them.
const NUMBERED: u8 = 32;

/// The button's name in the database.
pub fn name(button: u8) -> String {
    match NAMES.get(button as usize) {
        Some(n) => n.to_string(),
        None => format!("n{}", button.saturating_sub(NUMBERED) + 1),
    }
}

/// What is held down, a bit for each button.
type Held = u64;

fn bit(button: u8) -> Held {
    1u64.checked_shl(button as u32).unwrap_or(0)
}

/// The directions of a hat, 0 up and on clockwise; anything else is none.
fn hat(at: u32) -> Held {
    match at {
        0 => bit(UP),
        1 => bit(UP) | bit(RIGHT),
        2 => bit(RIGHT),
        3 => bit(RIGHT) | bit(DOWN),
        4 => bit(DOWN),
        5 => bit(DOWN) | bit(LEFT),
        6 => bit(LEFT),
        7 => bit(LEFT) | bit(UP),
        _ => 0,
    }
}

/// XInput's own bits, and the two triggers, which count as pressed from Microsoft's threshold on.
fn xbox(buttons: u16, lt: u8, rt: u8) -> Held {
    const MAP: [(u16, u8); 14] = [
        (0x0001, UP), (0x0002, DOWN), (0x0004, LEFT), (0x0008, RIGHT), (0x0010, START), (0x0020, BACK), (0x0040, LS),
        (0x0080, RS), (0x0100, LB), (0x0200, RB), (0x1000, A), (0x2000, B), (0x4000, X), (0x8000, Y),
    ];
    let mut held = MAP.iter().filter(|(b, _)| buttons & b != 0).fold(0, |h, (_, b)| h | bit(*b));
    for (value, b) in [(lt, LT), (rt, RT)] {
        if value > 30 {
            held |= bit(b);
        }
    }
    held
}

const SONY: u16 = 0x054c;
const DUALSENSE_EDGE: u16 = 0x0df2;
/// DualShock 4 (both), its wireless adapter, DualSense and DualSense Edge.
const PLAYSTATIONS: [u16; 5] = [0x05c4, 0x09cc, 0x0ba0, 0x0ce6, DUALSENSE_EDGE];

/// A PlayStation controller's own order: buttons 1 to 15.
const SONY_ORDER: [u8; 15] = [X, A, B, Y, LB, RB, LT, RT, BACK, START, LS, RS, GUIDE, TOUCH, MUTE];

/// The three bytes with every button, as they are in PlayStation controllers' long reports.
fn sony(b: [u8; 3], edge: bool) -> Held {
    let mut held = hat((b[0] & 15) as u32);
    let bits = (b[0] as u32 >> 4) | (b[1] as u32) << 4 | (b[2] as u32 & 7) << 12;
    for (i, button) in SONY_ORDER.iter().enumerate() {
        if bits & 1 << i != 0 {
            held |= bit(*button);
        }
    }
    if edge {
        held |= ((b[2] >> 4) as Held) << P1;
    }
    held
}

/// Over Bluetooth, once a game or Steam has asked for it, these controllers send a long report that their own
/// description calls "vendor defined", so Windows can't tell what is pressed. Where the buttons and the four stick
/// values are in it; None for any other report.
fn long_report(report: &[u8], edge: bool) -> Option<(Held, [u8; 4])> {
    // DualSense: 0x31, two bytes of its own, then as over USB. DualShock 4: 0x11 and three.
    let (sticks, buttons) = match report.first()? {
        0x31 => (2, 9),
        0x11 => (3, 7),
        _ => return None,
    };
    let b = report.get(buttons..buttons + 3)?;
    Some((sony([b[0], b[1], b[2]], edge), report.get(sticks..sticks + 4)?.try_into().ok()?))
}

/// What Windows makes of a report by the controller's own description: buttons by number, and the hat.
fn described(kind: u8, numbers: &[u16], at: Option<u32>) -> Held {
    let mut held = at.map_or(0, hat);
    for n in numbers {
        let button = match kind {
            PLAYSTATION => SONY_ORDER.get((*n as usize).wrapping_sub(1)).copied(),
            _ => (1..=32).contains(n).then(|| NUMBERED + *n as u8 - 1),
        };
        held |= button.map_or(0, bit);
    }
    held
}

/// Which presses are only repeats of another controller's.
#[derive(Default)]
struct Echoes {
    /// When, which controller, which button; taken once something has repeated it.
    recent: VecDeque<(u64, u64, u8, bool)>,
    /// Of each controller's last presses, which were repeats.
    past: HashMap<u64, VecDeque<bool>>,
}

/// A made-up controller follows the real one within a few milliseconds; two people pressing the same button don't, as a rule.
const ECHO_MS: u64 = 80;

impl Echoes {
    /// A controller that has mostly repeated another one is a made-up one: nothing of it counts, not even what was
    /// put on other buttons.
    fn made_up(&self, pad: u64) -> bool {
        self.past.get(&pad).is_some_and(|p| p.len() >= 6 && p.iter().filter(|r| **r).count() * 2 > p.len())
    }

    /// Whether this press counts.
    fn press(&mut self, now: u64, pad: u64, button: u8) -> bool {
        while self.recent.front().is_some_and(|(at, ..)| now.saturating_sub(*at) > ECHO_MS) {
            self.recent.pop_front();
        }
        // A controller with only numbers can't be compared by button.
        let same = |b: u8| b == button || b >= NUMBERED || button >= NUMBERED;
        let from = self.recent.iter().position(|(_, p, b, taken)| *p != pad && !taken && same(*b));
        let past = self.past.entry(pad).or_default();
        past.push_back(from.is_some());
        if past.len() > 20 {
            past.pop_front();
        }
        match from {
            Some(i) => {
                self.recent[i].3 = true;
                false
            }
            None if self.made_up(pad) => false,
            None => {
                self.recent.push_back((now, pad, button, false));
                true
            }
        }
    }
}

/// Every controller there is, and what it held last.
#[derive(Default)]
struct Pads {
    held: HashMap<u64, Held>,
    echoes: Echoes,
}

impl Pads {
    /// A controller's state. Gives the buttons that went down since the last one and count.
    fn now(&mut self, now: u64, pad: u64, held: Held) -> Vec<u8> {
        // What is held when it appears was pressed at some other time.
        let before = self.held.insert(pad, held).unwrap_or(held);
        let new = held & !before;
        (0..64).filter(|b| new & bit(*b) != 0).filter(|b| self.echoes.press(now, pad, *b)).collect()
    }

    fn gone(&mut self, pad: u64) {
        if self.held.remove(&pad).is_some() {
            // The next one in its place can be another one, and a made-up one may stand alone now.
            self.echoes = Echoes::default();
        }
    }
}

/// How far a stick has to be from the middle to count as being used: worn ones never rest there.
fn pushed(sticks: &[i32], full: i32) -> bool {
    sticks.iter().any(|v| v.abs() > full * 2 / 5)
}

#[cfg(windows)]
pub use imp::start;

#[cfg(windows)]
mod imp {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::core::w;
    use windows::Win32::Devices::HumanInterfaceDevice::{
        HidP_GetUsageValue, HidP_GetUsages, HidP_GetValueCaps, HidP_Input, HIDP_STATUS_SUCCESS, HIDP_VALUE_CAPS, PHIDP_PREPARSED_DATA,
    };
    use windows::Win32::Foundation::{HANDLE, HWND, WPARAM};
    use windows::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};
    use windows::Win32::UI::Input::{
        GetRawInputData, GetRawInputDeviceInfoW, RegisterRawInputDevices, HRAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RIDEV_DEVNOTIFY,
        RIDEV_INPUTSINK, RIDI_DEVICEINFO, RIDI_DEVICENAME, RIDI_PREPARSEDDATA, RID_DEVICE_INFO, RID_INPUT, RIM_TYPEHID,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, MsgWaitForMultipleObjects, PeekMessageW, HWND_MESSAGE, MSG, PM_REMOVE, QS_ALLINPUT, WINDOW_EX_STYLE,
        WINDOW_STYLE, WM_INPUT, WM_INPUT_DEVICE_CHANGE,
    };

    /// XInput has no way to say that something happened: it is asked this often, and only for controllers that are there.
    const ASK: Duration = Duration::from_millis(15);
    /// An empty place is asked rarely, because Windows looks through all devices for the answer.
    const LOOK: Duration = Duration::from_secs(5);

    const GENERIC: u16 = 1;
    const HAT: u16 = 0x39;
    const BUTTONS: u16 = 9;

    /// A controller that isn't an Xbox one, as it describes itself.
    struct Hid {
        kind: u8,
        edge: bool,
        about: Vec<u64>,
        /// The hat's lowest value.
        hat: Option<i32>,
    }

    /// The size first, then the thing itself.
    unsafe fn info(device: HANDLE, what: windows::Win32::UI::Input::RAW_INPUT_DEVICE_INFO_COMMAND, unit: usize) -> Option<(Vec<u64>, usize)> {
        let mut size = 0u32;
        GetRawInputDeviceInfoW(device, what, None, &mut size);
        let bytes = size as usize * unit;
        if bytes == 0 || bytes > 1 << 20 {
            return None;
        }
        let mut data = vec![0u64; bytes.div_ceil(8)];
        let got = GetRawInputDeviceInfoW(device, what, Some(data.as_mut_ptr().cast()), &mut size);
        (got != u32::MAX && got > 0).then_some((data, bytes))
    }

    unsafe fn meet(device: HANDLE) -> Option<Hid> {
        let (path, bytes) = info(device, RIDI_DEVICENAME, 2)?;
        let path = String::from_utf16_lossy(std::slice::from_raw_parts(path.as_ptr().cast::<u16>(), bytes / 2)).to_uppercase();
        // XInput reads these; here they would be there a second time.
        if path.contains("IG_") {
            return None;
        }
        let mut about = RID_DEVICE_INFO { cbSize: std::mem::size_of::<RID_DEVICE_INFO>() as u32, ..Default::default() };
        let mut size = about.cbSize;
        if GetRawInputDeviceInfoW(device, RIDI_DEVICEINFO, Some((&raw mut about).cast()), &mut size) == u32::MAX || about.dwType != RIM_TYPEHID {
            return None;
        }
        let (vendor, product) = (about.Anonymous.hid.dwVendorId as u16, about.Anonymous.hid.dwProductId as u16);
        let (about, _) = info(device, RIDI_PREPARSEDDATA, 1)?;
        let known = PHIDP_PREPARSED_DATA(about.as_ptr() as isize);
        let mut caps = vec![HIDP_VALUE_CAPS::default(); 64];
        let mut n = caps.len() as u16;
        let hat = if HidP_GetValueCaps(HidP_Input, caps.as_mut_ptr(), &mut n, known) == HIDP_STATUS_SUCCESS {
            caps[..n as usize].iter().find(|c| c.UsagePage == GENERIC && if c.IsRange.as_bool() {
                (c.Anonymous.Range.UsageMin..=c.Anonymous.Range.UsageMax).contains(&HAT)
            } else {
                c.Anonymous.NotRange.Usage == HAT
            }).map(|c| c.LogicalMin)
        } else {
            None
        };
        let kind = if vendor == SONY && PLAYSTATIONS.contains(&product) { PLAYSTATION } else { OTHER };
        Some(Hid { kind, edge: kind == PLAYSTATION && product == DUALSENSE_EDGE, about, hat })
    }

    impl Hid {
        /// What a report says is held, and whether a stick is being used. None if the report is about something else.
        unsafe fn read(&self, report: &mut [u8]) -> Option<(Held, bool)> {
            let used = |sticks: [u8; 4]| pushed(&sticks.map(|v| v as i32 - 128), 128);
            if self.kind == PLAYSTATION {
                if let Some((held, sticks)) = long_report(report, self.edge) {
                    return Some((held, used(sticks)));
                }
                if report.first() != Some(&1) {
                    return None;
                }
            }
            let known = PHIDP_PREPARSED_DATA(self.about.as_ptr() as isize);
            let (mut list, mut n) = ([0u16; 64], 64u32);
            // It fails for a report without buttons.
            if HidP_GetUsages(HidP_Input, BUTTONS, 0, list.as_mut_ptr(), &mut n, known, report) != HIDP_STATUS_SUCCESS {
                return None;
            }
            let at = self.hat.and_then(|least| {
                let mut value = 0u32;
                (HidP_GetUsageValue(HidP_Input, GENERIC, 0, HAT, &mut value, known, report) == HIDP_STATUS_SUCCESS).then(|| (value as i32 - least) as u32)
            });
            let sticks = if self.kind == PLAYSTATION { report.get(1..5).and_then(|s| s.try_into().ok()).is_some_and(used) } else { false };
            let mut held = described(self.kind, &list[..n as usize], at);
            // Its four more buttons aren't in its description. This is the long report by cable.
            if self.edge && report.len() == 64 {
                held |= ((report[10] >> 4) as Held) << P1;
            }
            Some((held, sticks))
        }
    }

    struct Reader {
        pads: Pads,
        /// None: known, and not one to read here.
        hids: HashMap<isize, Option<Hid>>,
        since: Instant,
        /// The message's data, kept for the next one. u64 for its alignment.
        data: Vec<u64>,
    }

    impl Reader {
        fn state(&mut self, pad: u64, kind: u8, held: Held, used: bool) {
            let new = self.pads.now(self.since.elapsed().as_millis() as u64, pad, held);
            crate::hooks::pad(kind, &new, held != 0 || used);
        }

        /// Everything XInput has. Returns whether any is there.
        unsafe fn ask(&mut self, places: impl Iterator<Item = u32>) -> [bool; 4] {
            let mut there = [false; 4];
            for i in places {
                let mut s = XINPUT_STATE::default();
                if XInputGetState(i, &mut s) != 0 {
                    self.pads.gone(i as u64);
                    continue;
                }
                there[i as usize] = true;
                let g = s.Gamepad;
                let used = pushed(&[g.sThumbLX as i32, g.sThumbLY as i32, g.sThumbRX as i32, g.sThumbRY as i32], 32767);
                self.state(i as u64, XBOX, xbox(g.wButtons.0, g.bLeftTrigger, g.bRightTrigger), used);
            }
            there
        }

        unsafe fn input(&mut self, message: HRAWINPUT) {
            const HEAD: usize = std::mem::size_of::<RAWINPUTHEADER>();
            let mut size = 0u32;
            GetRawInputData(message, RID_INPUT, None, &mut size, HEAD as u32);
            let bytes = size as usize;
            if !(HEAD + 8..1 << 16).contains(&bytes) {
                return;
            }
            self.data.resize(bytes.div_ceil(8), 0);
            if GetRawInputData(message, RID_INPUT, Some(self.data.as_mut_ptr().cast()), &mut size, HEAD as u32) as usize != bytes {
                return;
            }
            let head = *self.data.as_ptr().cast::<RAWINPUTHEADER>();
            if head.dwType != RIM_TYPEHID.0 {
                return;
            }
            let device = head.hDevice.0 as isize;
            let all = std::slice::from_raw_parts_mut(self.data.as_mut_ptr().cast::<u8>(), bytes);
            let word = |at: usize| u32::from_ne_bytes([all[at], all[at + 1], all[at + 2], all[at + 3]]) as usize;
            let one = word(HEAD);
            if one == 0 {
                return;
            }
            let mut found = Vec::new();
            {
                let Some(hid) = self.hids.entry(device).or_insert_with(|| meet(head.hDevice)) else { return };
                for report in all[HEAD + 8..].chunks_exact_mut(one) {
                    found.extend(hid.read(report).map(|(held, used)| (hid.kind, held, used)));
                }
            }
            for (kind, held, used) in found {
                self.state(own(device), kind, held, used);
            }
        }
    }

    /// Raw input's controllers beside XInput's 0 to 3.
    fn own(device: isize) -> u64 {
        device as u64 | 1 << 63
    }

    unsafe fn listen(window: HWND) -> bool {
        // Joysticks and gamepads, also while another program is in front.
        let of = |usage: u16| RAWINPUTDEVICE { usUsagePage: GENERIC, usUsage: usage, dwFlags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY, hwndTarget: window };
        RegisterRawInputDevices(&[of(4), of(5)], std::mem::size_of::<RAWINPUTDEVICE>() as u32).is_ok()
    }

    unsafe fn run() {
        // A window only messages know: raw input needs one.
        let window = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, None, None);
        if let Ok(window) = window {
            listen(window);
        }
        let mut r = Reader { pads: Pads::default(), hids: HashMap::new(), since: Instant::now(), data: Vec::new() };
        let mut there = r.ask(0..4);
        let (mut asked, mut looked) = (Instant::now(), Instant::now());
        loop {
            let any = there.iter().any(|t| *t);
            let wait = if any { ASK.saturating_sub(asked.elapsed()) } else { LOOK.saturating_sub(looked.elapsed()) };
            MsgWaitForMultipleObjects(None, false, wait.as_millis() as u32 + 1, QS_ALLINPUT);
            let mut msg = MSG::default();
            let mut changed = false;
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                match msg.message {
                    WM_INPUT => r.input(HRAWINPUT(msg.lParam.0 as _)),
                    WM_INPUT_DEVICE_CHANGE => {
                        // Come or gone: what was known about it no longer holds.
                        r.hids.remove(&msg.lParam.0);
                        if msg.wParam != WPARAM(1) {
                            r.pads.gone(own(msg.lParam.0));
                        }
                        changed = true;
                    }
                    _ => {}
                }
                DispatchMessageW(&msg);
            }
            if changed || looked.elapsed() >= LOOK {
                there = r.ask(0..4);
                (asked, looked) = (Instant::now(), Instant::now());
            } else if any && asked.elapsed() >= ASK {
                let now = r.ask((0..4).filter(|i| there[*i as usize]));
                (there, asked) = (now, Instant::now());
            }
        }
    }

    pub fn start() {
        let _ = std::thread::Builder::new().name("katsudo-pads".into()).spawn(|| unsafe { run() });
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Windows takes the request as it is made here, and asking XInput does no harm without a controller.
        #[test]
        fn windows_lets_us_listen() {
            unsafe {
                let window = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, None, None).unwrap();
                assert!(listen(window));
                let mut r = Reader { pads: Pads::default(), hids: HashMap::new(), since: Instant::now(), data: Vec::new() };
                r.ask(0..4);
                r.input(HRAWINPUT(std::ptr::null_mut()));
            }
        }
    }
}

#[cfg(not(windows))]
pub fn start() {}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(held: Held) -> String {
        (0..64).filter(|b| held & bit(*b) != 0).map(name).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn an_xbox_controller() {
        assert_eq!(names(xbox(0x1000, 0, 0)), "a");
        assert_eq!(names(xbox(0xffff, 255, 255)), "a b x y lb rb lt rt back start ls rs up down left right");
        assert_eq!(names(xbox(0, 30, 31)), "rt", "a trigger barely touched isn't a press");
    }

    /// Each button of a PlayStation controller, in every report it is in.
    #[test]
    fn a_playstation_controller_whichever_way_it_reports() {
        let each = [
            ([0x18, 0, 0], "x"), ([0x28, 0, 0], "a"), ([0x48, 0, 0], "b"), ([0x88, 0, 0], "y"),
            ([8, 1, 0], "lb"), ([8, 2, 0], "rb"), ([8, 4, 0], "lt"), ([8, 8, 0], "rt"), ([8, 0x10, 0], "back"), ([8, 0x20, 0], "start"),
            ([8, 0x40, 0], "ls"), ([8, 0x80, 0], "rs"), ([8, 0, 1], "guide"), ([8, 0, 2], "touch"), ([8, 0, 4], "mute"),
            ([0, 0, 0], "up"), ([1, 0, 0], "up right"), ([2, 0, 0], "right"), ([3, 0, 0], "down right"), ([4, 0, 0], "down"),
            ([5, 0, 0], "down left"), ([6, 0, 0], "left"), ([7, 0, 0], "up left"), ([8, 0, 0], ""), ([0x28, 1, 0], "a lb"),
        ];
        for (n, (bytes, want)) in each.iter().enumerate() {
            for (id, sticks, at, size) in [(0x31u8, 2, 9, 78), (0x11, 3, 7, 78)] {
                // Everything else in the report is noise.
                let mut report = vec![0xa5u8; size];
                report[0] = id;
                report[sticks..sticks + 4].copy_from_slice(&[128, 127, 0, 255]);
                report[at..at + 3].copy_from_slice(bytes);
                let (held, s) = long_report(&report, false).unwrap();
                assert_eq!((names(held).as_str(), s), (*want, [128, 127, 0, 255]), "report {id:#x}, {n}");
                for short in 0..at + 3 {
                    assert!(long_report(&report[..short], false).is_none(), "cut short at {short}");
                }
            }
            if n < 15 {
                assert_eq!(names(described(PLAYSTATION, &[n as u16 + 1], Some(8))), *want, "button {}", n + 1);
            }
        }
        // A DualSense Edge has four more; on others those bits mean something else.
        assert_eq!(names(sony([8, 0, 0xf0], true)), "p1 p2 p3 p4");
        assert_eq!(names(sony([8, 0, 0xf8], false)), "");
        assert!(long_report(&[1; 64], false).is_none(), "the short report describes itself");
    }

    #[test]
    fn any_other_controller_has_numbers() {
        assert_eq!(names(described(OTHER, &[1, 12, 32], Some(4))), "down n1 n12 n32");
        assert_eq!(names(described(OTHER, &[0, 33, 900], None)), "");
        assert_eq!(names(described(PLAYSTATION, &[0, 16], None)), "");
        assert!(name(bit(5).trailing_zeros() as u8) == "rb" && name(NUMBERED) == "n1");
    }

    #[test]
    fn a_press_counts_once_however_long_it_is_held() {
        let mut p = Pads::default();
        assert!(p.now(0, 1, bit(A)).is_empty(), "held as it was plugged in");
        assert!(p.now(10, 1, 0).is_empty());
        assert_eq!(p.now(20, 1, bit(A)), [A]);
        assert!(p.now(30, 1, bit(A)).is_empty());
        assert_eq!(p.now(40, 1, bit(A) | bit(B) | bit(UP)), [B, UP]);
        assert!(p.now(50, 1, 0).is_empty());
        assert_eq!(p.now(60, 1, bit(A)), [A]);
        p.gone(1);
        assert!(p.now(70, 1, bit(A)).is_empty(), "plugged in again");
    }

    /// Steam's made-up Xbox controller repeats a real one a few milliseconds later: one press, not two. Once that is
    /// known nothing of it counts, not even what Steam has put on another button.
    #[test]
    fn a_made_up_controller_counts_nothing() {
        let (real, fake) = (own_id(), 0u64);
        for late in [0, 4, 20, 60] {
            let mut p = Pads::default();
            p.now(0, real, 0);
            p.now(0, fake, 0);
            let mut n = 0;
            for i in 0..100u64 {
                let (t, b) = (1000 + i * 200, bit([A, X, RT, UP][i as usize % 4]));
                n += p.now(t, real, b).len();
                n += p.now(t + late, fake, b).len();
                p.now(t + 100, real, 0);
                p.now(t + 100 + late, fake, 0);
            }
            assert_eq!(n, 100, "{late} ms behind");
            p.now(30_000, real, bit(A));
            assert!(p.now(30_005, fake, bit(Y)).is_empty(), "put on another button");
            // The real one is unplugged: whatever is still there counts again.
            p.now(30_100, fake, 0);
            p.gone(real);
            assert_eq!(p.now(31_000, fake, bit(A)), [A]);
        }
        // One with only numbers, and its double with names.
        let mut p = Pads::default();
        p.now(0, real, 0);
        p.now(0, fake, 0);
        let mut n = 0;
        for i in 0..50u64 {
            n += p.now(1000 + i * 200, real, bit(NUMBERED + (i % 8) as u8)).len() + p.now(1006 + i * 200, fake, bit((i % 8) as u8)).len();
            p.now(1100 + i * 200, real, 0);
            p.now(1106 + i * 200, fake, 0);
        }
        assert_eq!(n, 50);
    }

    fn own_id() -> u64 {
        1 << 63 | 77
    }

    /// Two people, each on their own: all counts but the rare press of the same button at the very same moment.
    #[test]
    fn two_players_both_count() {
        let mut p = Pads::default();
        p.now(0, 0, 0);
        p.now(0, 1, 0);
        let (mut n, mut seed) = (0, 7u64);
        let mut random = |of: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) % of
        };
        let mut plan: Vec<(u64, u64, u8)> = Vec::new();
        for pad in 0..2 {
            let mut t = 1000;
            for _ in 0..500 {
                t += 120 + random(700);
                plan.push((t, pad, random(12) as u8));
            }
        }
        plan.sort();
        for (t, pad, b) in &plan {
            n += p.now(*t, *pad, bit(*b)).len();
            p.now(*t + 1, *pad, 0);
        }
        assert!(n > 970, "{n} of 1000");
    }

    #[test]
    fn a_worn_stick_is_not_somebody_playing() {
        assert!(!pushed(&[9000, -12_000, 0, 0], 32767));
        assert!(pushed(&[0, 0, -20_000, 0], 32767));
        assert!(!pushed(&[128 - 128, 127 - 128, 90 - 128, 170 - 128], 128));
        assert!(pushed(&[0, 127, 0, 0], 128));
    }
}
