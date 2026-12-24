//! What Katsudō says, in the language of whoever reads it. The English text is the key; a missing translation
//! stays English. `lang/*.json` hold the rest, for the window too (`src/words.ts`). `scripts/words.test.mjs`
//! finds every key, here and in the pages, and checks the translations.
//!
//! In a key, `{name}` is a place to fill, and what follows `||` is a hint for translators that nobody sees.
//!
//! Only what is shown goes through here. What is saved stays as it is in every language, and how private
//! windows and browsers are recognised (`tracker.rs`, `private.rs`) has nothing to do with it.

// Katsudō and its setup use the same file, each its own part of it.
#![allow(dead_code)]

use std::{collections::HashMap, fmt::Display, sync::OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    De,
    Es,
    Ru,
    Zh,
    Ja,
    Ko,
}

impl Lang {
    /// As Settings lists them.
    pub const ALL: [Self; 7] = [Self::En, Self::De, Self::Es, Self::Ru, Self::Zh, Self::Ja, Self::Ko];

    pub fn tag(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::De => "de",
            Self::Es => "es",
            Self::Ru => "ru",
            Self::Zh => "zh",
            Self::Ja => "ja",
            Self::Ko => "ko",
        }
    }

    /// Its own name, the same in every language.
    pub fn name(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::De => "Deutsch",
            Self::Es => "Español",
            Self::Ru => "Русский",
            Self::Zh => "简体中文",
            Self::Ja => "日本語",
            Self::Ko => "한국어",
        }
    }

    /// `de`, `de-AT` or `zh_Hans_CN`. None if Katsudō doesn't speak it.
    pub fn from_tag(tag: &str) -> Option<Self> {
        let first = tag.split(['-', '_', '.']).next().unwrap_or("");
        Self::ALL.into_iter().find(|l| l.tag().eq_ignore_ascii_case(first))
    }

    /// The language Windows itself is shown in.
    #[cfg(windows)]
    pub fn from_windows() -> Self {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            safe fn GetUserDefaultUILanguage() -> u16;
        }
        Self::from_id(GetUserDefaultUILanguage())
    }

    fn from_id(id: u16) -> Self {
        // The lower ten bits are the language, the others where it's spoken.
        match id & 0x3ff {
            0x07 => Self::De,
            0x0a => Self::Es,
            0x19 => Self::Ru,
            0x04 => Self::Zh,
            0x11 => Self::Ja,
            0x12 => Self::Ko,
            _ => Self::En,
        }
    }

    fn of(n: u8) -> Self {
        Self::ALL.into_iter().find(|l| *l as u8 == n).unwrap_or(Self::En)
    }

    /// The file with its texts, and of English the one with its two forms for counting.
    fn file(self) -> &'static str {
        match self {
            Self::En => include_str!("../../lang/en.json"),
            Self::De => include_str!("../../lang/de.json"),
            Self::Es => include_str!("../../lang/es.json"),
            Self::Ru => include_str!("../../lang/ru.json"),
            Self::Zh => include_str!("../../lang/zh.json"),
            Self::Ja => include_str!("../../lang/ja.json"),
            Self::Ko => include_str!("../../lang/ko.json"),
        }
    }
}

#[cfg(not(test))]
mod now {
    use super::Lang;
    use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

    static NOW: AtomicU8 = AtomicU8::new(0);

    pub fn set(l: Lang) {
        NOW.store(l as u8, Relaxed);
    }

    pub fn lang() -> Lang {
        Lang::of(NOW.load(Relaxed))
    }
}

/// Tests run side by side, so each has its own.
#[cfg(test)]
mod now {
    use super::Lang;
    use std::cell::Cell;

    thread_local!(static NOW: Cell<Lang> = const { Cell::new(Lang::En) });

    pub fn set(l: Lang) {
        NOW.set(l);
    }

    pub fn lang() -> Lang {
        NOW.get()
    }
}

pub use now::{lang, set};

/// The language that was chosen, or else the one of Windows. KATSUDO_LANG stands in for Windows' in tests, so
/// that none depends on the PC it runs on.
pub fn speak(chosen: Option<Lang>) {
    let system = || match std::env::var("KATSUDO_LANG") {
        Ok(tag) => Lang::from_tag(&tag).unwrap_or(Lang::En),
        #[cfg(windows)]
        Err(_) => Lang::from_windows(),
        #[cfg(not(windows))]
        Err(_) => Lang::En,
    };
    set(chosen.unwrap_or_else(system));
}

type Table = HashMap<&'static str, &'static str>;

/// Each read once, when its language is first used, and then kept.
static TABLES: [OnceLock<Table>; Lang::ALL.len()] = [const { OnceLock::new() }; Lang::ALL.len()];

fn table(l: Lang) -> &'static Table {
    TABLES[l as usize].get_or_init(|| parse(l.file()))
}

fn parse(file: &str) -> Table {
    let keep = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let all: serde_json::Map<String, serde_json::Value> = serde_json::from_str(file).unwrap_or_default();
    // Those with several forms are counted things, which only the pages have.
    all.into_iter().filter_map(|(k, v)| Some((keep(k), keep(v.as_str()?.into())))).collect()
}

/// What is shown of a key in English.
fn plain(key: &str) -> &str {
    key.split_once("||").map_or(key, |(text, _)| text)
}

/// Marks a text that is translated later, where it's shown. So the list of all of them has it.
pub const fn key(text: &'static str) -> &'static str {
    text
}

pub fn tr(key: &'static str) -> &'static str {
    tr_in(lang(), key)
}

fn tr_in(l: Lang, key: &'static str) -> &'static str {
    if l == Lang::En {
        return plain(key);
    }
    table(l).get(key).copied().unwrap_or_else(|| plain(key))
}

/// `fill("Couldn't save {file}", &[("file", &name)])`
pub fn fill(key: &'static str, with: &[(&str, &dyn Display)]) -> String {
    put(tr(key), with)
}

/// Fills the places of a text. What is put in is never looked at again, a file may be called `{n}`.
fn put(text: &str, with: &[(&str, &dyn Display)]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(text.len() + 32);
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let place = rest.find('}').and_then(|end| Some((end, with.iter().find(|w| w.0 == &rest[1..end])?)));
        match place {
            Some((end, w)) => {
                let _ = write!(out, "{}", w.1);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// What stands between two sentences.
pub fn gap() -> &'static str {
    if matches!(lang(), Lang::Zh | Lang::Ja) { "" } else { " " }
}

/// For the pages: the language, its texts, and English's forms for counting, as JSON.
pub fn json(l: Lang) -> String {
    let table = if l == Lang::En { "{}" } else { l.file() };
    format!(r#"{{"lang":"{}","table":{},"en":{}}}"#, l.tag(), table.trim(), Lang::En.file().trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_found() {
        for (tag, l) in [("de-AT", Some(Lang::De)), ("zh_Hans_CN", Some(Lang::Zh)), ("KO", Some(Lang::Ko)), ("en-GB", Some(Lang::En)), ("zh-TW", Some(Lang::Zh)), ("pt-BR", None), ("fr", None), ("", None), ("deu", None)] {
            assert_eq!(Lang::from_tag(tag), l, "{tag}");
        }
        for (id, l) in [(0x0409, Lang::En), (0x0c07, Lang::De), (0x080a, Lang::Es), (0x0419, Lang::Ru), (0x0804, Lang::Zh), (0x0411, Lang::Ja), (0x0412, Lang::Ko), (0x0404, Lang::Zh), (0x0416, Lang::En), (0x040c, Lang::En)] {
            assert_eq!(Lang::from_id(id), l);
        }
    }

    #[test]
    fn places_are_filled_once() {
        assert_eq!(put("{a} of {b}, {c}", &[("a", &"{b}"), ("b", &2)]), "{b} of 2, {c}");
        assert_eq!(put("100 { {}", &[]), "100 { {}");
        assert_eq!(fill("Open||button", &[]), "Open");
    }

    #[test]
    fn the_pages_get_their_words() {
        for l in Lang::ALL {
            let v: serde_json::Value = serde_json::from_str(&json(l)).unwrap();
            assert!(v["lang"] == l.tag() && v["table"].is_object() && v["en"].is_object());
        }
    }

    /// Every text of this program, in every language. The pages' and the rest: `scripts/words.test.mjs`.
    #[test]
    fn nothing_is_left_in_english() {
        fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let path = e.path();
                if path.is_dir() { files(&path, out) } else if path.extension().is_some_and(|x| x == "rs") && !path.ends_with("words.rs") { out.push(path) }
            }
        }
        let mut all = Vec::new();
        files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut all);
        let (mut found, mut left) = (0, Vec::new());
        for path in all {
            let code = std::fs::read_to_string(&path).unwrap();
            for call in ["tr(\"", "fill(\"", "key(\""] {
                for (at, _) in code.match_indices(call) {
                    let line = code[..at].rsplit('\n').next().unwrap_or("");
                    if line.trim_start().starts_with("//") || line.ends_with(|c: char| c.is_alphanumeric() || "_.".contains(c)) {
                        continue;
                    }
                    let quoted = serde_json::Deserializer::from_str(&code[at + call.len() - 1..]).into_iter::<String>().next().unwrap().unwrap();
                    found += 1;
                    left.extend(Lang::ALL.into_iter().filter(|l| *l != Lang::En && !table(*l).contains_key(quoted.as_str())).map(|l| format!("{}: {quoted:?} ({})", l.tag(), path.display())));
                }
            }
        }
        assert!(found > 10, "only {found} texts found");
        assert!(left.is_empty(), "{} left\n{}", left.len(), left.join("\n"));
    }
}
