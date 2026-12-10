use omadraw::model::{
    ArrowRouting, Arrowhead, CommentAnchor, CommentMessage, CommentThread, Document, GeoKind,
    Shape, ShapeKind, TextAlign, VerticalAlign,
};
use omadraw::omarchy::{OmarchyTheme, Translator};
use omadraw::render::headless::install_fonts;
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
    let img_ar = render_window_png(&mut app3, 960, 640, &["C".into(), "comments".into()]);
    assert!(app3.show_comments);
    assert_eq!(app3.tool, Tool::Comment);
    assert!(app3.translator.is_rtl());
    let distinct_ar: HashSet<[u8; 3]> = img_ar.pixels().map(|p| [p[0], p[1], p[2]]).collect();
    assert!(distinct_ar.len() > 20);

    // Escape closes overlays cleanly
    inject_look_key(&mut app2, "Escape");
    assert!(!app2.show_shortcuts);
}

fn step_ui(
    ctx: &egui::Context,
    app: &mut OmadrawApp,
    t: &mut f64,
    modifiers: egui::Modifiers,
    events: Vec<egui::Event>,
) {
    *t += 0.04;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 800.0),
        )),
        time: Some(*t),
        modifiers,
        events,
        ..Default::default()
    };
    let _ = ctx.run(raw, |c| app.ui_frame(c));
}

#[test]
fn tldraw_scroll_pan_zoom_drag_double_click_and_arrow_handles() {
    let dark_toml = "background = \"#0e0e10\"\nforeground = \"#e6e6e9\"\naccent = \"#FFD60A\"\n";
    let (_d, mut app) = make_app(dark_toml, "en");
    // Reset camera cleanly centered on (0,0) zoom=1.0 for deterministic math.
    {
        let page = app.doc.active_page_mut().unwrap();
        page.camera.x = 0.0;
        page.camera.y = 0.0;
        page.camera.zoom = 1.0;
        page.shapes.clear();
        page.shapes.push(Shape::new(
            "rect_a",
            -250.0,
            -50.0,
            ShapeKind::Geo {
                geo: GeoKind::Rectangle,
                w: 120.0,
                h: 80.0,
                text: "A".into(),
                align: TextAlign::Middle,
                vertical_align: VerticalAlign::Middle,
            },
        ));
        page.shapes.push(Shape::new(
            "rect_b",
            150.0,
            -50.0,
            ShapeKind::Geo {
                geo: GeoKind::Rectangle,
                w: 120.0,
                h: 80.0,
                text: "B".into(),
                align: TextAlign::Middle,
                vertical_align: VerticalAlign::Middle,
            },
        ));
        page.shapes.push(Shape::new(
            "arr_1",
            -130.0,
            -10.0,
            ShapeKind::Arrow {
                start: [0.0, 0.0],
                end: [180.0, 0.0],
                bend: 0.0,
                routing: ArrowRouting::Straight,
                arrowhead_start: Arrowhead::None,
                arrowhead_end: Arrowhead::Arrow,
                text: String::new(),
            },
        ));
    }

    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let mut t = 0.0;
    let center = egui::pos2(640.0, 400.0);

    // 2 warmup frames so egui widget rects/layer order settle identically to live frames
    for _ in 0..2 {
        step_ui(
            &ctx,
            &mut app,
            &mut t,
            egui::Modifiers::NONE,
            vec![egui::Event::PointerMoved(center)],
        );
    }

    // 1. Plain scroll pans vertically without changing zoom
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![
            egui::Event::PointerMoved(center),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -80.0),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let cam = app.doc.active_page().unwrap().camera;
    assert!((cam.zoom - 1.0).abs() < 1e-4, "plain scroll must not zoom");
    assert!(
        cam.y > 40.0,
        "plain downward scroll should pan camera down, got {}",
        cam.y
    );

    // 2. Shift + scroll pans horizontally
    let cam_x_before = cam.x;
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::SHIFT,
        vec![
            egui::Event::PointerMoved(center),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -60.0),
                modifiers: egui::Modifiers::SHIFT,
            },
        ],
    );
    let cam_after_shift = app.doc.active_page().unwrap().camera;
    assert!(
        cam_after_shift.x > cam_x_before + 30.0,
        "Shift+scroll should pan horizontally"
    );

    // 3. Ctrl + scroll zooms anchored at cursor
    let zoom_cursor = egui::pos2(820.0, 280.0);
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::CTRL,
        vec![
            egui::Event::PointerMoved(zoom_cursor),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 120.0),
                modifiers: egui::Modifiers::CTRL,
            },
        ],
    );
    let cam_zoomed = app.doc.active_page().unwrap().camera;
    assert!(cam_zoomed.zoom > 1.05, "Ctrl+scroll should zoom in");

    // Drain egui's exponential scroll/zoom smoother before resetting camera for hit-tests
    for _ in 0..8 {
        step_ui(&ctx, &mut app, &mut t, egui::Modifiers::NONE, vec![]);
    }
    // Reset camera to clean known transform for hit-testing tests
    {
        let cam = &mut app.doc.active_page_mut().unwrap().camera;
        cam.x = 0.0;
        cam.y = 0.0;
        cam.zoom = 1.0;
    }
    step_ui(&ctx, &mut app, &mut t, egui::Modifiers::NONE, vec![]);

    let canvas_c = app.last_canvas_rect.center();
    let to_screen = |wx: f32, wy: f32| egui::pos2(canvas_c.x + wx, canvas_c.y + wy);

    // 4. Plain click selects shape with ZERO undo entries
    let rect_a_center = to_screen(-190.0, -10.0);
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![
            egui::Event::PointerMoved(rect_a_center),
            egui::Event::PointerButton {
                pos: rect_a_center,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerButton {
            pos: rect_a_center,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(app.selected_ids.contains("rect_a"));
    assert!(!app.history.can_undo(), "plain click must not push undo");

    // 5. Pointer-down + drag moves shape with single undo entry
    let drag_end = to_screen(-150.0, 30.0);
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![
            egui::Event::PointerMoved(rect_a_center),
            egui::Event::PointerButton {
                pos: rect_a_center,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerMoved(drag_end)],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerButton {
            pos: drag_end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let moved_a = app.doc.active_page().unwrap().shape("rect_a").unwrap();
    assert!(moved_a.y > -20.0, "drag should move rect_a down");
    assert!(app.history.can_undo(), "drag must record undo");
    app.undo();
    let undone_a = app.doc.active_page().unwrap().shape("rect_a").unwrap();
    assert!((undone_a.y - (-50.0)).abs() < 1e-3);

    // 6. Double-click empty canvas creates Text shape & opens inline editor
    t += 0.6;
    let empty_pt = to_screen(0.0, 220.0);
    for _ in 0..2 {
        step_ui(
            &ctx,
            &mut app,
            &mut t,
            egui::Modifiers::NONE,
            vec![
                egui::Event::PointerMoved(empty_pt),
                egui::Event::PointerButton {
                    pos: empty_pt,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        step_ui(
            &ctx,
            &mut app,
            &mut t,
            egui::Modifiers::NONE,
            vec![egui::Event::PointerButton {
                pos: empty_pt,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
    }
    assert!(
        app.inline_editor.is_some(),
        "double-click on empty canvas should start inline text editor"
    );
    // Cancel empty text editor & clean up empty text shape
    if let Some(ed) = app.inline_editor.as_mut() {
        ed.text.clear();
    }
    app.commit_inline_edit();

    // 7. Select arrow, drag End handle onto rect_b -> creates Binding, then drag Bend handle
    app.selected_ids.clear();
    app.selected_ids.insert("arr_1".into());
    step_ui(&ctx, &mut app, &mut t, egui::Modifiers::NONE, vec![]);
    let end_handle = to_screen(50.0, -10.0); // arr_1 starts (-130,-10) + end (180,0) = (50,-10)
    let rect_b_target = to_screen(170.0, -10.0);
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![
            egui::Event::PointerMoved(end_handle),
            egui::Event::PointerButton {
                pos: end_handle,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerMoved(rect_b_target)],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerButton {
            pos: rect_b_target,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    {
        let page = app.doc.active_page().unwrap();
        assert!(
            page.bindings
                .iter()
                .any(|b| b.arrow_id == "arr_1" && b.target_id == "rect_b"),
            "dragging arrow end handle onto rect_b must bind it"
        );
    }

    // Drag arrow Bend handle down 60px
    let (s_pt, e_pt) = match &app.doc.active_page().unwrap().shape("arr_1").unwrap().kind {
        ShapeKind::Arrow { start, end, .. } => (*start, *end),
        _ => panic!(),
    };
    let arr_orig = app.doc.active_page().unwrap().shape("arr_1").unwrap();
    let mid_wx = arr_orig.x + (s_pt[0] + e_pt[0]) * 0.5;
    let mid_wy = arr_orig.y + (s_pt[1] + e_pt[1]) * 0.5;
    let mid_screen = to_screen(mid_wx, mid_wy);
    let bend_drag = to_screen(mid_wx, mid_wy + 60.0);
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![
            egui::Event::PointerMoved(mid_screen),
            egui::Event::PointerButton {
                pos: mid_screen,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerMoved(bend_drag)],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerButton {
            pos: bend_drag,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    match &app.doc.active_page().unwrap().shape("arr_1").unwrap().kind {
        ShapeKind::Arrow { bend, routing, .. } => {
            assert!(bend.abs() > 40.0, "bend should update, got {bend}");
            assert_eq!(*routing, ArrowRouting::Curved);
        }
        _ => panic!(),
    }
}

#[test]
fn instant_comment_composer_and_thread_popover() {
    let dark_toml = "background = \"#0e0e10\"\nforeground = \"#e6e6e9\"\naccent = \"#FFD60A\"\n";
    let (_d, mut app) = make_app(dark_toml, "en");
    {
        let page = app.doc.active_page_mut().unwrap();
        page.camera.x = 0.0;
        page.camera.y = 0.0;
        page.camera.zoom = 1.0;
    }
    let initial_comments = app.doc.comments.len();

    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let mut t = 0.0;
    let center = egui::pos2(640.0, 400.0);
    for _ in 0..2 {
        step_ui(
            &ctx,
            &mut app,
            &mut t,
            egui::Modifiers::NONE,
            vec![egui::Event::PointerMoved(center)],
        );
    }

    // Press C -> Comment tool (drawer stays closed)
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::Key {
            key: egui::Key::C,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(app.tool, Tool::Comment);
    assert!(!app.show_comments);

    // Click empty canvas -> opens instant composer without creating a placeholder thread
    let pin_screen = egui::pos2(680.0, 360.0);
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![
            egui::Event::PointerMoved(pin_screen),
            egui::Event::PointerButton {
                pos: pin_screen,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerButton {
            pos: pin_screen,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(app.pending_comment.is_some());
    assert_eq!(app.doc.comments.len(), initial_comments);

    // Type immediately into focused composer and press Enter -> commits real comment
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::Text("Check alignment".into())],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(app.pending_comment.is_none());
    assert_eq!(app.doc.comments.len(), initial_comments + 1);
    let created = app.doc.comments.last().unwrap().clone();
    assert_eq!(created.messages[0].text, "Check alignment");
    assert_eq!(
        app.open_comment_popover.as_deref(),
        Some(created.id.as_str())
    );
    assert_eq!(app.tool, Tool::Select);

    // Clicking with Comment tool then pressing Escape discards cleanly (0 ghost threads)
    app.tool = Tool::Comment;
    let ghost_pt = egui::pos2(500.0, 300.0);
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![
            egui::Event::PointerMoved(ghost_pt),
            egui::Event::PointerButton {
                pos: ghost_pt,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerButton {
            pos: ghost_pt,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(app.pending_comment.is_some());
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(app.pending_comment.is_none());
    assert_eq!(app.doc.comments.len(), initial_comments + 1);

    // Close popover, then in Select tool click existing pin -> opens popover & auto-focuses reply
    app.tool = Tool::Select;
    app.open_comment_popover = None;
    let page_snap = app.doc.active_page().unwrap().clone();
    let wp = omadraw::render::comment_pin_world_pos(&page_snap, &created.anchor);
    let vp = omadraw::render::ViewportTransform::new(app.last_canvas_rect, page_snap.camera);
    let existing_pin_pos = vp.world_to_screen(wp);
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![
            egui::Event::PointerMoved(existing_pin_pos),
            egui::Event::PointerButton {
                pos: existing_pin_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerButton {
            pos: existing_pin_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(
        app.open_comment_popover.as_deref(),
        Some(created.id.as_str())
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::Text("Looks good".into())],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let updated = app
        .doc
        .comments
        .iter()
        .find(|c| c.id == created.id)
        .unwrap();
    assert_eq!(updated.messages.len(), 2);
    assert_eq!(updated.messages[1].text, "Looks good");
}

#[test]
fn unsaved_changes_modal_has_readable_foreground_text_on_dark_theme() {
    let dark_toml =
        "background = \"#0e0e10\"\nforeground = \"#e6e6e9\"\naccent = \"#FFD60A\"\nmuted = \"#4a4a52\"\n";
    let (_d, mut app) = make_app(dark_toml, "en");
    app.show_grid = false;
    let snap = app.theme.snapshot();

    // Open the Unsaved Changes modal on a dark theme with bright yellow accent.
    app.pending_close_confirm = true;

    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let mut t = 0.0;
    for _ in 0..3 {
        step_ui(&ctx, &mut app, &mut t, egui::Modifiers::NONE, vec![]);
    }

    // Visuals::strong_text_color() must be readable light foreground, never black accent_foreground.
    let strong_col = ctx.style().visuals.strong_text_color();
    assert_eq!(strong_col, snap.foreground());
    assert!(
        omadraw::omarchy::contrast_ratio(strong_col, snap.surface_bg()) >= 4.5,
        "strong_text_color must have >= 4.5 contrast on surface_bg"
    );

    // Render modal PNG and verify bright foreground text pixels exist inside the center modal box.
    let img = render_window_png(&mut app, 960, 640, &[]);
    let mut bright_text_pixels = 0usize;
    for y in 240..400 {
        for x in 320..640 {
            let p = img.get_pixel(x, y);
            if p[0] > 200 && p[1] > 200 && p[2] > 200 {
                bright_text_pixels += 1;
            }
        }
    }
    assert!(
        bright_text_pixels > 40,
        "expected bright readable text pixels in Unsaved Changes modal, found {bright_text_pixels}"
    );
}

#[test]
fn eraser_preview_drops_opacity_before_delete_and_cancels_on_escape() {
    use omadraw::model::{FillStyle, PaletteColor, ShapeStyle};
    use omadraw::render::headless::render_egui_ui_png;
    use omadraw::ui::DragInteraction;

    let dark_toml = "background = \"#0e0e10\"\nforeground = \"#e6e6e9\"\naccent = \"#FFD60A\"\n";
    let (_d, mut app) = make_app(dark_toml, "en");
    app.show_grid = false;
    let snap = app.theme.snapshot();
    let bg = snap.background();

    {
        let page = app.doc.active_page_mut().unwrap();
        page.camera.x = 0.0;
        page.camera.y = 0.0;
        page.camera.zoom = 1.0;
        page.shapes.clear();
        let mut target = Shape::new(
            "erase_target",
            -80.0,
            -50.0,
            ShapeKind::Geo {
                geo: GeoKind::Rectangle,
                w: 160.0,
                h: 100.0,
                text: String::new(),
                align: TextAlign::Middle,
                vertical_align: VerticalAlign::Middle,
            },
        );
        target.style = ShapeStyle {
            color: PaletteColor::Blue,
            fill: FillStyle::Solid,
            ..Default::default()
        };
        page.shapes.push(target);
    }

    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let mut t = 0.0;
    let center = egui::pos2(640.0, 400.0);
    for _ in 0..2 {
        step_ui(
            &ctx,
            &mut app,
            &mut t,
            egui::Modifiers::NONE,
            vec![egui::Event::PointerMoved(center)],
        );
    }

    let canvas_c = app.last_canvas_rect.center();
    // Sample inside the 160x100 rectangle away from the horizontal eraser trail and center triangle-fan seam.
    let sample_px = ((canvas_c.x - 17.0) as u32, (canvas_c.y - 19.0) as u32);
    let render_center_pixel = |app: &mut OmadrawApp| -> [u8; 3] {
        let img = render_egui_ui_png(1280, 800, 1.0, bg, 1, |c| app.ui_frame(c));
        let p = img.get_pixel(sample_px.0, sample_px.1);
        [p[0], p[1], p[2]]
    };
    let dist_to_bg = |rgb: [u8; 3]| -> i32 {
        (rgb[0] as i32 - bg.r() as i32).abs()
            + (rgb[1] as i32 - bg.g() as i32).abs()
            + (rgb[2] as i32 - bg.b() as i32).abs()
    };

    let full_rgb = render_center_pixel(&mut app);
    let full_delta = dist_to_bg(full_rgb);
    assert!(full_delta > 150, "baseline solid shape should be vivid");

    // Switch to Eraser tool ('E'), press and drag across the rectangle without releasing.
    app.tool = Tool::Eraser;
    let p_start = egui::pos2(canvas_c.x - 140.0, canvas_c.y);
    let p_end = egui::pos2(canvas_c.x + 140.0, canvas_c.y);
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![
            egui::Event::PointerMoved(p_start),
            egui::Event::PointerButton {
                pos: p_start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerMoved(p_end)],
    );

    // Shape must still exist while dragging, and be queued in Erase::hit_ids.
    assert_eq!(app.doc.active_page().unwrap().shapes.len(), 1);
    match &app.interaction {
        Some(DragInteraction::Erase { hit_ids, .. }) => {
            assert!(
                hit_ids.contains("erase_target"),
                "eraser sweep must mark crossed shape in hit_ids"
            );
        }
        _ => panic!("expected DragInteraction::Erase"),
    }

    // Rendered pixel inside the crossed shape must visibly dim toward canvas background.
    let dimmed_rgb = render_center_pixel(&mut app);
    let dimmed_delta = dist_to_bg(dimmed_rgb);
    assert!(
        dimmed_delta < (full_delta * 2) / 3,
        "crossed shape opacity should drop noticeably: full_rgb={full_rgb:?} (delta={full_delta}), dimmed_rgb={dimmed_rgb:?} (delta={dimmed_delta})"
    );

    // Pressing Escape cancels erase and restores full opacity.
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(app.interaction.is_none());
    assert_eq!(app.doc.active_page().unwrap().shapes.len(), 1);
    let restored_delta = dist_to_bg(render_center_pixel(&mut app));
    assert!(
        (restored_delta - full_delta).abs() <= 6,
        "Escape should restore full opacity: full={full_delta}, restored={restored_delta}"
    );

    // Drag across again and release -> deletes shape, and undo brings it back.
    app.tool = Tool::Eraser;
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![
            egui::Event::PointerMoved(p_start),
            egui::Event::PointerButton {
                pos: p_start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerMoved(p_end)],
    );
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerButton {
            pos: p_end,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(app.doc.active_page().unwrap().shapes.len(), 0);
    app.undo();
    assert_eq!(app.doc.active_page().unwrap().shapes.len(), 1);
}

#[test]
fn keyboard_controls_main_menu_page_menu_and_quit_modal() {
    let dark_toml = "background = \"#0e0e10\"\nforeground = \"#e6e6e9\"\naccent = \"#FFD60A\"\n";
    let (_d, mut app) = make_app(dark_toml, "en");
    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let mut t = 0.0;
    for _ in 0..2 {
        step_ui(&ctx, &mut app, &mut t, egui::Modifiers::NONE, vec![]);
    }

    let send_key = |app: &mut OmadrawApp, t: &mut f64, key: egui::Key, mods: egui::Modifiers| {
        step_ui(
            &ctx,
            app,
            t,
            mods,
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: mods,
            }],
        );
    };

    // 1. Alt+M opens Main Menu at index 0.
    send_key(&mut app, &mut t, egui::Key::M, egui::Modifiers::ALT);
    assert!(app.show_menu);
    assert_eq!(app.menu_index, 0);

    // Select a shape first? No, test that ArrowDown / J move menu_index without changing tool.
    send_key(
        &mut app,
        &mut t,
        egui::Key::ArrowDown,
        egui::Modifiers::NONE,
    );
    assert_eq!(app.menu_index, 1);
    send_key(&mut app, &mut t, egui::Key::J, egui::Modifiers::NONE);
    assert_eq!(app.menu_index, 2);
    send_key(&mut app, &mut t, egui::Key::K, egui::Modifiers::NONE);
    assert_eq!(app.menu_index, 1);

    // Jump to End (Quit = 10), then Up to Shortcuts (9), press Enter -> opens shortcuts and closes menu.
    send_key(&mut app, &mut t, egui::Key::End, egui::Modifiers::NONE);
    assert_eq!(app.menu_index, 10);
    send_key(&mut app, &mut t, egui::Key::ArrowUp, egui::Modifiers::NONE);
    assert_eq!(app.menu_index, 9);
    send_key(&mut app, &mut t, egui::Key::Enter, egui::Modifiers::NONE);
    assert!(!app.show_menu);
    assert!(app.show_shortcuts);

    // Escape closes shortcuts modal.
    send_key(&mut app, &mut t, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!app.show_shortcuts);

    // 2. F10 opens Main Menu, ArrowRight switches to Page Menu, End selects "+ New Page", Enter creates Page 2.
    send_key(&mut app, &mut t, egui::Key::F10, egui::Modifiers::NONE);
    assert!(app.show_menu);
    send_key(
        &mut app,
        &mut t,
        egui::Key::ArrowRight,
        egui::Modifiers::NONE,
    );
    assert!(!app.show_menu);
    assert!(app.show_page_menu);
    assert_eq!(app.doc.pages.len(), 1);
    send_key(&mut app, &mut t, egui::Key::End, egui::Modifiers::NONE);
    assert_eq!(app.page_menu_index, 1);
    send_key(&mut app, &mut t, egui::Key::Enter, egui::Modifiers::NONE);
    assert!(!app.show_page_menu);
    assert_eq!(app.doc.pages.len(), 2);
    let page2_id = app.doc.pages[1].id.clone();
    assert_eq!(app.doc.active_page_id, page2_id);

    // Alt+P opens Page Menu, Home selects Page 1, Enter switches back to Page 1.
    send_key(&mut app, &mut t, egui::Key::P, egui::Modifiers::ALT);
    assert!(app.show_page_menu);
    send_key(&mut app, &mut t, egui::Key::Home, egui::Modifiers::NONE);
    send_key(&mut app, &mut t, egui::Key::Enter, egui::Modifiers::NONE);
    assert!(!app.show_page_menu);
    assert_eq!(app.doc.active_page_id, app.doc.pages[0].id);

    // 3. Unsaved Changes modal starts focused on Save (2), supports ArrowLeft/ArrowRight + Enter / Escape.
    app.pending_close_confirm = true;
    app.quit_confirm_index = 2;
    send_key(
        &mut app,
        &mut t,
        egui::Key::ArrowRight,
        egui::Modifiers::NONE,
    );
    assert_eq!(app.quit_confirm_index, 0);
    send_key(
        &mut app,
        &mut t,
        egui::Key::ArrowRight,
        egui::Modifiers::NONE,
    );
    assert_eq!(app.quit_confirm_index, 1);
    send_key(&mut app, &mut t, egui::Key::Escape, egui::Modifiers::NONE);
    assert!(!app.pending_close_confirm);
}

#[test]
fn adaptive_layout_has_no_overlapping_hud_across_tiled_sizes() {
    use omadraw::ui::panels::HudLayout;

    let dark_toml = "background = \"#0e0e10\"\nforeground = \"#e6e6e9\"\naccent = \"#FFD60A\"\n";

    let assert_no_hud_overlap = |label: &str, w: f32, h: f32, show_comments: bool, lang: &str| {
        let (_d, mut app) = make_app(dark_toml, lang);
        app.show_comments = show_comments;
        app.selected_ids.insert("s1".into());
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));

        for frame in 0..4 {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(frame as f64 * 0.04),
                ..Default::default()
            };
            let _ = ctx.run(raw, |c| app.ui_frame(c));
        }

        let r = app.hud_rects;
        let entries: Vec<(&str, egui::Rect)> = [
            ("top_bar", r.top_bar),
            ("style_panel", r.style_panel),
            ("tool_dock", r.tool_dock),
            ("zoom_pill", r.zoom_pill),
            ("comments_panel", r.comments_panel),
        ]
        .into_iter()
        .filter_map(|(name, opt)| opt.map(|rect| (name, rect)))
        .collect();

        assert!(
            entries.len() >= 4,
            "{label}: expected at least 4 HUD rects, got {}",
            entries.len()
        );

        let padded_screen = screen.expand(2.0);
        for (name, rect) in &entries {
            assert!(
                padded_screen.contains_rect(*rect),
                "{label} ({w}x{h}): {name} {rect:?} escapes screen {screen:?}"
            );
        }

        for i in 0..entries.len() {
            for j in (i + 1)..entries.len() {
                let (n1, r1) = entries[i];
                let (n2, r2) = entries[j];
                assert!(
                    !r1.shrink(1.0).intersects(r2.shrink(1.0)),
                    "{label} ({w}x{h}): {n1} {r1:?} overlaps {n2} {r2:?}"
                );
            }
        }
    };

    for (w, h) in [
        (1440.0, 900.0),
        (1280.0, 800.0),
        (960.0, 1080.0),
        (800.0, 600.0),
        (640.0, 540.0),
        (480.0, 720.0),
        (420.0, 420.0),
    ] {
        assert_no_hud_overlap("default", w, h, false, "en");
    }

    assert_no_hud_overlap("with_comments", 960.0, 640.0, true, "en");
    assert_no_hud_overlap("rtl_tiled", 640.0, 540.0, false, "ar");

    // On a small tiled window (640x540), Style Inspector auto-collapses and Alt+S / Escape toggles it.
    let (_d, mut app) = make_app(dark_toml, "en");
    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 540.0));
    let mut t = 0.0;
    let run_small = |ctx: &egui::Context,
                     app: &mut OmadrawApp,
                     t: &mut f64,
                     events: Vec<egui::Event>,
                     modifiers: egui::Modifiers| {
        *t += 0.04;
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(*t),
            modifiers,
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |c| app.ui_frame(c));
    };

    run_small(&ctx, &mut app, &mut t, vec![], egui::Modifiers::NONE);
    let collapsed = HudLayout::compute(screen, false, app.style_panel_override, false);
    assert!(!collapsed.style_auto_expanded);
    assert!(!collapsed.style_expanded);

    run_small(
        &ctx,
        &mut app,
        &mut t,
        vec![egui::Event::Key {
            key: egui::Key::S,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        }],
        egui::Modifiers::ALT,
    );
    let expanded = HudLayout::compute(screen, false, app.style_panel_override, false);
    assert!(expanded.style_expanded);
    assert!(expanded.style_is_overlay);

    run_small(
        &ctx,
        &mut app,
        &mut t,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        egui::Modifiers::NONE,
    );
    let after_esc = HudLayout::compute(screen, false, app.style_panel_override, false);
    assert!(!after_esc.style_expanded);
}

fn find_nth_label_center(
    shapes: &[egui::epaint::ClippedShape],
    label: &str,
    within: egui::Rect,
    nth: usize,
) -> Option<egui::Pos2> {
    fn walk(shape: &egui::Shape, label: &str, within: egui::Rect, out: &mut Vec<egui::Pos2>) {
        match shape {
            egui::Shape::Text(ts) => {
                if ts.galley.text() == label {
                    let c = egui::Rect::from_min_size(ts.pos, ts.galley.size()).center();
                    if within.contains(c) {
                        out.push(c);
                    }
                }
            }
            egui::Shape::Vec(list) => {
                for s in list {
                    walk(s, label, within, out);
                }
            }
            _ => {}
        }
    }
    let mut hits = Vec::new();
    for cs in shapes {
        walk(&cs.shape, label, within, &mut hits);
    }
    hits.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    hits.get(nth).copied()
}

fn click_point(ctx: &egui::Context, app: &mut OmadrawApp, t: &mut f64, pos: egui::Pos2) {
    step_ui(
        ctx,
        app,
        t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerMoved(pos)],
    );
    step_ui(
        ctx,
        app,
        t,
        egui::Modifiers::NONE,
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    step_ui(
        ctx,
        app,
        t,
        egui::Modifiers::NONE,
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
}

#[test]
fn style_inspector_fill_dash_font_selection_and_rendering_work() {
    use omadraw::model::{DashStyle, FillStyle, FontFamily, PaletteColor};

    let dark_toml = "background = \"#0e0e10\"\nforeground = \"#e6e6e9\"\naccent = \"#FFD60A\"\n";
    let (_d, mut app) = make_app(dark_toml, "en");
    {
        let page = app.doc.active_page_mut().unwrap();
        page.camera.x = 0.0;
        page.camera.y = 0.0;
        page.camera.zoom = 1.0;
        page.shapes.clear();
        page.shapes.push(Shape::new(
            "ellipse_1",
            -120.0,
            -70.0,
            ShapeKind::Geo {
                geo: GeoKind::Ellipse,
                w: 220.0,
                h: 140.0,
                text: "Hello World".into(),
                align: TextAlign::Middle,
                vertical_align: VerticalAlign::Middle,
            },
        ));
        let mut s2 = Shape::new(
            "rect_blue",
            -120.0,
            100.0,
            ShapeKind::Geo {
                geo: GeoKind::Rectangle,
                w: 140.0,
                h: 60.0,
                text: "Other".into(),
                align: TextAlign::Middle,
                vertical_align: VerticalAlign::Middle,
            },
        );
        s2.style.color = PaletteColor::Blue;
        s2.style.fill = FillStyle::Semi;
        s2.style.dash = DashStyle::Dashed;
        s2.style.font = FontFamily::Mono;
        page.shapes.push(s2);
    }
    app.show_grid = false;
    app.selected_ids.insert("ellipse_1".into());

    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let mut t = 0.0;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));

    let run_capture = |ctx: &egui::Context, app: &mut OmadrawApp, t: &mut f64| {
        *t += 0.04;
        ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(*t),
                ..Default::default()
            },
            |c| app.ui_frame(c),
        )
    };

    let mut out = run_capture(&ctx, &mut app, &mut t);
    for _ in 0..3 {
        out = run_capture(&ctx, &mut app, &mut t);
    }
    let inspector_rect = app
        .hud_rects
        .style_panel
        .expect("style inspector visible at 1280x800");

    let click_inspector_label = |label: &str,
                                 nth: usize,
                                 ctx: &egui::Context,
                                 app: &mut OmadrawApp,
                                 t: &mut f64,
                                 out: &mut egui::FullOutput| {
        let pos =
            find_nth_label_center(&out.shapes, label, inspector_rect, nth).unwrap_or_else(|| {
                panic!("missing inspector chip {label:?}[{nth}] in {inspector_rect:?}")
            });
        click_point(ctx, app, t, pos);
        *out = run_capture(ctx, app, t);
    };

    let snapshot_ellipse = |app: &OmadrawApp| {
        omadraw::render::headless::render_canvas_png(
            &app.doc,
            Some(app.doc.active_page_id.as_str()),
            &app.theme.snapshot(),
            Some(omadraw::model::geometry::Aabb::from_xywh(
                -130.0, -80.0, 240.0, 160.0,
            )),
            360,
            260,
            16.0,
        )
        .unwrap()
        .into_raw()
    };

    // Click all Fill options
    let mut fill_renders = Vec::new();
    for (lbl, expected) in [
        ("Solid", FillStyle::Solid),
        ("Pattern", FillStyle::Pattern),
        ("Semi", FillStyle::Semi),
        ("None", FillStyle::None),
    ] {
        click_inspector_label(lbl, 0, &ctx, &mut app, &mut t, &mut out);
        assert_eq!(app.current_style.fill, expected);
        assert_eq!(
            app.doc
                .active_page()
                .unwrap()
                .shape("ellipse_1")
                .unwrap()
                .style
                .fill,
            expected,
            "clicking Fill={lbl} did not update selected shape"
        );
        fill_renders.push((lbl, snapshot_ellipse(&app)));
    }
    for i in 0..fill_renders.len() {
        for j in (i + 1)..fill_renders.len() {
            assert_ne!(
                fill_renders[i].1, fill_renders[j].1,
                "Fill {} and {} must render visually differently",
                fill_renders[i].0, fill_renders[j].0
            );
        }
    }

    // Click all Dash options ("Solid" is nth=1 because Fill has "Solid" at nth=0)
    let mut dash_renders = Vec::new();
    for (lbl, nth, expected) in [
        ("Solid", 1, DashStyle::Solid),
        ("Dashed", 0, DashStyle::Dashed),
        ("Dotted", 0, DashStyle::Dotted),
        ("Sketch", 0, DashStyle::Draw),
    ] {
        click_inspector_label(lbl, nth, &ctx, &mut app, &mut t, &mut out);
        assert_eq!(app.current_style.dash, expected);
        assert_eq!(
            app.doc
                .active_page()
                .unwrap()
                .shape("ellipse_1")
                .unwrap()
                .style
                .dash,
            expected,
            "clicking Dash={lbl} did not update selected shape"
        );
        dash_renders.push((lbl, snapshot_ellipse(&app)));
    }
    assert_ne!(
        dash_renders[0].1, dash_renders[1].1,
        "Ellipse Solid vs Dashed must render differently"
    );
    assert_ne!(
        dash_renders[1].1, dash_renders[2].1,
        "Ellipse Dashed vs Dotted must render differently"
    );
    assert_ne!(
        dash_renders[0].1, dash_renders[3].1,
        "Ellipse Solid vs Draw must render differently"
    );

    // Click all Font options (and verify all 4 font families render distinctly)
    let mut font_renders = Vec::new();
    for (lbl, expected) in [
        ("Hand", FontFamily::Draw),
        ("Sans", FontFamily::Sans),
        ("Serif", FontFamily::Serif),
        ("Mono", FontFamily::Mono),
    ] {
        click_inspector_label(lbl, 0, &ctx, &mut app, &mut t, &mut out);
        assert_eq!(app.current_style.font, expected);
        assert_eq!(
            app.doc
                .active_page()
                .unwrap()
                .shape("ellipse_1")
                .unwrap()
                .style
                .font,
            expected,
            "clicking Font={lbl} did not update selected shape"
        );
        font_renders.push((lbl, snapshot_ellipse(&app)));
    }
    for i in 0..font_renders.len() {
        for j in (i + 1)..font_renders.len() {
            assert_ne!(
                font_renders[i].1, font_renders[j].1,
                "Font {} and {} must render visually differently",
                font_renders[i].0, font_renders[j].0
            );
        }
    }

    // Selecting both shapes and changing Fill must preserve rect_blue's own Blue color
    app.selected_ids.insert("rect_blue".into());
    run_capture(&ctx, &mut app, &mut t);
    click_inspector_label("Solid", 0, &ctx, &mut app, &mut t, &mut out);
    let page = app.doc.active_page().unwrap();
    assert_eq!(
        page.shape("rect_blue").unwrap().style.fill,
        FillStyle::Solid
    );
    assert_eq!(
        page.shape("rect_blue").unwrap().style.color,
        PaletteColor::Blue,
        "changing Fill on multi-selection must not overwrite unrelated Color field"
    );

    // Single-selecting rect_blue must sync current_style to rect_blue
    app.selected_ids.clear();
    app.selected_ids.insert("rect_blue".into());
    run_capture(&ctx, &mut app, &mut t);
    assert_eq!(app.current_style.color, PaletteColor::Blue);
    assert_eq!(app.current_style.font, FontFamily::Mono);
}

#[test]
fn inline_textbox_is_compact_hides_handles_and_tracks_live_style() {
    use omadraw::model::FontFamily;
    use omadraw::render::headless::{rasterize_egui_output, SoftwareTextureAtlas};

    let dark_toml = "background = \"#0e0e10\"\nforeground = \"#e6e6e9\"\naccent = \"#FFD60A\"\n";
    let (_d, mut app) = make_app(dark_toml, "en");
    {
        let page = app.doc.active_page_mut().unwrap();
        page.camera.x = 0.0;
        page.camera.y = 0.0;
        page.camera.zoom = 1.0;
        page.shapes.clear();
    }
    app.show_grid = false;

    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let mut atlas = SoftwareTextureAtlas::default();
    let mut t = 0.0;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 800.0));
    let run_capture = |app: &mut OmadrawApp,
                       t: &mut f64,
                       atlas: &mut SoftwareTextureAtlas,
                       events: Vec<egui::Event>| {
        *t += 0.04;
        let out = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(*t),
                events,
                ..Default::default()
            },
            |c| app.ui_frame(c),
        );
        atlas.apply_delta(&out.textures_delta);
        out
    };

    // Warm up HUD layout
    for _ in 0..3 {
        let _ = run_capture(&mut app, &mut t, &mut atlas, vec![]);
    }
    let inspector_rect = app.hud_rects.style_panel.expect("style inspector open");

    // Select Text tool and click canvas center to open inline editor on an empty Text shape
    app.tool = Tool::Text;
    let click_canvas = egui::pos2(500.0, 360.0);
    click_point(&ctx, &mut app, &mut t, click_canvas);
    let out = run_capture(&mut app, &mut t, &mut atlas, vec![]);

    let ed = app
        .inline_editor
        .as_ref()
        .expect("inline editor must open when clicking canvas with Text tool");
    assert!(
        ed.screen_rect.height() < 44.0,
        "empty single-line textbox must stay compact, got height {}",
        ed.screen_rect.height()
    );

    // Render full UI output and verify no selection/rotation handle pixels stick out above or left
    let bg = app.theme.snapshot().background();
    let ed_rect = ed.screen_rect;
    let img = rasterize_egui_output(&ctx, out, 1280, 800, &mut atlas, bg);
    // Rotation handle used to sit ~22px above top-center; left-edge handles sat just left of ed_rect
    let rot_y = (ed_rect.min.y - 18.0).round() as u32;
    let mid_x = ed_rect.center().x.round() as u32;
    for dx in -6_i32..=6 {
        let p = img.get_pixel((mid_x as i32 + dx) as u32, rot_y);
        assert_eq!(
            [p[0], p[1], p[2]],
            [bg.r(), bg.g(), bg.b()],
            "unexpected handle pixel above inline textbox at ({}, {})",
            mid_x as i32 + dx,
            rot_y
        );
    }
    let left_x = (ed_rect.min.x - 4.0).round() as u32;
    let mid_y = ed_rect.center().y.round() as u32;
    let lp = img.get_pixel(left_x, mid_y);
    assert_eq!(
        [lp[0], lp[1], lp[2]],
        [bg.r(), bg.g(), bg.b()],
        "unexpected resize handle pixel left of inline textbox"
    );

    // Clicking Font=Serif in the Style Inspector while inline-editing must keep editor open and update font live
    let out_for_click = run_capture(&mut app, &mut t, &mut atlas, vec![]);
    let serif_pos = find_nth_label_center(&out_for_click.shapes, "Serif", inspector_rect, 0)
        .expect("Serif chip in inspector");
    click_point(&ctx, &mut app, &mut t, serif_pos);
    let _ = run_capture(&mut app, &mut t, &mut atlas, vec![]);

    let ed_after = app
        .inline_editor
        .as_ref()
        .expect("clicking Style Inspector must keep inline editor active");
    let shape_id = ed_after.shape_id.clone();
    assert_eq!(
        app.doc
            .active_page()
            .unwrap()
            .shape(&shape_id)
            .unwrap()
            .style
            .font,
        FontFamily::Serif,
        "editing Text shape must update to Serif live"
    );

    // Type text and Escape to commit
    let _ = run_capture(
        &mut app,
        &mut t,
        &mut atlas,
        vec![egui::Event::Text("Polished".into())],
    );
    let _ = run_capture(
        &mut app,
        &mut t,
        &mut atlas,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(app.inline_editor.is_none());
    let saved = app
        .doc
        .active_page()
        .unwrap()
        .shape(&shape_id)
        .expect("committed text shape must persist");
    match &saved.kind {
        ShapeKind::Text { text, .. } => assert_eq!(text, "Polished"),
        other => panic!("expected Text shape, got {other:?}"),
    }
}

#[test]
fn main_menu_width_is_compact_and_adapts_to_screen_width() {
    let dark_toml = "background = \"#0e0e10\"\nforeground = \"#e6e6e9\"\naccent = \"#FFD60A\"\n";

    let measure_menu = |w: f32, h: f32, show_comments: bool, lang: &str| -> egui::Rect {
        let (_d, mut app) = make_app(dark_toml, lang);
        app.show_comments = show_comments;
        app.show_menu = true;
        let ctx = egui::Context::default();
        install_fonts(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));
        for frame in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(frame as f64 * 0.04),
                ..Default::default()
            };
            let _ = ctx.run(raw, |c| app.ui_frame(c));
        }
        let rect = app
            .hud_rects
            .main_menu
            .expect("main menu rect must be recorded when open");
        assert!(
            screen.expand(1.0).contains_rect(rect),
            "menu {rect:?} must stay within screen {screen:?}"
        );
        rect
    };

    let r_1440 = measure_menu(1440.0, 900.0, false, "en");
    let r_1280 = measure_menu(1280.0, 800.0, false, "en");
    let r_640 = measure_menu(640.0, 540.0, false, "en");
    let r_420 = measure_menu(420.0, 420.0, false, "en");
    let r_320 = measure_menu(320.0, 480.0, false, "en");
    let r_220 = measure_menu(220.0, 480.0, false, "en");
    let r_640_comments = measure_menu(640.0, 540.0, true, "en");
    let r_da_1280 = measure_menu(1280.0, 800.0, false, "da");
    let r_da_220 = measure_menu(220.0, 480.0, false, "da");
    let r_ar_640 = measure_menu(640.0, 540.0, false, "ar");

    assert!(
        r_1280.width() <= 290.0,
        "desktop menu width must stay compact, got {}",
        r_1280.width()
    );
    assert!(
        (r_1440.width() - r_1280.width()).abs() < 1.0,
        "menu width should not balloon on wider screens ({} vs {})",
        r_1440.width(),
        r_1280.width()
    );
    assert!(
        r_320.width() <= 320.0 - 24.0,
        "menu must stay within 320px screen margins, got {}",
        r_320.width()
    );
    assert!(
        r_220.width() < r_1280.width() && r_220.width() <= 200.0,
        "menu must adapt narrower on small screens (220px -> {}, 1280px -> {})",
        r_220.width(),
        r_1280.width()
    );
    assert!(
        r_da_220.width() < r_da_1280.width(),
        "Danish menu must adapt narrower on small screens (220px -> {}, 1280px -> {})",
        r_da_220.width(),
        r_da_1280.width()
    );
    assert!(
        r_640_comments.width() <= 640.0 - 200.0 - 24.0,
        "menu must respect open comments drawer width, got {}",
        r_640_comments.width()
    );
    assert!(r_640.width() <= 290.0);
    assert!(r_420.width() <= 290.0);
    assert!(r_da_1280.width() <= 290.0);
    assert!(r_ar_640.width() <= 290.0);
}

#[test]
fn unsaved_changes_dialog_omawrite_style_and_behavior() {
    use omadraw::omarchy::FilePicker;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    struct FakePicker {
        save_target: Mutex<Option<PathBuf>>,
    }
    impl FilePicker for FakePicker {
        fn open_document(&self) -> Option<PathBuf> {
            None
        }
        fn save_document(&self, _default_name: &str) -> Option<PathBuf> {
            self.save_target.lock().unwrap().clone()
        }
        fn open_image(&self) -> Option<PathBuf> {
            None
        }
        fn save_export(&self, _default_name: &str, _ext: &str) -> Option<PathBuf> {
            None
        }
    }

    let dark_toml = "background = \"#222222\"\ndark_background = \"#191919\"\nforeground = \"#c2c2b0\"\naccent = \"#78824b\"\n";
    let dir = tempdir().unwrap();
    let theme_dir = dir.path().join("current");
    std::fs::create_dir_all(theme_dir.join("theme")).unwrap();
    std::fs::write(theme_dir.join("theme/colors.toml"), dark_toml).unwrap();
    let lang_file = dir.path().join("language");
    std::fs::write(&lang_file, "en\n").unwrap();

    let picker = Arc::new(FakePicker {
        save_target: Mutex::new(None),
    });

    let mut app = OmadrawApp::new(
        None,
        Some(OmarchyTheme::new(Some(theme_dir), None, None, None)),
        Some(Translator::new(Some(lang_file.clone()), None)),
        Some(picker.clone()),
    );
    app.history.record(&app.doc);
    app.doc.name = "Sketch".into();
    assert!(app.history.is_dirty(&app.doc));

    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let mut t = 0.0;
    let send_key = |app: &mut OmadrawApp, t: &mut f64, key: egui::Key, mods: egui::Modifiers| {
        step_ui(
            &ctx,
            app,
            t,
            mods,
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: mods,
            }],
        );
    };

    // 1. Opening via request_quit / request_new / request_open focuses Save (idx = 2).
    app.request_quit(&ctx);
    assert!(app.pending_close_confirm);
    assert_eq!(app.quit_confirm_index, 2);
    step_ui(&ctx, &mut app, &mut t, egui::Modifiers::NONE, vec![]);

    let btns = app
        .hud_rects
        .quit_confirm_buttons
        .expect("quit confirm button rects recorded");
    for (name, r) in [("Cancel", btns[0]), ("Discard", btns[1]), ("Save", btns[2])] {
        assert!(
            r.width() >= 88.0 && r.height() >= 34.0,
            "{name} button should be at least 88x34, got {r:?}"
        );
    }
    assert!(btns[0].max.x < btns[1].min.x);
    assert!(btns[1].max.x < btns[2].min.x);
    // Right-aligned in centered 420px+ dialog on 1280px screen -> Save sits past center x=640.
    assert!(btns[2].max.x > 640.0);

    // 2. Arrow / Tab navigation cycles 2 -> 0 -> 1 -> 2 and 2 -> 1 -> 0 -> 2.
    send_key(&mut app, &mut t, egui::Key::Tab, egui::Modifiers::NONE);
    assert_eq!(app.quit_confirm_index, 0);
    send_key(&mut app, &mut t, egui::Key::Tab, egui::Modifiers::NONE);
    assert_eq!(app.quit_confirm_index, 1);
    send_key(&mut app, &mut t, egui::Key::Tab, egui::Modifiers::NONE);
    assert_eq!(app.quit_confirm_index, 2);
    send_key(
        &mut app,
        &mut t,
        egui::Key::ArrowLeft,
        egui::Modifiers::NONE,
    );
    assert_eq!(app.quit_confirm_index, 1);
    send_key(&mut app, &mut t, egui::Key::Tab, egui::Modifiers::SHIFT);
    assert_eq!(app.quit_confirm_index, 0);

    // 3. Alt+S while dialog is open triggers Save (NOT Style Inspector toggle), and cancelled portal leaves doc intact.
    let style_before = app.style_panel_override;
    send_key(&mut app, &mut t, egui::Key::S, egui::Modifiers::ALT);
    assert_eq!(app.style_panel_override, style_before);
    assert!(!app.pending_close_confirm);
    for _ in 0..5 {
        std::thread::sleep(std::time::Duration::from_millis(15));
        step_ui(&ctx, &mut app, &mut t, egui::Modifiers::NONE, vec![]);
    }
    assert!(!app.allow_close_once, "cancelled save must not close app");
    assert!(app.history.is_dirty(&app.doc));

    // 4. request_new -> Save on existing file_path persists changes and starts new document.
    let save_path = dir.path().join("saved_board.omadraw");
    app.file_path = Some(save_path.clone());
    app.doc.active_page_mut().unwrap().shapes.push(Shape::new(
        "saved_node",
        10.0,
        20.0,
        ShapeKind::Geo {
            geo: GeoKind::Rectangle,
            w: 80.0,
            h: 40.0,
            text: "Persisted".into(),
            align: TextAlign::Middle,
            vertical_align: VerticalAlign::Middle,
        },
    ));
    app.request_new();
    assert!(app.pending_close_confirm);
    send_key(&mut app, &mut t, egui::Key::S, egui::Modifiers::NONE);
    assert!(save_path.exists());
    assert!(app.file_path.is_none());
    assert!(!app.history.is_dirty(&app.doc));

    // 5. request_open -> Cancel (C / Escape) keeps doc unchanged; Discard (D) executes pending close.
    app.history.record(&app.doc);
    app.doc.name = "KeepMe".into();
    app.request_open(&ctx);
    assert!(app.pending_close_confirm);
    send_key(&mut app, &mut t, egui::Key::C, egui::Modifiers::ALT);
    assert!(!app.pending_close_confirm);
    assert_eq!(app.doc.name, "KeepMe");

    app.request_quit(&ctx);
    assert!(app.pending_close_confirm);
    send_key(&mut app, &mut t, egui::Key::D, egui::Modifiers::NONE);
    assert!(!app.pending_close_confirm);
    assert!(app.allow_close_once);

    // 6. Danish mnemonics (&Annuller, &Kassér, &Gem): G triggers Save, K triggers Discard, A triggers Cancel.
    app.allow_close_once = false;
    std::fs::write(&lang_file, "da\n").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < deadline && app.translator.language() != "da" {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(app.translator.language(), "da");

    app.request_quit(&ctx);
    assert!(app.pending_close_confirm);
    send_key(&mut app, &mut t, egui::Key::A, egui::Modifiers::NONE);
    assert!(!app.pending_close_confirm);
    assert!(!app.allow_close_once);

    app.request_quit(&ctx);
    send_key(&mut app, &mut t, egui::Key::K, egui::Modifiers::ALT);
    assert!(!app.pending_close_confirm);
    assert!(app.allow_close_once);
}

#[test]
fn ui_font_follows_system_font_and_updates_live() {
    use omadraw::model::FontFamily;
    use omadraw::omarchy::SystemFontSnapshot;
    use std::path::PathBuf;

    let dark_toml = "background = \"#0e0e10\"\nforeground = \"#e6e6e9\"\naccent = \"#FFD60A\"\n";
    let (_d, mut app) = make_app(dark_toml, "en");
    app.show_grid = false;
    {
        let page = app.doc.active_page_mut().unwrap();
        page.camera.x = 0.0;
        page.camera.y = 0.0;
        page.camera.zoom = 1.0;
        page.shapes.clear();
        let mut s = Shape::new(
            "sans_box",
            -90.0,
            -40.0,
            ShapeKind::Geo {
                geo: GeoKind::Rectangle,
                w: 180.0,
                h: 80.0,
                text: "Canvas Sans".into(),
                align: TextAlign::Middle,
                vertical_align: VerticalAlign::Middle,
            },
        );
        s.style.font = FontFamily::Sans;
        page.shapes.push(s);
    }

    let crop_bytes = |img: &image::RgbaImage, x0: u32, y0: u32, w: u32, h: u32| -> Vec<u8> {
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in y0..(y0 + h) {
            for x in x0..(x0 + w) {
                out.extend_from_slice(&img.get_pixel(x, y).0);
            }
        }
        out
    };

    app.system_font
        .set_snapshot_for_test(SystemFontSnapshot::default());
    let img_default = render_window_png(&mut app, 960, 640, &[]);
    let top_default = crop_bytes(&img_default, 0, 0, 260, 64);
    let canvas_default = crop_bytes(&img_default, 390, 280, 180, 80);

    let hand_font_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("share/l-handwriting.ttf");
    let custom_snap = SystemFontSnapshot {
        family: Some("L Handwriting".into()),
        regular_path: Some(hand_font_path),
        bold_path: None,
    };
    app.system_font.set_snapshot_for_test(custom_snap.clone());
    let img_custom = render_window_png(&mut app, 960, 640, &[]);
    let top_custom = crop_bytes(&img_custom, 0, 0, 260, 64);
    let canvas_custom = crop_bytes(&img_custom, 390, 280, 180, 80);

    assert_ne!(
        top_default, top_custom,
        "UI chrome pixels must reflect the active system font"
    );
    let max_canvas_delta = canvas_default
        .iter()
        .zip(canvas_custom.iter())
        .map(|(&a, &b)| (a as i32 - b as i32).abs())
        .max()
        .unwrap_or(0);
    assert!(
        max_canvas_delta <= 32,
        "Canvas FontFamily::Sans must stay independent of system UI font; max channel delta={max_canvas_delta}"
    );

    // Verify live switch on an already-initialized egui::Context updates its applied font snapshot
    // and changes Proportional layout metrics while keeping FontFamily::Name("sans") identical.
    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let mut t = 0.0;
    app.system_font
        .set_snapshot_for_test(SystemFontSnapshot::default());
    step_ui(&ctx, &mut app, &mut t, egui::Modifiers::NONE, vec![]);
    step_ui(&ctx, &mut app, &mut t, egui::Modifiers::NONE, vec![]);
    let applied_id = egui::Id::new("omadraw_applied_system_font");
    assert_eq!(
        ctx.data(|d| d.get_temp::<SystemFontSnapshot>(applied_id)),
        Some(SystemFontSnapshot::default())
    );
    let ui_size_before = ctx.fonts(|f| {
        f.layout_no_wrap(
            "Menu Untitled".into(),
            egui::FontId::proportional(15.0),
            egui::Color32::WHITE,
        )
        .size()
    });
    let sans_size_before = ctx.fonts(|f| {
        f.layout_no_wrap(
            "Canvas Sans".into(),
            egui::FontId::new(16.0, egui::FontFamily::Name("sans".into())),
            egui::Color32::WHITE,
        )
        .size()
    });

    app.system_font.set_snapshot_for_test(custom_snap.clone());
    step_ui(&ctx, &mut app, &mut t, egui::Modifiers::NONE, vec![]);
    assert_eq!(
        ctx.data(|d| d.get_temp::<SystemFontSnapshot>(applied_id)),
        Some(custom_snap)
    );
    // Step one more frame so egui finishes swapping FontDefinitions inside ctx.fonts().
    step_ui(&ctx, &mut app, &mut t, egui::Modifiers::NONE, vec![]);
    let ui_size_after = ctx.fonts(|f| {
        f.layout_no_wrap(
            "Menu Untitled".into(),
            egui::FontId::proportional(15.0),
            egui::Color32::WHITE,
        )
        .size()
    });
    let sans_size_after = ctx.fonts(|f| {
        f.layout_no_wrap(
            "Canvas Sans".into(),
            egui::FontId::new(16.0, egui::FontFamily::Name("sans".into())),
            egui::Color32::WHITE,
        )
        .size()
    });
    assert_ne!(
        ui_size_before, ui_size_after,
        "Default UI font metrics must update when system font changes"
    );
    assert_eq!(
        sans_size_before, sans_size_after,
        "Canvas FontFamily::Sans metrics must remain invariant"
    );
}

fn step_ui_dt(
    ctx: &egui::Context,
    app: &mut OmadrawApp,
    t: &mut f64,
    dt: f64,
    events: Vec<egui::Event>,
) {
    *t += dt;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 800.0),
        )),
        time: Some(*t),
        modifiers: egui::Modifiers::NONE,
        events,
        ..Default::default()
    };
    let _ = ctx.run(raw, |c| app.ui_frame(c));
}

#[test]
fn draw_tool_velocity_varies_width_and_is_zoom_invariant() {
    let dark_toml = "background = \"#0e0e10\"\nforeground = \"#e6e6e9\"\naccent = \"#FFD60A\"\n";
    let (_d, mut app) = make_app(dark_toml, "en");
    {
        let page = app.doc.active_page_mut().unwrap();
        page.shapes.clear();
        page.camera.x = 0.0;
        page.camera.y = 0.0;
        page.camera.zoom = 1.0;
    }
    app.tool = Tool::Draw;

    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let mut t = 0.0;
    for _ in 0..2 {
        step_ui_dt(&ctx, &mut app, &mut t, 0.04, vec![]);
    }

    let draw_stroke = |ctx: &egui::Context,
                       app: &mut OmadrawApp,
                       t: &mut f64,
                       segments: &[(f32, f32, usize, f64)]|
     -> Vec<f32> {
        let start = egui::pos2(240.0, 400.0);
        step_ui_dt(
            ctx,
            app,
            t,
            0.02,
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let mut cur = start;
        for &(dx, dy, steps, dt) in segments {
            for _ in 0..steps {
                cur.x += dx;
                cur.y += dy;
                step_ui_dt(ctx, app, t, dt, vec![egui::Event::PointerMoved(cur)]);
            }
        }
        step_ui_dt(
            ctx,
            app,
            t,
            0.02,
            vec![egui::Event::PointerButton {
                pos: cur,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let shape = app.doc.active_page().unwrap().shapes.last().unwrap();
        match &shape.kind {
            ShapeKind::Draw { points, .. } => points.iter().map(|pt| pt.p).collect(),
            other => panic!("expected Draw shape, got {other:?}"),
        }
    };

    // (a) Slow drag vs fast drag
    let slow_ps = draw_stroke(&ctx, &mut app, &mut t, &[(4.0, 0.0, 12, 0.08)]); // 50 pts/s
    let slow_mean = slow_ps.iter().sum::<f32>() / slow_ps.len() as f32;
    assert!(
        slow_mean > 0.85,
        "slow deliberate drag should have thick pressure (>0.85), got {slow_mean:.3}"
    );

    let fast_ps = draw_stroke(&ctx, &mut app, &mut t, &[(40.0, 0.0, 12, 0.016)]); // 2500 pts/s
    let fast_mean = fast_ps.iter().sum::<f32>() / fast_ps.len() as f32;
    assert!(
        fast_mean < 0.35,
        "fast drag should have thin pressure (<0.35), got {fast_mean:.3}"
    );
    assert!(slow_mean > fast_mean + 0.5);

    // (b) Alternating fast -> slow -> mid-stroke high-rate fast flick -> slow
    let taper_ps = draw_stroke(
        &ctx,
        &mut app,
        &mut t,
        &[
            (15.0, 0.0, 8, 0.005), // 3000 pts/s initial flick
            (2.6, 0.0, 8, 0.05),   // 52 pts/s slow
            (6.0, 0.0, 25, 0.002), // 3000 pts/s high-rate mid-stroke flick
            (-2.6, 0.0, 8, 0.05),  // 52 pts/s slow return
        ],
    );
    assert_eq!(taper_ps.len(), 50);
    let min_in = |s: &[f32]| s.iter().copied().fold(f32::INFINITY, f32::min);
    let max_in = |s: &[f32]| s.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert!(
        min_in(&taper_ps[..9]) < 0.20,
        "initial flick must be thin (<0.20), got {:.3}",
        min_in(&taper_ps[..9])
    );
    assert!(
        max_in(&taper_ps[9..17]) > 0.80,
        "first slow segment must thicken (>0.80), got {:.3}",
        max_in(&taper_ps[9..17])
    );
    assert!(
        min_in(&taper_ps[17..42]) < 0.20,
        "mid-stroke high-rate flick must thin down (<0.20), got {:.3}",
        min_in(&taper_ps[17..42])
    );
    assert!(
        max_in(&taper_ps[42..]) > 0.80,
        "final slow segment must thicken (>0.80), got {:.3}",
        max_in(&taper_ps[42..])
    );

    // (c) Screen-space velocity invariance across zoom levels (0.5x vs 2.0x)
    app.doc.active_page_mut().unwrap().camera.zoom = 0.5;
    let ps_zoom_out = draw_stroke(&ctx, &mut app, &mut t, &[(8.0, 0.0, 15, 0.02)]); // 400 pts/s
    app.doc.active_page_mut().unwrap().camera.zoom = 2.0;
    let ps_zoom_in = draw_stroke(&ctx, &mut app, &mut t, &[(8.0, 0.0, 15, 0.02)]); // 400 pts/s
    let p_out = *ps_zoom_out.last().unwrap();
    let p_in = *ps_zoom_in.last().unwrap();
    assert!(
        (p_out - p_in).abs() < 0.02,
        "screen-space velocity should be zoom-invariant: zoom 0.5 -> {p_out:.4}, zoom 2.0 -> {p_in:.4}"
    );
}

#[test]
fn trackpad_scroll_is_immediate_responsive_and_pinch_zooms_at_cursor() {
    use omadraw::omarchy::{PinchDelta, WaylandGestureListener};
    use omadraw::render::ViewportTransform;

    let dark_toml = "background = \"#0e0e10\"\nforeground = \"#e6e6e9\"\naccent = \"#FFD60A\"\n";
    let (_d, mut app) = make_app(dark_toml, "en");
    {
        let page = app.doc.active_page_mut().unwrap();
        page.camera.x = 0.0;
        page.camera.y = 0.0;
        page.camera.zoom = 1.0;
    }

    let (listener, shared_pinch) = WaylandGestureListener::new_mock();
    app = app.with_wayland_gestures(Some(listener));

    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let mut t = 0.0;
    let center = egui::pos2(640.0, 400.0);
    for _ in 0..2 {
        step_ui(
            &ctx,
            &mut app,
            &mut t,
            egui::Modifiers::NONE,
            vec![egui::Event::PointerMoved(center)],
        );
    }

    // 1. Trackpad Point deltas (< 8px and >= 8px) pan immediately by delta * 2.5 with zero trailing lag.
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![
            egui::Event::PointerMoved(center),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(-4.0, -20.0),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let cam1 = app.doc.active_page().unwrap().camera;
    assert!(
        (cam1.x - 10.0).abs() < 1e-3 && (cam1.y - 50.0).abs() < 1e-3,
        "expected immediate 2.5x pan (10.0, 50.0), got ({:.3}, {:.3})",
        cam1.x,
        cam1.y
    );

    // Next frame with no scroll events must have zero residual momentum/lag from egui smoothing.
    step_ui(&ctx, &mut app, &mut t, egui::Modifiers::NONE, vec![]);
    let cam_after_idle = app.doc.active_page().unwrap().camera;
    assert!(
        (cam_after_idle.x - cam1.x).abs() < 1e-4 && (cam_after_idle.y - cam1.y).abs() < 1e-4,
        "expected zero trailing scroll lag on idle frame"
    );

    // 2. Native Event::Zoom anchors zoom at the pointer cursor.
    let anchor = egui::pos2(860.0, 260.0);
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerMoved(anchor)],
    );
    let vp_before =
        ViewportTransform::new(app.last_canvas_rect, app.doc.active_page().unwrap().camera);
    let world_before = vp_before.screen_to_world(anchor);

    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerMoved(anchor), egui::Event::Zoom(1.5)],
    );
    let cam_zoom = app.doc.active_page().unwrap().camera;
    assert!(
        (cam_zoom.zoom - 1.5).abs() < 1e-3,
        "expected zoom=1.5 from Event::Zoom, got {}",
        cam_zoom.zoom
    );
    let vp_after = ViewportTransform::new(app.last_canvas_rect, cam_zoom);
    let world_after = vp_after.screen_to_world(anchor);
    assert!(
        (world_before[0] - world_after[0]).abs() < 1e-2
            && (world_before[1] - world_after[1]).abs() < 1e-2,
        "pinch zoom must stay anchored at cursor: before={world_before:?}, after={world_after:?}"
    );

    // 3. WaylandGestureListener pinch zoom + simultaneous two-finger pan.
    let cam_pre_wl = app.doc.active_page().unwrap().camera;
    {
        let mut guard = shared_pinch.lock().unwrap();
        *guard = PinchDelta {
            zoom_factor: 2.0,
            pan_delta: [-15.0, 30.0],
        };
    }
    step_ui(
        &ctx,
        &mut app,
        &mut t,
        egui::Modifiers::NONE,
        vec![egui::Event::PointerMoved(center)],
    );
    let cam_post_wl = app.doc.active_page().unwrap().camera;
    assert!(
        (cam_post_wl.zoom - cam_pre_wl.zoom * 2.0).abs() < 1e-3,
        "Wayland pinch should multiply zoom by 2.0: pre={}, post={}",
        cam_pre_wl.zoom,
        cam_post_wl.zoom
    );
    assert!(
        (cam_post_wl.x - (cam_pre_wl.x + 15.0 / cam_post_wl.zoom)).abs() < 0.5
            && (cam_post_wl.y - (cam_pre_wl.y - 30.0 / cam_post_wl.zoom)).abs() < 0.5,
        "Wayland pinch pan delta should shift camera smoothly"
    );
}
