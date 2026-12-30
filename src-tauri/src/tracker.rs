//! The native tracker. A one-second loop that follows the foreground app and window,
//! notices idle time, and every few seconds writes closed segments and input counts.
//!
//! Open segments live in memory (and are shown live through `Control::live`); they are
//! cut every five minutes and at local midnight, so a crash loses at most a few minutes
//! and every stored segment belongs to exactly one local day.

use crate::db::{self, LANE_ACTIVITY, LANE_APP, LANE_DOC, NATIVE_SOURCE};
use crate::{hooks, keys, win};
use crate::words::tr;
use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TICK: Duration = Duration::from_secs(1);
const FLUSH_EVERY: i64 = 10;
const CUT_EVERY: i64 = 300;
/// One pixel at 96 DPI, in metres. Pointer travel is approximate by nature.
const METRES_PER_PX: f64 = 0.0254 / 96.0;

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct Seg {
    pub lane: i64,
    pub start: i64,
    pub end: i64,
    #[serde(rename = "ref")]
    pub ref_id: i64,
    pub app_id: Option<i64>,
}

#[derive(Clone, Default, Serialize)]
pub struct Live {
    /// What isn't in the database yet: open now, or closed since the last save. Take this before reading the database.
    pub open: Vec<Seg>,
    pub app_name: Option<String>,
    pub title: Option<String>,
    pub active: bool,
}

pub struct Control {
    /// Unix seconds until which tracking is paused; 0 = running, i64::MAX = until resumed.
    pub paused_until: AtomicI64,
    pub idle_threshold_secs: AtomicU64,
    pub track_titles: AtomicBool,
    pub skip_private: AtomicBool,
    /// Browsers the person chose never to record, by the name of their program. None unless chosen.
    pub never_record: Mutex<HashSet<String>>,
    pub track_input: AtomicBool,
    /// A call (microphone or camera in use) or a video keeps you present while you don't type.
    pub presence_aware: AtomicBool,
    pub live: Mutex<Live>,
    /// The tracker runs (it doesn't in demo mode).
    pub running: AtomicBool,
    /// Set to ask the tracker for a final flush; it sets `flushed` when done and stops.
    pub quit: AtomicBool,
    pub flushed: AtomicBool,
    /// Stops the running import. It is one transaction, so nothing of it stays.
    pub import_cancel: AtomicBool,
    /// Interrupts what an import is asking of the database right now.
    pub importing: Mutex<Option<rusqlite::InterruptHandle>>,
    /// Counts restores. The database under the tracker was replaced: ids it remembers are stale.
    pub restored: AtomicU64,
}

impl Control {
    pub fn from_settings(conn: &Connection) -> Self {
        let idle_min = db::get_setting(conn, "idle_minutes").and_then(|v| v.parse().ok()).unwrap_or(5u64);
        Control {
            paused_until: AtomicI64::new(0),
            idle_threshold_secs: AtomicU64::new(idle_min * 60),
            track_titles: AtomicBool::new(db::get_bool(conn, "track_titles", true)),
            skip_private: AtomicBool::new(skip_private(conn)),
            never_record: Mutex::new(never_record(conn)),
            track_input: AtomicBool::new(db::get_bool(conn, "track_input", true)),
            presence_aware: AtomicBool::new(db::get_bool(conn, "presence_aware", true)),
            live: Mutex::new(Live::default()),
            running: AtomicBool::new(false),
            quit: AtomicBool::new(false),
            flushed: AtomicBool::new(false),
            import_cancel: AtomicBool::new(false),
            importing: Mutex::new(None),
            restored: AtomicU64::new(0),
        }
    }

    pub fn is_paused(&self, now: i64) -> bool {
        self.paused_until.load(Ordering::Relaxed) > now
    }

    /// Has the tracker write everything it holds, and waits until it has. A write takes milliseconds, and the
    /// tracker looks once a second; Windows allows about five seconds at a shutdown.
    pub fn finish(&self) {
        self.quit.store(true, Ordering::SeqCst);
        for _ in 0..70 {
            if !self.running.load(Ordering::SeqCst) || self.flushed.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn stop_import(&self) {
        self.import_cancel.store(true, Ordering::SeqCst);
        if let Some(i) = &*self.importing.lock().unwrap_or_else(|e| e.into_inner()) {
            i.interrupt();
        }
    }
}

#[derive(Default)]
struct Pending {
    private_seconds: i64,
    segs: Vec<Seg>,
    counts: hooks::Counts,
    net: HashMap<(String, i64), (u64, u64)>,
    uptime: HashMap<(String, i64), i64>,
}

#[derive(Clone)]
struct App {
    id: i64,
    name: String,
    path: String,
}

#[derive(Default)]
struct State {
    activity: Option<Seg>,
    app: Option<Seg>,
    doc: Option<Seg>,
    /// `Control::restored` when the ids here were looked up.
    restored: u64,
    app_ids: HashMap<String, App>,
    /// Taken from `hooks::APP_IDS` for new ids, and not given them yet.
    exes: HashMap<String, i64>,
    title_ids: HashMap<String, i64>,
    pending: Pending,
    last_net: win::NetTotals,
    private_active: bool,
    skip_network_sample: bool,
}

pub fn skip_private(conn: &Connection) -> bool {
    db::get_setting(conn, "skip_private").as_deref() != Some("false")
}

pub fn private_total(conn: &Connection) -> i64 {
    conn.query_row("SELECT CAST(value AS INTEGER) FROM meta WHERE key='private_seconds'", [], |r| r.get::<_, i64>(0))
        .unwrap_or(0).max(0)
}

pub const BROWSERS: [(&str, &str); 14] = [
    ("chrome.exe", "Chrome"), ("msedge.exe", "Edge"), ("firefox.exe", "Firefox"), ("brave.exe", "Brave"),
    ("opera.exe", "Opera"), ("vivaldi.exe", "Vivaldi"), ("chromium.exe", "Chromium"), ("librewolf.exe", "LibreWolf"),
    ("waterfox.exe", "Waterfox"), ("floorp.exe", "Floorp"), ("zen.exe", "Zen"), ("tor.exe", "Tor"),
    ("duckduckgo.exe", "DuckDuckGo"), ("mullvadbrowser.exe", "Mullvad Browser"),
];

fn browser(key: &str) -> bool {
    BROWSERS.iter().any(|(k, _)| *k == key)
}

/// The list as it is saved, a JSON list of programs. Anything that isn't a browser Katsudō knows is refused: other
/// apps can't be hidden with this.
pub fn never_list(value: &str) -> anyhow::Result<HashSet<String>> {
    let list: HashSet<String> = serde_json::from_str(value)?;
    if !list.iter().all(|k| browser(k)) {
        anyhow::bail!(tr("Only browsers Katsudō knows can be left out."));
    }
    Ok(list)
}

pub fn never_record(conn: &Connection) -> HashSet<String> {
    db::get_setting(conn, "never_record").and_then(|v| never_list(&v).ok()).unwrap_or_default()
}

/// Browsers that are private all the time and say nothing about it in the title: Mullvad Browser, and Tor Browser,
/// which runs as `firefox.exe` but from its own `Tor Browser\Browser` folder. Renamed or moved elsewhere, Tor Browser
/// looks like Firefox and isn't caught.
fn always_private(exe_path: &str) -> bool {
    let path = exe_path.to_lowercase().replace('/', "\\");
    db::app_key_from_path(&path) == "mullvadbrowser.exe" || path.contains("\\tor browser\\browser\\")
}

fn private_caption(key: &str, title: &str) -> bool {
    if !browser(key) {
        return false;
    }
    // A browser caption can omit the mode or be cut short by GetWindowTextW.
    // If all 511 code units were used, the part with the mode may be missing.
    if title.trim().is_empty() || title.encode_utf16().count() >= 511 {
        return true;
    }
    let lower = title.to_lowercase();
    PRIVATE_WORDS.iter().any(|marker| lower.contains(marker)) || beside_the_name(&lower)
}

/// What browsers write in the title of a private window, in small letters. Firefox and its relatives say it in their
/// own language; the words are the ones in Firefox's own language files (`browser-main-private-window-title`).
/// A language that isn't there shows the English words.
const PRIVATE_WORDS: [&str; 88] = [
    "inprivate", "incognito", "private browsing", "private window", "(private)", "private mode",
    "navigation privée", "privates fenster", "privater modus", "navegación privada", "ventana privada",
    "navegação privada", "janela privativa", "navegação privativa", "navigazione privata", "navigazione anonima",
    "シークレット", "プライベート", "隐私浏览", "无痕", "私密瀏覽", "隱私瀏覽", "無痕", "시크릿", "사생활 보호 모드",
    "приватное окно", "приватный просмотр", "инкогнито", "inkognito", "incógnito",
    "tryb prywatny", "privénavigatie", "priveenavigaasje", "приватний перегляд", "прыватнае агляданне",
    "gizli gezinti", "məxfi səyahət", "privat surfning", "privat browsing", "privat nettlesing", "huliðsvafur",
    "yksityinen selaus", "privaatne veebilehitsemine", "privātā pārlūkošana", "anonymní prohlížení",
    "súkromné prehliadanie", "privát böngészés", "navigare privată", "поверително сърфиране",
    "приватно прегледање", "privatno pregledavanje", "privatno pregledanje", "zasebno brskanje",
    "ιδιωτική περιήγηση", "shfletim privat", "navegació privada", "navegacion privada", "nabigatze pribatua",
    "navigatzione privada", "navigazion privade", "navegaçion privâ", "navigation private", "modus privat",
    "priwatny modus", "pori preifat", "brabhsadh prìobhaideach", "merdeiñ prevez", "privata retumo",
    "kundaha ñemi", "tunigin tusligt", "жекелік шолу", "тамошобинии хусусии", "პირადი თვალიერება",
    "գաղտնի դիտարկում", "التصفح الخاص", "مرور ناشناس", "نجی براؤزنگ", "גלישה פרטית",
    "การเรียกดูแบบส่วนตัว", "duyệt web riêng tư", "meramban privat", "penjelajahan pribadi", "pelayaran peribadi",
    "ব্যক্তিগত ব্রাউজিং", "ਪ੍ਰਾਈਵੇਟ ਬਰਾਊਜ਼ਿੰਗ", "ఆంతరంగిక విహారణ", "පෞද්. පිරික්සුම", "ᱯᱨᱟᱭᱣᱮᱴ ᱵᱽᱨᱟᱣᱩᱡᱤᱝ",
];

/// Firefox and two of its relatives end a normal title with a dash and their name, and nothing else. A private window
/// has its words right beside the name, before or after it: "Page — Mozilla Firefox Private Browsing". So a wording
/// nobody listed is noticed too. Only names that are the whole name in the title are here.
fn beside_the_name(lower: &str) -> bool {
    // Invisible marks for the direction of writing.
    let clean: String = lower.chars().filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')).collect();
    ["mozilla firefox", "librewolf", "zen browser"].iter().any(|name| {
        clean.rfind(name).is_some_and(|at| {
            let (before, after) = (clean[..at].trim_end(), clean[at + name.len()..].trim());
            !after.is_empty() || !(before.is_empty() || before.ends_with(['-', '–', '—']))
        })
    })
}

/// The titles as Firefox's own language files put them together on Windows.
#[test]
fn firefox_says_private_in_its_own_language() {
    let name = "Mozilla Firefox";
    let private = [
        format!("{name} Private Browsing"), format!("{name} Privater Modus"), format!("{name} Navegación privada"),
        format!("Navegación Privada de {name}"), format!("Приватный просмотр {name}"), format!("{name} 隐私浏览"),
        format!("{name} 隱私瀏覽模式"), format!("{name} プライベートブラウジング"), format!("{name} 사생활 보호 모드"),
        format!("Navigation privée de {name}"), format!("{name} Navigazione anonima"), format!("{name} — navegação privativa"),
        format!("Navegação privada do {name}"), format!("{name} — tryb prywatny"), format!("{name}-privénavigatie"),
        format!("Приватний перегляд {name}"), format!("{name} Gizli Gezinti"), format!("{name} Privat surfning"),
        format!("Anonymní prohlížení {name}u"), format!("Anonymní prohlížení — {name}"), format!("{name} privát böngészés"),
        format!("{name} Privat browsing"), format!("{name} Privat nettlesing"), format!("{name} — Yksityinen selaus"),
        format!("Ιδιωτική περιήγηση {name}"), format!("{name} Navigare privată"), format!("{name} Поверително сърфиране"),
        format!("{name} التصفح الخاص"), format!("גלישה פרטית של {name}"), format!("{name} duyệt web riêng tư"),
        format!("Meramban Privat {name}"), format!("Súkromné prehliadanie {name}u"), format!("{name} (Navegació privada)"),
        format!("{name} privatno pregledavanje"), format!("{name}: Zasebno brskanje"), format!("{name} - приватно прегледање"),
        format!("การเรียกดูแบบส่วนตัวใน {name}"), format!("Тамошобинии хусусии «{name}»"),
    ];
    for end in &private {
        for title in [end.clone(), format!("Garden — {end}"), format!("Garden — Work — {end}")] {
            assert!(private_caption("firefox.exe", &title), "{title}");
            // By its words alone too, for the relatives whose name isn't known for sure.
            let other = title.replace(name, "Sample");
            for exe in ["firefox.exe", "librewolf.exe", "waterfox.exe", "floorp.exe", "zen.exe"] {
                assert!(private_caption(exe, &other), "{exe}: {other}");
            }
        }
    }
    // A wording nobody listed, beside the name.
    for title in ["Garden — Mozilla Firefox Sample words", "Garden — Sample words Mozilla Firefox", "Garden — LibreWolf Sample words", "Garden — Zen Browser Sample words"] {
        assert!(private_caption("firefox.exe", title), "{title}");
    }
    // Normal windows stay recorded, pages about a browser too.
    for title in ["Mozilla Firefox", "Garden — Mozilla Firefox", "Garden – Mozilla Firefox", "Garden - Mozilla Firefox", "Garden — Work — Mozilla Firefox",
        "Mozilla Firefox 150 is here — Mozilla Firefox", "\u{200f}Garden — Mozilla Firefox\u{200e}", "Garden — LibreWolf", "LibreWolf",
        "Garden — Zen Browser", "Garden — Waterfox", "Garden — Waterfox Classic", "Garden — Firefox Developer Edition", "Garden — Firefox Nightly", "Library"] {
        assert!(!private_caption("firefox.exe", title), "{title}");
    }
}

/// Chromium's own words for the title, which it tells screen readers.
#[test]
fn chrome_in_traditional_chinese() {
    assert!(private_caption("chrome.exe", "範例 - Google Chrome (無痕模式)"));
    assert!(!private_caption("chrome.exe", "範例 - Google Chrome"));
}

#[test]
fn only_browsers_and_marked_or_incomplete_captions() {
    for (exe, caption) in [
        ("msedge.exe", "Example – InPrivate"),
        ("chrome.exe", "Example - Google Chrome (INCOGNITO)"),
        ("firefox.exe", "Sample — Private Browsing"),
        ("brave.exe", "Example · Private Window"),
        ("firefox.exe", "Example (プライベートブラウジング)"),
        ("vivaldi.exe", "Sample - Privates Fenster"),
        ("librewolf.exe", "Sample — Navigation privée"),
        ("chromium.exe", ""),
        ("chrome.exe", "Beispiel - Google Chrome (Inkognito)"),
        ("chrome.exe", "Ejemplo - Google Chrome (Incógnito)"),
        ("firefox.exe", "Exemplo — Navegação privativa"),
    ] {
        assert!(private_caption(exe, caption));
    }
    assert!(private_caption("chrome.exe", &"x".repeat(511)));
    assert!(private_caption("chrome.exe", &"🔹".repeat(256)));
    assert!(!private_caption("chrome.exe", "Garden — Google Chrome"));
    assert!(!private_caption("editor.exe", "Notes about private browsing"));
    assert!(!private_caption("studio.exe", ""));
}

#[test]
fn always_private_browsers_by_where_they_live() {
    assert!(always_private(r"C:\Users\Sample\Desktop\Tor Browser\Browser\firefox.exe"));
    assert!(always_private("D:/Tools/tor browser/Browser/firefox.exe"));
    assert!(always_private(r"C:\Program Files\Mullvad Browser\Browser\mullvadbrowser.exe"));
    assert!(!always_private(r"C:\Program Files\Mozilla Firefox\firefox.exe"));
    assert!(!always_private(r"C:\Tools\Editor\editor.exe"));
    let tor = win::Foreground { exe_path: r"C:\Tor Browser\Browser\firefox.exe".into(), title: "Search — Tor Browser".into(), window: (0, 0) };
    assert!(skip_window(true, Some(&tor)));
    assert!(!skip_window(false, Some(&tor)));
}

/// What is recorded and what is skipped is the same whatever language Katsudō itself speaks.
#[test]
fn the_language_changes_nothing_about_what_is_recorded() {
    use crate::words::Lang;
    let windows = [
        (r"C:\Made up\firefox.exe", "Sample — Private Browsing", true),
        (r"C:\Made up\firefox.exe", "Beispiel — Privater Modus", true),
        (r"C:\Made up\chrome.exe", "Ejemplo - Google Chrome (Incógnito)", true),
        (r"C:\Made up\firefox.exe", "Пример — Приватное окно", true),
        (r"C:\Made up\msedge.exe", "示例 - 隐私浏览", true),
        (r"C:\Made up\chrome.exe", "例 - Google Chrome (シークレット)", true),
        (r"C:\Made up\chrome.exe", "예 - Google Chrome (시크릿)", true),
        (r"C:\Tor Browser\Browser\firefox.exe", "Search — Tor Browser", true),
        (r"C:\Made up\firefox.exe", "Пример — Приватный просмотр Mozilla Firefox", true),
        (r"C:\Made up\firefox.exe", "예 — Mozilla Firefox 사생활 보호 모드", true),
        (r"C:\Made up\firefox.exe", "範例 — Mozilla Firefox 隱私瀏覽模式", true),
        (r"C:\Made up\chrome.exe", "範例 - Google Chrome (無痕模式)", true),
        (r"C:\Made up\firefox.exe", "Garden — Mozilla Firefox", false),
        (r"C:\Made up\firefox.exe", "Garden — Firefox", false),
        (r"C:\Made up\editor.exe", "Notes about private browsing", false),
    ];
    for l in Lang::ALL {
        crate::words::set(l);
        for (exe, title, private) in windows {
            let fg = win::Foreground { exe_path: exe.into(), title: title.into(), window: (0, 0) };
            assert_eq!(skip_window(true, Some(&fg)), private, "{l:?}: {title}");
            assert!(!skip_window(false, Some(&fg)) && never(&HashSet::from(["firefox.exe".into()]), Some(&fg)) == exe.ends_with("firefox.exe"));
        }
        // Every browser Katsudō knows, with a marked window, one without a title, and a plain one.
        for (exe, name) in BROWSERS {
            for (title, private) in [("Sample (InPrivate)", true), ("Beispiel (Inkognito)", true), ("", true), ("Garden", exe == "mullvadbrowser.exe")] {
                let fg = win::Foreground { exe_path: format!(r"C:\Made up\{exe}"), title: title.into(), window: (0, 0) };
                assert_eq!(skip_window(true, Some(&fg)), private, "{l:?}: {name}: {title}");
            }
            assert!(never_list(&format!(r#"["{exe}"]"#)).unwrap().contains(exe));
        }
        assert!(never_list(r#"["editor.exe"]"#).is_err());
    }
}

fn skip_window(enabled: bool, fg: Option<&win::Foreground>) -> bool {
    enabled && fg.is_some_and(|f| always_private(&f.exe_path) || private_caption(&db::app_key_from_path(&f.exe_path), &f.title))
}

/// A browser that is never recorded: treated as a private window, whatever its title says, but no time is kept either.
fn never(list: &HashSet<String>, fg: Option<&win::Foreground>) -> bool {
    !list.is_empty() && fg.is_some_and(|f| list.contains(&db::app_key_from_path(&f.exe_path)))
}

impl State {
    // Charge only the elapsed time since the last active private sample.
    // No timestamps, app ids, places or captions go into this counter.
    fn private_tick(&mut self, now: i64, gap: i64, private: bool, active: bool) {
        if self.private_active && (1..=5).contains(&gap) {
            self.pending.private_seconds += gap;
        }
        if private {
            self.close_all(now);
            self.skip_network_sample = true;
        }
        self.private_active = private && active;
    }

    fn close(&mut self, which: i64, at: i64) {
        let slot = match which {
            LANE_ACTIVITY => &mut self.activity,
            LANE_APP => &mut self.app,
            _ => &mut self.doc,
        };
        if let Some(mut s) = slot.take() {
            s.end = at.max(s.start);
            push_split(&mut self.pending.segs, s);
        }
    }

    fn close_all(&mut self, at: i64) {
        for lane in [LANE_ACTIVITY, LANE_APP, LANE_DOC] {
            self.close(lane, at);
        }
    }

    /// Keep `lane` open on `ref_id`, closing whatever else was open there.
    fn ensure(&mut self, lane: i64, ref_id: i64, app_id: Option<i64>, at: i64) {
        let current = match lane {
            LANE_ACTIVITY => self.activity,
            LANE_APP => self.app,
            _ => self.doc,
        };
        if matches!(current, Some(s) if s.ref_id == ref_id && s.app_id == app_id) {
            return;
        }
        self.close(lane, at);
        let seg = Some(Seg { lane, start: at, end: at, ref_id, app_id });
        match lane {
            LANE_ACTIVITY => self.activity = seg,
            LANE_APP => self.app = seg,
            _ => self.doc = seg,
        }
    }

    /// Everything not in the database yet, the open segments included.
    fn unsaved(&self) -> impl Iterator<Item = &Seg> {
        self.pending.segs.iter().chain(&self.activity).chain(&self.app).chain(&self.doc)
    }

    /// The same for the page, as of `now`. Without what was closed a moment ago today's numbers fell by up to five
    /// minutes until the next save. Whoever reads the database after this may find a part of it there already:
    /// `queries::rows` counts that once.
    fn live(&self, now: i64) -> Vec<Seg> {
        let open = [self.activity, self.app, self.doc].into_iter().flatten().map(|s| Seg { end: now, ..s });
        self.pending.segs.iter().copied().chain(open).collect()
    }

    /// After a backup was restored, apps and titles have other ids: give what isn't saved yet the ids of
    /// the database as it is now, so it isn't lost or counted for another app. If that fails nothing has
    /// changed, and it can be tried again. Call it with the database locked: a restore counts up
    /// `restored` before it lets go.
    fn renumber(&mut self, conn: &Connection, control: &Control) -> anyhow::Result<()> {
        let restored = control.restored.load(Ordering::SeqCst);
        if restored == self.restored {
            return Ok(());
        }
        // Input up to here was counted for the old ids. From here on it has none, until the next look at
        // what is in front. In this order, so nothing with an old id comes in after `take`.
        hooks::CURRENT_APP.store(0, Ordering::SeqCst);
        let exes = hooks::APP_IDS.lock().ok().and_then(|mut ids| ids.take()).unwrap_or_default();
        self.exes.extend(exes);
        self.pending.counts.merge(hooks::take());

        let apps: HashSet<i64> = self.unsaved().filter_map(|s| if s.lane == LANE_APP { Some(s.ref_id) } else { s.app_id })
            .chain(self.pending.counts.per_app.keys().copied())
            .chain(self.pending.counts.per_app_key.keys().map(|(app, _)| *app))
            .chain(self.pending.counts.per_pad.keys().map(|(app, ..)| *app))
            .collect();
        // The snapshot's own settings count from here on, titles included.
        let keep_titles = control.track_titles.load(Ordering::Relaxed);
        let titles: HashSet<i64> = self.unsaved().filter(|s| keep_titles && s.lane == LANE_DOC).map(|s| s.ref_id).collect();

        let (mut app_ids, mut title_ids) = (HashMap::new(), HashMap::new());
        let (mut new_app, mut new_title) = (HashMap::new(), HashMap::new());
        let tx = conn.unchecked_transaction()?;
        for (key, app) in self.app_ids.iter().filter(|(_, app)| apps.contains(&app.id)) {
            let now = store_app(&tx, key, &app.name, &app.path)?;
            new_app.insert(app.id, now.id);
            app_ids.insert(key.clone(), now);
        }
        for (text, id) in self.title_ids.iter().filter(|(_, id)| titles.contains(id)) {
            let now = db::upsert_title(&tx, text)?;
            new_title.insert(*id, now);
            title_ids.insert(text.clone(), now);
        }
        tx.commit()?;

        let moved = |s: Seg| {
            let ref_id = match s.lane {
                LANE_APP => *new_app.get(&s.ref_id)?,
                LANE_DOC => *new_title.get(&s.ref_id)?,
                _ => s.ref_id,
            };
            Some(Seg { ref_id, app_id: s.app_id.and_then(|a| new_app.get(&a).copied()), ..s })
        };
        let app_now = |id: i64| new_app.get(&id).copied().unwrap_or(0);
        self.pending.segs = std::mem::take(&mut self.pending.segs).into_iter().filter_map(moved).collect();
        for slot in [&mut self.activity, &mut self.app, &mut self.doc] {
            *slot = slot.take().and_then(moved);
        }
        self.pending.counts.rename_apps(app_now);
        if let Ok(mut ids) = hooks::APP_IDS.lock() {
            let exes = std::mem::take(&mut self.exes).into_iter().map(|(exe, id)| (exe, app_now(id))).filter(|(_, id)| *id != 0);
            ids.get_or_insert_default().extend(exes);
        }
        (self.app_ids, self.title_ids, self.restored) = (app_ids, title_ids, restored);
        Ok(())
    }

    /// Store what is open so far and carry on from `at`. While you may be on your way to
    /// being away, `at` is the last input rather than now: if the away threshold is reached,
    /// the time since then still gets taken back, as it would have been without the cut.
    fn cut_long(&mut self, now: i64, at: i64) {
        let today_start = db::day_bounds(&db::today()).map(|b| b.0).unwrap_or(0);
        for slot in [&mut self.activity, &mut self.app, &mut self.doc] {
            if let Some(s) = slot {
                if (now - s.start >= CUT_EVERY || s.start < today_start) && at > s.start {
                    let mut closed = *s;
                    closed.end = at;
                    push_split(&mut self.pending.segs, closed);
                    s.start = at;
                }
            }
        }
    }
}

/// Bytes received and sent since `last`, which is brought up to date. Each interface is compared
/// with itself, so one that goes away for a while and comes back isn't counted twice. One never
/// seen before starts from here; one whose counter went back started over.
fn net_since(last: &mut win::NetTotals, now: win::NetTotals) -> (u64, u64) {
    let more = |now: u64, before: u64| if now >= before { now - before } else { now };
    let (mut down, mut up) = (0, 0);
    for (id, (d, u)) in now {
        if let Some((d0, u0)) = last.insert(id, (d, u)) {
            down += more(d, d0);
            up += more(u, u0);
        }
    }
    (down, up)
}

/// Push a closed segment, split at local midnights; drop zero-length pieces.
pub fn push_split(out: &mut Vec<Seg>, seg: Seg) {
    let mut s = seg;
    while s.end > s.start {
        let day_end = db::next_local_midnight(s.start);
        if s.end <= day_end {
            out.push(s);
            break;
        }
        out.push(Seg { end: day_end, ..s });
        s.start = day_end;
    }
}

pub fn start(write: Arc<Mutex<Connection>>, control: Arc<Control>) {
    let st = State { restored: control.restored.load(Ordering::SeqCst), last_net: win::net_totals().unwrap_or_default(), ..State::default() };
    start_with(st, write, control, win::foreground);
}

/// `front` says which window is in front.
fn start_with(st: State, write: Arc<Mutex<Connection>>, control: Arc<Control>, front: fn() -> Option<win::Foreground>) {
    control.running.store(true, Ordering::SeqCst);
    std::thread::Builder::new()
        .name("katsudo-tracker".into())
        .spawn(move || run(st, write, control, front))
        .expect("spawn tracker");
}

/// A paused tracker, so nothing of this PC gets in, that holds a made-up stretch of 200 seconds and 7 keys.
#[cfg(test)]
pub fn start_with_a_sample(write: Arc<Mutex<Connection>>, control: Arc<Control>) {
    control.paused_until.store(i64::MAX, Ordering::SeqCst);
    let app = store_app(&write.lock().unwrap(), "sample.exe", "Sample", "sample.exe").unwrap().id;
    let now = db::now_secs();
    let mut st = State::default();
    st.pending.segs = vec![Seg { lane: LANE_APP, start: now - 300, end: now - 100, ref_id: app, app_id: None }];
    st.pending.counts.per_app.insert(app, hooks::AppCounts { keys: 7, ..Default::default() });
    start_with(st, write, control, win::foreground);
}

fn run(mut st: State, write: Arc<Mutex<Connection>>, control: Arc<Control>, front: fn() -> Option<win::Foreground>) {
    let mut last_tick = db::now_secs();
    let mut last_flush = last_tick;
    // Since when saving has failed, if it does.
    let mut failing = None;
    // Calls and videos: last checked, the answer, and the last moment one kept you present.
    let (mut presence_checked, mut presence, mut present_until) = (0i64, false, 0i64);

    let mut watch = hooks::Watch::default();
    let mut browsers = crate::private::Windows::new();
    let mut listed = false;
    loop {
        std::thread::sleep(TICK);
        let now = db::now_secs();
        let gap = now - last_tick;
        last_tick = now;

        // A backup was restored: app and title ids mean something else now. If this can't be done yet,
        // nothing is looked up or saved until it is.
        if control.restored.load(Ordering::SeqCst) != st.restored {
            if let Ok(conn) = write.lock() {
                let _ = st.renumber(&conn, &control);
            }
        }

        let paused = control.is_paused(now);
        if !paused && control.paused_until.load(Ordering::Relaxed) != 0 {
            control.paused_until.store(0, Ordering::Relaxed);
        }
        let skip = control.skip_private.load(Ordering::SeqCst);
        let never_list = control.never_record.lock().map(|l| l.clone()).unwrap_or_else(|e| e.into_inner().clone());
        let look = skip || !never_list.is_empty();
        let fg = if !paused && look { front() } else { None };
        let was_listed = std::mem::replace(&mut listed, never(&never_list, fg.as_ref()));
        let private = listed || skip_window(skip, fg.as_ref())
            || skip && fg.as_ref().is_some_and(|f| crate::private::asks(&db::app_key_from_path(&f.exe_path)) && browsers.skip(f.window.0, f.window.1));
        let count = !paused && !private && control.track_input.load(Ordering::Relaxed);
        if !count {
            hooks::ENABLED.store(false, Ordering::SeqCst);
            hooks::CURRENT_APP.store(0, Ordering::SeqCst);
        }

        // Windows quietly drops a hook that once answered too slowly: set them again.
        if win::last_input().is_some_and(|at| watch.tick(at, hooks::SEEN_KEYS.load(Ordering::Relaxed), hooks::SEEN_MOUSE.load(Ordering::Relaxed))) {
            hooks::renew();
        }

        // A long gap means the machine slept: end everything where the gap began.
        if gap > 30 {
            st.close_all(now - gap + 1);
        } else if gap < 0 {
            // The clock was set back: end everything at the last moment known, and start from now.
            st.close_all(now - gap);
            (last_flush, presence_checked, present_until) = (last_flush.min(now), 0, present_until.min(now));
        }

        let mut app_name = None;
        let mut title_text = None;
        let mut active = false;
        let mut game = 0i64;
        // Windows doesn't count a controller as input, Katsudō does.
        let idle = if paused { 0 } else { win::idle_secs().min(hooks::pad_idle_secs()) };
        let threshold = control.idle_threshold_secs.load(Ordering::Relaxed);
        let was_private = st.private_active;
        st.private_tick(now, gap, private, idle < threshold && !listed);
        if paused || private {
            st.close_all(now);
            st.skip_network_sample = true;
            presence = false;
            presence_checked = 0;
            present_until = now;
        } else {
            // Past the away threshold, a call or a video still counts as being here. Only
            // checked then, every few seconds.
            if idle >= threshold && control.presence_aware.load(Ordering::Relaxed) {
                if now - presence_checked >= 5 {
                    presence_checked = now;
                    presence = win::mic_or_camera_in_use() || win::display_kept_on();
                }
                if presence {
                    present_until = now;
                }
            } else {
                presence = false;
            }
            active = idle < threshold || presence;
            if active {
                st.ensure(LANE_ACTIVITY, 1, None, now);
                match if look { fg } else { front() } {
                    Some(fg) => {
                        let key = db::app_key_from_path(&fg.exe_path);
                        if let Some((app_id, name)) = resolve_app(&write, &control, &mut st, &key, &fg.exe_path) {
                            hooks::CURRENT_APP.store(app_id, Ordering::Relaxed);
                            if crate::counter::linked() {
                                if let Ok(mut ids) = hooks::APP_IDS.lock() {
                                    ids.get_or_insert_default().insert(fg.exe_path.clone(), app_id);
                                }
                            }
                            if crate::rhythm::is_game(&key) {
                                game = app_id;
                            }
                            st.ensure(LANE_APP, app_id, None, now);
                            app_name = Some(name);
                            let title = fg.title.trim().to_string();
                            if control.track_titles.load(Ordering::Relaxed) && !title.is_empty() {
                                match resolve_title(&write, &control, &mut st, &title) {
                                    Some(tid) => st.ensure(LANE_DOC, tid, Some(app_id), now),
                                    // Couldn't be looked up: don't credit this time to the last title.
                                    None => st.close(LANE_DOC, now),
                                }
                                title_text = Some(title);
                            } else {
                                st.close(LANE_DOC, now);
                            }
                        } else {
                            // The app couldn't be looked up: don't credit this time or input to the last one.
                            hooks::CURRENT_APP.store(0, Ordering::Relaxed);
                            st.close(LANE_APP, now);
                            st.close(LANE_DOC, now);
                        }
                    }
                    None => {
                        hooks::CURRENT_APP.store(0, Ordering::Relaxed);
                        st.close(LANE_APP, now);
                        st.close(LANE_DOC, now);
                    }
                }
            } else {
                // Idle: the away period began when input stopped, or when the call or video ended.
                let away_from = (now - idle as i64).max(present_until).max(st.activity.map(|s| s.start).unwrap_or(0));
                if matches!(st.activity, Some(s) if s.ref_id == 1) {
                    st.close(LANE_APP, away_from);
                    st.close(LANE_DOC, away_from);
                    st.ensure(LANE_ACTIVITY, 0, None, away_from);
                } else {
                    st.ensure(LANE_ACTIVITY, 0, None, now);
                }
            }
            // Active on input alone: cut where input stopped. Kept present by a call or a video,
            // or already away: cut now.
            let cut_at = if active && idle < threshold { now - idle as i64 } else { now };
            st.cut_long(now, cut_at);
            let (day, hour) = db::local_day_hour(now);
            if !was_private && !was_listed {
                *st.pending.uptime.entry((day, hour)).or_default() += gap.clamp(0, 5) * 1000;
            }
        }

        crate::rhythm::IN_GAME.store(game, Ordering::Relaxed);
        if count && !hooks::ENABLED.load(Ordering::SeqCst) {
            // Drain any last delayed input with counting still disabled.
            crate::counter::pump();
            hooks::reset_mouse_origin();
            hooks::ENABLED.store(true, Ordering::SeqCst);
        }
        if let Ok(mut live) = control.live.lock() {
            live.open = st.live(now);
            live.app_name = app_name;
            live.title = title_text;
            live.active = active;
        }

        // On quit, close everything and write it all before the process ends.
        let quitting = control.quit.load(Ordering::SeqCst);
        if quitting {
            st.close_all(now);
        }
        if quitting || now - last_flush >= FLUSH_EVERY {
            last_flush = now;
            st.pending.counts.merge(hooks::take());
            if let Some(totals) = win::net_totals() {
                if st.skip_network_sample {
                    // A delta spanning a hidden window cannot safely be split.
                    st.last_net = totals;
                    st.skip_network_sample = paused || private;
                } else {
                    let (down, up) = net_since(&mut st.last_net, totals);
                    let e = st.pending.net.entry(db::local_day_hour(now)).or_default();
                    e.0 += down;
                    e.1 += up;
                }
            }
            if quitting {
                if let Err(e) = save_last(&write, &control, &mut st, now) {
                    crate::trouble::unsaved(&e);
                }
                control.flushed.store(true, Ordering::SeqCst);
                return;
            }
            if let Ok(conn) = write.try_lock() {
                match save(&conn, &control, &mut st, now) {
                    Ok(()) => failing = None,
                    // Kept, and tried again. An import holds the database for a while, which is no problem.
                    Err(e) => {
                        let since = *failing.get_or_insert(now);
                        if now - since >= 300 {
                            crate::trouble::unsaved(&e);
                        }
                    }
                }
            }
        }
    }
}

/// Writes what isn't saved yet. If that fails it is kept, for the next try.
fn save(conn: &Connection, control: &Control, st: &mut State, now: i64) -> anyhow::Result<()> {
    // Seqlock: readers of "database + unflushed" retry while this is odd.
    hooks::FLUSH_SEQ.fetch_add(1, Ordering::SeqCst);
    let done = st.renumber(conn, control).and_then(|_| flush(conn, &st.pending, now));
    if !control.is_paused(now) {
        let _ = crate::uptime::still_on(conn, now);
    }
    if done.is_ok() {
        let (k, c) = st.pending.counts.per_app.values().fold((0, 0), |(k, c), a| (k + a.keys, c + a.clicks));
        hooks::UNFLUSHED_KEYS.fetch_sub(k as i64, Ordering::SeqCst);
        hooks::UNFLUSHED_CLICKS.fetch_sub(c as i64, Ordering::SeqCst);
        st.pending = Pending::default();
    }
    hooks::FLUSH_SEQ.fetch_add(1, Ordering::SeqCst);
    done
}

/// How long the last save tries. With the second the tracker may need to notice, less than `Control::finish` waits.
const LAST_TRIES: Duration = Duration::from_millis(2300);

/// The last save before Katsudō ends. An import or a sync holds the database, for minutes sometimes, and all it held
/// back until now would be lost: it is stopped, which undoes it as a whole, and the save tried again until it's in.
fn save_last(write: &Mutex<Connection>, control: &Control, st: &mut State, now: i64) -> anyhow::Result<()> {
    let until = std::time::Instant::now() + LAST_TRIES;
    loop {
        control.stop_import();
        let done = save(&write.lock().unwrap_or_else(|e| e.into_inner()), control, st, now);
        if done.is_ok() || std::time::Instant::now() >= until {
            return done;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn resolve_app(write: &Mutex<Connection>, control: &Control, st: &mut State, key: &str, path: &str) -> Option<(i64, String)> {
    if let Some(app) = st.app_ids.get(key) {
        return Some((app.id, app.name.clone()));
    }
    let conn = write.lock().ok()?;
    // A backup was restored just now: this id wouldn't go with the ones remembered here.
    if control.restored.load(Ordering::SeqCst) != st.restored {
        return None;
    }
    let name = win::app_display_name(path).unwrap_or_else(|| {
        let stem = key.trim_end_matches(".exe");
        let mut c = stem.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    });
    let app = store_app(&conn, key, &name, path).ok()?;
    st.app_ids.insert(key.to_string(), app.clone());
    Some((app.id, app.name))
}

/// The app as the database has it, added if it isn't there. It may have another name there.
fn store_app(conn: &Connection, key: &str, name: &str, path: &str) -> anyhow::Result<App> {
    let id = db::upsert_app(conn, key, name, Some(path))?;
    let name = conn.query_row("SELECT name FROM app WHERE id = ?1", [id], |r| r.get(0))?;
    Ok(App { id, name, path: path.to_string() })
}

fn resolve_title(write: &Mutex<Connection>, control: &Control, st: &mut State, title: &str) -> Option<i64> {
    if let Some(id) = st.title_ids.get(title) {
        return Some(*id);
    }
    let conn = write.lock().ok()?;
    if control.restored.load(Ordering::SeqCst) != st.restored {
        return None;
    }
    let id = db::upsert_title(&conn, title).ok()?;
    if st.title_ids.len() > 5000 {
        // Those of time that isn't saved yet are still needed if a backup is restored.
        let unsaved: HashSet<i64> = st.unsaved().filter(|s| s.lane == LANE_DOC).map(|s| s.ref_id).collect();
        st.title_ids.retain(|_, id| unsaved.contains(id));
    }
    st.title_ids.insert(title.to_string(), id);
    Some(id)
}

fn flush(conn: &Connection, p: &Pending, now: i64) -> anyhow::Result<()> {
    let tx = conn.unchecked_transaction()?;
    if p.private_seconds > 0 {
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('private_seconds', ?1)
             ON CONFLICT(key) DO UPDATE SET value=CAST(MAX(0, CAST(meta.value AS INTEGER)) + CAST(excluded.value AS INTEGER) AS TEXT)",
            [p.private_seconds.to_string()],
        )?;
    }
    {
        let mut seg = tx.prepare_cached(
            "INSERT INTO segment (lane, start, end, ref, app_id, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?;
        for s in &p.segs {
            seg.execute(params![s.lane, s.start, s.end, s.ref_id, s.app_id, NATIVE_SOURCE])?;
        }
        let (day, hour) = db::local_day_hour(now);
        let mut input = tx.prepare_cached(
            "INSERT INTO input_hour (day, hour, source, app_id, keys, clicks, scrolls, distance_m)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (day, hour, source, app_id) DO UPDATE SET
               keys = keys + excluded.keys, clicks = clicks + excluded.clicks,
               scrolls = scrolls + excluded.scrolls, distance_m = distance_m + excluded.distance_m",
        )?;
        for (app, c) in &p.counts.per_app {
            input.execute(params![
                day,
                hour,
                NATIVE_SOURCE,
                app,
                c.keys as i64,
                c.clicks as i64,
                c.scrolls as i64,
                c.distance_px * METRES_PER_PX
            ])?;
        }
        let mut key = tx.prepare_cached(
            "INSERT INTO key_day (day, source, key, count) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (day, source, key) DO UPDATE SET count = count + excluded.count",
        )?;
        for (vk, n) in &p.counts.per_key {
            key.execute(params![day, NATIVE_SOURCE, keys::from_vk(*vk), *n as i64])?;
        }
        let mut app_key = tx.prepare_cached(
            "INSERT INTO key_app_day (day, app_id, key, count) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (day, app_id, key) DO UPDATE SET count = count + excluded.count",
        )?;
        for ((app, vk), n) in &p.counts.per_app_key {
            let name = keys::from_vk(*vk);
            if *app != 0 && !name.is_empty() {
                app_key.execute(params![day, app, name, *n as i64])?;
            }
        }
        let mut pad = tx.prepare_cached(
            "INSERT INTO pad_day (day, source, app_id, kind, button, count) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (day, source, app_id, kind, button) DO UPDATE SET count = count + excluded.count",
        )?;
        for ((app, kind, button), n) in &p.counts.per_pad {
            pad.execute(params![day, NATIVE_SOURCE, app, kind, crate::pads::name(*button), *n as i64])?;
        }
        if !p.counts.per_cell.is_empty() {
            let mut cell = tx.prepare_cached(
                "INSERT INTO mouse_cell (day, source, x, y, clicks, moves) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (day, source, x, y) DO UPDATE SET clicks = clicks + excluded.clicks, moves = moves + excluded.moves",
            )?;
            for ((x, y), c) in &p.counts.per_cell {
                cell.execute(params![day, NATIVE_SOURCE, x, y, c.clicks as i64, c.moves as i64])?;
            }
            let screens = win::screens();
            if !screens.is_empty() {
                tx.execute(
                    "INSERT INTO mouse_layout (day, screens) VALUES (?1, ?2) ON CONFLICT (day) DO UPDATE SET screens = excluded.screens",
                    params![day, serde_json::to_string(&screens)?],
                )?;
            }
        }
        let mut net = tx.prepare_cached(
            "INSERT INTO net_hour (day, hour, source, download, upload) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (day, hour, source) DO UPDATE SET
               download = download + excluded.download, upload = upload + excluded.upload",
        )?;
        for ((d, h), (down, up)) in &p.net {
            net.execute(params![d, h, NATIVE_SOURCE, *down as i64, *up as i64])?;
        }
        let mut up = tx.prepare_cached(
            "INSERT INTO uptime_hour (day, hour, source, ms) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (day, hour, source) DO UPDATE SET ms = ms + excluded.ms",
        )?;
        for ((d, h), ms) in &p.uptime {
            up.execute(params![d, h, NATIVE_SOURCE, ms])?;
        }
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What wasn't saved yet when a backup was restored used to be lost, or counted for another app.
    #[test]
    fn unsaved_time_and_input_move_to_a_restored_database() {
        let open = || {
            let conn = Connection::open_in_memory().unwrap();
            db::migrate(&conn).unwrap();
            conn
        };
        let (before, after) = (open(), open());
        let mut st = State::default();
        for key in ["one.exe", "two.exe", "unused.exe"] {
            let app = store_app(&before, key, key, key).unwrap();
            st.app_ids.insert(key.into(), app);
        }
        for title in ["first", "second"] {
            st.title_ids.insert(title.into(), db::upsert_title(&before, title).unwrap());
        }
        // In the backup the same numbers are other apps and titles, and one app has a name of its own.
        for key in ["other.exe", "another.exe", "two.exe"] {
            store_app(&after, key, if key == "two.exe" { "Mine" } else { key }, key).unwrap();
        }
        db::upsert_title(&after, "other").unwrap();
        let (one, two) = (st.app_ids["one.exe"].id, st.app_ids["two.exe"].id);
        let (first, second) = (st.title_ids["first"], st.title_ids["second"]);
        st.pending.segs = vec![
            Seg { lane: LANE_APP, start: 100, end: 200, ref_id: one, app_id: None },
            Seg { lane: LANE_DOC, start: 100, end: 200, ref_id: first, app_id: Some(one) },
        ];
        st.activity = Some(Seg { lane: LANE_ACTIVITY, start: 100, end: 100, ref_id: 1, app_id: None });
        st.app = Some(Seg { lane: LANE_APP, start: 200, end: 200, ref_id: two, app_id: None });
        st.doc = Some(Seg { lane: LANE_DOC, start: 200, end: 200, ref_id: second, app_id: Some(two) });
        st.pending.counts.per_app.insert(one, hooks::AppCounts { keys: 5, ..Default::default() });
        st.pending.counts.per_app.insert(two, hooks::AppCounts { keys: 7, ..Default::default() });
        st.pending.counts.per_app.insert(0, hooks::AppCounts { keys: 1, ..Default::default() });
        st.pending.counts.per_app_key.insert((two, 0x41), 7);
        st.pending.counts.per_pad.insert((two, crate::pads::XBOX, 0), 9);

        let control = Control::from_settings(&after);
        st.renumber(&after, &control).unwrap();
        assert_eq!(st.app.unwrap().ref_id, two, "nothing was restored: the same ids");
        control.restored.fetch_add(1, Ordering::SeqCst);
        // The first try fails: nothing has changed, and the next one does it all.
        *hooks::APP_IDS.lock().unwrap() = Some(HashMap::from([("C:\\one.exe".to_string(), one), ("C:\\unused.exe".to_string(), st.app_ids["unused.exe"].id)]));
        assert!(st.renumber(&Connection::open_in_memory().unwrap(), &control).is_err());
        assert_eq!((st.app.unwrap().ref_id, st.pending.segs[0].ref_id, st.pending.counts.per_app[&one].keys), (two, one, 5));
        st.renumber(&after, &control).unwrap();
        assert_eq!(hooks::APP_IDS.lock().unwrap().take().unwrap(), HashMap::from([("C:\\one.exe".to_string(), st.app_ids["one.exe"].id)]));
        st.close_all(300);
        flush(&after, &st.pending, 300).unwrap();

        let all = |sql: &str| -> Vec<String> { after.prepare(sql).unwrap().query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap() };
        assert_eq!(all("SELECT a.key || ' ' || s.start FROM segment s JOIN app a ON a.id = s.ref WHERE s.lane = 1 ORDER BY s.start"), ["one.exe 100", "two.exe 200"]);
        assert_eq!(all("SELECT t.text || ' ' || a.key FROM segment s JOIN title t ON t.id = s.ref JOIN app a ON a.id = s.app_id WHERE s.lane = 2 ORDER BY s.start"), ["first one.exe", "second two.exe"]);
        assert_eq!(all("SELECT ref || ' ' || start || ' ' || end FROM segment WHERE lane = 0"), ["1 100 300"]);
        assert_eq!(all("SELECT COALESCE(a.name, '?') || ' ' || i.keys FROM input_hour i LEFT JOIN app a ON a.id = i.app_id ORDER BY i.keys"), ["? 1", "one.exe 5", "Mine 7"]);
        assert_eq!(all("SELECT a.key || ' ' || k.count FROM key_app_day k JOIN app a ON a.id = k.app_id"), ["two.exe 7"]);
        assert_eq!(all("SELECT a.key || ' ' || p.button || ' ' || p.count FROM pad_day p JOIN app a ON a.id = p.app_id"), ["two.exe a 9"]);
        assert!(all("SELECT key FROM app WHERE key = 'unused.exe'").is_empty(), "only what is needed is added");
        assert!(st.app_ids.contains_key("two.exe") && !st.app_ids.contains_key("unused.exe"));
    }

    /// Everything in every table, a line for each row.
    fn all_rows(conn: &Connection) -> Vec<String> {
        let tables: Vec<String> = conn.prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name").unwrap()
            .query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        let mut out = Vec::new();
        for t in tables {
            let mut stmt = conn.prepare(&format!("SELECT * FROM {t}")).unwrap();
            let n = stmt.column_count();
            let rows = stmt.query_map([], |r| (0..n).map(|i| r.get::<_, rusqlite::types::Value>(i).map(|v| format!("{v:?}"))).collect::<rusqlite::Result<Vec<_>>>()).unwrap();
            out.extend(rows.map(|r| format!("{t}: {}", r.unwrap().join(" "))));
        }
        out.sort();
        out
    }

    /// Quitting while an import or a sync was writing lost all the time since it had begun: the last save found the
    /// database held, and there was no other. Now the import is stopped. Nothing of it stays, nothing else changes.
    #[test]
    fn quitting_during_an_import_keeps_the_last_minutes_and_nothing_of_the_import() {
        use crate::import;
        let dir = std::env::temp_dir().join(format!("katsudo-quit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Another PC's made-up history, imported once before, so a part of it is taken away first the second time.
        let src = db::open(&dir.join("other.db")).unwrap();
        db::migrate(&src).unwrap();
        src.execute_batch(
            "INSERT INTO app (id, key, name) VALUES (5, 'other.exe', 'Other');
             INSERT INTO title (id, text) VALUES (6, 'other title');
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000)
             INSERT INTO segment (lane, start, end, ref, app_id, source) SELECT 1, i * 10, i * 10 + 9, 5, NULL, 1 FROM n;
             INSERT INTO input_hour (day, hour, source, app_id, keys, clicks, scrolls, distance_m) VALUES ('2026-01-02', 3, 1, 5, 40, 4, 0, 0);",
        ).unwrap();
        let conn = db::open(&dir.join("katsudo.db")).unwrap();
        db::migrate(&conn).unwrap();
        let app = store_app(&conn, "one.exe", "One", "one.exe").unwrap().id;
        conn.execute("INSERT INTO segment (lane, start, end, ref, source) VALUES (1, 100, 200, ?1, 1), (0, 100, 200, 1, 1)", [app]).unwrap();
        let inner = crate::Inner::new(conn, dir.join("katsudo.db"), dir.clone()).unwrap();
        let ctx = |progress| import::Ctx { kind: import::katsudo::KIND, cancel: &inner.control.import_cancel, progress };
        let mut first = crate::import_database(&inner).unwrap();
        let tx = first.transaction().unwrap();
        import::katsudo::import(&src, &tx, &ctx(&|_| {}), "made up").unwrap();
        tx.commit().unwrap();
        // More than one report's worth, so the second import is in the middle of it when Katsudō quits.
        src.execute_batch("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 160000)
            INSERT INTO segment (lane, start, end, ref, app_id, source) SELECT 1, 50000 + i, 50001 + i, 5, NULL, 1 FROM n;").unwrap();

        // Once in the middle of an import, once inside a single statement that would take forever.
        for (n, endless) in [(0, false), (1, true)] {
            inner.control.import_cancel.store(false, Ordering::SeqCst);
            let mut expected = all_rows(&inner.write.lock().unwrap());
            let mut st = State::default();
            let (start, end) = (1000 + n * 100, 1060 + n * 100);
            st.pending.segs = vec![Seg { lane: LANE_APP, start, end, ref_id: app, app_id: None }];
            st.pending.uptime.insert(("2026-01-02".into(), n), 60_000);
            let (tell, told) = std::sync::mpsc::channel();
            let imported = std::thread::scope(|s| {
                let (inner, src_path) = (&inner, dir.join("other.db"));
                let import = s.spawn(move || -> anyhow::Result<()> {
                    let src = db::open(&src_path)?;
                    let mut conn = crate::import_database(inner)?;
                    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                    let report = |p: import::Progress| {
                        if p.phase == "Timeline" && !endless {
                            let _ = tell.send(());
                            // Katsudō quits now; without that the import would go on, and end well.
                            for _ in 0..200 {
                                if inner.control.import_cancel.load(Ordering::SeqCst) { break; }
                                std::thread::sleep(Duration::from_millis(20));
                            }
                        }
                    };
                    let ctx = import::Ctx { kind: import::katsudo::KIND, cancel: &inner.control.import_cancel, progress: &report };
                    import::katsudo::import(&src, &tx, &ctx, "made up")?;
                    if endless {
                        let _ = tell.send(());
                        tx.execute("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 300000000)
                            INSERT INTO title (text) SELECT 'endless' WHERE (SELECT SUM(i) FROM n) > 0", [])?;
                    }
                    tx.commit()?;
                    Ok(())
                });
                told.recv_timeout(Duration::from_secs(60)).expect("the import never got there");
                let saved = save_last(&inner.write, &inner.control, &mut st, 2000);
                (import.join().unwrap(), saved)
            });
            assert!(imported.0.is_err(), "the import was stopped");
            imported.1.expect("the last minutes were lost");
            let conn = inner.write.lock().unwrap();
            let id: i64 = conn.query_row("SELECT id FROM segment WHERE start = ?1 AND source = 1", [start], |r| r.get(0)).unwrap();
            expected.push(format!("segment: Integer({id}) Integer(1) Integer({start}) Integer({end}) Integer({app}) Null Integer(1)"));
            expected.push(format!("uptime_hour: Text(\"2026-01-02\") Integer({n}) Integer(1) Integer(60000)"));
            expected.sort();
            let now = all_rows(&conn);
            assert!(now.len() > 1000 && now == expected, "{:?}", now.iter().filter(|r| !expected.contains(r)).chain(expected.iter().filter(|r| !now.contains(r))).take(6).collect::<Vec<_>>());
        }
        drop(inner);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Fifteen minutes, second by second: the page's numbers never fall and never count a second twice. Not when an
    /// app is left or five minutes are up, not while an import blocks saving, and not when the save comes between
    /// the page's look at the tracker and its look at the database.
    #[test]
    fn todays_numbers_grow_by_a_second_each_second() {
        let conn = Connection::open_in_memory().unwrap();
        db::migrate(&conn).unwrap();
        let mut st = State::default();
        let t0 = db::now_secs() - 1000;
        let seen = |live: &[Seg], lane: i64| {
            let mut by: std::collections::BTreeMap<i64, i64> = Default::default();
            for r in crate::queries::rows(&conn, lane, t0 - 10, t0 + 2000, live).unwrap() {
                *by.entry(r.ref_id).or_default() += r.end - r.start;
            }
            by
        };
        let (mut apps, mut docs): (std::collections::BTreeMap<i64, i64>, std::collections::BTreeMap<i64, i64>) = Default::default();
        let mut before = Vec::new();
        for t in t0..t0 + 900 {
            let n = t - t0;
            // What was in front in the second up to now.
            if n > 0 {
                *apps.entry(10 + (n - 1) / 37 % 3).or_default() += 1;
                *docs.entry(20 + (n - 1) / 11 % 4).or_default() += 1;
            }
            st.ensure(LANE_ACTIVITY, 1, None, t);
            st.ensure(LANE_APP, 10 + n / 37 % 3, None, t);
            st.ensure(LANE_DOC, 20 + n / 11 % 4, None, t);
            st.cut_long(t, t);
            let live = st.live(t);
            let check = |when: &str| {
                assert_eq!(seen(&live, LANE_ACTIVITY).values().sum::<i64>(), n, "active, {when}, second {n}");
                assert_eq!(seen(&live, LANE_APP), apps, "apps, {when}, second {n}");
                assert_eq!(seen(&live, LANE_DOC), docs, "windows, {when}, second {n}");
            };
            check("before the save");
            // Every ten seconds, but not while an import holds the database.
            if n % 10 == 0 && !(300..620).contains(&n) {
                flush(&conn, &st.pending, t).unwrap();
                st.pending = Pending::default();
                check("saved between the two looks");
                // The page looked at the tracker a second earlier still.
                for (lane, all) in [(LANE_ACTIVITY, n), (LANE_APP, n), (LANE_DOC, n)] {
                    let sum = seen(&before, lane).values().sum::<i64>();
                    assert!(sum == all || sum == all - 1, "lane {lane}: {sum} at second {n}");
                }
            }
            before = live;
        }
        assert_eq!(apps.values().sum::<i64>(), 899);
    }

    #[test]
    fn titles_stay_out_of_a_backup_that_does_not_keep_them() {
        let conn = Connection::open_in_memory().unwrap();
        db::migrate(&conn).unwrap();
        db::set_setting(&conn, "track_titles", "false").unwrap();
        let mut st = State::default();
        st.app_ids.insert("one.exe".into(), App { id: 9, name: "One".into(), path: "one.exe".into() });
        st.title_ids.insert("made up".into(), 4);
        st.pending.segs = vec![Seg { lane: LANE_DOC, start: 100, end: 200, ref_id: 4, app_id: Some(9) }];
        st.app = Some(Seg { lane: LANE_APP, start: 200, end: 200, ref_id: 9, app_id: None });
        let control = Control::from_settings(&conn);
        control.restored.fetch_add(1, Ordering::SeqCst);
        st.renumber(&conn, &control).unwrap();
        assert!(st.pending.segs.is_empty() && st.title_ids.is_empty() && st.app.is_some());
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM title", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }

    #[test]
    fn private_time_has_only_one_aggregate_and_no_history() -> anyhow::Result<()> {
        let c = Connection::open_in_memory()?;
        db::migrate(&c)?;
        let fg = win::Foreground { exe_path: "msedge.exe".into(), title: "Sample document - InPrivate".into(), window: (0, 0) };
        assert!(skip_window(skip_private(&c), Some(&fg)));
        let mut st = State::default();
        for t in 100..=105 {
            st.private_tick(t, 1, true, true);
        }
        st.private_tick(106, 1, false, false);
        assert!(st.skip_network_sample);
        assert!(st.unsaved().next().is_none());
        flush(&c, &st.pending, 106)?;
        assert_eq!(private_total(&c), 6);
        let more = Pending { private_seconds: 3, ..Pending::default() };
        flush(&c, &more, 109)?;
        assert_eq!(private_total(&c), 9);
        for table in ["app", "title", "segment", "input_hour", "key_day", "key_app_day", "mouse_cell", "rhythm_session", "net_hour", "uptime_hour", "pad_day"] {
            let rows: i64 = c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?;
            assert_eq!(rows, 0, "{table}");
        }
        db::set_setting(&c, "skip_private", "false")?;
        assert!(!skip_window(skip_private(&c), Some(&fg)));
        db::set_setting(&c, "skip_private", "broken")?;
        assert!(skip_private(&c));
        Ok(())
    }

    /// The tracker itself, with made-up windows in front: an editor, then Opera, then the editor again. In a process of
    /// its own, because it empties the counters that other tests fill.
    #[test]
    fn a_browser_that_is_never_recorded_leaves_no_row_anywhere() {
        static FRONT: Mutex<&str> = Mutex::new("");
        fn front() -> Option<win::Foreground> {
            let app = *FRONT.lock().unwrap();
            Some(win::Foreground { exe_path: format!(r"C:\Made up\{app}"), title: format!("A page in {app}"), window: (1, 1) })
        }
        if std::env::var_os("KATSUDO_TEST_NEVER").is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["tracker::tests::a_browser_that_is_never_recorded_leaves_no_row_anywhere", "--exact"])
                .env("KATSUDO_TEST_NEVER", "1").output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
            return;
        }
        // Without "Skip private browser windows" too: this is a choice of its own.
        for skip in ["true", "false"] {
            let conn = Connection::open_in_memory().unwrap();
            db::migrate(&conn).unwrap();
            db::set_setting(&conn, "skip_private", skip).unwrap();
            db::set_setting(&conn, "never_record", r#"["opera.exe"]"#).unwrap();
            let control = Arc::new(Control::from_settings(&conn));
            control.idle_threshold_secs.store(u64::MAX / 4, Ordering::SeqCst); // nobody may be at this PC
            let write = Arc::new(Mutex::new(conn));
            *FRONT.lock().unwrap() = "opera.exe";
            start_with(State { last_net: win::net_totals().unwrap_or_default(), ..State::default() }, write.clone(), control.clone(), front);
            std::thread::sleep(Duration::from_millis(3500));
            assert!(!hooks::ENABLED.load(Ordering::SeqCst) && hooks::CURRENT_APP.load(Ordering::SeqCst) == 0, "no key or click counts");
            hooks::pad(crate::pads::XBOX, &[0], true);
            assert!(control.live.lock().unwrap().open.is_empty());
            *FRONT.lock().unwrap() = "editor.exe";
            std::thread::sleep(Duration::from_millis(3000));
            assert!(hooks::ENABLED.load(Ordering::SeqCst), "the editor counts");
            assert!(hooks::pad_idle_secs() < 60, "a controller was used, wherever that was");
            hooks::pad(crate::pads::XBOX, &[0, 3], true);
            *FRONT.lock().unwrap() = "opera.exe";
            std::thread::sleep(Duration::from_millis(2500));
            control.finish();
            let c = write.lock().unwrap();
            let one = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
            assert_eq!(one("SELECT COUNT(*) FROM app WHERE key <> 'editor.exe'"), 0);
            assert_eq!(one("SELECT COUNT(*) FROM title WHERE text <> 'A page in editor.exe'"), 0);
            assert_eq!(one("SELECT COUNT(DISTINCT ref) FROM segment WHERE lane = 1"), 1);
            for lane in [LANE_ACTIVITY, LANE_APP, LANE_DOC] {
                let secs = one(&format!("SELECT SUM(end - start) FROM segment WHERE lane = {lane}"));
                assert!((2..=4).contains(&secs), "lane {lane}: {secs} seconds, only the editor's");
            }
            assert_eq!(private_total(&c), 0, "not as private time either");
            assert_eq!(one("SELECT COUNT(*) FROM net_hour"), 0, "nor what it downloaded");
            assert_eq!(one("SELECT COUNT(*) FROM pad_day p JOIN app a ON a.id = p.app_id WHERE a.key = 'editor.exe' AND p.count = 1"), 2, "a controller's buttons too");
            assert_eq!(one("SELECT SUM(count) FROM pad_day"), 2);
            assert!(one("SELECT COALESCE(SUM(ms), 0) FROM uptime_hour") <= 4000);
        }
    }

    #[test]
    fn private_time_closes_public_lanes_and_excludes_sleep_and_idle() {
        let mut st = State::default();
        st.ensure(LANE_ACTIVITY, 1, None, 100);
        st.ensure(LANE_APP, 7, None, 100);
        st.ensure(LANE_DOC, 8, Some(7), 100);
        st.private_tick(101, 1, true, true);
        st.private_tick(301, 200, true, false);
        st.private_tick(302, 1, false, false);
        assert!(st.activity.is_none() && st.app.is_none() && st.doc.is_none());
        assert_eq!(st.pending.private_seconds, 0);
        assert_eq!(st.pending.segs.len(), 3);
        assert!(st.pending.segs.iter().all(|seg| seg.end == 101));
    }

    #[test]
    fn a_returning_adapter_is_not_counted_twice() {
        let of = |v: &[(u64, u64, u64)]| v.iter().map(|(id, d, u)| (*id, (*d, *u))).collect::<win::NetTotals>();
        let mut last = of(&[(1, 1000, 100), (2, 5000, 500)]);
        assert_eq!(net_since(&mut last, of(&[(1, 1100, 110), (2, 5000, 500)])), (100, 10));
        assert_eq!(net_since(&mut last, of(&[(1, 1200, 120)])), (100, 10), "adapter 2 went away");
        assert_eq!(net_since(&mut last, of(&[(1, 1200, 120), (2, 5050, 505)])), (50, 5), "and came back");
        assert_eq!(net_since(&mut last, of(&[(1, 30, 3), (2, 5050, 505)])), (30, 3), "adapter 1 started over");
        assert_eq!(net_since(&mut last, of(&[(3, 9000, 900)])), (0, 0), "a new one starts from here");
    }
}
