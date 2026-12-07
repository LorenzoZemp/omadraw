use omadraw::model::{
    CommentAnchor, CommentMessage, CommentThread, Document, GeoKind, Shape, ShapeKind, TextAlign,
    VerticalAlign,
};
use omadraw::omarchy::{OmarchyTheme, Translator};
use omadraw::ui::shortcuts::{inject_look_key, Tool};
use omadraw::ui::{render_window_png, OmadrawApp};
use std::collections::HashSet;
use tempfile::tempdir;

fn make_app(theme_toml: &str, lang: &str) -> (tempfile::TempDir, OmadrawApp) {
    let dir = tempdir().unwrap();
    let theme_dir = dir.path().join("current");
    std::fs::create_dir_all(theme_dir.join("theme")).unwrap();
    std::fs::write(theme_dir.join("theme/colors.toml"), theme_toml).unwrap();

    let lang_file = dir.path().join("language");
    std::fs::write(&lang_file, format!("{lang}\n")).unwrap();

    let theme = OmarchyTheme::new(Some(theme_dir), None, None, None);
    let translator = Translator::new(Some(lang_file), None);
    let mut app = OmadrawApp::new(None, Some(theme), Some(translator), None);

    let mut doc = Document::new("Demo");
    let pid = doc.active_page_id.clone();
    doc.active_page_mut().unwrap().shapes.push(Shape::new(
        "s1",
        100.0,
        100.0,
        ShapeKind::Geo {
            geo: GeoKind::Rectangle,
            w: 180.0,
            h: 90.0,
            text: "Node".into(),
            align: TextAlign::Middle,
            vertical_align: VerticalAlign::Middle,
        },
    ));
    doc.comments.push(CommentThread {
        id: "c1".into(),
        page_id: pid,
        anchor: CommentAnchor::Page { x: 120.0, y: 80.0 },
        resolved: false,
        messages: vec![CommentMessage {
            author: "agent".into(),
            text: "Review spacing".into(),
            created_at: 1,
        }],
    });
    app.doc = doc;
    app.zoom_to_fit();
    (dir, app)
}

#[test]
fn offscreen_ui_renders_dark_light_danish_arabic_and_overlays() {
    let dark_toml = "background = \"#0e0e10\"\nforeground = \"#e6e6e9\"\naccent = \"#FFD60A\"\n";
    let light_toml =
        "mode = \"light\"\nbackground = \"#eff1f5\"\nforeground = \"#4c4f69\"\naccent = \"#1e66f5\"\n";

    // Dark English
    let (_d1, mut app1) = make_app(dark_toml, "en");
    let img_dark = render_window_png(&mut app1, 960, 640, &[]);
    assert_eq!(img_dark.dimensions(), (960, 640));

    // Light Danish + Shortcuts overlay
    let (_d2, mut app2) = make_app(light_toml, "da");
    let img_light_da = render_window_png(&mut app2, 960, 640, &["?".into()]);
    assert!(app2.show_shortcuts);
    let distinct: HashSet<[u8; 3]> = img_light_da.pixels().map(|p| [p[0], p[1], p[2]]).collect();
    assert!(distinct.len() > 20);

    // Dark Arabic RTL + Comments drawer
    let (_d3, mut app3) = make_app(dark_toml, "ar");
    let img_ar = render_window_png(&mut app3, 960, 640, &["C".into()]);
    assert!(app3.show_comments);
    assert_eq!(app3.tool, Tool::Comment);
    assert!(app3.translator.is_rtl());
    let distinct_ar: HashSet<[u8; 3]> = img_ar.pixels().map(|p| [p[0], p[1], p[2]]).collect();
    assert!(distinct_ar.len() > 20);

    // Escape closes overlays cleanly
    inject_look_key(&mut app2, "Escape");
    assert!(!app2.show_shortcuts);
}
