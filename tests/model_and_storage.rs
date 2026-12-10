use omadraw::model::geometry::{
    align_shapes, distribute_shapes, group_shapes, hit_test_page, recompute_bound_arrows,
    reparent_shapes, shape_world_bounds, shape_world_origin, stack_shapes, ungroup_shapes, AlignOp,
    Axis,
};
use omadraw::model::sketch::{
    dashed_draw_points, geo_outline_polygon, geo_stroke_polylines, hachure_lines_for_polygon,
    has_non_default_pressure, smooth_freehand_points, smooth_freehand_polyline,
    stroke_width_for_pressure, variable_stroke_outline_contours, velocity_to_pressure,
    StrokeVelocityTracker,
};
use omadraw::model::{
    new_id, ArrowRouting, ArrowTerminal, Arrowhead, Binding, DashStyle, Document, DrawPoint,
    GeoKind, History, Shape, ShapeKind, TextAlign, VerticalAlign,
};
use omadraw::storage::{add_image_asset, load_document, save_document};
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use tempfile::tempdir;

#[test]
fn undo_redo_and_content_dirty_tracking() {
    let mut doc = Document::new("Test Board");
    let mut history = History::new(&doc);
    assert!(!history.is_dirty(&doc));

    history.record(&doc);
    let box_id = new_id("geo");
    doc.active_page_mut().unwrap().shapes.push(Shape::new(
        box_id.clone(),
        100.0,
        120.0,
        ShapeKind::Geo {
            geo: GeoKind::Rectangle,
            w: 160.0,
            h: 80.0,
            text: "Hello".into(),
            align: TextAlign::Middle,
            vertical_align: VerticalAlign::Middle,
        },
    ));
    assert!(history.is_dirty(&doc));

    assert!(history.undo(&mut doc));
    assert!(doc.active_page().unwrap().shapes.is_empty());
    // Undoing back to saved state clears dirty flag!
    assert!(!history.is_dirty(&doc));

    assert!(history.redo(&mut doc));
    assert_eq!(doc.active_page().unwrap().shapes.len(), 1);
    assert!(history.is_dirty(&doc));

    history.mark_saved(&doc);
    assert!(!history.is_dirty(&doc));
}

#[test]
fn bound_arrows_follow_moved_and_resized_shapes() {
    let mut doc = Document::new("Arrows");
    let page = doc.active_page_mut().unwrap();

    page.shapes.push(Shape::new(
        "a",
        0.0,
        0.0,
        ShapeKind::Geo {
            geo: GeoKind::Rectangle,
            w: 100.0,
            h: 60.0,
            text: "A".into(),
            align: TextAlign::Middle,
            vertical_align: VerticalAlign::Middle,
        },
    ));
    page.shapes.push(Shape::new(
        "b",
        300.0,
        0.0,
        ShapeKind::Geo {
            geo: GeoKind::Ellipse,
            w: 100.0,
            h: 60.0,
            text: "B".into(),
            align: TextAlign::Middle,
            vertical_align: VerticalAlign::Middle,
        },
    ));
    page.shapes.push(Shape::new(
        "arr",
        0.0,
        0.0,
        ShapeKind::Arrow {
            start: [0.0, 0.0],
            end: [10.0, 0.0],
            bend: 0.0,
            routing: ArrowRouting::Straight,
            arrowhead_start: Arrowhead::None,
            arrowhead_end: Arrowhead::Arrow,
            text: String::new(),
        },
    ));
    page.bindings.push(Binding {
        id: "bind1".into(),
        arrow_id: "arr".into(),
        target_id: "a".into(),
        terminal: ArrowTerminal::Start,
        normalized_anchor: [0.5, 0.5],
        is_exact: false,
    });
    page.bindings.push(Binding {
        id: "bind2".into(),
        arrow_id: "arr".into(),
        target_id: "b".into(),
        terminal: ArrowTerminal::End,
        normalized_anchor: [0.5, 0.5],
        is_exact: false,
    });

    recompute_bound_arrows(page);
    let arr = page.shape("arr").unwrap();
    // Rectangle A right edge is x = 100, center y = 30.
    assert!((arr.x - 100.0).abs() < 1e-2, "arr.x={}", arr.x);
    assert!((arr.y - 30.0).abs() < 1e-2, "arr.y={}", arr.y);
    if let ShapeKind::Arrow { end, .. } = arr.kind {
        // Ellipse B left edge is x = 300, center y = 30 -> delta x = 200.
        assert!((end[0] - 200.0).abs() < 1e-2, "end[0]={}", end[0]);
        assert!(end[1].abs() < 1e-2, "end[1]={}", end[1]);
    } else {
        panic!("expected arrow");
    }

    // Move B down and verify arrow updates cleanly.
    page.shape_mut("b").unwrap().y = 200.0;
    recompute_bound_arrows(page);
    let arr2 = page.shape("arr").unwrap();
    let end_world = match arr2.kind {
        ShapeKind::Arrow { end, .. } => [arr2.x + end[0], arr2.y + end[1]],
        _ => unreachable!(),
    };
    let b_bounds = shape_world_bounds(page, page.shape("b").unwrap());
    assert!(b_bounds.expand(1.5).contains_point(end_world));
}

#[test]
fn arrange_grouping_and_hit_testing() {
    let mut doc = Document::new("Arrange");
    let page = doc.active_page_mut().unwrap();
    for (id, x, y) in [("s1", 10.0, 40.0), ("s2", 180.0, 90.0), ("s3", 320.0, 10.0)] {
        page.shapes.push(Shape::new(
            id,
            x,
            y,
            ShapeKind::Geo {
                geo: GeoKind::Rectangle,
                w: 80.0,
                h: 50.0,
                text: id.into(),
                align: TextAlign::Middle,
                vertical_align: VerticalAlign::Middle,
            },
        ));
    }

    let ids = vec!["s1".into(), "s2".into(), "s3".into()];
    assert!(align_shapes(page, &ids, AlignOp::Top));
    assert!((page.shape("s1").unwrap().y - 10.0).abs() < 1e-3);
    assert!((page.shape("s2").unwrap().y - 10.0).abs() < 1e-3);

    assert!(distribute_shapes(page, &ids, Axis::Horizontal));
    assert!(stack_shapes(page, &ids, Axis::Vertical, 20.0));
    assert!((page.shape("s2").unwrap().y - (page.shape("s1").unwrap().y + 70.0)).abs() < 1e-3);

    let gid = group_shapes(page, &ids).unwrap();
    assert_eq!(
        page.shape("s1").unwrap().parent_id.as_deref(),
        Some(gid.as_str())
    );
    let hit = hit_test_page(
        page,
        [
            page.shape("s1").unwrap().x + 10.0,
            page.shape("s1").unwrap().y + 10.0,
        ],
        2.0,
    );
    assert_eq!(hit.map(|s| s.id.as_str()), Some("s1"));

    let freed = ungroup_shapes(page, &[gid]);
    assert_eq!(freed.len(), 3);
    assert!(page.shape("s1").unwrap().parent_id.is_none());

    // Frame reparenting preserves world coordinates.
    page.shapes.push(Shape::new(
        "frame1",
        50.0,
        50.0,
        ShapeKind::Frame {
            name: "F".into(),
            w: 400.0,
            h: 400.0,
        },
    ));
    let before = shape_world_origin(page, page.shape("s1").unwrap());
    assert!(reparent_shapes(page, &["s1".into()], Some("frame1")));
    let after = shape_world_origin(page, page.shape("s1").unwrap());
    assert!((before[0] - after[0]).abs() < 1e-3);
    assert!((before[1] - after[1]).abs() < 1e-3);
}

#[test]
fn deterministic_sketch_and_hachure() {
    let p1 = geo_stroke_polylines(
        "shape_1",
        GeoKind::Rectangle,
        120.0,
        80.0,
        DashStyle::Draw,
        3.5,
    );
    let p2 = geo_stroke_polylines(
        "shape_1",
        GeoKind::Rectangle,
        120.0,
        80.0,
        DashStyle::Draw,
        3.5,
    );
    assert_eq!(p1, p2);
    assert_eq!(p1.len(), 2); // 2 smooth continuous rounded-corner loops
    assert!(p1[0].len() > 20 && p1[1].len() > 20);

    let pill = geo_stroke_polylines("pill_1", GeoKind::Pill, 160.0, 60.0, DashStyle::Draw, 3.5);
    assert_eq!(pill.len(), 2);
    assert!(pill[0].len() > 40);

    let ellipse = geo_stroke_polylines(
        "ellipse_1",
        GeoKind::Ellipse,
        140.0,
        90.0,
        DashStyle::Draw,
        3.5,
    );
    assert_eq!(ellipse.len(), 2);
    assert!(ellipse[0].len() > 70);

    // Freehand spline smoothing tests
    assert!(smooth_freehand_polyline(&[], false).is_empty());
    assert_eq!(smooth_freehand_polyline(&[[10.0, 20.0]], false).len(), 1);
    assert_eq!(
        smooth_freehand_polyline(&[[0.0, 0.0], [10.0, 5.0]], false),
        vec![[0.0, 0.0], [10.0, 5.0]]
    );

    let raw_open = [[0.0, 0.0], [20.0, 0.0], [40.0, 25.0], [60.0, 25.0]];
    let smooth_open = smooth_freehand_polyline(&raw_open, false);
    assert_eq!(smooth_open.first().copied(), Some(raw_open[0]));
    assert_eq!(smooth_open.last().copied(), Some(raw_open[3]));
    assert!(smooth_open.len() > raw_open.len());

    let raw_closed = [[0.0, 0.0], [40.0, 0.0], [40.0, 40.0], [0.0, 40.0]];
    let smooth_closed = smooth_freehand_polyline(&raw_closed, true);
    assert!(smooth_closed.len() > raw_closed.len());

    let poly = geo_outline_polygon(GeoKind::Diamond, 100.0, 100.0);
    let hachure = hachure_lines_for_polygon(&poly, 10.0);
    assert!(!hachure.is_empty());
}

fn tiny_png_bytes() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 100, 40, 255]));
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut buf, image::ImageFormat::Png)
        .unwrap();
    buf.into_inner()
}

#[test]
fn omadraw_zip_save_load_dedup_and_permissions() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("board.omadraw");

    let mut doc = Document::new("Zip Test");
    let png = tiny_png_bytes();
    let (id1, w1, h1) = add_image_asset(&mut doc, png.clone()).unwrap();
    let (id2, _, _) = add_image_asset(&mut doc, png.clone()).unwrap();
    assert_eq!(id1, id2);
    assert_eq!((w1, h1), (4, 4));

    doc.active_page_mut().unwrap().shapes.push(Shape::new(
        "img1",
        25.0,
        45.0,
        ShapeKind::Image {
            asset_id: id1.clone(),
            w: 120.0,
            h: 120.0,
            alt: "sample".into(),
        },
    ));

    save_document(&file_path, &doc).unwrap();
    // Verify existing permissions are preserved on overwrite.
    std::fs::set_permissions(&file_path, std::fs::Permissions::from_mode(0o640)).unwrap();
    save_document(&file_path, &doc).unwrap();
    let mode = std::fs::metadata(&file_path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640);

    // Inspect ZIP contents to verify `document.json` does not embed raw asset bytes.
    let raw_zip = std::fs::File::open(&file_path).unwrap();
    let mut zip = zip::ZipArchive::new(raw_zip).unwrap();
    let mut doc_json = String::new();
    zip.by_name("document.json")
        .unwrap()
        .read_to_string(&mut doc_json)
        .unwrap();
    assert!(!doc_json.contains("\"bytes\""));
    assert!(zip.by_name(&format!("assets/{id1}.png")).is_ok());

    let loaded = load_document(&file_path).unwrap();
    assert_eq!(loaded.name, "Zip Test");
    assert_eq!(loaded.assets.get(&id1).unwrap().bytes, png);
    assert_eq!(loaded.active_page().unwrap().shapes.len(), 1);
}

#[test]
fn tldr_json_best_effort_import() {
    let dir = tempdir().unwrap();
    let tldr_path = dir.path().join("sample.tldr");
    let tldr = serde_json::json!({
        "records": [
            { "id": "page:page", "typeName": "page", "name": "Main Page" },
            {
                "id": "shape:box1",
                "typeName": "shape",
                "type": "geo",
                "parentId": "page:page",
                "x": 50.0,
                "y": 60.0,
                "props": {
                    "geo": "rectangle",
                    "w": 200.0,
                    "h": 100.0,
                    "color": "blue",
                    "fill": "semi",
                    "richText": {
                        "type": "doc",
                        "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "Service A" }] }]
                    }
                }
            },
            {
                "id": "shape:box2",
                "typeName": "shape",
                "type": "geo",
                "parentId": "page:page",
                "x": 400.0,
                "y": 60.0,
                "props": { "geo": "ellipse", "w": 120.0, "h": 80.0, "text": "DB" }
            },
            {
                "id": "shape:arr1",
                "typeName": "shape",
                "type": "arrow",
                "parentId": "page:page",
                "x": 0.0,
                "y": 0.0,
                "props": { "start": { "x": 0.0, "y": 0.0 }, "end": { "x": 100.0, "y": 0.0 } }
            },
            {
                "id": "binding:b1",
                "typeName": "binding",
                "type": "arrow",
                "fromId": "shape:arr1",
                "toId": "shape:box1",
                "props": { "terminal": "start", "normalizedAnchor": { "x": 0.5, "y": 0.5 }, "isExact": false }
            },
            {
                "id": "binding:b2",
                "typeName": "binding",
                "type": "arrow",
                "fromId": "shape:arr1",
                "toId": "shape:box2",
                "props": { "terminal": "end", "normalizedAnchor": { "x": 0.5, "y": 0.5 }, "isExact": false }
            },
            { "id": "unknown:1", "typeName": "mystery", "foo": 42 }
        ]
    });
    std::fs::write(&tldr_path, serde_json::to_string(&tldr).unwrap()).unwrap();

    let doc = load_document(&tldr_path).unwrap();
    assert_eq!(doc.pages[0].name, "Main Page");
    assert_eq!(doc.pages[0].shapes.len(), 3);
    assert_eq!(doc.pages[0].bindings.len(), 2);
}

#[test]
fn velocity_pressure_and_variable_stroke_helpers() {
    // Slow movement -> thick (near 1.0); fast flicks -> thin (near 0.05)
    let p_still = velocity_to_pressure(0.0);
    let p_slow = velocity_to_pressure(60.0);
    let p_med = velocity_to_pressure(250.0);
    let p_fast = velocity_to_pressure(2400.0);
    assert!((p_still - 1.0).abs() < 1e-4);
    assert!(p_slow > 0.85);
    assert!((p_med - 0.5).abs() < 1e-4);
    assert!(p_fast <= 0.06);
    assert!(p_fast >= 0.05);

    // Default p = 0.5 preserves exact base_width; fast flicks thin down to 0.50x
    assert!((stroke_width_for_pressure(10.0, 0.5) - 10.0).abs() < 1e-4);
    assert!((stroke_width_for_pressure(10.0, 1.0) - 14.0).abs() < 1e-4);
    assert!((stroke_width_for_pressure(10.0, 0.0) - 5.0).abs() < 1e-4);

    let uniform = vec![
        DrawPoint {
            x: 0.0,
            y: 0.0,
            p: 0.5,
        },
        DrawPoint {
            x: 50.0,
            y: 0.0,
            p: 0.5,
        },
    ];
    assert!(!has_non_default_pressure(&uniform));

    let raw = vec![
        DrawPoint {
            x: 0.0,
            y: 0.0,
            p: 0.95,
        },
        DrawPoint {
            x: 20.0,
            y: 0.0,
            p: 0.5,
        },
        DrawPoint {
            x: 40.0,
            y: 25.0,
            p: 0.2,
        },
        DrawPoint {
            x: 60.0,
            y: 25.0,
            p: 0.8,
        },
    ];
    assert!(has_non_default_pressure(&raw));
    let smooth = smooth_freehand_points(&raw, false);
    assert!(smooth.len() > raw.len());
    assert!((smooth.first().unwrap().p - 0.95).abs() < 1e-4);
    assert!((smooth.last().unwrap().p - 0.8).abs() < 1e-4);

    let dashes = dashed_draw_points(&smooth, 10.0, 6.0, false);
    assert!(dashes.len() >= 2);
    assert!(dashes.iter().all(|seg| seg.len() >= 2));

    let open_contours = variable_stroke_outline_contours(&smooth, 6.0, false);
    assert_eq!(open_contours.len(), 1);
    assert!(open_contours[0].len() > 20);

    let closed_contours = variable_stroke_outline_contours(&raw, 6.0, true);
    assert_eq!(closed_contours.len(), 2);
}

#[test]
fn stroke_velocity_tracker_handles_high_hz_and_repeated_midstroke_flicks() {
    let mut t = 0.0_f64;
    let mut x = 0.0_f32;
    let mut tracker = StrokeVelocityTracker::new([x, 0.0], t);

    // 1. High-rate 1000Hz fast flick (2.5px per 1ms = 2500 pts/s) with interleaved 0-move frames
    for _ in 0..20 {
        t += 0.0005;
        tracker.observe([x, 0.0], t);
        t += 0.0005;
        x += 2.5;
        tracker.observe([x, 0.0], t);
        let (p, _) = tracker.sample_pressure(0.001);
        let _ = p;
    }
    assert!(
        tracker.current_speed() > 2000.0,
        "1000Hz flick speed should stay >2000 pts/s, got {}",
        tracker.current_speed()
    );
    let (p_fast1, _) = tracker.sample_pressure(0.001);
    assert!(
        p_fast1 < 0.12,
        "1000Hz fast flick should reach thin pressure (<0.12), got {p_fast1:.3}"
    );

    // 2. Slow deliberate movement (1px per 20ms = 50 pts/s for 200ms) -> thick (>0.80)
    for _ in 0..10 {
        t += 0.020;
        x += 1.0;
        tracker.observe([x, 0.0], t);
    }
    let (p_slow, _) = tracker.sample_pressure(0.200);
    assert!(
        p_slow > 0.80,
        "slow movement should climb to thick pressure (>0.80), got {p_slow:.3}"
    );

    // 3. Pause 200ms (4x 50ms stationary frames), then mid-stroke fast flick for 50ms -> thin (<0.15)
    for _ in 0..4 {
        t += 0.050;
        tracker.observe([x, 0.0], t);
    }
    let mut p_mid_flick = p_slow;
    for _ in 0..10 {
        t += 0.005;
        x += 15.0;
        tracker.observe([x, 0.0], t);
        p_mid_flick = tracker.sample_pressure(0.005).0;
    }
    assert!(
        p_mid_flick < 0.15,
        "mid-stroke flick after pause must thin down (<0.15), got {p_mid_flick:.3}"
    );
}
