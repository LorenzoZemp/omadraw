use omadraw::omarchy::{
    contrast_ratio, plural_category, read_theme_colors, shape_arabic, OmarchyTheme, SystemFont,
    ThemeSnapshot, Translator,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::time::{Duration, Instant};
use tempfile::tempdir;

#[test]
fn colors_toml_parsing_aliases_and_fallback() {
    let dir = tempdir().unwrap();

    // Missing file yields dark fallback with #FFD60A accent.
    let missing = read_theme_colors(&dir.path().join("nope.toml"));
    assert!(!missing.light);
    assert_eq!(missing.color("accent"), Some([0xFF, 0xD6, 0x0A]));
    assert_eq!(missing.color("background"), Some([0x0e, 0x0e, 0x10]));

    // Quoted, bare, and trailing comments + light mode detection + aliases.
    let light_toml = dir.path().join("colors.toml");
    std::fs::write(
        &light_toml,
        r##"
mode = "light"
bg = #eff1f5 # bare hex with comment
fg = "#4c4f69" # quoted hex with comment
accent = "#1e66f5"
color1 = #d20f39
color8 = "#9ca0b0"
"##,
    )
    .unwrap();
    let parsed = read_theme_colors(&light_toml);
    assert!(parsed.light);
    assert_eq!(parsed.color("background"), Some([0xef, 0xf1, 0xf5]));
    assert_eq!(parsed.color("foreground"), Some([0x4c, 0x4f, 0x69]));
    assert_eq!(parsed.color("red"), Some([0xd2, 0x0f, 0x39]));
    assert_eq!(parsed.color("muted"), Some([0x9c, 0xa0, 0xb0]));
}

#[test]
fn live_theme_and_hyprland_socket_configreloaded() {
    let dir = tempdir().unwrap();
    let theme_dir = dir.path().join("current");
    std::fs::create_dir_all(theme_dir.join("theme")).unwrap();
    std::fs::write(
        theme_dir.join("theme/colors.toml"),
        "background = \"#111111\"\nforeground = \"#eeeeee\"\naccent = \"#00ff88\"\n",
    )
    .unwrap();

    let radius_file = dir.path().join("rounding.txt");
    std::fs::write(&radius_file, "6").unwrap();

    let fake_hyprctl = dir.path().join("fake-hyprctl");
    std::fs::write(
        &fake_hyprctl,
        format!(
            "#!/bin/sh\nr=$(cat '{}')\necho \"{{\\\"int\\\": $r}}\"\n",
            radius_file.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&fake_hyprctl, std::fs::Permissions::from_mode(0o755)).unwrap();

    let sock_path = dir.path().join("hypr.sock2");
    let listener = UnixListener::bind(&sock_path).unwrap();

    let server_handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        std::thread::sleep(Duration::from_millis(120));
        let _ = stream.write_all(b"workspace>>2\nconfigreloaded>>\n");
        let _ = stream.flush();
        std::thread::sleep(Duration::from_millis(300));
    });

    let theme = OmarchyTheme::new(
        Some(theme_dir.clone()),
        Some(fake_hyprctl),
        Some(sock_path),
        None,
    );
    assert_eq!(theme.radius(), 6);
    assert_eq!(
        theme.snapshot().accent(),
        egui::Color32::from_rgb(0x00, 0xff, 0x88)
    );

    // Change rounding on disk and wait for `configreloaded>>` event to trigger hyprctl re-query.
    std::fs::write(&radius_file, "14").unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && theme.radius() != 14 {
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(theme.radius(), 14);

    // Update colors.toml and verify live reload via notify watcher.
    std::fs::write(
        theme_dir.join("theme/colors.toml"),
        "mode = \"light\"\nbackground = \"#fafafa\"\nforeground = \"#111111\"\naccent = \"#ff5500\"\n",
    )
    .unwrap();
    let deadline2 = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline2 && !theme.light() {
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(theme.light());
    assert_eq!(
        theme.snapshot().accent(),
        egui::Color32::from_rgb(0xff, 0x55, 0x00)
    );

    let _ = server_handle.join();
}

#[test]
fn live_translator_plurals_and_arabic_shaping() {
    let dir = tempdir().unwrap();
    let lang_file = dir.path().join("omarchy/language");
    std::fs::create_dir_all(lang_file.parent().unwrap()).unwrap();
    std::fs::write(&lang_file, "en\n").unwrap();

    let tr = Translator::new(Some(lang_file.clone()), None);
    assert_eq!(tr.language(), "en");
    assert!(!tr.is_rtl());
    assert_eq!(tr.tr_n("status.shapes_count", 1), "1 shape");
    assert_eq!(tr.tr_n("status.shapes_count", 3), "3 shapes");

    // Switch live to Danish.
    std::fs::write(&lang_file, "da\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && tr.language() != "da" {
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(tr.language(), "da");
    assert!(!tr.is_rtl());
    assert_ne!(tr.tr("file.save"), "Save");

    // Switch live to Arabic and verify RTL + CLDR plurals + contextual shaping.
    std::fs::write(&lang_file, "ar\n").unwrap();
    let deadline2 = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline2 && tr.language() != "ar" {
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(tr.language(), "ar");
    assert!(tr.is_rtl());
    assert_eq!(plural_category("ar", 0), "zero");
    assert_eq!(plural_category("ar", 1), "one");
    assert_eq!(plural_category("ar", 2), "two");
    assert_eq!(plural_category("ar", 5), "few");
    assert_eq!(plural_category("ar", 15), "many");
    assert_eq!(plural_category("ar", 100), "other");

    let shaped = shape_arabic("مرحبا");
    assert_ne!(shaped, "مرحبا");
    assert!(shaped
        .chars()
        .any(|c| ('\u{FE70}'..='\u{FEFF}').contains(&c)));
}

fn collect_placeholders(s: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            if next == b'n' {
                set.insert("%n".to_string());
                i += 2;
                continue;
            }
            if next.is_ascii_digit() {
                set.insert(format!("%{}", next as char));
                i += 2;
                continue;
            }
        }
        i += 1;
    }
    set
}

fn collect_rust_tr_keys(dir: &Path, keys: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            collect_rust_tr_keys(&path, keys);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            let src = std::fs::read_to_string(&path).unwrap();
            for pat in [".tr(\"", ".tr_args(\"", ".tr_n(\""] {
                let mut rest = src.as_str();
                while let Some(idx) = rest.find(pat) {
                    let after = &rest[idx + pat.len()..];
                    if let Some(end) = after.find('"') {
                        let key = &after[..end];
                        if !key.is_empty() && !key.contains('\\') {
                            keys.insert(key.to_string());
                        }
                    }
                    rest = after;
                }
            }
        }
    }
}

#[test]
fn i18n_catalog_parity_and_placeholders() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let en_raw = std::fs::read_to_string(root.join("src/ui/i18n/en.json")).unwrap();
    let da_raw = std::fs::read_to_string(root.join("src/ui/i18n/da.json")).unwrap();
    let ar_raw = std::fs::read_to_string(root.join("src/ui/i18n/ar.json")).unwrap();

    let en: BTreeMap<String, Value> = serde_json::from_str(&en_raw).unwrap();
    let da: BTreeMap<String, Value> = serde_json::from_str(&da_raw).unwrap();
    let ar: BTreeMap<String, Value> = serde_json::from_str(&ar_raw).unwrap();

    let en_keys: BTreeSet<&String> = en.keys().collect();
    let da_keys: BTreeSet<&String> = da.keys().collect();
    let ar_keys: BTreeSet<&String> = ar.keys().collect();
    assert_eq!(en_keys, da_keys, "da.json keys must match en.json");
    assert_eq!(en_keys, ar_keys, "ar.json keys must match en.json");

    // Verify every tr(...) call in src/ exists in en.json.
    let mut used_keys = BTreeSet::new();
    collect_rust_tr_keys(&root.join("src"), &mut used_keys);
    for k in &used_keys {
        assert!(en.contains_key(k), "Missing key '{k}' in en.json");
    }

    // Verify matching placeholders and non-empty `other` plural forms.
    for (key, en_val) in &en {
        for (lang, cat) in [("da", &da), ("ar", &ar)] {
            let val = &cat[key];
            match (en_val, val) {
                (Value::String(es), Value::String(ts)) => {
                    assert!(!ts.trim().is_empty(), "{lang}.{key} must not be empty");
                    assert_eq!(
                        collect_placeholders(es),
                        collect_placeholders(ts),
                        "placeholder mismatch in {lang}.{key}"
                    );
                }
                (Value::Object(eo), Value::Object(to)) => {
                    let eo_other = eo.get("other").and_then(Value::as_str).unwrap();
                    let to_other = to
                        .get("other")
                        .and_then(Value::as_str)
                        .unwrap_or_else(|| panic!("{lang}.{key} missing 'other' plural form"));
                    assert_eq!(
                        collect_placeholders(eo_other),
                        collect_placeholders(to_other),
                        "plural placeholder mismatch in {lang}.{key}"
                    );
                }
                _ => panic!("type mismatch between en.{key} and {lang}.{key}"),
            }
        }
    }
}

#[test]
fn accessible_text_contrast_across_dark_and_light_themes() {
    let dir = tempdir().unwrap();

    // 1. Default dark fallback with bright accent (#FFD60A)
    let default_snap = ThemeSnapshot::default();
    assert!(
        contrast_ratio(default_snap.foreground(), default_snap.surface_bg()) >= 4.5,
        "default dark foreground contrast too low"
    );
    assert!(
        contrast_ratio(default_snap.readable_muted(), default_snap.surface_bg()) >= 4.5,
        "default dark readable_muted contrast too low on surface_bg"
    );
    assert!(
        contrast_ratio(default_snap.readable_muted(), default_snap.background()) >= 4.5,
        "default dark readable_muted contrast too low on background"
    );

    // 2. Tokyo-Night style dark theme with low-contrast muted color8 (#3b4261)
    let tokyo = dir.path().join("tokyo.toml");
    std::fs::write(
        &tokyo,
        "background = \"#1a1b26\"\nforeground = \"#c0caf5\"\naccent = \"#7aa2f7\"\ncolor8 = \"#3b4261\"\n",
    )
    .unwrap();
    let tokyo_snap = ThemeSnapshot::from_palette(read_theme_colors(&tokyo), 8);
    assert!(
        contrast_ratio(tokyo_snap.readable_muted(), tokyo_snap.surface_bg()) >= 4.5,
        "tokyo dark readable_muted must reach WCAG AA 4.5:1"
    );

    // 3. Catppuccin Latte light theme
    let latte = dir.path().join("latte.toml");
    std::fs::write(
        &latte,
        "mode = \"light\"\nbackground = \"#eff1f5\"\nforeground = \"#4c4f69\"\naccent = \"#1e66f5\"\ncolor8 = \"#9ca0b0\"\n",
    )
    .unwrap();
    let latte_snap = ThemeSnapshot::from_palette(read_theme_colors(&latte), 8);
    assert!(
        contrast_ratio(latte_snap.readable_muted(), latte_snap.surface_bg()) >= 4.5,
        "latte light readable_muted must reach WCAG AA 4.5:1"
    );
}

#[test]
fn live_system_font_watcher_reloads_on_fontconfig_change() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let dir = tempdir().unwrap();
    let cfg_home = dir.path().join("xdg_config");
    let fontconfig_dir = cfg_home.join("fontconfig");
    std::fs::create_dir_all(&fontconfig_dir).unwrap();

    let ttc_skip = dir.path().join("Fallback.ttc");
    let font_a = dir.path().join("FontA.ttf");
    let font_a_bold = dir.path().join("FontA-Bold.ttf");
    let font_b = dir.path().join("FontB.otf");
    let font_b_bold = dir.path().join("FontB-Bold.otf");
    for f in [&ttc_skip, &font_a, &font_a_bold, &font_b, &font_b_bold] {
        std::fs::write(f, b"dummy").unwrap();
    }

    let fonts_conf = fontconfig_dir.join("fonts.conf");
    std::fs::write(&fonts_conf, "FontA\n").unwrap();

    let fake_fc_match = dir.path().join("fake-fc-match");
    std::fs::write(
        &fake_fc_match,
        format!(
            r#"#!/bin/sh
conf="$XDG_CONFIG_HOME/fontconfig/fonts.conf"
sel=$(cat "$conf" 2>/dev/null | tr -d '\n')
echo "IgnoredTTC	{ttc}"
if [ "$sel" = "FontB" ]; then
  if echo "$*" | grep -q "bold"; then
    echo "FontB,FontB Alt	{fb_bold}"
  else
    echo "FontB,FontB Alt	{fb}"
  fi
else
  if echo "$*" | grep -q "bold"; then
    echo "FontA	{fa_bold}"
  else
    echo "FontA	{fa}"
  fi
fi
"#,
            ttc = ttc_skip.display(),
            fa = font_a.display(),
            fa_bold = font_a_bold.display(),
            fb = font_b.display(),
            fb_bold = font_b_bold.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&fake_fc_match, std::fs::Permissions::from_mode(0o755)).unwrap();

    let changes = Arc::new(AtomicUsize::new(0));
    let changes_cb = Arc::clone(&changes);
    let sys_font = SystemFont::new(
        Some(fontconfig_dir),
        Some(fake_fc_match),
        Some(Arc::new(move || {
            changes_cb.fetch_add(1, Ordering::SeqCst);
        })),
    );

    let initial = sys_font.snapshot();
    assert_eq!(initial.family.as_deref(), Some("FontA"));
    assert_eq!(initial.regular_path.as_deref(), Some(font_a.as_path()));
    assert_eq!(initial.bold_path.as_deref(), Some(font_a_bold.as_path()));

    // Rewrite fonts.conf and wait for notify watcher to reload FontB live.
    std::fs::write(&fonts_conf, "FontB\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && sys_font.snapshot().family.as_deref() != Some("FontB") {
        std::thread::sleep(Duration::from_millis(25));
    }

    let updated = sys_font.snapshot();
    assert_eq!(updated.family.as_deref(), Some("FontB"));
    assert_eq!(updated.regular_path.as_deref(), Some(font_b.as_path()));
    assert_eq!(updated.bold_path.as_deref(), Some(font_b_bold.as_path()));
    assert!(changes.load(Ordering::SeqCst) >= 1);
}
