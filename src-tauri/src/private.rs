//! Chrome, Brave and Opera give a private window the same title as a normal one. What they tell screen
//! readers differs: the part that fills the window is called "Page - Google Chrome (Incognito)" there. The
//! brackets come after the browser's own name, where no page can write, and only their being there counts, so
//! it works in every language. A guest window has them too, and is skipped as well: it keeps no traces either.

use std::collections::HashMap;
use std::sync::mpsc::{channel, sync_channel, Receiver, SyncSender};
use std::time::{Duration, Instant};

/// Browsers on Chromium that don't say it in the title. Edge does.
pub fn asks(key: &str) -> bool {
    matches!(key, "chrome.exe" | "brave.exe" | "opera.exe" | "vivaldi.exe" | "chromium.exe")
}

/// The window's title and the name its content gives itself: is it a private window? None if they don't match.
fn told(title: &str, name: &str) -> Option<bool> {
    // Some titles carry invisible marks for the direction of writing, or a space of no width.
    let clean = |s: &str| s.chars().filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')).collect::<String>().trim().to_string();
    let (title, name) = (clean(title), clean(name));
    // The browser's name, or the page's in an app window, which has no browser name.
    let last = [" - ", " – ", " — "].iter().filter_map(|s| title.rfind(s).map(|i| i + s.len())).max().unwrap_or(0);
    let browser = &title[last..];
    if browser.is_empty() {
        return None;
    }
    let rest = name[name.rfind(browser)? + browser.len()..].trim();
    Some(rest.starts_with(['(', '（']) && rest.ends_with([')', '）']))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Known {
    Private,
    Normal,
    /// No answer yet. `once`: it said private a moment ago. Asked again before that is believed for good, because an
    /// app window's page can change its title ("Chat" to "Chat (1)") between the two readings.
    Not { since: Instant, asked: Instant, once: bool },
}

/// How long a window that gives no answer is left out. After that it counts as normal, as every window did before.
const PATIENCE: Duration = Duration::from_secs(10);
const LATER: Duration = Duration::from_secs(30);

pub struct Windows {
    known: HashMap<(isize, u32), Known>,
    ask: SyncSender<isize>,
    answers: Receiver<(isize, Option<bool>)>,
    /// The window being asked right now. A browser that hangs holds up this question, never the tracker.
    asking: Option<isize>,
}

impl Windows {
    pub fn new() -> Self {
        Self::with(look)
    }

    /// `look` is made on the thread that uses it.
    fn with<L: FnMut(isize) -> Option<bool>>(make: impl FnOnce() -> L + Send + 'static) -> Self {
        let (ask, questions) = sync_channel::<isize>(1);
        let (answer, answers) = channel();
        let _ = std::thread::Builder::new().name("katsudo-private".into()).spawn(move || {
            let mut look = make();
            for window in questions {
                if answer.send((window, look(window))).is_err() {
                    break;
                }
            }
        });
        Windows { known: HashMap::new(), ask, answers, asking: None }
    }

    /// Leave this window out? A window is private or not for as long as it's open, so it's asked only until it has
    /// said so.
    pub fn skip(&mut self, window: isize, pid: u32) -> bool {
        let now = Instant::now();
        if self.known.len() > 500 {
            self.known.clear();
        }
        self.known.entry((window, pid)).or_insert(Known::Not { since: now, asked: now - LATER, once: false });
        while let Ok(a) = self.answers.try_recv() {
            self.take(a);
        }
        if let Some(Known::Not { since, asked, .. }) = self.known.get_mut(&(window, pid)) {
            let late = now.duration_since(*since) > PATIENCE;
            if self.asking.is_none() && (!late || now.duration_since(*asked) >= LATER) && self.ask.try_send(window).is_ok() {
                *asked = now;
                self.asking = Some(window);
                // Usually there within some milliseconds.
                if let Ok(a) = self.answers.recv_timeout(Duration::from_millis(250)) {
                    self.take(a);
                }
            }
        }
        match self.known[&(window, pid)] {
            Known::Private => true,
            Known::Normal => false,
            Known::Not { since, once, .. } => once || now.duration_since(since) <= PATIENCE,
        }
    }

    fn take(&mut self, (window, said): (isize, Option<bool>)) {
        self.asking = None;
        for (_, k) in self.known.iter_mut().filter(|(w, _)| w.0 == window) {
            if let Known::Not { once, .. } = k {
                match said {
                    Some(true) if *once => *k = Known::Private,
                    Some(true) => *once = true,
                    Some(false) => *k = Known::Normal,
                    None => {}
                }
            }
        }
    }
}

#[cfg(windows)]
fn look() -> impl FnMut(isize) -> Option<bool> {
    use windows::core::Interface;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::UI::Accessibility::{CUIAutomation8, IUIAutomation, IUIAutomation2};
    let mut windows_ui: Option<IUIAutomation> = None;
    move |window| unsafe {
        if windows_ui.is_none() {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let ui: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
            if let Ok(ui) = ui.cast::<IUIAutomation2>() {
                let _ = ui.SetConnectionTimeout(2000);
                let _ = ui.SetTransactionTimeout(2000);
            }
            windows_ui = Some(ui);
        }
        let ui = windows_ui.as_ref()?;
        let hwnd = HWND(window as _);
        let title = crate::win::title_of(hwnd);
        // Only the window and what it holds directly, never the page.
        let walk = ui.RawViewWalker().ok()?;
        let mut part = walk.GetFirstChildElement(&ui.ElementFromHandle(hwnd).ok()?).ok();
        for _ in 0..8 {
            let p = part?;
            if p.CurrentClassName().is_ok_and(|c| c.to_string().ends_with("RootView")) {
                let name = p.CurrentName().ok()?.to_string();
                // The page changed while it was read: ask again later.
                return if crate::win::title_of(hwnd) == title { told(&title, &name) } else { None };
            }
            part = walk.GetNextSiblingElement(&p).ok();
        }
        None
    }
}

#[cfg(not(windows))]
fn look() -> impl FnMut(isize) -> Option<bool> {
    |_| None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As read from the real browsers in December 2026, with made-up pages.
    #[test]
    fn what_the_browsers_say() {
        for (title, name) in [
            ("Secret garden - Google Chrome", "Secret garden - Google Chrome (Incognito)"),
            ("Secret garden - Google Chrome", "Secret garden - Google Chrome (anonym)"),
            ("Secret garden - Google Chrome", "Secret garden - Google Chrome（シークレット モード）"),
            ("\u{202a}Secret garden - Google Chrome\u{202c}", "Secret garden - Google Chrome (التصفح المتخفي)"),
            ("Secret garden - Google Chrome", "Secret garden - Audio playing - Google Chrome (Incognito)"),
            ("Secret garden – Brave", "Secret garden – Brave (Navigation privée)"),
            ("Secret garden - Opera", "Secret garden - Opera（プライベート）"),
            // An app window, and a guest.
            ("Secret garden", "Secret garden (Incognito)"),
            ("Garden notes - Google Chrome", "Garden notes - Google Chrome (Guest)"),
        ] {
            assert_eq!(told(title, name), Some(true), "{name}");
        }
        for (title, name) in [
            ("Garden notes - Google Chrome", "Garden notes - Google Chrome"),
            ("Garden notes - Google Chrome", "Garden notes - Google Chrome - Person 1"),
            ("Garden notes - Google Chrome", "Garden notes - Google Chrome - Sam (Work)"),
            ("Garden notes - Google Chrome", "Garden notes - Audio playing - Google Chrome"),
            ("Fake (Incognito) - Google Chrome", "Fake (Incognito) - Google Chrome"),
            ("Brave (Private) - Brave", "Brave (Private) - Brave"),
            ("Song (live)", "Song (live)"),
            ("\u{202a}Garden notes - Brave\u{202c}", "Garden notes - Brave"),
        ] {
            assert_eq!(told(title, name), Some(false), "{name}");
        }
        for (title, name) in [("", "Garden"), ("Garden - Opera", ""), ("Garden notes", "Something else")] {
            assert_eq!(told(title, name), None);
        }
    }

    #[test]
    fn a_window_is_asked_until_it_has_said_so() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        let mut w = Windows::with(|| |window: isize| {
            ASKED.fetch_add(1, SeqCst);
            match window { 1 => Some(true), 2 => Some(false), _ => None }
        });
        for _ in 0..5 {
            assert!(w.skip(1, 7));
        }
        assert_eq!((w.known[&(1, 7)], ASKED.load(SeqCst)), (Known::Private, 2));
        for _ in 0..5 {
            assert!(!w.skip(2, 7));
        }
        assert_eq!((w.known[&(2, 7)], ASKED.load(SeqCst)), (Known::Normal, 3));
        // No answer: left out at first, and normal in the end.
        assert!(w.skip(3, 7));
        let long_ago = Instant::now() - PATIENCE - Duration::from_secs(1);
        w.known.insert((3, 7), Known::Not { since: long_ago, asked: Instant::now(), once: false });
        assert!(!w.skip(3, 7));
    }

    #[test]
    fn one_wrong_reading_is_not_for_good() {
        let mut said = vec![Some(false), Some(true)];
        let mut w = Windows::with(move || move |_| said.pop().flatten());
        assert!(w.skip(1, 7));
        assert!(!w.skip(1, 7));
        assert_eq!(w.known[&(1, 7)], Known::Normal);
    }

    #[test]
    fn a_browser_that_hangs_holds_nothing_up() {
        let mut w = Windows::with(|| |_| { std::thread::sleep(Duration::from_secs(60)); None });
        let start = Instant::now();
        for _ in 0..20 {
            assert!(w.skip(1, 7));
        }
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}
