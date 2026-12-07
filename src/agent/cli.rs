use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use clap::{Parser, Subcommand, ValueEnum};
use serde_json::{json, Value};

use crate::model::geometry::Aabb;
use crate::model::{
    ArrowRouting, DashStyle, Document, DrawPoint, FillStyle, FontFamily, GeoKind, History,
    PaletteColor, ShapeKind, ShapeStyle, StrokeSize, TextAlign, VerticalAlign,
};
use crate::omarchy::{read_clipboard_image, read_theme_colors, ThemeSnapshot};
use crate::render::headless::render_canvas_png;
use crate::render::svg::export_svg;
use crate::storage::{load_document, save_document};
use crate::ui::{render_window_png, OmadrawApp};

use super::install_bundled_skill;
use super::lint::lint_page;
use super::ops::{apply_batch, AgentOp, AlignKind, ArrangeAction, AxisKind, ZOrderKind};
use super::server::{discover_instances, InstanceInfo};

/// Result of dispatching CLI arguments before starting the GUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliDispatch {
    RunGui(Option<PathBuf>),
    Exit(i32),
}

const KNOWN_SUBCOMMANDS: &[&str] = &[
    "open",
    "new",
    "docs",
    "inspect",
    "shapes",
    "bindings",
    "pages",
    "comments",
    "lint",
    "add",
    "update",
    "delete",
    "connect",
    "image",
    "arrange",
    "batch",
    "mermaid",
    "screenshot",
    "export",
    "save",
    "skill",
    "help",
];

#[derive(Parser, Debug)]
#[command(
    name = "omadraw",
    version,
    about = "Native Rust tldraw-style infinite canvas & agent CLI"
)]
struct Cli {
    /// Output machine-readable JSON
    #[arg(long, global = true)]
    json: bool,

    /// Target a running instance by document ID, name, file path, or PID
    #[arg(long, global = true, value_name = "ID_OR_NAME")]
    doc: Option<String>,

    /// Operate headlessly on a .omadraw or .tldr file
    #[arg(long, global = true, value_name = "PATH")]
    file: Option<PathBuf>,

    /// Target page ID (defaults to active page)
    #[arg(long, global = true, value_name = "PAGE_ID")]
    page: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Open the GUI (optionally loading a document file)
    Open { file: Option<PathBuf> },
    /// Create a new .omadraw document
    New {
        name: String,
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(long)]
        headless: bool,
    },
    /// List running omadraw instances
    Docs,
    /// Inspect full document JSON
    Inspect,
    /// List shapes on the active or specified page
    Shapes,
    /// List arrow bindings on the active or specified page
    Bindings,
    /// List pages in the document
    Pages,
    /// List comment threads
    Comments,
    /// Run layout & diagram lint checks
    Lint,
    /// Add a new shape to the canvas
    Add {
        #[arg(value_enum)]
        kind: AddKind,
        #[arg(long, default_value_t = 0.0)]
        x: f32,
        #[arg(long, default_value_t = 0.0)]
        y: f32,
        #[arg(long)]
        w: Option<f32>,
        #[arg(long)]
        h: Option<f32>,
        #[arg(long)]
        geo: Option<String>,
        #[arg(long)]
        text: Option<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        fill: Option<String>,
        #[arg(long)]
        dash: Option<String>,
        #[arg(long)]
        size: Option<String>,
        #[arg(long)]
        font: Option<String>,
        #[arg(long)]
        points: Option<String>,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        parent: Option<String>,
    },
    /// Update an existing shape
    Update {
        id: String,
        #[arg(long)]
        x: Option<f32>,
        #[arg(long)]
        y: Option<f32>,
        #[arg(long)]
        w: Option<f32>,
        #[arg(long)]
        h: Option<f32>,
        #[arg(long)]
        text: Option<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        fill: Option<String>,
        #[arg(long)]
        dash: Option<String>,
        #[arg(long)]
        size: Option<String>,
        #[arg(long)]
        font: Option<String>,
        #[arg(long)]
        rotation: Option<f32>,
        #[arg(long)]
        opacity: Option<f32>,
        #[arg(long)]
        lock: Option<bool>,
    },
    /// Delete one or more shapes by ID
    Delete {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Connect two shapes with a bound arrow
    Connect {
        from: String,
        to: String,
        #[arg(long)]
        label: Option<String>,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        routing: Option<String>,
        #[arg(long)]
        bend: Option<f32>,
        #[arg(long)]
        id: Option<String>,
    },
    /// Insert an image from a file path or the Wayland clipboard
    Image {
        path: Option<PathBuf>,
        #[arg(long)]
        clipboard: bool,
        #[arg(long, default_value_t = 0.0)]
        x: f32,
        #[arg(long, default_value_t = 0.0)]
        y: f32,
        #[arg(long)]
        w: Option<f32>,
        #[arg(long)]
        h: Option<f32>,
        #[arg(long)]
        id: Option<String>,
    },
    /// Align, distribute, stack, group, ungroup, reparent, or reorder shapes
    Arrange {
        #[command(subcommand)]
        action: ArrangeCliAction,
    },
    /// Apply a JSON batch of AgentOp commands
    Batch {
        #[arg(value_name = "JSON")]
        ops_json: Option<String>,
        #[arg(long)]
        stdin: bool,
        #[arg(long)]
        ops_file: Option<PathBuf>,
    },
    /// Render a Mermaid diagram onto the canvas
    Mermaid {
        source: Option<String>,
        #[arg(long)]
        stdin: bool,
        #[arg(long)]
        mermaid_file: Option<PathBuf>,
        #[arg(long)]
        x: Option<f32>,
        #[arg(long)]
        y: Option<f32>,
    },
    /// Capture a PNG screenshot of the canvas or full window
    Screenshot {
        #[arg(long, default_value = "canvas")]
        mode: String,
        #[arg(long)]
        bounds: Option<String>,
        #[arg(long, default_value = "1280x800")]
        size: String,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Export the canvas to PNG or SVG
    Export {
        #[arg(long)]
        format: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Save the document
    Save {
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Manage bundled agent skills
    Skill {
        #[command(subcommand)]
        cmd: SkillCliCommand,
    },
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum AddKind {
    Geo,
    Text,
    Note,
    Frame,
    Line,
    Draw,
}

#[derive(Subcommand, Debug)]
enum ArrangeCliAction {
    Align {
        #[arg(value_enum)]
        kind: AlignCliKind,
        #[arg(required = true)]
        ids: Vec<String>,
    },
    Distribute {
        #[arg(value_enum)]
        axis: AxisCliKind,
        #[arg(required = true)]
        ids: Vec<String>,
    },
    Stack {
        #[arg(value_enum)]
        axis: AxisCliKind,
        #[arg(long, default_value_t = 24.0)]
        gap: f32,
        #[arg(required = true)]
        ids: Vec<String>,
    },
    Group {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    Ungroup {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    Reparent {
        #[arg(required = true)]
        ids: Vec<String>,
        #[arg(long)]
        parent: Option<String>,
    },
    Z {
        #[arg(value_enum)]
        kind: ZOrderCliKind,
        #[arg(required = true)]
        ids: Vec<String>,
    },
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum AlignCliKind {
    Left,
    #[value(alias = "center_x", alias = "centerx")]
    CenterX,
    Right,
    Top,
    #[value(alias = "center_y", alias = "centery")]
    CenterY,
    Bottom,
}

impl From<AlignCliKind> for AlignKind {
    fn from(v: AlignCliKind) -> Self {
        match v {
            AlignCliKind::Left => AlignKind::Left,
            AlignCliKind::CenterX => AlignKind::CenterX,
            AlignCliKind::Right => AlignKind::Right,
            AlignCliKind::Top => AlignKind::Top,
            AlignCliKind::CenterY => AlignKind::CenterY,
            AlignCliKind::Bottom => AlignKind::Bottom,
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum AxisCliKind {
    Horizontal,
    Vertical,
}

impl From<AxisCliKind> for AxisKind {
    fn from(v: AxisCliKind) -> Self {
        match v {
            AxisCliKind::Horizontal => AxisKind::Horizontal,
            AxisCliKind::Vertical => AxisKind::Vertical,
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum ZOrderCliKind {
    Front,
    Back,
    Forward,
    Backward,
}

impl From<ZOrderCliKind> for ZOrderKind {
    fn from(v: ZOrderCliKind) -> Self {
        match v {
            ZOrderCliKind::Front => ZOrderKind::Front,
            ZOrderCliKind::Back => ZOrderKind::Back,
            ZOrderCliKind::Forward => ZOrderKind::Forward,
            ZOrderCliKind::Backward => ZOrderKind::Backward,
        }
    }
}

#[derive(Subcommand, Debug)]
enum SkillCliCommand {
    /// Install the bundled omadraw skill into ~/.agents/skills/omadraw
    Install,
}

/// Checks if raw CLI `args` (excluding argv[0]) should launch the GUI directly or execute a CLI subcommand.
pub fn try_run_cli(args: &[String]) -> CliDispatch {
    if args.is_empty() {
        return CliDispatch::RunGui(None);
    }

    let has_help_or_version = args
        .iter()
        .any(|a| matches!(a.as_str(), "-h" | "--help" | "-V" | "--version"));

    if !has_help_or_version {
        if let Some(first_pos) = first_non_flag_arg(args) {
            if !KNOWN_SUBCOMMANDS.contains(&first_pos.as_str()) {
                return CliDispatch::RunGui(Some(PathBuf::from(first_pos)));
            }
        }
    }

    let mut argv = Vec::with_capacity(args.len() + 1);
    argv.push("omadraw".to_string());
    argv.extend(args.iter().cloned());

    let cli = match Cli::try_parse_from(&argv) {
        Ok(c) => c,
        Err(e) => {
            let code = e.exit_code();
            let _ = e.print();
            return CliDispatch::Exit(code);
        }
    };

    let json_mode = cli.json;
    match execute_cli(cli) {
        Ok(dispatch) => dispatch,
        Err(err) => {
            if json_mode {
                println!("{}", json!({ "ok": false, "error": err }));
            } else {
                eprintln!("Error: {err}");
            }
            CliDispatch::Exit(1)
        }
    }
}

fn first_non_flag_arg(args: &[String]) -> Option<String> {
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if matches!(arg.as_str(), "--doc" | "--file" | "--page") {
            skip_next = true;
            continue;
        }
        if arg.starts_with("--doc=") || arg.starts_with("--file=") || arg.starts_with("--page=") {
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        return Some(arg.clone());
    }
    None
}

fn execute_cli(cli: Cli) -> Result<CliDispatch, String> {
    let json_mode = cli.json;
    let doc_filter = cli.doc.clone();
    let file_opt = cli.file.clone();
    let page_opt = cli.page.clone();

    match cli.command {
        Commands::Open { file } => Ok(CliDispatch::RunGui(file)),
        Commands::New {
            name,
            dir,
            headless,
        } => {
            let target_dir = resolve_new_dir(dir);
            let filename = if name.ends_with(".omadraw") {
                name.clone()
            } else {
                format!("{name}.omadraw")
            };
            let path = target_dir.join(&filename);
            if path.exists() {
                return Err(format!("File already exists: {}", path.display()));
            }
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Untitled");
            let doc = Document::new(stem);
            save_document(&path, &doc)?;

            if headless {
                let val = json!({
                    "ok": true,
                    "doc_id": doc.id,
                    "name": doc.name,
                    "file_path": path.display().to_string(),
                });
                print_output(json_mode, &val, &path.display().to_string());
                Ok(CliDispatch::Exit(0))
            } else {
                Ok(CliDispatch::RunGui(Some(path)))
            }
        }
        Commands::Docs => {
            let instances = discover_instances(None);
            let val = serde_json::to_value(&instances)
                .map_err(|e| format!("Failed to serialize instances: {e}"))?;
            let text = if instances.is_empty() {
                "No running omadraw instances.".to_string()
            } else {
                instances
                    .iter()
                    .map(|i| {
                        format!(
                            "pid={} port={} doc_id={} name={:?} file={}",
                            i.pid,
                            i.port,
                            i.doc_id,
                            i.name,
                            i.file_path.as_deref().unwrap_or("-")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            print_output(json_mode, &val, &text);
            Ok(CliDispatch::Exit(0))
        }
        Commands::Skill { cmd } => match cmd {
            SkillCliCommand::Install => {
                let paths = install_bundled_skill()?;
                let path_strs: Vec<String> =
                    paths.iter().map(|p| p.display().to_string()).collect();
                let val = json!({ "ok": true, "installed": path_strs });
                print_output(
                    json_mode,
                    &val,
                    &format!("Installed omadraw skill: {}", path_strs.join(", ")),
                );
                Ok(CliDispatch::Exit(0))
            }
        },
        Commands::Inspect => {
            if let Some(path) = file_opt {
                let doc = load_document(&path)?;
                let val = serde_json::to_value(&doc)
                    .map_err(|e| format!("Failed to serialize document: {e}"))?;
                print_value(json_mode, &val);
            } else {
                let val = call_live_json(doc_filter.as_deref(), "GET", "/api/doc", None)?;
                print_value(json_mode, &val);
            }
            Ok(CliDispatch::Exit(0))
        }
        Commands::Shapes => {
            if let Some(path) = file_opt {
                let doc = load_document(&path)?;
                let page = resolve_doc_page(&doc, page_opt.as_deref())?;
                let val = serde_json::to_value(&page.shapes)
                    .map_err(|e| format!("Failed to serialize shapes: {e}"))?;
                print_value(json_mode, &val);
            } else {
                let route = with_page_query("/api/shapes", page_opt.as_deref());
                let val = call_live_json(doc_filter.as_deref(), "GET", &route, None)?;
                print_value(json_mode, &val);
            }
            Ok(CliDispatch::Exit(0))
        }
        Commands::Bindings => {
            if let Some(path) = file_opt {
                let doc = load_document(&path)?;
                let page = resolve_doc_page(&doc, page_opt.as_deref())?;
                let val = serde_json::to_value(&page.bindings)
                    .map_err(|e| format!("Failed to serialize bindings: {e}"))?;
                print_value(json_mode, &val);
            } else {
                let route = with_page_query("/api/bindings", page_opt.as_deref());
                let val = call_live_json(doc_filter.as_deref(), "GET", &route, None)?;
                print_value(json_mode, &val);
            }
            Ok(CliDispatch::Exit(0))
        }
        Commands::Pages => {
            if let Some(path) = file_opt {
                let doc = load_document(&path)?;
                let pages: Vec<Value> = doc
                    .pages
                    .iter()
                    .map(|p| {
                        json!({
                            "id": p.id,
                            "name": p.name,
                            "active": p.id == doc.active_page_id,
                            "shape_count": p.shapes.len(),
                            "binding_count": p.bindings.len(),
                        })
                    })
                    .collect();
                let val = json!(pages);
                print_value(json_mode, &val);
            } else {
                let val = call_live_json(doc_filter.as_deref(), "GET", "/api/pages", None)?;
                print_value(json_mode, &val);
            }
            Ok(CliDispatch::Exit(0))
        }
        Commands::Comments => {
            if let Some(path) = file_opt {
                let doc = load_document(&path)?;
                let comments: Vec<_> = match page_opt.as_deref() {
                    Some(pid) => doc
                        .comments
                        .iter()
                        .filter(|c| c.page_id == pid)
                        .cloned()
                        .collect(),
                    None => doc.comments.clone(),
                };
                let val = serde_json::to_value(&comments)
                    .map_err(|e| format!("Failed to serialize comments: {e}"))?;
                print_value(json_mode, &val);
            } else {
                let route = with_page_query("/api/comments", page_opt.as_deref());
                let val = call_live_json(doc_filter.as_deref(), "GET", &route, None)?;
                print_value(json_mode, &val);
            }
            Ok(CliDispatch::Exit(0))
        }
        Commands::Lint => {
            if let Some(path) = file_opt {
                let doc = load_document(&path)?;
                let page = resolve_doc_page(&doc, page_opt.as_deref())?;
                let issues = lint_page(page);
                let val = serde_json::to_value(&issues)
                    .map_err(|e| format!("Failed to serialize lint issues: {e}"))?;
                print_value(json_mode, &val);
            } else {
                let route = with_page_query("/api/lint", page_opt.as_deref());
                let val = call_live_json(doc_filter.as_deref(), "GET", &route, None)?;
                print_value(json_mode, &val);
            }
            Ok(CliDispatch::Exit(0))
        }
        Commands::Add {
            kind,
            x,
            y,
            w,
            h,
            geo,
            text,
            name,
            color,
            fill,
            dash,
            size,
            font,
            points,
            id,
            parent,
        } => {
            let style = build_style_from_flags(
                color.as_deref(),
                fill.as_deref(),
                dash.as_deref(),
                size.as_deref(),
                font.as_deref(),
            )?;
            let shape_kind = match kind {
                AddKind::Geo => ShapeKind::Geo {
                    geo: parse_geo_kind(geo.as_deref())?,
                    w: w.unwrap_or(180.0),
                    h: h.unwrap_or(90.0),
                    text: text.unwrap_or_default(),
                    align: TextAlign::Middle,
                    vertical_align: VerticalAlign::Middle,
                },
                AddKind::Text => ShapeKind::Text {
                    text: text.unwrap_or_default(),
                    w: w.unwrap_or(200.0),
                    auto_size: w.is_none(),
                    align: TextAlign::Start,
                },
                AddKind::Note => ShapeKind::Note {
                    text: text.unwrap_or_default(),
                    w: w.unwrap_or(200.0),
                    h: h.unwrap_or(200.0),
                },
                AddKind::Frame => ShapeKind::Frame {
                    name: name.or(text).unwrap_or_else(|| "Frame".to_string()),
                    w: w.unwrap_or(400.0),
                    h: h.unwrap_or(300.0),
                },
                AddKind::Line => {
                    let pts = match points.as_deref() {
                        Some(raw) => parse_line_points(raw)?,
                        None => vec![[0.0, 0.0], [w.unwrap_or(140.0), h.unwrap_or(0.0)]],
                    };
                    ShapeKind::Line { points: pts }
                }
                AddKind::Draw => {
                    let pts = match points.as_deref() {
                        Some(raw) => parse_draw_points(raw)?,
                        None => vec![
                            DrawPoint {
                                x: 0.0,
                                y: 0.0,
                                p: 0.5,
                            },
                            DrawPoint {
                                x: w.unwrap_or(120.0),
                                y: h.unwrap_or(40.0),
                                p: 0.5,
                            },
                        ],
                    };
                    ShapeKind::Draw {
                        points: pts,
                        is_closed: false,
                        is_complete: true,
                    }
                }
            };

            let op = AgentOp::AddShape {
                id,
                page_id: page_opt,
                parent_id: parent,
                x,
                y,
                rotation: None,
                opacity: None,
                is_locked: None,
                style,
                meta: None,
                kind: shape_kind,
            };
            run_ops_command(file_opt, doc_filter.as_deref(), vec![op], json_mode)?;
            Ok(CliDispatch::Exit(0))
        }
        Commands::Update {
            id,
            x,
            y,
            w,
            h,
            text,
            name,
            color,
            fill,
            dash,
            size,
            font,
            rotation,
            opacity,
            lock,
        } => {
            let op = AgentOp::UpdateShape {
                id,
                page_id: page_opt,
                x,
                y,
                w,
                h,
                text,
                name,
                rotation,
                opacity,
                is_locked: lock,
                style: None,
                color: color.as_deref().map(parse_palette_color).transpose()?,
                fill: fill.as_deref().map(parse_fill_style).transpose()?,
                dash: dash.as_deref().map(parse_dash_style).transpose()?,
                size: size.as_deref().map(parse_stroke_size).transpose()?,
                font: font.as_deref().map(parse_font_family).transpose()?,
                meta: None,
            };
            run_ops_command(file_opt, doc_filter.as_deref(), vec![op], json_mode)?;
            Ok(CliDispatch::Exit(0))
        }
        Commands::Delete { ids } => {
            let op = AgentOp::DeleteShapes {
                ids,
                page_id: page_opt,
            };
            run_ops_command(file_opt, doc_filter.as_deref(), vec![op], json_mode)?;
            Ok(CliDispatch::Exit(0))
        }
        Commands::Connect {
            from,
            to,
            label,
            color,
            routing,
            bend,
            id,
        } => {
            let style = build_style_from_flags(color.as_deref(), None, None, None, None)?;
            let routing = routing.as_deref().map(parse_arrow_routing).transpose()?;
            let op = AgentOp::Connect {
                id,
                page_id: page_opt,
                from,
                to,
                label,
                routing,
                arrowhead_start: None,
                arrowhead_end: None,
                style,
                bend,
            };
            run_ops_command(file_opt, doc_filter.as_deref(), vec![op], json_mode)?;
            Ok(CliDispatch::Exit(0))
        }
        Commands::Image {
            path,
            clipboard,
            x,
            y,
            w,
            h,
            id,
        } => {
            let (img_path, bytes_base64) = if clipboard {
                let png = read_clipboard_image()
                    .map_err(|e| format!("Failed to read image from clipboard: {e}"))?;
                (None, Some(STANDARD.encode(&png)))
            } else if let Some(p) = path {
                (Some(p.display().to_string()), None)
            } else {
                return Err("Provide an image <path> or pass --clipboard".to_string());
            };
            let op = AgentOp::AddImage {
                id,
                page_id: page_opt,
                path: img_path,
                bytes_base64,
                x,
                y,
                w,
                h,
                alt: None,
            };
            run_ops_command(file_opt, doc_filter.as_deref(), vec![op], json_mode)?;
            Ok(CliDispatch::Exit(0))
        }
        Commands::Arrange { action } => {
            let arrange_action = match action {
                ArrangeCliAction::Align { kind, ids } => ArrangeAction::Align {
                    ids,
                    align: kind.into(),
                },
                ArrangeCliAction::Distribute { axis, ids } => ArrangeAction::Distribute {
                    ids,
                    axis: axis.into(),
                },
                ArrangeCliAction::Stack { axis, gap, ids } => ArrangeAction::Stack {
                    ids,
                    axis: axis.into(),
                    gap,
                },
                ArrangeCliAction::Group { ids } => ArrangeAction::Group { ids },
                ArrangeCliAction::Ungroup { ids } => ArrangeAction::Ungroup { ids },
                ArrangeCliAction::Reparent { ids, parent } => ArrangeAction::Reparent {
                    ids,
                    parent_id: parent,
                },
                ArrangeCliAction::Z { kind, ids } => ArrangeAction::ZOrder {
                    ids,
                    order: kind.into(),
                },
            };
            let op = AgentOp::Arrange {
                page_id: page_opt,
                action: arrange_action,
            };
            run_ops_command(file_opt, doc_filter.as_deref(), vec![op], json_mode)?;
            Ok(CliDispatch::Exit(0))
        }
        Commands::Batch {
            ops_json,
            stdin,
            ops_file,
        } => {
            let raw = read_text_input(ops_json, stdin, ops_file, "batch ops JSON")?;
            let ops_list = parse_batch_ops(&raw)?;
            run_ops_command(file_opt, doc_filter.as_deref(), ops_list, json_mode)?;
            Ok(CliDispatch::Exit(0))
        }
        Commands::Mermaid {
            source,
            stdin,
            mermaid_file,
            x,
            y,
        } => {
            let src = read_text_input(source, stdin, mermaid_file, "Mermaid diagram source")?;
            let position = match (x, y) {
                (Some(px), Some(py)) => Some([px, py]),
                (Some(px), None) => Some([px, 0.0]),
                (None, Some(py)) => Some([0.0, py]),
                (None, None) => None,
            };
            if let Some(file_path) = file_opt {
                let op = AgentOp::Mermaid {
                    page_id: page_opt,
                    source: src,
                    position,
                };
                run_ops_command(Some(file_path), None, vec![op], json_mode)?;
            } else {
                let payload = json!({
                    "source": src,
                    "position": position,
                    "page_id": page_opt,
                });
                let body = serde_json::to_string(&payload)
                    .map_err(|e| format!("Failed to serialize mermaid request: {e}"))?;
                let val =
                    call_live_json(doc_filter.as_deref(), "POST", "/api/mermaid", Some(&body))?;
                print_value(json_mode, &val);
            }
            Ok(CliDispatch::Exit(0))
        }
        Commands::Screenshot {
            mode,
            bounds,
            size,
            out,
        } => {
            let (width, height) = parse_size(&size)?;
            let bounds_arr = bounds.as_deref().map(parse_bounds).transpose()?;
            let out_path = out.unwrap_or_else(default_screenshot_path);
            let mode_norm = mode.to_ascii_lowercase();
            if mode_norm != "canvas" && mode_norm != "window" {
                return Err(format!(
                    "Invalid screenshot mode '{mode}'; expected 'canvas' or 'window'"
                ));
            }

            if let Some(file_path) = file_opt {
                let img = if mode_norm == "window" {
                    let mut app = OmadrawApp::new(Some(file_path), None, None, None);
                    render_window_png(&mut app, width, height, &[])
                } else {
                    let doc = load_document(&file_path)?;
                    let theme = current_theme_snapshot();
                    let aabb = bounds_arr.map(|[bx, by, bw, bh]| Aabb::from_xywh(bx, by, bw, bh));
                    render_canvas_png(&doc, page_opt.as_deref(), &theme, aabb, width, height, 32.0)?
                };
                if let Some(parent) = out_path.parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent).map_err(|e| {
                            format!("Failed to create directory {}: {e}", parent.display())
                        })?;
                    }
                }
                img.save(&out_path).map_err(|e| {
                    format!("Failed to save screenshot {}: {e}", out_path.display())
                })?;
                let val = json!({
                    "file_path": out_path.display().to_string(),
                    "width": width,
                    "height": height,
                    "mode": mode_norm,
                });
                print_output(json_mode, &val, &out_path.display().to_string());
            } else {
                let payload = json!({
                    "mode": mode_norm,
                    "page_id": page_opt,
                    "bounds": bounds_arr,
                    "width": width,
                    "height": height,
                    "out": out_path.display().to_string(),
                });
                let body = serde_json::to_string(&payload)
                    .map_err(|e| format!("Failed to serialize screenshot request: {e}"))?;
                let val = call_live_json(
                    doc_filter.as_deref(),
                    "POST",
                    "/api/screenshot",
                    Some(&body),
                )?;
                print_value(json_mode, &val);
            }
            Ok(CliDispatch::Exit(0))
        }
        Commands::Export { format, out } => {
            let fmt = format.to_ascii_lowercase();
            if fmt != "png" && fmt != "svg" {
                return Err(format!(
                    "Unsupported export format '{format}'; expected 'png' or 'svg'"
                ));
            }
            if let Some(file_path) = file_opt {
                let doc = load_document(&file_path)?;
                let theme = current_theme_snapshot();
                if let Some(parent) = out.parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent).map_err(|e| {
                            format!("Failed to create directory {}: {e}", parent.display())
                        })?;
                    }
                }
                if fmt == "svg" {
                    let svg = export_svg(&doc, page_opt.as_deref(), &theme, None)?;
                    std::fs::write(&out, svg)
                        .map_err(|e| format!("Failed to write SVG {}: {e}", out.display()))?;
                } else {
                    let img = render_canvas_png(
                        &doc,
                        page_opt.as_deref(),
                        &theme,
                        None,
                        1600,
                        1200,
                        32.0,
                    )?;
                    img.save(&out)
                        .map_err(|e| format!("Failed to write PNG {}: {e}", out.display()))?;
                }
                let val = json!({
                    "ok": true,
                    "format": fmt,
                    "file_path": out.display().to_string(),
                });
                print_output(json_mode, &val, &out.display().to_string());
            } else {
                let payload = json!({
                    "format": fmt,
                    "out": out.display().to_string(),
                    "page_id": page_opt,
                });
                let body = serde_json::to_string(&payload)
                    .map_err(|e| format!("Failed to serialize export request: {e}"))?;
                let val =
                    call_live_json(doc_filter.as_deref(), "POST", "/api/export", Some(&body))?;
                print_value(json_mode, &val);
            }
            Ok(CliDispatch::Exit(0))
        }
        Commands::Save { out } => {
            if let Some(file_path) = file_opt {
                let doc = load_document(&file_path)?;
                let dest = out.unwrap_or(file_path);
                save_document(&dest, &doc)?;
                let val = json!({
                    "ok": true,
                    "file_path": dest.display().to_string(),
                });
                print_output(json_mode, &val, &dest.display().to_string());
            } else {
                let payload = match out {
                    Some(p) => json!({ "path": p.display().to_string() }),
                    None => json!({}),
                };
                let body = serde_json::to_string(&payload)
                    .map_err(|e| format!("Failed to serialize save request: {e}"))?;
                let val = call_live_json(doc_filter.as_deref(), "POST", "/api/save", Some(&body))?;
                print_value(json_mode, &val);
            }
            Ok(CliDispatch::Exit(0))
        }
    }
}

fn resolve_new_dir(dir: Option<PathBuf>) -> PathBuf {
    if let Some(d) = dir {
        return d;
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let docs = home.join("Documents");
        if docs.is_dir() {
            return docs;
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn current_theme_snapshot() -> ThemeSnapshot {
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local/state/omarchy/current");
    let primary = base.join("theme").join("colors.toml");
    let fallback = base.join("colors.toml");
    let colors_path = if primary.exists() { primary } else { fallback };
    let mut palette = read_theme_colors(&colors_path);
    if base.join("theme").join("light.mode").exists() || base.join("light.mode").exists() {
        palette.light = true;
    }
    ThemeSnapshot::from_palette(palette, 0)
}

static SHOT_SEQ: AtomicU64 = AtomicU64::new(1);

fn default_screenshot_path() -> PathBuf {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = SHOT_SEQ.fetch_add(1, Ordering::Relaxed);
    PathBuf::from(format!(
        "/tmp/omadraw-shot-{millis}-{}-{seq}.png",
        std::process::id()
    ))
}

fn resolve_doc_page<'a>(
    doc: &'a Document,
    page_id: Option<&str>,
) -> Result<&'a crate::model::Page, String> {
    match page_id {
        Some(pid) => doc
            .page(pid)
            .ok_or_else(|| format!("Page '{pid}' not found")),
        None => doc
            .active_page()
            .ok_or_else(|| "Document has no active page".to_string()),
    }
}

fn with_page_query(route: &str, page_id: Option<&str>) -> String {
    match page_id {
        Some(pid) if !pid.is_empty() => format!("{route}?page={}", url_encode(pid)),
        _ => route.to_string(),
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

fn run_ops_command(
    file_opt: Option<PathBuf>,
    doc_filter: Option<&str>,
    ops_list: Vec<AgentOp>,
    json_mode: bool,
) -> Result<(), String> {
    if let Some(path) = file_opt {
        let mut doc = load_document(&path)?;
        let mut history = History::new(&doc);
        let res = apply_batch(&mut doc, &mut history, ops_list)?;
        save_document(&path, &doc)?;
        let val = serde_json::to_value(&res)
            .map_err(|e| format!("Failed to serialize BatchResult: {e}"))?;
        print_value(json_mode, &val);
    } else {
        let body = serde_json::to_string(&ops_list)
            .map_err(|e| format!("Failed to serialize AgentOp list: {e}"))?;
        let val = call_live_json(doc_filter, "POST", "/api/ops", Some(&body))?;
        print_value(json_mode, &val);
    }
    Ok(())
}

fn parse_batch_ops(raw: &str) -> Result<Vec<AgentOp>, String> {
    let val: Value = serde_json::from_str(raw).map_err(|e| format!("Invalid batch JSON: {e}"))?;
    if val.is_array() {
        serde_json::from_value::<Vec<AgentOp>>(val).map_err(|e| format!("Invalid ops array: {e}"))
    } else if let Some(arr) = val.get("ops").filter(|v| v.is_array()) {
        serde_json::from_value::<Vec<AgentOp>>(arr.clone())
            .map_err(|e| format!("Invalid ops array: {e}"))
    } else {
        let single: AgentOp =
            serde_json::from_value(val).map_err(|e| format!("Invalid AgentOp: {e}"))?;
        Ok(vec![single])
    }
}

fn read_text_input(
    inline: Option<String>,
    use_stdin: bool,
    file_path: Option<PathBuf>,
    label: &str,
) -> Result<String, String> {
    if let Some(p) = file_path {
        return std::fs::read_to_string(&p)
            .map_err(|e| format!("Failed to read {label} from {}: {e}", p.display()));
    }
    if use_stdin {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("Failed to read {label} from stdin: {e}"))?;
        return Ok(buf);
    }
    if let Some(s) = inline {
        return Ok(s);
    }
    Err(format!(
        "No {label} provided (pass positional argument, --stdin, or file flag)"
    ))
}

fn select_instance(doc_filter: Option<&str>) -> Result<InstanceInfo, String> {
    let instances = discover_instances(None);
    if instances.is_empty() {
        return Err(
            "No running omadraw instances found. Launch omadraw or pass --file <path>.".to_string(),
        );
    }
    let Some(target) = doc_filter else {
        return Ok(instances.into_iter().next().unwrap());
    };

    if let Some(found) = instances.iter().find(|i| i.doc_id == target) {
        return Ok(found.clone());
    }
    if let Some(found) = instances.iter().find(|i| i.name == target) {
        return Ok(found.clone());
    }
    if let Some(found) = instances
        .iter()
        .find(|i| i.name.eq_ignore_ascii_case(target))
    {
        return Ok(found.clone());
    }
    if let Some(found) = instances.iter().find(|i| i.pid.to_string() == target) {
        return Ok(found.clone());
    }
    if let Some(found) = instances.iter().find(|i| {
        i.file_path
            .as_deref()
            .is_some_and(|fp| fp == target || fp.ends_with(target))
    }) {
        return Ok(found.clone());
    }

    Err(format!("No running omadraw instance matching '{target}'"))
}

fn call_live_json(
    doc_filter: Option<&str>,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> Result<Value, String> {
    let inst = select_instance(doc_filter)?;
    let (status, resp_body) = http_request(inst.port, &inst.token, method, path, body)?;
    let parsed: Value = serde_json::from_str(&resp_body)
        .unwrap_or_else(|_| json!({ "ok": (200..300).contains(&status), "raw": resp_body }));
    if !(200..300).contains(&status) {
        let msg = parsed
            .get("error")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| format!("HTTP {status}: {resp_body}"));
        return Err(msg);
    }
    Ok(parsed)
}

/// Executes a raw HTTP/1.1 request against `127.0.0.1:<port>` with optional Bearer auth.
pub fn http_request(
    port: u16,
    token: &str,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> Result<(u16, String), String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .map_err(|e| format!("Failed to connect to 127.0.0.1:{port}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let mut req_buf = String::new();
    req_buf.push_str(&format!("{method} {path} HTTP/1.1\r\n"));
    req_buf.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    req_buf.push_str("Connection: close\r\n");
    if !token.is_empty() {
        req_buf.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    if let Some(b) = body {
        req_buf.push_str("Content-Type: application/json\r\n");
        req_buf.push_str(&format!("Content-Length: {}\r\n", b.len()));
        req_buf.push_str("\r\n");
        req_buf.push_str(b);
    } else {
        if method.eq_ignore_ascii_case("POST") || method.eq_ignore_ascii_case("PUT") {
            req_buf.push_str("Content-Length: 0\r\n");
        }
        req_buf.push_str("\r\n");
    }

    stream
        .write_all(req_buf.as_bytes())
        .map_err(|e| format!("Failed to write HTTP request: {e}"))?;
    stream
        .flush()
        .map_err(|e| format!("Failed to flush HTTP request: {e}"))?;

    let mut raw_resp = Vec::new();
    stream
        .read_to_end(&mut raw_resp)
        .map_err(|e| format!("Failed to read HTTP response: {e}"))?;

    parse_http_response(&raw_resp)
}

fn parse_http_response(raw: &[u8]) -> Result<(u16, String), String> {
    let split_idx = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "Malformed HTTP response (missing header terminator)".to_string())?;
    let header_bytes = &raw[..split_idx];
    let body_bytes = &raw[split_idx + 4..];

    let header_str = String::from_utf8_lossy(header_bytes);
    let mut lines = header_str.lines();
    let status_line = lines
        .next()
        .ok_or_else(|| "Malformed HTTP response (missing status line)".to_string())?;
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("Invalid HTTP status line: {status_line}"))?;

    let is_chunked = lines.any(|line| {
        if let Some((k, v)) = line.split_once(':') {
            k.trim().eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
        } else {
            false
        }
    });

    let decoded = if is_chunked {
        decode_chunked_body(body_bytes)?
    } else {
        body_bytes.to_vec()
    };

    Ok((status_code, String::from_utf8_lossy(&decoded).into_owned()))
}

fn decode_chunked_body(mut bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while let Some(crlf) = bytes.windows(2).position(|w| w == b"\r\n") {
        let len_str = String::from_utf8_lossy(&bytes[..crlf]);
        let hex_part = len_str.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(hex_part, 16)
            .map_err(|e| format!("Invalid chunked encoding length '{hex_part}': {e}"))?;
        bytes = &bytes[crlf + 2..];
        if chunk_len == 0 {
            break;
        }
        if bytes.len() < chunk_len {
            out.extend_from_slice(bytes);
            break;
        }
        out.extend_from_slice(&bytes[..chunk_len]);
        bytes = &bytes[chunk_len..];
        if bytes.starts_with(b"\r\n") {
            bytes = &bytes[2..];
        }
    }
    Ok(out)
}

fn print_value(json_mode: bool, val: &Value) {
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(val).unwrap_or_else(|_| val.to_string())
        );
    } else if let Some(s) = val.as_str() {
        println!("{s}");
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(val).unwrap_or_else(|_| val.to_string())
        );
    }
}

fn print_output(json_mode: bool, val: &Value, human_text: &str) {
    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(val).unwrap_or_else(|_| val.to_string())
        );
    } else {
        println!("{human_text}");
    }
}

fn build_style_from_flags(
    color: Option<&str>,
    fill: Option<&str>,
    dash: Option<&str>,
    size: Option<&str>,
    font: Option<&str>,
) -> Result<Option<ShapeStyle>, String> {
    if color.is_none() && fill.is_none() && dash.is_none() && size.is_none() && font.is_none() {
        return Ok(None);
    }
    let mut style = ShapeStyle::default();
    if let Some(c) = color {
        style.color = parse_palette_color(c)?;
    }
    if let Some(f) = fill {
        style.fill = parse_fill_style(f)?;
    }
    if let Some(d) = dash {
        style.dash = parse_dash_style(d)?;
    }
    if let Some(s) = size {
        style.size = parse_stroke_size(s)?;
    }
    if let Some(f) = font {
        style.font = parse_font_family(f)?;
    }
    Ok(Some(style))
}

fn parse_geo_kind(raw: Option<&str>) -> Result<GeoKind, String> {
    match raw
        .unwrap_or("rectangle")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "rect" | "rectangle" | "box" => Ok(GeoKind::Rectangle),
        "ellipse" | "circle" | "oval" => Ok(GeoKind::Ellipse),
        "diamond" | "rhombus" => Ok(GeoKind::Diamond),
        "triangle" => Ok(GeoKind::Triangle),
        "pill" | "capsule" | "stadium" => Ok(GeoKind::Pill),
        "cloud" => Ok(GeoKind::Cloud),
        "star" => Ok(GeoKind::Star),
        other => Err(format!("Unknown geo kind '{other}'")),
    }
}

fn parse_palette_color(raw: &str) -> Result<PaletteColor, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "foreground" | "fg" | "black" | "white" => Ok(PaletteColor::Foreground),
        "accent" => Ok(PaletteColor::Accent),
        "red" => Ok(PaletteColor::Red),
        "orange" => Ok(PaletteColor::Orange),
        "yellow" => Ok(PaletteColor::Yellow),
        "green" => Ok(PaletteColor::Green),
        "cyan" => Ok(PaletteColor::Cyan),
        "blue" => Ok(PaletteColor::Blue),
        "magenta" | "purple" | "violet" => Ok(PaletteColor::Magenta),
        "muted" | "gray" | "grey" => Ok(PaletteColor::Muted),
        other => Err(format!("Unknown palette color '{other}'")),
    }
}

fn parse_fill_style(raw: &str) -> Result<FillStyle, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "none" => Ok(FillStyle::None),
        "semi" => Ok(FillStyle::Semi),
        "solid" => Ok(FillStyle::Solid),
        "pattern" | "hatch" => Ok(FillStyle::Pattern),
        other => Err(format!("Unknown fill style '{other}'")),
    }
}

fn parse_dash_style(raw: &str) -> Result<DashStyle, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "draw" | "sketch" => Ok(DashStyle::Draw),
        "solid" => Ok(DashStyle::Solid),
        "dashed" | "dash" => Ok(DashStyle::Dashed),
        "dotted" | "dot" => Ok(DashStyle::Dotted),
        other => Err(format!("Unknown dash style '{other}'")),
    }
}

fn parse_stroke_size(raw: &str) -> Result<StrokeSize, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "s" | "small" => Ok(StrokeSize::S),
        "m" | "medium" => Ok(StrokeSize::M),
        "l" | "large" => Ok(StrokeSize::L),
        "xl" | "xlarge" | "x-large" => Ok(StrokeSize::XL),
        other => Err(format!("Unknown stroke size '{other}'")),
    }
}

fn parse_font_family(raw: &str) -> Result<FontFamily, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "draw" => Ok(FontFamily::Draw),
        "sans" => Ok(FontFamily::Sans),
        "serif" => Ok(FontFamily::Serif),
        "mono" | "monospace" => Ok(FontFamily::Mono),
        other => Err(format!("Unknown font family '{other}'")),
    }
}

fn parse_arrow_routing(raw: &str) -> Result<ArrowRouting, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "straight" => Ok(ArrowRouting::Straight),
        "curved" | "curve" => Ok(ArrowRouting::Curved),
        "elbow" | "orthogonal" => Ok(ArrowRouting::Elbow),
        other => Err(format!("Unknown arrow routing '{other}'")),
    }
}

fn parse_line_points(raw: &str) -> Result<Vec<[f32; 2]>, String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') {
        return serde_json::from_str(trimmed)
            .map_err(|e| format!("Invalid JSON points array: {e}"));
    }
    let mut pts = Vec::new();
    for token in trimmed.split(|c: char| c.is_whitespace() || c == ';') {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        let (xs, ys) = token
            .split_once(',')
            .ok_or_else(|| format!("Invalid point '{token}', expected 'x,y'"))?;
        let x: f32 = xs
            .trim()
            .parse()
            .map_err(|_| format!("Invalid x coordinate in '{token}'"))?;
        let y: f32 = ys
            .trim()
            .parse()
            .map_err(|_| format!("Invalid y coordinate in '{token}'"))?;
        pts.push([x, y]);
    }
    if pts.len() < 2 {
        return Err("At least 2 points are required".to_string());
    }
    Ok(pts)
}

fn parse_draw_points(raw: &str) -> Result<Vec<DrawPoint>, String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') {
        if let Ok(pts) = serde_json::from_str::<Vec<DrawPoint>>(trimmed) {
            return Ok(pts);
        }
        if let Ok(pairs) = serde_json::from_str::<Vec<[f32; 2]>>(trimmed) {
            return Ok(pairs
                .into_iter()
                .map(|[x, y]| DrawPoint { x, y, p: 0.5 })
                .collect());
        }
    }
    let mut pts = Vec::new();
    for token in trimmed.split(|c: char| c.is_whitespace() || c == ';') {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        let parts: Vec<&str> = token.split(',').collect();
        if parts.len() < 2 || parts.len() > 3 {
            return Err(format!(
                "Invalid draw point '{token}', expected 'x,y' or 'x,y,p'"
            ));
        }
        let x: f32 = parts[0]
            .trim()
            .parse()
            .map_err(|_| format!("Invalid x coordinate in '{token}'"))?;
        let y: f32 = parts[1]
            .trim()
            .parse()
            .map_err(|_| format!("Invalid y coordinate in '{token}'"))?;
        let p: f32 = if parts.len() == 3 {
            parts[2]
                .trim()
                .parse()
                .map_err(|_| format!("Invalid pressure in '{token}'"))?
        } else {
            0.5
        };
        pts.push(DrawPoint { x, y, p });
    }
    if pts.is_empty() {
        return Err("At least 1 draw point is required".to_string());
    }
    Ok(pts)
}

fn parse_bounds(raw: &str) -> Result<[f32; 4], String> {
    let parts: Vec<&str> = raw.split(',').map(str::trim).collect();
    if parts.len() != 4 {
        return Err(format!("Invalid --bounds '{raw}', expected 'x,y,w,h'"));
    }
    let x: f32 = parts[0]
        .parse()
        .map_err(|_| format!("Invalid bounds x: '{}'", parts[0]))?;
    let y: f32 = parts[1]
        .parse()
        .map_err(|_| format!("Invalid bounds y: '{}'", parts[1]))?;
    let w: f32 = parts[2]
        .parse()
        .map_err(|_| format!("Invalid bounds w: '{}'", parts[2]))?;
    let h: f32 = parts[3]
        .parse()
        .map_err(|_| format!("Invalid bounds h: '{}'", parts[3]))?;
    Ok([x, y, w, h])
}

fn parse_size(raw: &str) -> Result<(u32, u32), String> {
    let lower = raw.trim().to_ascii_lowercase();
    let (ws, hs) = lower
        .split_once('x')
        .ok_or_else(|| format!("Invalid --size '{raw}', expected 'WxH'"))?;
    let w: u32 = ws
        .trim()
        .parse()
        .map_err(|_| format!("Invalid width in --size '{raw}'"))?;
    let h: u32 = hs
        .trim()
        .parse()
        .map_err(|_| format!("Invalid height in --size '{raw}'"))?;
    if w == 0 || h == 0 {
        return Err("Screenshot dimensions must be positive".to_string());
    }
    Ok((w, h))
}
