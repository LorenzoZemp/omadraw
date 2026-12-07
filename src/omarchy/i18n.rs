use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use unicode_bidi::{BidiInfo, Level};

const DEBOUNCE_WINDOW: Duration = Duration::from_millis(60);

const EN_JSON: &str = include_str!("../ui/i18n/en.json");
const DA_JSON: &str = include_str!("../ui/i18n/da.json");
const AR_JSON: &str = include_str!("../ui/i18n/ar.json");

#[derive(Debug, Clone)]
enum CatalogEntry {
    Text(String),
    Plural(HashMap<String, String>),
}

type Catalog = HashMap<String, CatalogEntry>;

enum WatchMsg {
    Fs,
    Stop,
}

/// Live Omarchy translator with compiled starter catalogs, CLDR plurals, Arabic shaping, and BiDi reordering.
pub struct Translator {
    language_file: PathBuf,
    language: Arc<RwLock<String>>,
    catalogs: HashMap<String, Catalog>,
    on_change: Option<Arc<dyn Fn() + Send + Sync>>,
    stop_flag: Arc<AtomicBool>,
    watch_tx: mpsc::Sender<WatchMsg>,
    watcher: Arc<Mutex<Option<RecommendedWatcher>>>,
    watch_thread: Option<JoinHandle<()>>,
}

impl Translator {
    /// Creates a new `Translator` watching `language_file` (default `$HOME/.config/omarchy/language`).
    pub fn new(
        language_file: Option<PathBuf>,
        on_change: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let language_file = language_file.unwrap_or_else(default_language_file);
        let initial_lang = read_language(&language_file);
        let language = Arc::new(RwLock::new(initial_lang));

        let mut catalogs = HashMap::new();
        catalogs.insert("en".to_string(), parse_catalog(EN_JSON));
        catalogs.insert("da".to_string(), parse_catalog(DA_JSON));
        catalogs.insert("ar".to_string(), parse_catalog(AR_JSON));

        let stop_flag = Arc::new(AtomicBool::new(false));
        let (watch_tx, watch_rx) = mpsc::channel::<WatchMsg>();
        let fs_tx = watch_tx.clone();
        let watcher = notify::recommended_watcher(move |_res| {
            let _ = fs_tx.send(WatchMsg::Fs);
        })
        .ok();
        let watcher = Arc::new(Mutex::new(watcher));

        arm_language_watches(&watcher, &language_file);

        let watch_thread = {
            let language_file = language_file.clone();
            let language = Arc::clone(&language);
            let on_change = on_change.clone();
            let stop_flag = Arc::clone(&stop_flag);
            let watcher = Arc::clone(&watcher);
            thread::Builder::new()
                .name("omadraw-i18n-watch".to_string())
                .spawn(move || {
                    run_language_watch_loop(
                        watch_rx,
                        watcher,
                        language_file,
                        language,
                        on_change,
                        stop_flag,
                    );
                })
                .ok()
        };

        Self {
            language_file,
            language,
            catalogs,
            on_change,
            stop_flag,
            watch_tx,
            watcher,
            watch_thread,
        }
    }

    /// Registers or replaces a JSON catalog for `lang` (useful for tests or extra locales).
    pub fn add_catalog_json(&mut self, lang: impl Into<String>, json: &str) {
        self.catalogs
            .insert(normalize_lang(&lang.into()), parse_catalog(json));
    }

    /// Returns the active language tag (e.g. `"en"`, `"da"`, `"ar"`, `"pt-BR"`).
    pub fn language(&self) -> String {
        self.language
            .read()
            .expect("translator language lock poisoned")
            .clone()
    }

    /// Re-reads `language_file` immediately and notifies `on_change` if the language changed.
    pub fn reload_now(&self) {
        let next = read_language(&self.language_file);
        let changed = {
            let mut guard = self
                .language
                .write()
                .expect("translator language lock poisoned");
            if *guard != next {
                *guard = next;
                true
            } else {
                false
            }
        };
        if changed {
            if let Some(cb) = &self.on_change {
                cb();
            }
        }
    }

    /// Overrides the active language in memory (intended for tests).
    pub fn set_language_for_test(&self, lang: &str) {
        let next = normalize_lang(lang);
        let changed = {
            let mut guard = self
                .language
                .write()
                .expect("translator language lock poisoned");
            if *guard != next {
                *guard = next;
                true
            } else {
                false
            }
        };
        if changed {
            if let Some(cb) = &self.on_change {
                cb();
            }
        }
    }

    /// Returns `true` when the active language is right-to-left (`ar`, `he`, `fa`, `ur`, etc.).
    pub fn is_rtl(&self) -> bool {
        let lang = self.language();
        is_rtl_lang(&lang)
    }

    /// Looks up a translation string using the fallback chain: `full -> base -> en -> key`.
    pub fn tr(&self, key: &str) -> String {
        let lang = self.language();
        self.lookup_text(&lang, key)
            .unwrap_or_else(|| key.to_string())
    }

    /// Looks up a translation string and substitutes `%1`, `%2`, ... in a single left-to-right pass.
    pub fn tr_args(&self, key: &str, args: &[&str]) -> String {
        let template = self.tr(key);
        substitute_positional_args(&template, args)
    }

    /// Looks up a pluralized translation string using CLDR rules and replaces `%n` with `n`.
    pub fn tr_n(&self, key: &str, n: i64) -> String {
        let lang = self.language();
        let cat = plural_category(&lang, n);
        let template = self
            .lookup_plural(&lang, key, cat)
            .unwrap_or_else(|| key.to_string());
        template.replace("%n", &n.to_string())
    }

    /// Shapes Arabic glyphs and reorders BiDi lines visually for `egui` rendering when RTL chars are present.
    pub fn visual_text(&self, text: &str) -> String {
        visual_text_with_level(
            text,
            if self.is_rtl() {
                Some(Level::rtl())
            } else {
                None
            },
        )
    }

    fn candidate_langs(&self, full: &str) -> Vec<String> {
        let normalized = normalize_lang(full);
        let mut list = Vec::with_capacity(3);
        if !normalized.is_empty() {
            list.push(normalized.clone());
        }
        if let Some(base) = base_language(&normalized) {
            if !list.iter().any(|l| l == base) {
                list.push(base.to_string());
            }
        }
        if !list.iter().any(|l| l == "en") {
            list.push("en".to_string());
        }
        list
    }

    fn lookup_text(&self, lang: &str, key: &str) -> Option<String> {
        for cand in self.candidate_langs(lang) {
            if let Some(cat) = self.catalogs.get(&cand) {
                if let Some(entry) = cat.get(key) {
                    match entry {
                        CatalogEntry::Text(s) => return Some(s.clone()),
                        CatalogEntry::Plural(map) => {
                            if let Some(s) = map.get("other").or_else(|| map.values().next()) {
                                return Some(s.clone());
                            }
                        }
                    }
                }
            }
        }
        None
    }

    fn lookup_plural(&self, lang: &str, key: &str, category: &str) -> Option<String> {
        for cand in self.candidate_langs(lang) {
            if let Some(cat) = self.catalogs.get(&cand) {
                if let Some(entry) = cat.get(key) {
                    match entry {
                        CatalogEntry::Plural(map) => {
                            if let Some(s) = map.get(category).or_else(|| map.get("other")) {
                                return Some(s.clone());
                            }
                        }
                        CatalogEntry::Text(s) => return Some(s.clone()),
                    }
                }
                // Also support flat `key.category` / `key.other` entries if present.
                let flat_cat = format!("{key}.{category}");
                if let Some(CatalogEntry::Text(s)) = cat.get(&flat_cat) {
                    return Some(s.clone());
                }
                let flat_other = format!("{key}.other");
                if let Some(CatalogEntry::Text(s)) = cat.get(&flat_other) {
                    return Some(s.clone());
                }
            }
        }
        None
    }
}

impl Drop for Translator {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        let _ = self.watch_tx.send(WatchMsg::Stop);
        if let Ok(mut w) = self.watcher.lock() {
            w.take();
        }
        if let Some(handle) = self.watch_thread.take() {
            let _ = handle.join();
        }
    }
}

/// Shapes Arabic glyphs and reorders BiDi lines automatically when RTL characters appear.
pub fn visual_text_auto(text: &str) -> String {
    visual_text_with_level(text, None)
}

fn visual_text_with_level(text: &str, default_level: Option<Level>) -> String {
    if !contains_rtl_char(text) {
        return text.to_string();
    }
    text.split('\n')
        .map(|line| {
            if !contains_rtl_char(line) {
                return line.to_string();
            }
            let shaped = shape_arabic(line);
            let bidi = BidiInfo::new(&shaped, default_level);
            match bidi.paragraphs.first() {
                Some(para) => bidi.reorder_line(para, para.range.clone()).into_owned(),
                None => shaped,
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Reads and normalizes the language code from `path`, defaulting to `"en"`.
pub fn read_language(path: &Path) -> String {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return "en".to_string();
    };
    let normalized = normalize_lang(&raw);
    if normalized.is_empty() {
        "en".to_string()
    } else {
        normalized
    }
}

fn default_language_file() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config/omarchy/language")
}

fn normalize_lang(raw: &str) -> String {
    let trimmed = raw.trim();
    // Strip optional POSIX encoding suffix such as `.UTF-8`.
    let no_enc = trimmed.split('.').next().unwrap_or(trimmed).trim();
    no_enc.replace('_', "-")
}

fn base_language(lang: &str) -> Option<&str> {
    let (base, _) = lang.split_once('-')?;
    if base.is_empty() {
        None
    } else {
        Some(base)
    }
}

fn is_rtl_lang(lang: &str) -> bool {
    let base = lang
        .split(['-', '_'])
        .next()
        .unwrap_or(lang)
        .to_ascii_lowercase();
    matches!(
        base.as_str(),
        "ar" | "he" | "fa" | "ur" | "iw" | "ps" | "sd" | "ug" | "yi"
    )
}

fn parse_catalog(json: &str) -> Catalog {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(json) else {
        return HashMap::new();
    };
    let mut out = HashMap::with_capacity(map.len());
    for (k, v) in map {
        match v {
            Value::String(s) => {
                out.insert(k, CatalogEntry::Text(s));
            }
            Value::Object(forms) => {
                let mut plural = HashMap::new();
                for (form_k, form_v) in forms {
                    if let Value::String(s) = form_v {
                        plural.insert(form_k, s);
                    }
                }
                if !plural.is_empty() {
                    out.insert(k, CatalogEntry::Plural(plural));
                }
            }
            _ => {}
        }
    }
    out
}

fn substitute_positional_args(template: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(template.len());
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 {
                if let Ok(idx) = template[i + 1..j].parse::<usize>() {
                    if idx >= 1 && idx <= args.len() {
                        out.push_str(args[idx - 1]);
                        i = j;
                        continue;
                    }
                }
            }
        }
        let ch = template[i..].chars().next().expect("valid utf-8 boundary");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Returns the CLDR cardinal plural category (`"zero"`, `"one"`, `"two"`, `"few"`, `"many"`, `"other"`).
pub fn plural_category(lang: &str, n: i64) -> &'static str {
    let n = n.unsigned_abs();
    let base = lang
        .split(['-', '_'])
        .next()
        .unwrap_or(lang)
        .to_ascii_lowercase();

    match base.as_str() {
        "ar" => {
            if n == 0 {
                "zero"
            } else if n == 1 {
                "one"
            } else if n == 2 {
                "two"
            } else if (3..=10).contains(&(n % 100)) {
                "few"
            } else if (11..=99).contains(&(n % 100)) {
                "many"
            } else {
                "other"
            }
        }
        "fr" | "pt" | "hi" | "fa" => {
            if n <= 1 {
                "one"
            } else {
                "other"
            }
        }
        "ja" | "zh" | "ko" | "vi" | "th" | "id" | "ms" => "other",
        "ru" | "uk" | "be" | "sr" | "hr" | "bs" => {
            let mod10 = n % 10;
            let mod100 = n % 100;
            if mod10 == 1 && mod100 != 11 {
                "one"
            } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
                "few"
            } else if mod10 == 0 || (5..=9).contains(&mod10) || (11..=14).contains(&mod100) {
                "many"
            } else {
                "other"
            }
        }
        "pl" => {
            let mod10 = n % 10;
            let mod100 = n % 100;
            if n == 1 {
                "one"
            } else if (2..=4).contains(&mod10) && !(12..=14).contains(&mod100) {
                "few"
            } else if (n != 1 && mod10 <= 1)
                || (5..=9).contains(&mod10)
                || (12..=14).contains(&mod100)
            {
                "many"
            } else {
                "other"
            }
        }
        "cs" | "sk" => {
            if n == 1 {
                "one"
            } else if (2..=4).contains(&n) {
                "few"
            } else {
                "other"
            }
        }
        "ro" => {
            if n == 1 {
                "one"
            } else if n == 0 || (1..=19).contains(&(n % 100)) {
                "few"
            } else {
                "other"
            }
        }
        "lt" => {
            let mod10 = n % 10;
            let mod100 = n % 100;
            if mod10 == 1 && !(11..=19).contains(&mod100) {
                "one"
            } else if (2..=9).contains(&mod10) && !(11..=19).contains(&mod100) {
                "few"
            } else {
                "other"
            }
        }
        "lv" => {
            let mod10 = n % 10;
            let mod100 = n % 100;
            if mod10 == 0 || (11..=19).contains(&mod100) {
                "zero"
            } else if mod10 == 1 && mod100 != 11 {
                "one"
            } else {
                "other"
            }
        }
        "ga" => match n {
            1 => "one",
            2 => "two",
            3..=6 => "few",
            7..=10 => "many",
            _ => "other",
        },
        "cy" => match n {
            0 => "zero",
            1 => "one",
            2 => "two",
            3 => "few",
            6 => "many",
            _ => "other",
        },
        _ => {
            if n == 1 {
                "one"
            } else {
                "other"
            }
        }
    }
}

fn contains_rtl_char(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            c as u32,
            0x0590..=0x05FF
                | 0x0600..=0x06FF
                | 0x0750..=0x077F
                | 0x08A0..=0x08FF
                | 0xFB50..=0xFDFF
                | 0xFE70..=0xFEFF
        )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JoinType {
    Transparent,
    NonJoining,
    RightJoining,
    DualJoining,
}

#[derive(Debug, Clone, Copy)]
struct ArabicForms {
    isolated: char,
    final_form: char,
    initial: Option<char>,
    medial: Option<char>,
}

fn is_transparent_arabic(c: char) -> bool {
    matches!(
        c as u32,
        0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06ED
    )
}

fn arabic_forms(c: char) -> Option<(JoinType, ArabicForms)> {
    let (jt, iso, fin, ini, med) = match c {
        '\u{0621}' => (JoinType::NonJoining, '\u{FE80}', '\u{FE80}', None, None),
        '\u{0622}' => (JoinType::RightJoining, '\u{FE81}', '\u{FE82}', None, None),
        '\u{0623}' => (JoinType::RightJoining, '\u{FE83}', '\u{FE84}', None, None),
        '\u{0624}' => (JoinType::RightJoining, '\u{FE85}', '\u{FE86}', None, None),
        '\u{0625}' => (JoinType::RightJoining, '\u{FE87}', '\u{FE88}', None, None),
        '\u{0626}' => (
            JoinType::DualJoining,
            '\u{FE89}',
            '\u{FE8A}',
            Some('\u{FE8B}'),
            Some('\u{FE8C}'),
        ),
        '\u{0627}' => (JoinType::RightJoining, '\u{FE8D}', '\u{FE8E}', None, None),
        '\u{0628}' => (
            JoinType::DualJoining,
            '\u{FE8F}',
            '\u{FE90}',
            Some('\u{FE91}'),
            Some('\u{FE92}'),
        ),
        '\u{0629}' => (JoinType::RightJoining, '\u{FE93}', '\u{FE94}', None, None),
        '\u{062A}' => (
            JoinType::DualJoining,
            '\u{FE95}',
            '\u{FE96}',
            Some('\u{FE97}'),
            Some('\u{FE98}'),
        ),
        '\u{062B}' => (
            JoinType::DualJoining,
            '\u{FE99}',
            '\u{FE9A}',
            Some('\u{FE9B}'),
            Some('\u{FE9C}'),
        ),
        '\u{062C}' => (
            JoinType::DualJoining,
            '\u{FE9D}',
            '\u{FE9E}',
            Some('\u{FE9F}'),
            Some('\u{FEA0}'),
        ),
        '\u{062D}' => (
            JoinType::DualJoining,
            '\u{FEA1}',
            '\u{FEA2}',
            Some('\u{FEA3}'),
            Some('\u{FEA4}'),
        ),
        '\u{062E}' => (
            JoinType::DualJoining,
            '\u{FEA5}',
            '\u{FEA6}',
            Some('\u{FEA7}'),
            Some('\u{FEA8}'),
        ),
        '\u{062F}' => (JoinType::RightJoining, '\u{FEA9}', '\u{FEAA}', None, None),
        '\u{0630}' => (JoinType::RightJoining, '\u{FEAB}', '\u{FEAC}', None, None),
        '\u{0631}' => (JoinType::RightJoining, '\u{FEAD}', '\u{FEAE}', None, None),
        '\u{0632}' => (JoinType::RightJoining, '\u{FEAF}', '\u{FEB0}', None, None),
        '\u{0633}' => (
            JoinType::DualJoining,
            '\u{FEB1}',
            '\u{FEB2}',
            Some('\u{FEB3}'),
            Some('\u{FEB4}'),
        ),
        '\u{0634}' => (
            JoinType::DualJoining,
            '\u{FEB5}',
            '\u{FEB6}',
            Some('\u{FEB7}'),
            Some('\u{FEB8}'),
        ),
        '\u{0635}' => (
            JoinType::DualJoining,
            '\u{FEB9}',
            '\u{FEBA}',
            Some('\u{FEBB}'),
            Some('\u{FEBC}'),
        ),
        '\u{0636}' => (
            JoinType::DualJoining,
            '\u{FEBD}',
            '\u{FEBE}',
            Some('\u{FEBF}'),
            Some('\u{FEC0}'),
        ),
        '\u{0637}' => (
            JoinType::DualJoining,
            '\u{FEC1}',
            '\u{FEC2}',
            Some('\u{FEC3}'),
            Some('\u{FEC4}'),
        ),
        '\u{0638}' => (
            JoinType::DualJoining,
            '\u{FEC5}',
            '\u{FEC6}',
            Some('\u{FEC7}'),
            Some('\u{FEC8}'),
        ),
        '\u{0639}' => (
            JoinType::DualJoining,
            '\u{FEC9}',
            '\u{FECA}',
            Some('\u{FECB}'),
            Some('\u{FECC}'),
        ),
        '\u{063A}' => (
            JoinType::DualJoining,
            '\u{FECD}',
            '\u{FECE}',
            Some('\u{FECF}'),
            Some('\u{FED0}'),
        ),
        '\u{0640}' => (
            JoinType::DualJoining,
            '\u{0640}',
            '\u{0640}',
            Some('\u{0640}'),
            Some('\u{0640}'),
        ),
        '\u{0641}' => (
            JoinType::DualJoining,
            '\u{FED1}',
            '\u{FED2}',
            Some('\u{FED3}'),
            Some('\u{FED4}'),
        ),
        '\u{0642}' => (
            JoinType::DualJoining,
            '\u{FED5}',
            '\u{FED6}',
            Some('\u{FED7}'),
            Some('\u{FED8}'),
        ),
        '\u{0643}' => (
            JoinType::DualJoining,
            '\u{FED9}',
            '\u{FEDA}',
            Some('\u{FEDB}'),
            Some('\u{FEDC}'),
        ),
        '\u{0644}' => (
            JoinType::DualJoining,
            '\u{FEDD}',
            '\u{FEDE}',
            Some('\u{FEDF}'),
            Some('\u{FEE0}'),
        ),
        '\u{0645}' => (
            JoinType::DualJoining,
            '\u{FEE1}',
            '\u{FEE2}',
            Some('\u{FEE3}'),
            Some('\u{FEE4}'),
        ),
        '\u{0646}' => (
            JoinType::DualJoining,
            '\u{FEE5}',
            '\u{FEE6}',
            Some('\u{FEE7}'),
            Some('\u{FEE8}'),
        ),
        '\u{0647}' => (
            JoinType::DualJoining,
            '\u{FEE9}',
            '\u{FEEA}',
            Some('\u{FEEB}'),
            Some('\u{FEEC}'),
        ),
        '\u{0648}' => (JoinType::RightJoining, '\u{FEED}', '\u{FEEE}', None, None),
        '\u{0649}' => (JoinType::RightJoining, '\u{FEEF}', '\u{FEF0}', None, None),
        '\u{064A}' => (
            JoinType::DualJoining,
            '\u{FEF1}',
            '\u{FEF2}',
            Some('\u{FEF3}'),
            Some('\u{FEF4}'),
        ),
        '\u{067E}' => (
            JoinType::DualJoining,
            '\u{FB56}',
            '\u{FB57}',
            Some('\u{FB58}'),
            Some('\u{FB59}'),
        ),
        '\u{0686}' => (
            JoinType::DualJoining,
            '\u{FB7A}',
            '\u{FB7B}',
            Some('\u{FB7C}'),
            Some('\u{FB7D}'),
        ),
        '\u{0698}' => (JoinType::RightJoining, '\u{FB8A}', '\u{FB8B}', None, None),
        '\u{06A9}' => (
            JoinType::DualJoining,
            '\u{FB8E}',
            '\u{FB8F}',
            Some('\u{FB90}'),
            Some('\u{FB91}'),
        ),
        '\u{06AF}' => (
            JoinType::DualJoining,
            '\u{FB92}',
            '\u{FB93}',
            Some('\u{FB94}'),
            Some('\u{FB95}'),
        ),
        '\u{06CC}' => (
            JoinType::DualJoining,
            '\u{FBFC}',
            '\u{FBFD}',
            Some('\u{FBFE}'),
            Some('\u{FBFF}'),
        ),
        _ => return None,
    };
    Some((
        jt,
        ArabicForms {
            isolated: iso,
            final_form: fin,
            initial: ini,
            medial: med,
        },
    ))
}

fn join_type_of(c: char) -> JoinType {
    if is_transparent_arabic(c) {
        JoinType::Transparent
    } else if let Some((jt, _)) = arabic_forms(c) {
        jt
    } else {
        JoinType::NonJoining
    }
}

fn lam_alef_ligature(alef: char, joins_right: bool) -> Option<char> {
    match alef {
        '\u{0622}' => Some(if joins_right { '\u{FEF6}' } else { '\u{FEF5}' }),
        '\u{0623}' => Some(if joins_right { '\u{FEF8}' } else { '\u{FEF7}' }),
        '\u{0625}' => Some(if joins_right { '\u{FEFA}' } else { '\u{FEF9}' }),
        '\u{0627}' => Some(if joins_right { '\u{FEFC}' } else { '\u{FEFB}' }),
        _ => None,
    }
}

/// Converts Arabic characters into Presentation Forms-B (isolated/initial/medial/final)
/// and applies mandatory Lam+Alef ligatures.
pub fn shape_arabic(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return String::new();
    }

    let join_types: Vec<JoinType> = chars.iter().copied().map(join_type_of).collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        let jt = join_types[i];

        if jt == JoinType::Transparent || jt == JoinType::NonJoining {
            if let Some((_, forms)) = arabic_forms(ch) {
                out.push(forms.isolated);
            } else {
                out.push(ch);
            }
            i += 1;
            continue;
        }

        // Find previous non-transparent character.
        let prev_jt = (0..i)
            .rev()
            .map(|idx| join_types[idx])
            .find(|&t| t != JoinType::Transparent)
            .unwrap_or(JoinType::NonJoining);
        let joins_right = prev_jt == JoinType::DualJoining;

        // Check mandatory Lam + Alef ligature (skipping transparent combining marks).
        if ch == '\u{0644}' {
            if let Some(next_idx) =
                ((i + 1)..chars.len()).find(|&idx| join_types[idx] != JoinType::Transparent)
            {
                if let Some(lig) = lam_alef_ligature(chars[next_idx], joins_right) {
                    out.push(lig);
                    for &mark in &chars[(i + 1)..next_idx] {
                        out.push(mark);
                    }
                    i = next_idx + 1;
                    continue;
                }
            }
        }

        // Find next non-transparent character.
        let next_jt = ((i + 1)..chars.len())
            .map(|idx| join_types[idx])
            .find(|&t| t != JoinType::Transparent)
            .unwrap_or(JoinType::NonJoining);
        let joins_left = jt == JoinType::DualJoining
            && matches!(next_jt, JoinType::DualJoining | JoinType::RightJoining);

        if let Some((_, forms)) = arabic_forms(ch) {
            let shaped = match (joins_right, joins_left) {
                (true, true) => forms.medial.unwrap_or(forms.final_form),
                (true, false) => forms.final_form,
                (false, true) => forms.initial.unwrap_or(forms.isolated),
                (false, false) => forms.isolated,
            };
            out.push(shaped);
        } else {
            out.push(ch);
        }
        i += 1;
    }

    out
}

fn nearest_existing_ancestor(path: &Path) -> Option<PathBuf> {
    for ancestor in path.ancestors() {
        if ancestor.exists() {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

fn arm_language_watches(watcher: &Arc<Mutex<Option<RecommendedWatcher>>>, language_file: &Path) {
    let Ok(mut guard) = watcher.lock() else {
        return;
    };
    let Some(w) = guard.as_mut() else {
        return;
    };

    let mut targets = Vec::new();
    if let Some(anc) = nearest_existing_ancestor(language_file) {
        targets.push(anc);
    }
    if let Some(parent) = language_file.parent() {
        targets.push(parent.to_path_buf());
    }
    targets.push(language_file.to_path_buf());

    let mut seen = HashSet::new();
    for target in targets {
        if !seen.insert(target.clone()) {
            continue;
        }
        let _ = w.unwatch(&target);
        if target.exists() {
            let _ = w.watch(&target, RecursiveMode::NonRecursive);
        }
    }
}

fn run_language_watch_loop(
    rx: mpsc::Receiver<WatchMsg>,
    watcher: Arc<Mutex<Option<RecommendedWatcher>>>,
    language_file: PathBuf,
    language: Arc<RwLock<String>>,
    on_change: Option<Arc<dyn Fn() + Send + Sync>>,
    stop_flag: Arc<AtomicBool>,
) {
    loop {
        match rx.recv() {
            Ok(WatchMsg::Stop) | Err(_) => break,
            Ok(WatchMsg::Fs) => {
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                let start = Instant::now();
                let mut deadline = start + DEBOUNCE_WINDOW;
                loop {
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    match rx.recv_timeout(deadline - now) {
                        Ok(WatchMsg::Stop) => return,
                        Ok(WatchMsg::Fs) => {
                            deadline = (Instant::now() + DEBOUNCE_WINDOW)
                                .min(start + Duration::from_millis(200));
                        }
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }

                arm_language_watches(&watcher, &language_file);
                let next = read_language(&language_file);
                let changed = {
                    let mut guard = language.write().expect("translator language lock poisoned");
                    if *guard != next {
                        *guard = next;
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    if let Some(cb) = &on_change {
                        cb();
                    }
                }
            }
        }
    }
}
