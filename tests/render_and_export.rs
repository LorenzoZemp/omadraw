use omadraw::model::geometry::recompute_bound_arrows;
use omadraw::model::{
    ArrowRouting, ArrowTerminal, Arrowhead, Binding, CommentAnchor, CommentMessage, CommentThread,
    DashStyle, Document, DrawPoint, FillStyle, GeoKind, PaletteColor, Shape, ShapeKind, ShapeStyle,
    StrokeSize, TextAlign, VerticalAlign,
};
use omadraw::omarchy::ThemeSnapshot;
use omadraw::render::headless::render_canvas_png;
use omadraw::render::svg::export_svg;
use omadraw::storage::add_image_asset;
use std::collections::HashSet;

fn make_sample_document() -> Document {
    let mut doc = Document::new("Render Test");

    // Add a tiny 8x8 RGBA PNG asset.
    let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([64, 180, 255, 255]));
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut buf, image::ImageFormat::Png)
        .unwrap();
    let (asset_id, _, _) = add_image_asset(&mut doc, buf.into_inner()).unwrap();

    let page_id = doc.active_page_id.clone();
    let page = doc.active_page_mut().unwrap();

    let mut frame = Shape::new(
        "frame_1",
        0.0,
        0.0,
        ShapeKind::Frame {
            name: "Architecture".into(),
            w: 620.0,
            h: 360.0,
        },
    );
    frame.z_index = 1;
    page.shapes.push(frame);

    let mut box_a = Shape::new(
        "box_a",
        40.0,
        60.0,
        ShapeKind::Geo {
            geo: GeoKind::Rectangle,
            w: 180.0,
            h: 90.0,
            text: "Gateway".into(),
            align: TextAlign::Middle,
            vertical_align: VerticalAlign::Middle,
        },
    );
    box_a.parent_id = Some("frame_1".into());
    box_a.style = ShapeStyle {
        color: PaletteColor::Blue,
        fill: FillStyle::Pattern,
        dash: DashStyle::Draw,
        size: StrokeSize::M,
        ..Default::default()
    };
    box_a.z_index = 2;
    page.shapes.push(box_a);

    let mut box_b = Shape::new(
        "box_b",
        340.0,
        60.0,
        ShapeKind::Geo {
            geo: GeoKind::Ellipse,
            w: 180.0,
            h: 90.0,
            text: "مرحبا".into(),
            align: TextAlign::Middle,
            vertical_align: VerticalAlign::Middle,
        },
    );
    box_b.parent_id = Some("frame_1".into());
    box_b.style.color = PaletteColor::Green;
    box_b.style.fill = FillStyle::Semi;
    box_b.z_index = 3;
    page.shapes.push(box_b);

    let mut note = Shape::new(
        "note_1",
        40.0,
        200.0,
        ShapeKind::Note {
            text: "Sticky Note!".into(),
            w: 180.0,
            h: 120.0,
        },
    );
    note.parent_id = Some("frame_1".into());
    note.style.color = PaletteColor::Yellow;
    note.z_index = 4;
    page.shapes.push(note);

    let mut img_shape = Shape::new(
        "img_1",
        280.0,
        200.0,
        ShapeKind::Image {
            asset_id,
            w: 96.0,
            h: 96.0,
            alt: "icon".into(),
        },
    );
    img_shape.parent_id = Some("frame_1".into());
    img_shape.z_index = 5;
    page.shapes.push(img_shape);

    let mut arrow = Shape::new(
        "arr_1",
        0.0,
        0.0,
        ShapeKind::Arrow {
            start: [0.0, 0.0],
            end: [50.0, 0.0],
            bend: 0.0,
            routing: ArrowRouting::Straight,
            arrowhead_start: Arrowhead::None,
            arrowhead_end: Arrowhead::Triangle,
            text: "HTTPS".into(),
        },
    );
    arrow.style.color = PaletteColor::Accent;
    arrow.z_index = 6;
    page.shapes.push(arrow);

    page.bindings.push(Binding {
        id: "b1".into(),
        arrow_id: "arr_1".into(),
        target_id: "box_a".into(),
        terminal: ArrowTerminal::Start,
        normalized_anchor: [0.5, 0.5],
        is_exact: false,
    });
    page.bindings.push(Binding {
        id: "b2".into(),
        arrow_id: "arr_1".into(),
        target_id: "box_b".into(),
        terminal: ArrowTerminal::End,
        normalized_anchor: [0.5, 0.5],
        is_exact: false,
    });

    recompute_bound_arrows(page);

    doc.comments.push(CommentThread {
        id: "c1".into(),
        page_id,
        anchor: CommentAnchor::Shape {
            shape_id: "box_a".into(),
            offset: [0.0, 0.0],
        },
        resolved: false,
        messages: vec![CommentMessage {
            author: "agent".into(),
            text: "Looks clean".into(),
            created_at: 1,
        }],
    });

    doc
}

#[test]
fn headless_canvas_png_renders_visible_pixels_and_text() {
    let doc = make_sample_document();
    let theme = ThemeSnapshot::default();
    let png = render_canvas_png(&doc, None, &theme, None, 800, 500, 32.0).unwrap();
    assert_eq!(png.dimensions(), (800, 500));

    let bg = theme.background();
    let mut non_bg = 0usize;
    let mut distinct_colors = HashSet::new();
    for p in png.pixels() {
        distinct_colors.insert([p[0], p[1], p[2]]);
        if (p[0] as i16 - bg.r() as i16).abs() > 8
            || (p[1] as i16 - bg.g() as i16).abs() > 8
            || (p[2] as i16 - bg.b() as i16).abs() > 8
        {
            non_bg += 1;
        }
    }
    assert!(
        non_bg > 5000,
        "expected rendered shapes/text, got {non_bg} non-bg pixels"
    );
    assert!(distinct_colors.len() > 10, "expected rich palette colors");
}

#[test]
fn svg_export_contains_shapes_text_and_embedded_image() {
    let doc = make_sample_document();
    let theme = ThemeSnapshot::default();
    let svg = export_svg(&doc, None, &theme, None).unwrap();
    assert!(svg.starts_with("<svg "));
    assert!(svg.contains("</svg>"));
    assert!(svg.contains("<path "));
    assert!(svg.contains("Gateway"));
    assert!(svg.contains("HTTPS"));
    assert!(svg.contains("data:image/png;base64,"));
}

#[test]
fn dot_grid_covers_ultrawide_and_zoomed_out_viewport() {
    let mut app = omadraw::ui::OmadrawApp::new(None, None, None, None);
    app.show_grid = true;
    app.doc.active_page_mut().unwrap().camera.zoom = 0.25;
    let theme = app.theme.snapshot();
    let png = omadraw::ui::render_window_png(&mut app, 3440, 1440, &[]);
    let bg = theme.background();

    let is_dot = |x: u32, y: u32| -> bool {
        let p = png.get_pixel(x, y);
        (p[0] as i16 - bg.r() as i16).abs() > 3
            || (p[1] as i16 - bg.g() as i16).abs() > 3
            || (p[2] as i16 - bg.b() as i16).abs() > 3
    };

    let mut tl = false;
    let mut tr = false;
    let mut bl = false;
    let mut br = false;
    for y in (120..520).step_by(2) {
        for x in (120..720).step_by(2) {
            if is_dot(x, y) {
                tl = true;
            }
            if is_dot(2500 + x, y) {
                tr = true;
            }
            if is_dot(x, 750 + y) {
                bl = true;
            }
            if is_dot(2500 + x, 750 + y) {
                br = true;
            }
        }
    }
    assert!(
        tl && tr && bl && br,
        "missing dot grid quadrant: tl={tl} tr={tr} bl={bl} br={br}"
    );
}

#[test]
fn variable_width_draw_renders_tapered_png_and_filled_svg_outline() {
    let mut doc = Document::new("Variable Draw");
    let mut tapered = Shape::new(
        "draw_tapered",
        0.0,
        0.0,
        ShapeKind::Draw {
            points: vec![
                DrawPoint {
                    x: 0.0,
                    y: 0.0,
                    p: 1.0,
                },
                DrawPoint {
                    x: 80.0,
                    y: 0.0,
                    p: 0.85,
                },
                DrawPoint {
                    x: 160.0,
                    y: 0.0,
                    p: 0.2,
                },
                DrawPoint {
                    x: 240.0,
                    y: 0.0,
                    p: 0.10,
                },
            ],
            is_closed: false,
            is_complete: true,
        },
    );
    tapered.style = ShapeStyle {
        color: PaletteColor::Foreground,
        size: StrokeSize::XL,
        dash: DashStyle::Draw,
        ..Default::default()
    };
    doc.active_page_mut().unwrap().shapes.push(tapered);

    let theme = ThemeSnapshot::default();
    let png = render_canvas_png(&doc, None, &theme, None, 480, 200, 32.0).unwrap();
    let bg = theme.background();
    let is_ink = |x: u32, y: u32| -> bool {
        let p = png.get_pixel(x, y);
        (p[0] as i16 - bg.r() as i16).abs() > 16
            || (p[1] as i16 - bg.g() as i16).abs() > 16
            || (p[2] as i16 - bg.b() as i16).abs() > 16
    };

    let col_ink_span = |x_start: u32, x_end: u32| -> f32 {
        let mut total = 0usize;
        let mut cols = 0usize;
        for x in x_start..x_end {
            let mut count = 0usize;
            for y in 0..png.height() {
                if is_ink(x, y) {
                    count += 1;
                }
            }
            if count > 0 {
                total += count;
                cols += 1;
            }
        }
        assert!(cols > 5, "expected inked columns in [{x_start}..{x_end}]");
        total as f32 / cols as f32
    };

    let thick_span = col_ink_span(60, 120);
    let thin_span = col_ink_span(360, 420);
    assert!(
        thick_span > thin_span * 1.5,
        "expected thick start ({thick_span:.2}px) > 1.5x thin end ({thin_span:.2}px)"
    );

    let svg_var = export_svg(&doc, None, &theme, None).unwrap();
    assert!(
        svg_var.contains("stroke=\"none\""),
        "variable-pressure SVG should export a filled outline path"
    );

    // Uniform default pressure (p = 0.5) should keep compact stroked SVG path.
    let mut doc_uniform = Document::new("Uniform Draw");
    let mut uniform = Shape::new(
        "draw_uniform",
        0.0,
        0.0,
        ShapeKind::Draw {
            points: vec![
                DrawPoint {
                    x: 0.0,
                    y: 0.0,
                    p: 0.5,
                },
                DrawPoint {
                    x: 120.0,
                    y: 0.0,
                    p: 0.5,
                },
                DrawPoint {
                    x: 240.0,
                    y: 0.0,
                    p: 0.5,
                },
            ],
            is_closed: false,
            is_complete: true,
        },
    );
    uniform.style.size = StrokeSize::XL;
    doc_uniform.active_page_mut().unwrap().shapes.push(uniform);
    let svg_uniform = export_svg(&doc_uniform, None, &theme, None).unwrap();
    assert!(
        svg_uniform.contains("fill=\"none\" stroke=")
            && svg_uniform.contains("stroke-width=\"9.00\""),
        "uniform-pressure SVG should keep stroked path: {svg_uniform}"
    );
}

#[test]
fn variable_width_draw_has_no_slits_on_rapid_tapers_and_hairpins() {
    use omadraw::model::geometry::page_content_bounds;
    use omadraw::model::sketch::smooth_freehand_points;

    let mut doc = Document::new("Slit Check");
    let raw_points = vec![
        DrawPoint {
            x: 0.0,
            y: 0.0,
            p: 0.05,
        },
        DrawPoint {
            x: 30.0,
            y: 2.0,
            p: 0.4,
        },
        DrawPoint {
            x: 55.0,
            y: 4.0,
            p: 1.0,
        },
        DrawPoint {
            x: 80.0,
            y: 5.0,
            p: 0.2,
        },
        DrawPoint {
            x: 115.0,
            y: 6.0,
            p: 0.95,
        },
        // Sharp ~170-degree hairpin turnaround with rapid width change
        DrawPoint {
            x: 140.0,
            y: 8.0,
            p: 1.0,
        },
        DrawPoint {
            x: 120.0,
            y: 16.0,
            p: 0.65,
        },
        DrawPoint {
            x: 60.0,
            y: 45.0,
            p: 0.1,
        },
        DrawPoint {
            x: 10.0,
            y: 70.0,
            p: 0.9,
        },
    ];
    let mut shape = Shape::new(
        "draw_hairpin",
        0.0,
        0.0,
        ShapeKind::Draw {
            points: raw_points.clone(),
            is_closed: false,
            is_complete: true,
        },
    );
    shape.style = ShapeStyle {
        color: PaletteColor::Foreground,
        size: StrokeSize::XL,
        dash: DashStyle::Draw,
        ..Default::default()
    };
    doc.active_page_mut().unwrap().shapes.push(shape);

    let width = 520u32;
    let height = 320u32;
    let padding = 32.0f32;
    let theme = ThemeSnapshot::default();
    let png = render_canvas_png(&doc, None, &theme, None, width, height, padding).unwrap();

    let page = doc.active_page().unwrap();
    let padded = page_content_bounds(page).unwrap().expand(padding.max(16.0));
    let zoom = ((width as f32 / padded.width().max(1.0))
        .min(height as f32 / padded.height().max(1.0)))
    .clamp(0.05, 4.0);
    let center = padded.center();
    let to_img = |wx: f32, wy: f32| -> [f32; 2] {
        [
            width as f32 * 0.5 + (wx - center[0]) * zoom,
            height as f32 * 0.5 + (wy - center[1]) * zoom,
        ]
    };

    let bg = theme.background();
    let is_ink = |px: i32, py: i32| -> bool {
        if px < 0 || py < 0 || px >= width as i32 || py >= height as i32 {
            return false;
        }
        let p = png.get_pixel(px as u32, py as u32);
        (p[0] as i16 - bg.r() as i16).abs() > 24
            || (p[1] as i16 - bg.g() as i16).abs() > 24
            || (p[2] as i16 - bg.b() as i16).abs() > 24
    };
    let has_ink_near = |sx: f32, sy: f32| -> bool {
        let cx = sx.round() as i32;
        let cy = sy.round() as i32;
        (-1..=1).any(|dy| (-1..=1).any(|dx| is_ink(cx + dx, cy + dy)))
    };

    let smooth = smooth_freehand_points(&raw_points, false);
    let mut sampled = 0usize;
    let mut missed = 0usize;
    for w in smooth.windows(2) {
        let a = to_img(w[0].x, w[0].y);
        let b = to_img(w[1].x, w[1].y);
        let len = (b[0] - a[0]).hypot(b[1] - a[1]);
        let steps = (len * 2.0).ceil().max(1.0) as usize;
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let sx = a[0] + (b[0] - a[0]) * t;
            let sy = a[1] + (b[1] - a[1]) * t;
            sampled += 1;
            if !has_ink_near(sx, sy) {
                missed += 1;
            }
        }
    }
    assert!(sampled > 200);
    assert_eq!(
        missed, 0,
        "found {missed}/{sampled} unpainted centerline samples (slits) along variable-width hairpin"
    );
}
