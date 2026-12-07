use std::collections::BTreeMap;
use std::sync::{mpsc, Arc};

use omadraw::agent::cli::{http_request, try_run_cli, CliDispatch};
use omadraw::agent::lint::{diff_lints, lint_page};
use omadraw::agent::mermaid::render_mermaid_into_page;
use omadraw::agent::ops::{apply_batch, AgentOp};
use omadraw::agent::server::{discover_instances, AgentServerHandle};
use omadraw::agent::ServerCommand;
use omadraw::model::{
    ArrowRouting, Arrowhead, Document, GeoKind, History, Shape, ShapeKind, TextAlign, VerticalAlign,
};
use omadraw::omarchy::ThemeSnapshot;
use omadraw::render::headless::render_canvas_png;
use omadraw::storage::load_document;
use serde_json::json;
use tempfile::tempdir;

#[test]
fn mermaid_all_four_diagram_types_zero_lints() {
    let diagrams = [
        (
            "flowchart",
            r#"
flowchart TD
    subgraph Backend
        A[API Gateway] --> B(Auth Service)
        B --> C[(Postgres)]
    end
    D{Valid Token?} -->|yes| A
    D -.->|no| E([401 Unauthorized])
"#,
        ),
        (
            "sequence",
            r#"
sequenceDiagram
    participant U as User
    participant A as Auth
    U->>A: Login Request
    A-->>U: JWT Token
"#,
        ),
        (
            "state",
            r#"
stateDiagram-v2
    [*] --> Idle
    Idle --> Active : start
    Active --> Done : finish
    Done --> [*]
"#,
        ),
        (
            "mindmap",
            r#"
mindmap
  root((omadraw))
    Canvas
      Sketchy Strokes
      Bound Arrows
    Agent
      Mermaid
      Linting
"#,
        ),
    ];

    for (label, src) in diagrams {
        let mut doc = Document::new(label);
        let page = doc.active_page_mut().unwrap();
        let report = render_mermaid_into_page(page, src, None)
            .unwrap_or_else(|e| panic!("{label} failed: {e}"));
        assert!(
            !report.created_shape_ids.is_empty(),
            "{label} created no shapes"
        );
        let issues = lint_page(page);
        assert!(
            issues.is_empty(),
            "{label} produced unexpected lint issues: {issues:#?}"
        );
    }
}

#[test]
fn lint_rules_ignore_and_delta() {
    let mut doc = Document::new("Lint Test");
    let page = doc.active_page_mut().unwrap();

    // Two overlapping rectangles
    page.shapes.push(Shape::new(
        "r1",
        0.0,
        0.0,
        ShapeKind::Geo {
            geo: GeoKind::Rectangle,
            w: 120.0,
            h: 80.0,
            text: "One".into(),
            align: TextAlign::Middle,
            vertical_align: VerticalAlign::Middle,
        },
    ));
    page.shapes.push(Shape::new(
        "r2",
        20.0,
        10.0,
        ShapeKind::Geo {
            geo: GeoKind::Rectangle,
            w: 120.0,
            h: 80.0,
            text: "Two".into(),
            align: TextAlign::Middle,
            vertical_align: VerticalAlign::Middle,
        },
    ));
    // Unbound arrow
    page.shapes.push(Shape::new(
        "arr_unbound",
        0.0,
        200.0,
        ShapeKind::Arrow {
            start: [0.0, 0.0],
            end: [100.0, 0.0],
            bend: 0.0,
            routing: ArrowRouting::Straight,
            arrowhead_start: Arrowhead::None,
            arrowhead_end: Arrowhead::Arrow,
            text: String::new(),
        },
    ));
    // Frame + child outside frame
    page.shapes.push(Shape::new(
        "f1",
        300.0,
        0.0,
        ShapeKind::Frame {
            name: "F".into(),
            w: 150.0,
            h: 150.0,
        },
    ));
    let mut child = Shape::new(
        "child_out",
        120.0,
        20.0,
        ShapeKind::Geo {
            geo: GeoKind::Rectangle,
            w: 80.0,
            h: 60.0,
            text: String::new(),
            align: TextAlign::Middle,
            vertical_align: VerticalAlign::Middle,
        },
    );
    child.parent_id = Some("f1".into());
    page.shapes.push(child);

    // Text crossing frame border
    page.shapes.push(Shape::new(
        "t_cross",
        280.0,
        60.0,
        ShapeKind::Text {
            text: "Crossing Text Label".into(),
            w: 120.0,
            auto_size: true,
            align: TextAlign::Start,
        },
    ));

    // Tiny geo with overflowing text
    page.shapes.push(Shape::new(
        "tiny_geo",
        0.0,
        300.0,
        ShapeKind::Geo {
            geo: GeoKind::Rectangle,
            w: 60.0,
            h: 36.0,
            text: "Line 1\nLine 2\nLine 3\nLine 4".into(),
            align: TextAlign::Middle,
            vertical_align: VerticalAlign::Middle,
        },
    ));

    let before = lint_page(page);
    let codes: Vec<&str> = before.iter().map(|i| i.code.as_str()).collect();
    assert!(codes.contains(&"overlapping-shapes"), "codes={codes:?}");
    assert!(codes.contains(&"unbound-arrow"), "codes={codes:?}");
    assert!(codes.contains(&"shape-outside-frame"), "codes={codes:?}");
    assert!(codes.contains(&"text-crosses-container"), "codes={codes:?}");
    assert!(codes.contains(&"text-overflow"), "codes={codes:?}");

    // Opt out arr_unbound via meta.lintIgnore and check delta
    page.shape_mut("arr_unbound")
        .unwrap()
        .meta
        .insert("lintIgnore".into(), json!(["unbound-arrow"]));
    let after = lint_page(page);
    let delta = diff_lints(&before, &after);
    assert!(delta.new.is_empty());
    assert!(delta.resolved.iter().any(|i| i.code == "unbound-arrow"));
}

#[test]
fn atomic_batch_single_undo_and_rollback_on_error() {
    let mut doc = Document::new("Batch");
    let mut history = History::new(&doc);

    let ops = vec![
        AgentOp::AddShape {
            id: Some("n1".into()),
            page_id: None,
            parent_id: None,
            x: 50.0,
            y: 50.0,
            rotation: None,
            opacity: None,
            is_locked: None,
            style: None,
            meta: None,
            kind: ShapeKind::Geo {
                geo: GeoKind::Rectangle,
                w: 140.0,
                h: 70.0,
                text: "Source".into(),
                align: TextAlign::Middle,
                vertical_align: VerticalAlign::Middle,
            },
        },
        AgentOp::AddShape {
            id: Some("n2".into()),
            page_id: None,
            parent_id: None,
            x: 320.0,
            y: 50.0,
            rotation: None,
            opacity: None,
            is_locked: None,
            style: None,
            meta: None,
            kind: ShapeKind::Geo {
                geo: GeoKind::Rectangle,
                w: 140.0,
                h: 70.0,
                text: "Sink".into(),
                align: TextAlign::Middle,
                vertical_align: VerticalAlign::Middle,
            },
        },
        AgentOp::Connect {
            id: Some("edge1".into()),
            page_id: None,
            from: "n1".into(),
            to: "n2".into(),
            label: Some("calls".into()),
            routing: None,
            arrowhead_start: None,
            arrowhead_end: None,
            style: None,
            bend: None,
        },
    ];

    let res = apply_batch(&mut doc, &mut history, ops).unwrap();
    assert_eq!(res.created_ids.len(), 3);
    assert!(res.lints.new.is_empty());
    assert_eq!(doc.active_page().unwrap().shapes.len(), 3);
    assert_eq!(doc.active_page().unwrap().bindings.len(), 2);

    // Single undo removes entire batch.
    assert!(history.undo(&mut doc));
    assert!(doc.active_page().unwrap().shapes.is_empty());

    // Failing second op rolls back first op.
    let bad_ops = vec![
        AgentOp::AddShape {
            id: Some("temp".into()),
            page_id: None,
            parent_id: None,
            x: 0.0,
            y: 0.0,
            rotation: None,
            opacity: None,
            is_locked: None,
            style: None,
            meta: None,
            kind: ShapeKind::Note {
                text: "Should rollback".into(),
                w: 200.0,
                h: 200.0,
            },
        },
        AgentOp::Connect {
            id: None,
            page_id: None,
            from: "temp".into(),
            to: "missing_target".into(),
            label: None,
            routing: None,
            arrowhead_start: None,
            arrowhead_end: None,
            style: None,
            bend: None,
        },
    ];
    let err = apply_batch(&mut doc, &mut history, bad_ops);
    assert!(err.is_err());
    assert!(doc.active_page().unwrap().shapes.is_empty());
}

#[test]
fn live_http_server_auth_ops_and_screenshot() {
    let dir = tempdir().unwrap();
    let instances_dir = dir.path().join("instances");
    let shot_out = dir.path().join("shot.png");

    let (cmd_tx, cmd_rx) = mpsc::channel::<ServerCommand>();
    let handle = AgentServerHandle::start(
        Some(instances_dir.clone()),
        "doc_live".into(),
        "Live Test".into(),
        None,
        cmd_tx,
        Arc::new(|| {}),
    )
    .unwrap();
    let info = handle.info();

    let worker = std::thread::spawn(move || {
        let mut doc = Document::new("Live Test");
        let mut history = History::new(&doc);
        let theme = ThemeSnapshot::default();
        while let Ok(cmd) = cmd_rx.recv() {
            match cmd {
                ServerCommand::ApplyOps { ops, reply } => {
                    let r = apply_batch(&mut doc, &mut history, ops)
                        .map(|b| serde_json::to_value(b).unwrap());
                    let _ = reply.send(r);
                }
                ServerCommand::GetLint { reply, .. } => {
                    let issues = lint_page(doc.active_page().unwrap());
                    let _ = reply.send(Ok(json!({ "count": issues.len(), "issues": issues })));
                }
                ServerCommand::Screenshot {
                    width,
                    height,
                    out,
                    reply,
                    ..
                } => {
                    let p = out.unwrap();
                    let img =
                        render_canvas_png(&doc, None, &theme, None, width, height, 32.0).unwrap();
                    img.save(&p).unwrap();
                    let _ = reply.send(Ok(json!({ "file_path": p.to_string_lossy() })));
                }
                _ => {}
            }
        }
    });

    // Unauthenticated health check succeeds
    let (code, _) = http_request(info.port, "", "GET", "/health", None).unwrap();
    assert_eq!(code, 200);

    // Missing/wrong token is rejected with 401
    let (code, _) = http_request(info.port, "wrong", "GET", "/api/lint", None).unwrap();
    assert_eq!(code, 401);

    // Discover live instance from registry
    let discovered = discover_instances(Some(&instances_dir));
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].port, info.port);

    // POST /api/mermaid
    let mermaid_body = json!({ "source": "flowchart LR\n  A[Client] --> B[Server]" }).to_string();
    let (code, body) = http_request(
        info.port,
        &info.token,
        "POST",
        "/api/mermaid",
        Some(&mermaid_body),
    )
    .unwrap();
    assert_eq!(code, 200, "body={body}");

    // GET /api/lint -> 0 issues
    let (code, lint_body) = http_request(info.port, &info.token, "GET", "/api/lint", None).unwrap();
    assert_eq!(code, 200);
    let lint_v: serde_json::Value = serde_json::from_str(&lint_body).unwrap();
    assert_eq!(lint_v["count"], 0);

    // POST /api/screenshot
    let shot_body = json!({
        "mode": "canvas",
        "width": 640,
        "height": 400,
        "out": shot_out.to_string_lossy()
    })
    .to_string();
    let (code, _) = http_request(
        info.port,
        &info.token,
        "POST",
        "/api/screenshot",
        Some(&shot_body),
    )
    .unwrap();
    assert_eq!(code, 200);
    assert!(shot_out.exists());

    drop(handle);
    let _ = worker.join();
    assert!(!instances_dir
        .join(format!("{}.json", std::process::id()))
        .exists());
}

#[test]
fn headless_cli_file_roundtrip() {
    let dir = tempdir().unwrap();
    let board = dir.path().join("cli-board.omadraw");
    let svg_out = dir.path().join("cli-board.svg");
    let png_out = dir.path().join("cli-board.png");

    let run = |args: &[&str]| -> CliDispatch {
        let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        try_run_cli(&owned)
    };

    assert_eq!(
        run(&[
            "new",
            "cli-board",
            "--dir",
            dir.path().to_str().unwrap(),
            "--headless",
            "--json"
        ]),
        CliDispatch::Exit(0)
    );
    assert!(board.exists());

    assert_eq!(
        run(&[
            "mermaid",
            "flowchart TD\n  X[Start] --> Y[Finish]",
            "--file",
            board.to_str().unwrap(),
            "--json"
        ]),
        CliDispatch::Exit(0)
    );

    assert_eq!(
        run(&[
            "add",
            "note",
            "--id",
            "n_note",
            "--x",
            "400",
            "--y",
            "80",
            "--text",
            "CLI Note",
            "--file",
            board.to_str().unwrap(),
            "--json"
        ]),
        CliDispatch::Exit(0)
    );

    assert_eq!(
        run(&["lint", "--file", board.to_str().unwrap(), "--json"]),
        CliDispatch::Exit(0)
    );

    assert_eq!(
        run(&[
            "export",
            "--format",
            "svg",
            "--out",
            svg_out.to_str().unwrap(),
            "--file",
            board.to_str().unwrap(),
            "--json"
        ]),
        CliDispatch::Exit(0)
    );
    assert!(std::fs::read_to_string(&svg_out)
        .unwrap()
        .contains("CLI Note"));

    assert_eq!(
        run(&[
            "screenshot",
            "--mode",
            "canvas",
            "--size",
            "640x400",
            "--out",
            png_out.to_str().unwrap(),
            "--file",
            board.to_str().unwrap(),
            "--json"
        ]),
        CliDispatch::Exit(0)
    );
    assert!(png_out.exists());

    let loaded = load_document(&board).unwrap();
    assert!(loaded.active_page().unwrap().shapes.len() >= 4);
    let _ = BTreeMap::<String, String>::new();
}
