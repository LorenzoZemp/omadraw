use omadraw::model::geometry::{
    align_shapes, distribute_shapes, group_shapes, hit_test_page, recompute_bound_arrows,
    reparent_shapes, shape_world_bounds, shape_world_origin, stack_shapes, ungroup_shapes, AlignOp,
    Axis,
};
use omadraw::model::sketch::{
    geo_outline_polygon, geo_stroke_polylines, hachure_lines_for_polygon,
};
use omadraw::model::{
    new_id, ArrowRouting, ArrowTerminal, Arrowhead, Binding, DashStyle, Document, GeoKind, History,
    Shape, ShapeKind, TextAlign, VerticalAlign,
};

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
    assert_eq!(p1.len(), 8); // 4 edges * 2 passes

    let poly = geo_outline_polygon(GeoKind::Diamond, 100.0, 100.0);
    let hachure = hachure_lines_for_polygon(&poly, 10.0);
    assert!(!hachure.is_empty());
}
