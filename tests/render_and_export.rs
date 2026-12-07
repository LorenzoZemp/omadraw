use omadraw::model::geometry::recompute_bound_arrows;
use omadraw::model::{
    ArrowRouting, ArrowTerminal, Arrowhead, Binding, CommentAnchor, CommentMessage, CommentThread,
    DashStyle, Document, FillStyle, GeoKind, PaletteColor, Shape, ShapeKind, ShapeStyle,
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
