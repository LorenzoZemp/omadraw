use crate::model::PaletteColor;
use egui::Color32;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, ErrorKind};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const DEBOUNCE_WINDOW: Duration = Duration::from_millis(80);
const MAX_DEBOUNCE_WAIT: Duration = Duration::from_millis(250);
const SOCKET_READ_TIMEOUT: Duration = Duration::from_millis(400);
const SOCKET_RECONNECT_DELAY: Duration = Duration::from_millis(500);

/// Parsed Omarchy theme color palette and light/dark mode flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemePalette {
    pub colors: HashMap<String, [u8; 3]>,
    pub light: bool,
}

impl Default for ThemePalette {
    fn default() -> Self {
        fallback_dark_palette()
    }
}

impl ThemePalette {
    /// Returns the RGB triplet for a named color key if present.
    pub fn color(&self, key: &str) -> Option<[u8; 3]> {
        self.colors.get(key).copied()
    }
}

/// Immutable snapshot of the active Omarchy theme and Hyprland corner rounding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeSnapshot {
    pub colors: HashMap<String, [u8; 3]>,
    pub light: bool,
    pub radius: u8,
}

impl Default for ThemeSnapshot {
    fn default() -> Self {
        let palette = fallback_dark_palette();
        Self {
            colors: palette.colors,
            light: palette.light,
            radius: 0,
        }
    }
}

impl ThemeSnapshot {
    /// Builds a snapshot from a parsed palette and corner radius.
    pub fn from_palette(palette: ThemePalette, radius: u8) -> Self {
        Self {
            colors: palette.colors,
            light: palette.light,
            radius,
        }
    }

    /// Returns the raw RGB triplet for `key` if present.
    pub fn color_rgb(&self, key: &str) -> Option<[u8; 3]> {
        self.colors.get(key).copied()
    }

    /// Returns the `egui::Color32` for `key` if present.
    pub fn color(&self, key: &str) -> Option<Color32> {
        self.color_rgb(key).map(rgb_to_color32)
    }

    /// Primary accent color.
    pub fn accent(&self) -> Color32 {
        self.color("accent")
            .unwrap_or_else(|| Color32::from_rgb(0xFF, 0xD6, 0x0A))
    }

    /// High-contrast foreground color (black or white) for text on `bg`.
    pub fn contrast_fg_for(bg: Color32) -> Color32 {
        if relative_luminance([bg.r(), bg.g(), bg.b()]) > 0.179 {
            Color32::BLACK
        } else {
            Color32::WHITE
        }
    }

    /// High-contrast foreground color (black or white) for text on `accent()`.
    pub fn accent_foreground(&self) -> Color32 {
        Self::contrast_fg_for(self.accent())
    }

    /// Returns a readable primary text color on `bg`, falling back to black/white if needed.
    pub fn readable_on(&self, bg: Color32) -> Color32 {
        let fg = self.foreground();
        if contrast_ratio(fg, bg) >= 4.5 {
            fg
        } else {
            Self::contrast_fg_for(bg)
        }
    }

    /// Secondary text color guaranteed to meet WCAG AA contrast (`>= 4.5`) on UI surfaces.
    pub fn readable_muted(&self) -> Color32 {
        let surf = self.surface_bg();
        let bg = self.background();
        let target = self.readable_on(surf);
        let start = color32_to_rgb(self.muted());
        let end = color32_to_rgb(target);
        for step in 0..=20 {
            let t = step as f32 / 20.0;
            let candidate = rgb_to_color32(lerp_rgb(start, end, t));
            if contrast_ratio(candidate, surf) >= 4.5 && contrast_ratio(candidate, bg) >= 4.5 {
                return candidate;
            }
        }
        target
    }

    /// Canvas / window background color.
    pub fn background(&self) -> Color32 {
        self.color("background")
            .unwrap_or_else(|| Color32::from_rgb(0x0e, 0x0e, 0x10))
    }

    /// Primary foreground / ink color.
    pub fn foreground(&self) -> Color32 {
        self.color("foreground")
            .unwrap_or_else(|| Color32::from_rgb(0xe6, 0xe6, 0xe9))
    }

    /// Selection highlight fill color.
    pub fn selection(&self) -> Color32 {
        self.color("selection")
            .unwrap_or_else(|| Color32::from_rgb(0x3a, 0x3a, 0x40))
    }

    /// Muted / secondary text and icon color.
    pub fn muted(&self) -> Color32 {
        self.color("muted")
            .unwrap_or_else(|| Color32::from_rgb(0x5c, 0x5c, 0x66))
    }

    /// Elevated UI panel/toolbar background derived from the active theme.
    pub fn surface_bg(&self) -> Color32 {
        let bg = color32_to_rgb(self.background());
        let fg = color32_to_rgb(self.foreground());
        if let Some(lighter) = self.color_rgb("lighter_background") {
            if lighter != bg {
                return rgb_to_color32(lighter);
            }
        }
        let t = if self.light { 0.04 } else { 0.07 };
        rgb_to_color32(lerp_rgb(bg, fg, t))
    }

    /// Subtle UI border color for panels and controls.
    pub fn surface_border(&self) -> Color32 {
        let bg = color32_to_rgb(self.background());
        let muted = color32_to_rgb(self.muted());
        rgb_to_color32(lerp_rgb(bg, muted, 0.5))
    }

    /// Resolves a semantic `PaletteColor` to a theme `Color32`.
    pub fn palette_color(&self, color: PaletteColor) -> Color32 {
        match color {
            PaletteColor::Foreground => self.foreground(),
            PaletteColor::Accent => self.accent(),
            PaletteColor::Red => self
                .color("red")
                .unwrap_or_else(|| Color32::from_rgb(0xf7, 0x76, 0x8e)),
            PaletteColor::Orange => self
                .color("orange")
                .unwrap_or_else(|| Color32::from_rgb(0xff, 0x9e, 0x64)),
            PaletteColor::Yellow => self
                .color("yellow")
                .unwrap_or_else(|| Color32::from_rgb(0xe0, 0xaf, 0x68)),
            PaletteColor::Green => self
                .color("green")
                .unwrap_or_else(|| Color32::from_rgb(0x9e, 0xce, 0x6a)),
            PaletteColor::Cyan => self
                .color("cyan")
                .unwrap_or_else(|| Color32::from_rgb(0x7d, 0xcf, 0xff)),
            PaletteColor::Blue => self
                .color("blue")
                .unwrap_or_else(|| Color32::from_rgb(0x7a, 0xa2, 0xf7)),
            PaletteColor::Magenta => self
                .color("magenta")
                .unwrap_or_else(|| Color32::from_rgb(0xbb, 0x9a, 0xf7)),
            PaletteColor::Muted => self.muted(),
        }
    }

    /// Soft, readable sticky-note background tint preserving contrast with `foreground()`.
    pub fn note_bg(&self, color: PaletteColor) -> Color32 {
        let bg = color32_to_rgb(self.background());
        let target = color32_to_rgb(self.palette_color(color));
        let factor = match color {
            PaletteColor::Foreground | PaletteColor::Muted => {
                if self.light {
                    0.12
                } else {
                    0.20
                }
            }
            _ => {
                if self.light {
                    0.22
                } else {
                    0.24
                }
            }
        };
        rgb_to_color32(lerp_rgb(bg, target, factor))
    }
}

/// Computes WCAG 2.x relative luminance in `[0.0, 1.0]` for an sRGB `[r, g, b]` color.
pub fn relative_luminance(rgb: [u8; 3]) -> f32 {
    fn linearize(c: u8) -> f32 {
        let s = c as f32 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * linearize(rgb[0]) + 0.7152 * linearize(rgb[1]) + 0.0722 * linearize(rgb[2])
}

/// Computes WCAG 2.x contrast ratio in `[1.0, 21.0]` between two colors.
pub fn contrast_ratio(a: Color32, b: Color32) -> f32 {
    let la = relative_luminance([a.r(), a.g(), a.b()]);
    let lb = relative_luminance([b.r(), b.g(), b.b()]);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Returns the default dark fallback palette.
fn fallback_dark_palette() -> ThemePalette {
    let mut colors = HashMap::new();
    colors.insert("background".to_string(), [0x0e, 0x0e, 0x10]);
    colors.insert("foreground".to_string(), [0xe6, 0xe6, 0xe9]);
    colors.insert("accent".to_string(), [0xFF, 0xD6, 0x0A]);
    colors.insert("selection".to_string(), [0x3a, 0x3a, 0x40]);
    colors.insert("muted".to_string(), [0x5c, 0x5c, 0x66]);
    colors.insert("red".to_string(), [0xf7, 0x76, 0x8e]);
    colors.insert("green".to_string(), [0x9e, 0xce, 0x6a]);
    colors.insert("yellow".to_string(), [0xe0, 0xaf, 0x68]);
    colors.insert("orange".to_string(), [0xff, 0x9e, 0x64]);
    colors.insert("blue".to_string(), [0x7a, 0xa2, 0xf7]);
    colors.insert("magenta".to_string(), [0xbb, 0x9a, 0xf7]);
    colors.insert("cyan".to_string(), [0x7d, 0xcf, 0xff]);
    ThemePalette {
        colors,
        light: false,
    }
}

/// Reads and resolves an Omarchy `colors.toml` file, falling back to the default dark palette.
pub fn read_theme_colors(path: &Path) -> ThemePalette {
    let Ok(content) = std::fs::read_to_string(path) else {
        return fallback_dark_palette();
    };
    parse_theme_colors(&content)
}

fn parse_theme_colors(content: &str) -> ThemePalette {
    let mut raw_colors: HashMap<String, [u8; 3]> = HashMap::new();
    let mut explicit_mode: Option<bool> = None;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((lhs, rhs)) = trimmed.split_once('=') else {
            continue;
        };
        let key = lhs.trim().to_ascii_lowercase();
        let Some(val) = extract_toml_value(rhs) else {
            continue;
        };
        if key == "mode" {
            match val.to_ascii_lowercase().as_str() {
                "light" => explicit_mode = Some(true),
                "dark" => explicit_mode = Some(false),
                _ => {}
            }
            continue;
        }
        if let Some(rgb) = parse_hex_rgb(&val) {
            raw_colors.insert(key, rgb);
        }
    }

    if raw_colors.is_empty() && explicit_mode.is_none() {
        return fallback_dark_palette();
    }

    let defaults = fallback_dark_palette();
    let mut resolved = raw_colors.clone();

    let resolve_key = |raw: &HashMap<String, [u8; 3]>, aliases: &[&str], default_key: &str| {
        for alias in aliases {
            if let Some(&rgb) = raw.get(*alias) {
                return rgb;
            }
        }
        defaults.colors[default_key]
    };

    let bg = resolve_key(&raw_colors, &["background", "bg", "color0"], "background");
    let fg = resolve_key(&raw_colors, &["foreground", "fg", "color7"], "foreground");
    let accent = resolve_key(&raw_colors, &["accent"], "accent");
    let red = resolve_key(&raw_colors, &["red", "color1"], "red");
    let green = resolve_key(&raw_colors, &["green", "color2"], "green");
    let yellow = resolve_key(&raw_colors, &["yellow", "color3"], "yellow");
    let blue = resolve_key(&raw_colors, &["blue", "color4"], "blue");
    let magenta = resolve_key(&raw_colors, &["magenta", "color5", "purple"], "magenta");
    let cyan = resolve_key(&raw_colors, &["cyan", "color6"], "cyan");
    let muted = resolve_key(
        &raw_colors,
        &["muted", "color8", "dark_foreground"],
        "muted",
    );
    let selection = if let Some(&rgb) = raw_colors
        .get("selection")
        .or_else(|| raw_colors.get("selection_background"))
        .or_else(|| raw_colors.get("color8"))
    {
        rgb
    } else if raw_colors.contains_key("background")
        || raw_colors.contains_key("bg")
        || raw_colors.contains_key("color0")
    {
        bg
    } else {
        defaults.colors["selection"]
    };
    let orange = if let Some(&rgb) = raw_colors.get("orange") {
        rgb
    } else if raw_colors.contains_key("yellow") || raw_colors.contains_key("color3") {
        yellow
    } else {
        defaults.colors["orange"]
    };

    resolved.insert("background".to_string(), bg);
    resolved.insert("foreground".to_string(), fg);
    resolved.insert("accent".to_string(), accent);
    resolved.insert("red".to_string(), red);
    resolved.insert("green".to_string(), green);
    resolved.insert("yellow".to_string(), yellow);
    resolved.insert("blue".to_string(), blue);
    resolved.insert("magenta".to_string(), magenta);
    resolved.insert("cyan".to_string(), cyan);
    resolved.insert("muted".to_string(), muted);
    resolved.insert("selection".to_string(), selection);
    resolved.insert("orange".to_string(), orange);

    if !resolved.contains_key("lighter_background") {
        resolved.insert("lighter_background".to_string(), lerp_rgb(bg, fg, 0.07));
    }
    if !resolved.contains_key("dark_background") {
        resolved.insert("dark_background".to_string(), lerp_rgb(bg, [0, 0, 0], 0.15));
    }
    if !resolved.contains_key("darker_background") {
        resolved.insert(
            "darker_background".to_string(),
            lerp_rgb(bg, [0, 0, 0], 0.30),
        );
    }

    let light = explicit_mode.unwrap_or_else(|| relative_luminance(bg) > 0.5);

    ThemePalette {
        colors: resolved,
        light,
    }
}

fn extract_toml_value(rhs: &str) -> Option<String> {
    let rhs = rhs.trim();
    if rhs.is_empty() || rhs.starts_with('#') && !is_hex_prefix(rhs) {
        return None;
    }

    if let Some(quote) = rhs.chars().next().filter(|&c| c == '"' || c == '\'') {
        let rest = &rhs[quote.len_utf8()..];
        let end = rest.find(quote)?;
        return Some(rest[..end].trim().to_string());
    }

    // Bare value: may start with `#RRGGBB` and have a trailing `# comment`.
    let token = if let Some(after_hash) = rhs.strip_prefix('#') {
        let end = after_hash
            .find(|c: char| c.is_whitespace() || c == '#')
            .map(|i| 1 + i)
            .unwrap_or(rhs.len());
        &rhs[..end]
    } else {
        rhs.split('#').next().unwrap_or("").trim()
    };

    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

fn is_hex_prefix(s: &str) -> bool {
    let rest = s.strip_prefix('#').unwrap_or("");
    let hex_len = rest.chars().take_while(|c| c.is_ascii_hexdigit()).count();
    hex_len == 6 || hex_len == 3
}

fn parse_hex_rgb(raw: &str) -> Option<[u8; 3]> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some([r, g, b])
    } else if hex.len() == 3 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
        let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
        let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
        Some([r, g, b])
    } else {
        None
    }
}

fn rgb_to_color32(rgb: [u8; 3]) -> Color32 {
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}

fn color32_to_rgb(c: Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

fn lerp_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 {
        ((x as f32) + ((y as f32) - (x as f32)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2])]
}

enum WatchMsg {
    Fs,
    Stop,
}

/// Live Omarchy theme and Hyprland rounding controller with zero-polling file and socket watchers.
pub struct OmarchyTheme {
    theme_dir: PathBuf,
    snapshot: Arc<RwLock<ThemeSnapshot>>,
    on_change: Option<Arc<dyn Fn() + Send + Sync>>,
    stop_flag: Arc<AtomicBool>,
    stop_cond: Arc<(Mutex<bool>, Condvar)>,
    active_socket: Arc<Mutex<Option<UnixStream>>>,
    watch_tx: mpsc::Sender<WatchMsg>,
    watcher: Arc<Mutex<Option<RecommendedWatcher>>>,
    watch_thread: Option<JoinHandle<()>>,
    socket_thread: Option<JoinHandle<()>>,
}

impl OmarchyTheme {
    /// Creates a new live theme watcher.
    ///
    /// - `theme_dir`: defaults to `$HOME/.local/state/omarchy/current`.
    /// - `hyprctl_bin`: explicit path to `hyprctl` (or uses `"hyprctl"` when
    ///   `HYPRLAND_INSTANCE_SIGNATURE` is set).
    /// - `hypr_socket`: explicit path to Hyprland `.socket2.sock` (or uses
    ///   `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket2.sock` when env vars exist).
    /// - `on_change`: optional callback invoked whenever colors, mode, or radius change.
    pub fn new(
        theme_dir: Option<PathBuf>,
        hyprctl_bin: Option<PathBuf>,
        hypr_socket: Option<PathBuf>,
        on_change: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let theme_dir = theme_dir.unwrap_or_else(default_theme_dir);
        let initial_palette = load_palette_from_dir(&theme_dir);

        let effective_hyprctl = hyprctl_bin.or_else(|| {
            std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").map(|_| PathBuf::from("hyprctl"))
        });

        let initial_radius = effective_hyprctl
            .as_deref()
            .and_then(query_hypr_rounding)
            .unwrap_or(0);

        let snapshot = Arc::new(RwLock::new(ThemeSnapshot::from_palette(
            initial_palette,
            initial_radius,
        )));

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_cond = Arc::new((Mutex::new(false), Condvar::new()));
        let active_socket = Arc::new(Mutex::new(None));

        let (watch_tx, watch_rx) = mpsc::channel::<WatchMsg>();
        let fs_tx = watch_tx.clone();
        let watcher = notify::recommended_watcher(move |_res| {
            let _ = fs_tx.send(WatchMsg::Fs);
        })
        .ok();
        let watcher = Arc::new(Mutex::new(watcher));

        arm_theme_watches(&watcher, &theme_dir);

        let watch_thread = {
            let theme_dir = theme_dir.clone();
            let snapshot = Arc::clone(&snapshot);
            let on_change = on_change.clone();
            let stop_flag = Arc::clone(&stop_flag);
            let watcher = Arc::clone(&watcher);
            thread::Builder::new()
                .name("omadraw-theme-watch".to_string())
                .spawn(move || {
                    run_theme_watch_loop(
                        watch_rx, watcher, theme_dir, snapshot, on_change, stop_flag,
                    );
                })
                .ok()
        };

        let effective_socket = hypr_socket.or_else(default_hypr_socket);
        let socket_thread = if let Some(sock_path) = effective_socket {
            let snapshot = Arc::clone(&snapshot);
            let on_change = on_change.clone();
            let stop_flag = Arc::clone(&stop_flag);
            let stop_cond = Arc::clone(&stop_cond);
            let active_socket = Arc::clone(&active_socket);
            let hyprctl = effective_hyprctl.unwrap_or_else(|| PathBuf::from("hyprctl"));
            thread::Builder::new()
                .name("omadraw-hypr-socket".to_string())
                .spawn(move || {
                    run_hypr_socket_loop(
                        sock_path,
                        hyprctl,
                        snapshot,
                        on_change,
                        stop_flag,
                        stop_cond,
                        active_socket,
                    );
                })
                .ok()
        } else {
            None
        };

        Self {
            theme_dir,
            snapshot,
            on_change,
            stop_flag,
            stop_cond,
            active_socket,
            watch_tx,
            watcher,
            watch_thread,
            socket_thread,
        }
    }

    /// Returns a cloned copy of the current `ThemeSnapshot`.
    pub fn snapshot(&self) -> ThemeSnapshot {
        self.snapshot
            .read()
            .expect("theme snapshot lock poisoned")
            .clone()
    }

    /// Re-reads the theme palette from `theme_dir` immediately.
    pub fn reload_now(&self) {
        let palette = load_palette_from_dir(&self.theme_dir);
        let changed = {
            let mut guard = self.snapshot.write().expect("theme snapshot lock poisoned");
            let updated = ThemeSnapshot::from_palette(palette, guard.radius);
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

    /// Overrides the corner radius (intended for tests).
    pub fn set_radius_for_test(&self, radius: u8) {
        let changed = {
            let mut guard = self.snapshot.write().expect("theme snapshot lock poisoned");
            if guard.radius != radius {
                guard.radius = radius;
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

    /// Replaces the current theme snapshot directly (intended for tests/previews).
    pub fn set_snapshot_for_test(&self, snap: ThemeSnapshot) {
        let mut guard = self.snapshot.write().expect("theme snapshot lock poisoned");
        *guard = snap;
    }

    /// Returns the current Hyprland rounding radius in pixels.
    pub fn radius(&self) -> u8 {
        self.snapshot
            .read()
            .expect("theme snapshot lock poisoned")
            .radius
    }

    /// Returns whether the active theme is a light theme.
    pub fn light(&self) -> bool {
        self.snapshot
            .read()
            .expect("theme snapshot lock poisoned")
            .light
    }

    /// Returns the watched theme directory.
    pub fn theme_dir(&self) -> &Path {
        &self.theme_dir
    }
}

impl Drop for OmarchyTheme {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        {
            let (lock, cvar) = &*self.stop_cond;
            if let Ok(mut stopped) = lock.lock() {
                *stopped = true;
                cvar.notify_all();
            }
        }
        if let Ok(mut stream_guard) = self.active_socket.lock() {
            if let Some(stream) = stream_guard.take() {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
        let _ = self.watch_tx.send(WatchMsg::Stop);
        if let Ok(mut w) = self.watcher.lock() {
            w.take();
        }
        if let Some(handle) = self.watch_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.socket_thread.take() {
            let _ = handle.join();
        }
    }
}

fn default_theme_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local/state/omarchy/current")
}

fn default_hypr_socket() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    Some(
        PathBuf::from(runtime)
            .join("hypr")
            .join(sig)
            .join(".socket2.sock"),
    )
}

fn resolve_colors_path(theme_dir: &Path) -> PathBuf {
    let primary = theme_dir.join("theme").join("colors.toml");
    if primary.exists() {
        return primary;
    }
    let direct = theme_dir.join("colors.toml");
    if direct.exists() {
        return direct;
    }
    primary
}

fn load_palette_from_dir(theme_dir: &Path) -> ThemePalette {
    let path = resolve_colors_path(theme_dir);
    read_theme_colors(&path)
}

fn nearest_existing_ancestor(path: &Path) -> Option<PathBuf> {
    for ancestor in path.ancestors() {
        if ancestor.exists() {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

fn arm_theme_watches(watcher: &Arc<Mutex<Option<RecommendedWatcher>>>, theme_dir: &Path) {
    let Ok(mut guard) = watcher.lock() else {
        return;
    };
    let Some(w) = guard.as_mut() else {
        return;
    };

    let theme_subdir = theme_dir.join("theme");
    let colors_primary = theme_subdir.join("colors.toml");
    let colors_direct = theme_dir.join("colors.toml");

    let mut targets = Vec::new();
    if let Some(anc) = nearest_existing_ancestor(&colors_primary) {
        targets.push(anc);
    }
    targets.push(theme_dir.to_path_buf());
    targets.push(theme_subdir.clone());
    targets.push(colors_primary);
    targets.push(colors_direct);

    let mut seen = HashSet::new();
    for target in targets {
        if !seen.insert(target.clone()) {
            continue;
        }
        // Unwatch first so replaced symlinks/inodes bind cleanly to the new target.
        let _ = w.unwatch(&target);
        if target.exists() {
            let _ = w.watch(&target, RecursiveMode::NonRecursive);
        }
    }
}

fn run_theme_watch_loop(
    rx: mpsc::Receiver<WatchMsg>,
    watcher: Arc<Mutex<Option<RecommendedWatcher>>>,
    theme_dir: PathBuf,
    snapshot: Arc<RwLock<ThemeSnapshot>>,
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

                arm_theme_watches(&watcher, &theme_dir);
                let palette = load_palette_from_dir(&theme_dir);
                let changed = {
                    let mut guard = snapshot.write().expect("theme snapshot lock poisoned");
                    let updated = ThemeSnapshot::from_palette(palette, guard.radius);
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

fn query_hypr_rounding(hyprctl_bin: &Path) -> Option<u8> {
    let output = Command::new(hyprctl_bin)
        .args(["getoption", "decoration:rounding", "-j"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    let int_val = parsed.get("int")?.as_i64()?;
    Some(int_val.clamp(0, 255) as u8)
}

fn wait_or_stop(stop_flag: &AtomicBool, stop_cond: &(Mutex<bool>, Condvar), dur: Duration) -> bool {
    if stop_flag.load(Ordering::SeqCst) {
        return true;
    }
    let (lock, cvar) = stop_cond;
    if let Ok(guard) = lock.lock() {
        if *guard || stop_flag.load(Ordering::SeqCst) {
            return true;
        }
        let (guard, _) = cvar
            .wait_timeout(guard, dur)
            .unwrap_or_else(|e| e.into_inner());
        return *guard || stop_flag.load(Ordering::SeqCst);
    }
    stop_flag.load(Ordering::SeqCst)
}

fn run_hypr_socket_loop(
    sock_path: PathBuf,
    hyprctl_bin: PathBuf,
    snapshot: Arc<RwLock<ThemeSnapshot>>,
    on_change: Option<Arc<dyn Fn() + Send + Sync>>,
    stop_flag: Arc<AtomicBool>,
    stop_cond: Arc<(Mutex<bool>, Condvar)>,
    active_socket: Arc<Mutex<Option<UnixStream>>>,
) {
    while !stop_flag.load(Ordering::SeqCst) {
        match UnixStream::connect(&sock_path) {
            Ok(stream) => {
                let _ = stream.set_read_timeout(Some(SOCKET_READ_TIMEOUT));
                if let Ok(dup) = stream.try_clone() {
                    if let Ok(mut guard) = active_socket.lock() {
                        *guard = Some(dup);
                    }
                }

                let mut reader = BufReader::new(stream);
                let mut line = String::new();
                while !stop_flag.load(Ordering::SeqCst) {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) => break,
                        Ok(_) => {
                            if line.trim_start().starts_with("configreloaded>>") {
                                if let Some(new_radius) = query_hypr_rounding(&hyprctl_bin) {
                                    let changed = {
                                        let mut guard =
                                            snapshot.write().expect("theme snapshot lock poisoned");
                                        if guard.radius != new_radius {
                                            guard.radius = new_radius;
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
                        Err(e)
                            if e.kind() == ErrorKind::WouldBlock
                                || e.kind() == ErrorKind::TimedOut
                                || e.kind() == ErrorKind::Interrupted =>
                        {
                            continue;
                        }
                        Err(_) => break,
                    }
                }

                if let Ok(mut guard) = active_socket.lock() {
                    guard.take();
                }
                if wait_or_stop(&stop_flag, &stop_cond, SOCKET_RECONNECT_DELAY) {
                    break;
                }
            }
            Err(_) => {
                if wait_or_stop(&stop_flag, &stop_cond, SOCKET_RECONNECT_DELAY) {
                    break;
                }
            }
        }
    }
}
