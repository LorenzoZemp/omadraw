use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const DEBOUNCE_WINDOW: Duration = Duration::from_millis(80);
const MAX_DEBOUNCE_WAIT: Duration = Duration::from_millis(250);

/// Immutable snapshot of the user's active system font resolved via Fontconfig.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemFontSnapshot {
    pub family: Option<String>,
    pub regular_path: Option<PathBuf>,
    pub bold_path: Option<PathBuf>,
}

fn is_supported_font_path(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ttf") || ext.eq_ignore_ascii_case("otf"))
}

fn query_fc_match(
    pattern: &str,
    fontconfig_dir: Option<&Path>,
    fc_match_bin: Option<&Path>,
) -> Option<(String, PathBuf)> {
    let bin = fc_match_bin.unwrap_or_else(|| Path::new("fc-match"));
    let mut cmd = Command::new(bin);
    cmd.args(["-s", pattern, "-f", "%{family[0]}\t%{file}\n"]);
    if let Some(cfg_home) = fontconfig_dir.and_then(Path::parent) {
        cmd.env("XDG_CONFIG_HOME", cfg_home);
    }
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((family_raw, file_raw)) = trimmed.split_once('\t') else {
            continue;
        };
        let file = PathBuf::from(file_raw.trim());
        if is_supported_font_path(&file) {
            let family = family_raw
                .split(',')
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("monospace")
                .to_string();
            return Some((family, file));
        }
    }
    None
}

/// Resolves the user's active system font via `fc-match` on the `monospace` alias.
pub fn resolve_system_font(
    fontconfig_dir: Option<&Path>,
    fc_match_bin: Option<&Path>,
) -> SystemFontSnapshot {
    let regular = query_fc_match("monospace", fontconfig_dir, fc_match_bin);
    let bold = query_fc_match("monospace:weight=bold", fontconfig_dir, fc_match_bin);
    SystemFontSnapshot {
        family: regular.as_ref().map(|(fam, _)| fam.clone()),
        regular_path: regular.map(|(_, p)| p),
        bold_path: bold.map(|(_, p)| p),
    }
}

enum WatchMsg {
    Fs,
    Stop,
}

/// Live Fontconfig system font watcher with zero-polling `notify` updates.
pub struct SystemFont {
    fontconfig_dir: PathBuf,
    fc_match_bin: Option<PathBuf>,
    explicit_dir: bool,
    snapshot: Arc<RwLock<SystemFontSnapshot>>,
    on_change: Option<Arc<dyn Fn() + Send + Sync>>,
    stop_flag: Arc<AtomicBool>,
    watch_tx: mpsc::Sender<WatchMsg>,
    watcher: Arc<Mutex<Option<RecommendedWatcher>>>,
    watch_thread: Option<JoinHandle<()>>,
}

impl SystemFont {
    /// Creates a new live system font watcher.
    ///
    /// - `fontconfig_dir`: defaults to `$XDG_CONFIG_HOME/fontconfig` or `$HOME/.config/fontconfig`.
    /// - `fc_match_bin`: explicit path to `fc-match` (defaults to `"fc-match"`).
    /// - `on_change`: optional callback invoked whenever the resolved font changes.
    pub fn new(
        fontconfig_dir: Option<PathBuf>,
        fc_match_bin: Option<PathBuf>,
        on_change: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let explicit_dir = fontconfig_dir.is_some();
        let fontconfig_dir = fontconfig_dir.unwrap_or_else(default_fontconfig_dir);
        let initial = resolve_system_font(
            explicit_dir.then_some(fontconfig_dir.as_path()),
            fc_match_bin.as_deref(),
        );
        let snapshot = Arc::new(RwLock::new(initial));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let (watch_tx, watch_rx) = mpsc::channel::<WatchMsg>();
        let fs_tx = watch_tx.clone();
        let watcher = notify::recommended_watcher(move |_res| {
            let _ = fs_tx.send(WatchMsg::Fs);
        })
        .ok();
        let watcher = Arc::new(Mutex::new(watcher));

        arm_font_watches(&watcher, &fontconfig_dir);

        let watch_thread = {
            let fontconfig_dir = fontconfig_dir.clone();
            let fc_match_bin = fc_match_bin.clone();
            let snapshot = Arc::clone(&snapshot);
            let on_change = on_change.clone();
            let stop_flag = Arc::clone(&stop_flag);
            let watcher = Arc::clone(&watcher);
            thread::Builder::new()
                .name("omadraw-font-watch".to_string())
                .spawn(move || {
                    run_font_watch_loop(
                        watch_rx,
                        watcher,
                        fontconfig_dir,
                        fc_match_bin,
                        explicit_dir,
                        snapshot,
                        on_change,
                        stop_flag,
                    );
                })
                .ok()
        };

        Self {
            fontconfig_dir,
            fc_match_bin,
            explicit_dir,
            snapshot,
            on_change,
            stop_flag,
            watch_tx,
            watcher,
            watch_thread,
        }
    }

    /// Returns a cloned copy of the current `SystemFontSnapshot`.
    pub fn snapshot(&self) -> SystemFontSnapshot {
        self.snapshot
            .read()
            .expect("system font snapshot lock poisoned")
            .clone()
    }

    /// Re-queries `fc-match` immediately and notifies if the resolved font changed.
    pub fn reload_now(&self) {
        let updated = resolve_system_font(
            self.explicit_dir.then_some(self.fontconfig_dir.as_path()),
            self.fc_match_bin.as_deref(),
        );
        let changed = {
            let mut guard = self
                .snapshot
                .write()
                .expect("system font snapshot lock poisoned");
            if *guard != updated {
                *guard = updated;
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

    /// Replaces the current snapshot directly (intended for tests/previews).
    pub fn set_snapshot_for_test(&self, snap: SystemFontSnapshot) {
        let mut guard = self
            .snapshot
            .write()
            .expect("system font snapshot lock poisoned");
        *guard = snap;
    }
}

impl Drop for SystemFont {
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

fn default_fontconfig_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("fontconfig");
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config/fontconfig")
}

fn nearest_existing_ancestor(path: &Path) -> Option<PathBuf> {
    for ancestor in path.ancestors() {
        if ancestor.exists() {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

fn arm_font_watches(watcher: &Arc<Mutex<Option<RecommendedWatcher>>>, fontconfig_dir: &Path) {
    let Ok(mut guard) = watcher.lock() else {
        return;
    };
    let Some(w) = guard.as_mut() else {
        return;
    };

    let fonts_conf = fontconfig_dir.join("fonts.conf");
    let conf_d = fontconfig_dir.join("conf.d");
    let mut targets = Vec::new();
    if let Some(anc) = nearest_existing_ancestor(&fonts_conf) {
        targets.push(anc);
    }
    targets.push(fontconfig_dir.to_path_buf());
    targets.push(fonts_conf);
    targets.push(conf_d);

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

#[allow(clippy::too_many_arguments)]
fn run_font_watch_loop(
    rx: mpsc::Receiver<WatchMsg>,
    watcher: Arc<Mutex<Option<RecommendedWatcher>>>,
    fontconfig_dir: PathBuf,
    fc_match_bin: Option<PathBuf>,
    explicit_dir: bool,
    snapshot: Arc<RwLock<SystemFontSnapshot>>,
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
                            let next = Instant::now() + DEBOUNCE_WINDOW;
                            let cap = start + MAX_DEBOUNCE_WAIT;
                            deadline = next.min(cap);
                        }
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }

                arm_font_watches(&watcher, &fontconfig_dir);
                let updated = resolve_system_font(
                    explicit_dir.then_some(fontconfig_dir.as_path()),
                    fc_match_bin.as_deref(),
                );
                let changed = {
                    let mut guard = snapshot
                        .write()
                        .expect("system font snapshot lock poisoned");
                    if *guard != updated {
                        *guard = updated;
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
