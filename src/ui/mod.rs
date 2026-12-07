use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{
    CursorIcon, FontId, Id, PointerButton, Pos2, Rect, Sense, TextEdit, Vec2, ViewportCommand,
};
use image::RgbaImage;

use crate::agent::lint::lint_page;
use crate::agent::ops::apply_batch;
use crate::agent::server::AgentServerHandle;
use crate::agent::ServerCommand;
use crate::model::geometry::{
    align_shapes, compute_snap_guides, distribute_shapes, group_shapes, hit_test_page,
    page_content_bounds, recompute_bound_arrows, reparent_shapes, rotate_point_around,
    shape_local_bounds, shape_world_bounds, shape_world_origin, shapes_in_marquee, ungroup_shapes,
    Aabb, AlignOp, Axis, SnapGuide,
};
use crate::model::{
    new_id, ArrowRouting, ArrowTerminal, Arrowhead, Binding, Camera, CommentAnchor, CommentMessage,
    CommentThread, Document, DrawPoint, GeoKind, History, Shape, ShapeKind, ShapeStyle, TextAlign,
    VerticalAlign,
};
use crate::omarchy::{
    read_clipboard_image, read_clipboard_text, write_clipboard_image, FilePicker, OmarchyTheme,
    PortalFilePicker, ThemeSnapshot, Translator,
};
use crate::render::headless::{render_canvas_png, render_egui_ui_png};
use crate::render::svg::export_svg;
use crate::render::{paint_canvas, RenderOptions, TextureCache, ViewportTransform};
use crate::storage::{add_image_asset, load_document, save_document};

pub mod panels;
pub mod shortcuts;

use shortcuts::{handle_keyboard_shortcuts, inject_look_key, Tool};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

pub enum DragInteraction {
    Pan {
        start_screen: Pos2,
        start_cam: [f32; 2],
    },
    Move {
        start_world: [f32; 2],
        initial_origins: HashMap<String, [f32; 2]>,
        initial_bounds: Aabb,
    },
    Resize {
        handle: ResizeHandle,
        shape_id: String,
        initial_bounds: Aabb,
        initial_shape: Shape,
    },
    Rotate {
        shape_id: String,
        center: [f32; 2],
        start_angle: f32,
        initial_rotation: f32,
    },
    Marquee {
        start_world: [f32; 2],
        current_world: [f32; 2],
        additive: bool,
    },
    CreateBox {
        start_world: [f32; 2],
        current_world: [f32; 2],
        tool: Tool,
    },
    CreateArrow {
        start_world: [f32; 2],
        current_world: [f32; 2],
        start_binding: Option<(String, [f32; 2])>,
    },
    CreateLine {
        start_world: [f32; 2],
        current_world: [f32; 2],
    },
    Draw {
        points: Vec<DrawPoint>,
    },
    Erase {
        trail: Vec<[f32; 2]>,
        hit_ids: HashSet<String>,
    },
}

pub enum PortalResult {
    OpenDoc(Option<PathBuf>),
    SaveDoc {
        path: Option<PathBuf>,
        quit_after: bool,
    },
    OpenImage(Option<PathBuf>),
    ExportPng(Option<PathBuf>),
    ExportSvg(Option<PathBuf>),
}

pub struct InlineEditor {
    pub shape_id: String,
    pub text: String,
    pub screen_rect: Rect,
    pub focus_requested: bool,
}

pub struct Toast {
    pub message: String,
    pub is_error: bool,
    pub expires_at: Instant,
}

/// Main interactive `omadraw` application state.
pub struct OmadrawApp {
    pub doc: Document,
    pub history: History,
    pub file_path: Option<PathBuf>,
    pub theme: OmarchyTheme,
    pub translator: Translator,
    pub textures: TextureCache,
    pub file_picker: Arc<dyn FilePicker>,

    pub tool: Tool,
    pub last_geo: GeoKind,
    pub current_style: ShapeStyle,
    pub selected_ids: HashSet<String>,
    pub hovered_shape_id: Option<String>,
    pub binding_target_id: Option<String>,

    pub show_grid: bool,
    pub snap_to_grid: bool,
    pub show_minimap: bool,
    pub show_shortcuts: bool,
    pub show_comments: bool,
    pub comments_open_only: bool,
    pub selected_comment_id: Option<String>,
    pub comment_draft: String,
    pub show_geo_picker: bool,
    pub show_menu: bool,
    pub show_page_menu: bool,
    pub page_rename_buf: Option<(String, String)>,

    pub pending_close_confirm: bool,
    pub allow_close_once: bool,
    pub space_panning: bool,
    pub last_pointer_world: [f32; 2],
    pub last_canvas_rect: Rect,

    pub interaction: Option<DragInteraction>,
    pub inline_editor: Option<InlineEditor>,
    pub editing_shape_id: Option<String>,
    pub snap_guides: Vec<SnapGuide>,
    pub clipboard_shapes: Vec<Shape>,
    pub toast: Option<Toast>,

    pub portal_tx: Sender<PortalResult>,
    pub portal_rx: Receiver<PortalResult>,

    pub agent_rx: Option<Receiver<ServerCommand>>,
    pub server_handle: Option<AgentServerHandle>,
    last_reported_meta: (String, String, Option<String>),
}

impl OmadrawApp {
    pub fn new(
        initial_file: Option<PathBuf>,
        theme: Option<OmarchyTheme>,
        translator: Option<Translator>,
        file_picker: Option<Arc<dyn FilePicker>>,
    ) -> Self {
        let theme = theme.unwrap_or_else(|| OmarchyTheme::new(None, None, None, None));
        let translator = translator.unwrap_or_else(|| Translator::new(None, None));
        let file_picker = file_picker.unwrap_or_else(|| Arc::new(PortalFilePicker));

        let (doc, file_path, load_err) = match initial_file {
            Some(path) if path.exists() => match load_document(&path) {
                Ok(d) => (d, Some(path), None),
                Err(e) => (Document::default(), Some(path), Some(e)),
            },
            Some(path) => {
                let name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Untitled")
                    .to_string();
                (Document::new(name), Some(path), None)
            }
            None => (Document::default(), None, None),
        };

        let history = History::new(&doc);
        let (portal_tx, portal_rx) = mpsc::channel();

        let mut app = Self {
            doc,
            history,
            file_path,
            theme,
            translator,
            textures: TextureCache::default(),
            file_picker,
            tool: Tool::Select,
            last_geo: GeoKind::Rectangle,
            current_style: ShapeStyle::default(),
            selected_ids: HashSet::new(),
            hovered_shape_id: None,
            binding_target_id: None,
            show_grid: true,
            snap_to_grid: false,
            show_minimap: false,
            show_shortcuts: false,
            show_comments: false,
            comments_open_only: false,
            selected_comment_id: None,
            comment_draft: String::new(),
            show_geo_picker: false,
            show_menu: false,
            show_page_menu: false,
            page_rename_buf: None,
            pending_close_confirm: false,
            allow_close_once: false,
            space_panning: false,
            last_pointer_world: [0.0, 0.0],
            last_canvas_rect: Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0)),
            interaction: None,
            inline_editor: None,
            editing_shape_id: None,
            snap_guides: Vec::new(),
            clipboard_shapes: Vec::new(),
            toast: None,
            portal_tx,
            portal_rx,
            agent_rx: None,
            server_handle: None,
            last_reported_meta: (String::new(), String::new(), None),
        };

        if app
            .doc
            .active_page()
            .is_some_and(|p| !p.shapes.is_empty() && p.camera == Camera::default())
        {
            app.zoom_to_fit();
        }
        if let Some(err) = load_err {
            app.set_toast(err, true);
        }
        app
    }

    pub fn attach_agent_server(&mut self, rx: Receiver<ServerCommand>, handle: AgentServerHandle) {
        self.agent_rx = Some(rx);
        self.server_handle = Some(handle);
        self.sync_server_meta();
    }

    fn sync_server_meta(&mut self) {
        let fp = self
            .file_path
            .as_ref()
            .map(|p| p.to_string_lossy().to_string());
        let meta = (self.doc.id.clone(), self.doc.name.clone(), fp);
        if meta != self.last_reported_meta {
            if let Some(handle) = &self.server_handle {
                handle.update_doc_meta(meta.0.clone(), meta.1.clone(), meta.2.clone());
            }
            self.last_reported_meta = meta;
        }
    }

    fn poll_agent_server(&mut self, ctx: &egui::Context) {
        let mut cmds = Vec::new();
        if let Some(rx) = &self.agent_rx {
            while let Ok(cmd) = rx.try_recv() {
                cmds.push(cmd);
            }
        }
        if !cmds.is_empty() {
            ctx.request_repaint();
        }
        for cmd in cmds {
            self.handle_server_command(cmd);
        }
        if ctx.input(|i| i.focused) {
            if let Some(handle) = &self.server_handle {
                handle.touch_focus();
            }
        }
        self.sync_server_meta();
    }

    fn handle_server_command(&mut self, cmd: ServerCommand) {
        match cmd {
            ServerCommand::GetDoc { reply } => {
                let val = serde_json::json!({
                    "id": self.doc.id,
                    "name": self.doc.name,
                    "active_page_id": self.doc.active_page_id,
                    "file_path": self.file_path.as_ref().map(|p| p.to_string_lossy().to_string()),
                    "dirty": self.history.is_dirty(&self.doc),
                    "pages_count": self.doc.pages.len(),
                    "assets_count": self.doc.assets.len(),
                    "comments_count": self.doc.comments.len(),
                });
                let _ = reply.send(Ok(val));
            }
            ServerCommand::GetShapes { page_id, reply } => {
                let res = self
                    .resolve_page(page_id.as_deref())
                    .map(|p| serde_json::json!({ "page_id": p.id, "shapes": p.shapes }));
                let _ = reply.send(res);
            }
            ServerCommand::GetBindings { page_id, reply } => {
                let res = self
                    .resolve_page(page_id.as_deref())
                    .map(|p| serde_json::json!({ "page_id": p.id, "bindings": p.bindings }));
                let _ = reply.send(res);
            }
            ServerCommand::GetPages { reply } => {
                let pages: Vec<serde_json::Value> = self
                    .doc
                    .pages
                    .iter()
                    .map(|p| {
                        serde_json::json!({
                            "id": p.id,
                            "name": p.name,
                            "shapes_count": p.shapes.len(),
                            "bindings_count": p.bindings.len(),
                            "active": p.id == self.doc.active_page_id,
                        })
                    })
                    .collect();
                let _ = reply.send(Ok(serde_json::json!({
                    "active_page_id": self.doc.active_page_id,
                    "pages": pages,
                })));
            }
            ServerCommand::GetComments { page_id, reply } => {
                let target_pid = page_id.unwrap_or_else(|| self.doc.active_page_id.clone());
                let comments: Vec<_> = self
                    .doc
                    .comments
                    .iter()
                    .filter(|c| c.page_id == target_pid)
                    .cloned()
                    .collect();
                let _ = reply.send(Ok(serde_json::json!({
                    "page_id": target_pid,
                    "comments": comments,
                })));
            }
            ServerCommand::GetLint { page_id, reply } => {
                let res = self.resolve_page(page_id.as_deref()).map(|p| {
                    let issues = lint_page(p);
                    serde_json::json!({
                        "page_id": p.id,
                        "count": issues.len(),
                        "issues": issues,
                    })
                });
                let _ = reply.send(res);
            }
            ServerCommand::ApplyOps { ops, reply } => {
                let res = apply_batch(&mut self.doc, &mut self.history, ops).map(|batch| {
                    if batch.zoom_to_fit_requested {
                        self.zoom_to_fit();
                    }
                    serde_json::to_value(batch).unwrap_or_default()
                });
                let _ = reply.send(res);
            }
            ServerCommand::Save { path, reply } => {
                let target = path.or_else(|| self.file_path.clone());
                let res = match target {
                    Some(p) => save_document(&p, &self.doc).map(|()| {
                        self.file_path = Some(p.clone());
                        self.history.mark_saved(&self.doc);
                        serde_json::json!({
                            "saved": true,
                            "file_path": p.to_string_lossy().to_string(),
                        })
                    }),
                    None => Err("Document has no file path; pass `path` to save".to_string()),
                };
                let _ = reply.send(res);
            }
            ServerCommand::Screenshot {
                mode,
                page_id,
                bounds,
                width,
                height,
                out,
                reply,
            } => {
                let out_path = out.unwrap_or_else(|| {
                    std::env::temp_dir().join(format!("omadraw-shot-{}.png", now_secs()))
                });
                let snap = self.theme.snapshot();
                let img_res = if mode == "window" {
                    let mut preview = OmadrawApp::new(
                        None,
                        Some(OmarchyTheme::new(None, None, None, None)),
                        None,
                        Some(Arc::clone(&self.file_picker)),
                    );
                    preview.doc = self.doc.clone();
                    preview.show_grid = self.show_grid;
                    preview.show_minimap = self.show_minimap;
                    preview.show_comments = self.show_comments;
                    preview.show_shortcuts = self.show_shortcuts;
                    preview.selected_ids = self.selected_ids.clone();
                    Ok(render_window_png(&mut preview, width, height, &[]))
                } else {
                    let aabb = bounds.map(|[x, y, w, h]| Aabb::from_xywh(x, y, w, h));
                    render_canvas_png(
                        &self.doc,
                        page_id.as_deref(),
                        &snap,
                        aabb,
                        width,
                        height,
                        32.0,
                    )
                };
                let res = img_res.and_then(|img| {
                    if let Some(parent) = out_path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    img.save(&out_path)
                        .map_err(|e| format!("Failed to save screenshot: {e}"))?;
                    Ok(serde_json::json!({
                        "file_path": out_path.to_string_lossy().to_string(),
                        "width": width,
                        "height": height,
                        "mode": mode,
                    }))
                });
                let _ = reply.send(res);
            }
            ServerCommand::Export {
                format,
                page_id,
                out,
                reply,
            } => {
                let snap = self.theme.snapshot();
                let res = match format.to_ascii_lowercase().as_str() {
                    "svg" => {
                        export_svg(&self.doc, page_id.as_deref(), &snap, None).and_then(|svg| {
                            std::fs::write(&out, svg)
                                .map_err(|e| format!("Failed to write SVG: {e}"))
                        })
                    }
                    "png" => render_canvas_png(
                        &self.doc,
                        page_id.as_deref(),
                        &snap,
                        None,
                        1600,
                        1000,
                        32.0,
                    )
                    .and_then(|img| {
                        img.save(&out)
                            .map_err(|e| format!("Failed to write PNG: {e}"))
                    }),
                    other => Err(format!("Unsupported export format: {other}")),
                }
                .map(|()| {
                    serde_json::json!({
                        "exported": true,
                        "format": format,
                        "out": out.to_string_lossy().to_string(),
                    })
                });
                let _ = reply.send(res);
            }
        }
    }

    fn resolve_page(&self, page_id: Option<&str>) -> Result<&crate::model::Page, String> {
        match page_id {
            Some(pid) => self
                .doc
                .page(pid)
                .ok_or_else(|| format!("Page '{pid}' not found")),
            None => self
                .doc
                .active_page()
                .ok_or_else(|| "Document has no active page".to_string()),
        }
    }

    /// Translates `key` and applies Arabic contextual shaping + BiDi reordering when needed.
    pub fn t(&self, key: &str) -> String {
        let raw = self.translator.tr(key);
        self.translator.visual_text(&raw)
    }

    pub fn t_args(&self, key: &str, args: &[&str]) -> String {
        let raw = self.translator.tr_args(key, args);
        self.translator.visual_text(&raw)
    }

    pub fn t_n(&self, key: &str, n: i64) -> String {
        let raw = self.translator.tr_n(key, n);
        self.translator.visual_text(&raw)
    }

    pub fn display_str(&self, s: &str) -> String {
        self.translator.visual_text(s)
    }

    pub fn set_toast(&mut self, msg: impl Into<String>, is_error: bool) {
        self.toast = Some(Toast {
            message: msg.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_secs(3),
        });
    }

    pub fn display_doc_name(&self) -> String {
        if let Some(p) = &self.file_path {
            if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                return stem.to_string();
            }
        }
        if self.doc.name == "Untitled" || self.doc.name.trim().is_empty() {
            self.t("doc.untitled")
        } else {
            self.doc.name.clone()
        }
    }

    pub fn undo(&mut self) {
        if self.history.undo(&mut self.doc) {
            self.selected_ids.clear();
        }
    }

    pub fn redo(&mut self) {
        if self.history.redo(&mut self.doc) {
            self.selected_ids.clear();
        }
    }

    pub fn new_document(&mut self) {
        self.doc = Document::new("Untitled");
        self.history = History::new(&self.doc);
        self.file_path = None;
        self.selected_ids.clear();
        self.selected_comment_id = None;
        self.textures.clear();
    }

    pub fn select_all(&mut self) {
        if let Some(page) = self.doc.active_page() {
            self.selected_ids = page
                .shapes
                .iter()
                .filter(|s| !matches!(s.kind, ShapeKind::Group))
                .map(|s| s.id.clone())
                .collect();
        }
    }

    pub fn delete_selected(&mut self) {
        if self.selected_ids.is_empty() {
            return;
        }
        self.history.record(&self.doc);
        let del = self.selected_ids.clone();
        if let Some(page) = self.doc.active_page_mut() {
            page.shapes
                .retain(|s| !(del.contains(&s.id) && !s.is_locked));
            let remaining: HashSet<String> = page.shapes.iter().map(|s| s.id.clone()).collect();
            page.bindings
                .retain(|b| remaining.contains(&b.arrow_id) && remaining.contains(&b.target_id));
            recompute_bound_arrows(page);
        }
        self.selected_ids.retain(|id| {
            self.doc
                .active_page()
                .is_some_and(|p| p.shape(id).is_some())
        });
    }

    pub fn copy_selected_shapes(&mut self) {
        let Some(page) = self.doc.active_page() else {
            return;
        };
        self.clipboard_shapes = page
            .shapes
            .iter()
            .filter(|s| self.selected_ids.contains(&s.id))
            .cloned()
            .collect();
    }

    pub fn duplicate_selected(&mut self) {
        self.copy_selected_shapes();
        self.paste_copied_shapes([24.0, 24.0]);
    }

    fn paste_copied_shapes(&mut self, offset: [f32; 2]) {
        if self.clipboard_shapes.is_empty() {
            return;
        }
        let cloned = self.clipboard_shapes.clone();
        self.history.record(&self.doc);
        let mut new_sel = HashSet::new();
        if let Some(page) = self.doc.active_page_mut() {
            for (base_z, mut s) in (page.next_z_index()..).zip(cloned) {
                let nid = new_id("shape");
                s.id = nid.clone();
                s.parent_id = None;
                s.x += offset[0];
                s.y += offset[1];
                s.z_index = base_z;
                page.shapes.push(s);
                new_sel.insert(nid);
            }
        }
        self.selected_ids = new_sel;
    }

    pub fn paste_from_clipboard(&mut self) {
        // 1. Try Wayland clipboard image first (screenshots!).
        if let Ok(bytes) = read_clipboard_image() {
            let at = self.last_pointer_world;
            if self.insert_image_bytes(bytes, at).is_ok() {
                let msg = self.t("toast.pasted_image");
                self.set_toast(msg, false);
                return;
            }
        }
        // 2. If we have copied canvas shapes in memory, paste them around the pointer.
        if !self.clipboard_shapes.is_empty() {
            self.paste_copied_shapes([24.0, 24.0]);
            return;
        }
        // 3. Otherwise try clipboard text as a Text shape under the pointer.
        if let Ok(txt) = read_clipboard_text() {
            let trimmed = txt.trim();
            if !trimmed.is_empty() {
                self.history.record(&self.doc);
                let id = new_id("text");
                let mut shape = Shape::new(
                    id.clone(),
                    self.last_pointer_world[0],
                    self.last_pointer_world[1],
                    ShapeKind::Text {
                        text: trimmed.to_string(),
                        w: 280.0,
                        auto_size: true,
                        align: TextAlign::Start,
                    },
                );
                shape.style = self.current_style;
                if let Some(page) = self.doc.active_page_mut() {
                    shape.z_index = page.next_z_index();
                    page.shapes.push(shape);
                }
                self.selected_ids.clear();
                self.selected_ids.insert(id);
            }
        }
    }

    pub fn insert_image_bytes(
        &mut self,
        bytes: Vec<u8>,
        world_center: [f32; 2],
    ) -> Result<String, String> {
        let before = self.doc.clone();
        let (asset_id, w, h) = add_image_asset(&mut self.doc, bytes)?;
        self.history.record(&before);

        // Scale large screenshots down sensibly to fit ~480px max edge while keeping aspect ratio.
        let mut disp_w = w as f32;
        let mut disp_h = h as f32;
        let max_edge = disp_w.max(disp_h);
        if max_edge > 520.0 {
            let scale = 520.0 / max_edge;
            disp_w *= scale;
            disp_h *= scale;
        }

        let id = new_id("img");
        let mut shape = Shape::new(
            id.clone(),
            world_center[0] - disp_w * 0.5,
            world_center[1] - disp_h * 0.5,
            ShapeKind::Image {
                asset_id,
                w: disp_w,
                h: disp_h,
                alt: String::new(),
            },
        );
        if let Some(page) = self.doc.active_page_mut() {
            shape.z_index = page.next_z_index();
            page.shapes.push(shape);
        }
        self.selected_ids.clear();
        self.selected_ids.insert(id.clone());
        Ok(id)
    }

    pub fn copy_canvas_png_to_clipboard(&mut self) {
        let snap = self.theme.snapshot();
        match render_canvas_png(&self.doc, None, &snap, None, 1280, 800, 32.0) {
            Ok(img) => {
                let mut buf = std::io::Cursor::new(Vec::new());
                if image::DynamicImage::ImageRgba8(img)
                    .write_to(&mut buf, image::ImageFormat::Png)
                    .is_ok()
                {
                    if let Err(e) = write_clipboard_image(&buf.into_inner()) {
                        self.set_toast(e.to_string(), true);
                    } else {
                        let msg = self.t_args("toast.exported", &["PNG"]);
                        self.set_toast(msg, false);
                    }
                }
            }
            Err(e) => self.set_toast(e, true),
        }
    }

    pub fn group_selected(&mut self) {
        if self.selected_ids.len() < 2 {
            return;
        }
        let ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        self.history.record(&self.doc);
        if let Some(page) = self.doc.active_page_mut() {
            if let Some(gid) = group_shapes(page, &ids) {
                self.selected_ids.clear();
                self.selected_ids.insert(gid);
            }
        }
    }

    pub fn ungroup_selected(&mut self) {
        if self.selected_ids.is_empty() {
            return;
        }
        let ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        self.history.record(&self.doc);
        if let Some(page) = self.doc.active_page_mut() {
            let freed = ungroup_shapes(page, &ids);
            if !freed.is_empty() {
                self.selected_ids = freed.into_iter().collect();
            }
        }
    }

    pub fn toggle_lock_selected(&mut self) {
        if self.selected_ids.is_empty() {
            return;
        }
        self.history.record(&self.doc);
        let sel = self.selected_ids.clone();
        if let Some(page) = self.doc.active_page_mut() {
            let all_locked = page
                .shapes
                .iter()
                .filter(|s| sel.contains(&s.id))
                .all(|s| s.is_locked);
            for s in &mut page.shapes {
                if sel.contains(&s.id) {
                    s.is_locked = !all_locked;
                }
            }
        }
    }

    pub fn align_selected(&mut self, op: AlignOp) {
        if self.selected_ids.len() < 2 {
            return;
        }
        let ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        self.history.record(&self.doc);
        if let Some(page) = self.doc.active_page_mut() {
            align_shapes(page, &ids, op);
        }
    }

    pub fn distribute_selected(&mut self, axis: Axis) {
        if self.selected_ids.len() < 3 {
            return;
        }
        let ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        self.history.record(&self.doc);
        if let Some(page) = self.doc.active_page_mut() {
            distribute_shapes(page, &ids, axis);
        }
    }

    pub fn nudge_selected(&mut self, dx: f32, dy: f32) {
        if self.selected_ids.is_empty() {
            return;
        }
        self.history.record(&self.doc);
        let sel = self.selected_ids.clone();
        if let Some(page) = self.doc.active_page_mut() {
            for s in &mut page.shapes {
                if sel.contains(&s.id) && !s.is_locked {
                    s.x += dx;
                    s.y += dy;
                }
            }
            recompute_bound_arrows(page);
        }
    }

    pub fn apply_style_to_selected(&mut self) {
        if self.selected_ids.is_empty() {
            return;
        }
        self.history.record(&self.doc);
        let sel = self.selected_ids.clone();
        let style = self.current_style;
        if let Some(page) = self.doc.active_page_mut() {
            for s in &mut page.shapes {
                if sel.contains(&s.id) && !s.is_locked {
                    s.style = style;
                }
            }
        }
    }

    pub fn zoom_by(&mut self, factor: f32) {
        if let Some(page) = self.doc.active_page_mut() {
            page.camera.zoom = (page.camera.zoom * factor).clamp(0.1, 8.0);
        }
    }

    pub fn zoom_reset(&mut self) {
        if let Some(page) = self.doc.active_page_mut() {
            page.camera.zoom = 1.0;
        }
    }

    pub fn zoom_to_fit(&mut self) {
        let rect = self.last_canvas_rect;
        let rtl = self.translator.is_rtl();
        let left_pad = if rtl { 255.0 } else { 44.0 };
        let right_pad = if rtl { 44.0 } else { 255.0 };
        let safe_w = (rect.width() - left_pad - right_pad).max(320.0);
        let safe_h = (rect.height() - 150.0).max(240.0);
        // Shift camera slightly away from the side inspector so shapes fit cleanly in view.
        let shift_x = (right_pad - left_pad) * 0.5;
        if let Some(page) = self.doc.active_page_mut() {
            if let Some(bounds) = page_content_bounds(page) {
                let padded = bounds.expand(48.0);
                let zoom = ((safe_w / padded.width().max(1.0))
                    .min(safe_h / padded.height().max(1.0)))
                .clamp(0.15, 2.0);
                let c = padded.center();
                page.camera = Camera {
                    x: c[0] + shift_x / zoom,
                    y: c[1],
                    zoom,
                };
            } else {
                page.camera = Camera::default();
            }
        }
    }

    pub fn zoom_to_selection(&mut self) {
        if self.selected_ids.is_empty() {
            self.zoom_to_fit();
            return;
        }
        let rect = self.last_canvas_rect;
        let sel = self.selected_ids.clone();
        if let Some(page) = self.doc.active_page_mut() {
            let mut acc: Option<Aabb> = None;
            for id in &sel {
                if let Some(s) = page.shape(id) {
                    let b = shape_world_bounds(page, s);
                    acc = Some(match acc {
                        Some(p) => p.union(b),
                        None => b,
                    });
                }
            }
            if let Some(bounds) = acc {
                let padded = bounds.expand(80.0);
                let zoom = ((rect.width() / padded.width().max(1.0))
                    .min(rect.height() / padded.height().max(1.0)))
                .clamp(0.15, 3.0);
                let c = padded.center();
                page.camera = Camera {
                    x: c[0],
                    y: c[1],
                    zoom,
                };
            }
        }
    }

    pub fn trigger_save(&mut self, ctx: &egui::Context) {
        if let Some(path) = self.file_path.clone() {
            match save_document(&path, &self.doc) {
                Ok(()) => {
                    self.history.mark_saved(&self.doc);
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("file")
                        .to_string();
                    let msg = self.t_args("toast.saved", &[&name]);
                    self.set_toast(msg, false);
                }
                Err(e) => {
                    let msg = self.t_args("toast.error", &[&e]);
                    self.set_toast(msg, true);
                }
            }
        } else {
            self.trigger_save_as(ctx);
        }
    }

    pub fn trigger_save_as(&mut self, ctx: &egui::Context) {
        self.spawn_portal(ctx, false, |picker, name| PortalResult::SaveDoc {
            path: picker.save_document(&name),
            quit_after: false,
        });
    }

    pub fn trigger_save_and_quit(&mut self, ctx: &egui::Context) {
        if let Some(path) = self.file_path.clone() {
            match save_document(&path, &self.doc) {
                Ok(()) => {
                    self.history.mark_saved(&self.doc);
                    self.allow_close_once = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                Err(e) => {
                    let msg = self.t_args("toast.error", &[&e]);
                    self.set_toast(msg, true);
                }
            }
        } else {
            self.spawn_portal(ctx, false, |picker, name| PortalResult::SaveDoc {
                path: picker.save_document(&name),
                quit_after: true,
            });
        }
    }

    pub fn trigger_open(&mut self, ctx: &egui::Context) {
        self.spawn_portal(ctx, false, |picker, _| {
            PortalResult::OpenDoc(picker.open_document())
        });
    }

    pub fn trigger_insert_image(&mut self, ctx: &egui::Context) {
        self.spawn_portal(ctx, false, |picker, _| {
            PortalResult::OpenImage(picker.open_image())
        });
    }

    pub fn trigger_export_png(&mut self, ctx: &egui::Context) {
        self.spawn_portal(ctx, false, |picker, name| {
            PortalResult::ExportPng(picker.save_export(&name, "png"))
        });
    }

    pub fn trigger_export_svg(&mut self, ctx: &egui::Context) {
        self.spawn_portal(ctx, false, |picker, name| {
            PortalResult::ExportSvg(picker.save_export(&name, "svg"))
        });
    }

    fn spawn_portal(
        &self,
        ctx: &egui::Context,
        _unused: bool,
        f: impl FnOnce(Arc<dyn FilePicker>, String) -> PortalResult + Send + 'static,
    ) {
        let picker = Arc::clone(&self.file_picker);
        let tx = self.portal_tx.clone();
        let name = self.doc.name.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = f(picker, name);
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    fn poll_portal(&mut self, ctx: &egui::Context) {
        while let Ok(res) = self.portal_rx.try_recv() {
            match res {
                PortalResult::OpenDoc(Some(path)) => match load_document(&path) {
                    Ok(d) => {
                        self.doc = d;
                        self.history = History::new(&self.doc);
                        self.file_path = Some(path);
                        self.selected_ids.clear();
                        self.textures.clear();
                        self.zoom_to_fit();
                    }
                    Err(e) => {
                        let msg = self.t_args("toast.error", &[&e]);
                        self.set_toast(msg, true);
                    }
                },
                PortalResult::SaveDoc {
                    path: Some(path),
                    quit_after,
                } => match save_document(&path, &self.doc) {
                    Ok(()) => {
                        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                            self.doc.name = stem.to_string();
                        }
                        self.file_path = Some(path.clone());
                        self.history.mark_saved(&self.doc);
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("file")
                            .to_string();
                        let msg = self.t_args("toast.saved", &[&name]);
                        self.set_toast(msg, false);
                        if quit_after {
                            self.allow_close_once = true;
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                        }
                    }
                    Err(e) => {
                        let msg = self.t_args("toast.error", &[&e]);
                        self.set_toast(msg, true);
                    }
                },
                PortalResult::OpenImage(Some(path)) => match std::fs::read(&path) {
                    Ok(bytes) => {
                        let center = self
                            .doc
                            .active_page()
                            .map(|p| [p.camera.x, p.camera.y])
                            .unwrap_or([0.0, 0.0]);
                        if let Err(e) = self.insert_image_bytes(bytes, center) {
                            let msg = self.t_args("toast.error", &[&e]);
                            self.set_toast(msg, true);
                        }
                    }
                    Err(e) => {
                        let msg = self.t_args("toast.error", &[&e.to_string()]);
                        self.set_toast(msg, true);
                    }
                },
                PortalResult::ExportPng(Some(path)) => {
                    let snap = self.theme.snapshot();
                    match render_canvas_png(&self.doc, None, &snap, None, 1600, 1000, 32.0) {
                        Ok(img) => {
                            if let Err(e) = img.save(&path) {
                                let msg = self.t_args("toast.error", &[&e.to_string()]);
                                self.set_toast(msg, true);
                            } else {
                                let name = path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("PNG")
                                    .to_string();
                                let msg = self.t_args("toast.exported", &[&name]);
                                self.set_toast(msg, false);
                            }
                        }
                        Err(e) => {
                            let msg = self.t_args("toast.error", &[&e]);
                            self.set_toast(msg, true);
                        }
                    }
                }
                PortalResult::ExportSvg(Some(path)) => {
                    let snap = self.theme.snapshot();
                    match export_svg(&self.doc, None, &snap, None) {
                        Ok(svg) => {
                            if let Err(e) = std::fs::write(&path, svg) {
                                let msg = self.t_args("toast.error", &[&e.to_string()]);
                                self.set_toast(msg, true);
                            } else {
                                let name = path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("SVG")
                                    .to_string();
                                let msg = self.t_args("toast.exported", &[&name]);
                                self.set_toast(msg, false);
                            }
                        }
                        Err(e) => {
                            let msg = self.t_args("toast.error", &[&e]);
                            self.set_toast(msg, true);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub fn request_quit(&mut self, ctx: &egui::Context) {
        if self.history.is_dirty(&self.doc) {
            self.pending_close_confirm = true;
        } else {
            self.allow_close_once = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    pub fn cancel_active_interaction(&mut self) {
        self.interaction = None;
        self.snap_guides.clear();
        self.binding_target_id = None;
    }

    pub fn commit_inline_edit(&mut self) {
        let Some(ed) = self.inline_editor.take() else {
            self.editing_shape_id = None;
            return;
        };
        self.editing_shape_id = None;
        let current_text = self
            .doc
            .active_page()
            .and_then(|p| p.shape(&ed.shape_id))
            .map(shape_text_value)
            .unwrap_or_default();
        if current_text != ed.text {
            self.history.record(&self.doc);
            if let Some(page) = self.doc.active_page_mut() {
                if let Some(shape) = page.shape_mut(&ed.shape_id) {
                    set_shape_text(shape, ed.text);
                }
            }
        }
    }

    fn begin_inline_edit(&mut self, shape_id: &str, vp: ViewportTransform) {
        let Some(page) = self.doc.active_page() else {
            return;
        };
        let Some(shape) = page.shape(shape_id) else {
            return;
        };
        if shape.is_locked
            || matches!(
                shape.kind,
                ShapeKind::Image { .. }
                    | ShapeKind::Draw { .. }
                    | ShapeKind::Line { .. }
                    | ShapeKind::Group
            )
        {
            return;
        }
        let text = shape_text_value(shape);
        let bounds = shape_world_bounds(page, shape);
        let mut screen_rect = vp.world_aabb_to_screen(bounds);
        if screen_rect.width() < 120.0 {
            screen_rect = Rect::from_center_size(
                screen_rect.center(),
                Vec2::new(140.0, screen_rect.height().max(36.0)),
            );
        }
        if screen_rect.height() < 34.0 {
            screen_rect =
                Rect::from_center_size(screen_rect.center(), Vec2::new(screen_rect.width(), 36.0));
        }
        self.editing_shape_id = Some(shape_id.to_string());
        self.inline_editor = Some(InlineEditor {
            shape_id: shape_id.to_string(),
            text,
            screen_rect,
            focus_requested: true,
        });
    }

    fn apply_egui_theme(&self, ctx: &egui::Context, snap: &ThemeSnapshot) {
        let mut visuals = if snap.light {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        };
        let r = snap.radius.min(12);
        visuals.window_fill = snap.surface_bg();
        visuals.panel_fill = snap.surface_bg();
        visuals.extreme_bg_color = snap.background();
        visuals.faint_bg_color = snap.surface_bg();
        visuals.override_text_color = Some(snap.foreground());
        visuals.selection.bg_fill = snap.selection();
        visuals.selection.stroke = egui::Stroke::new(1.0_f32, snap.accent());
        visuals.window_stroke = egui::Stroke::new(1.0_f32, snap.surface_border());
        visuals.window_corner_radius = egui::CornerRadius::same(r);
        visuals.widgets.noninteractive.bg_fill = snap.surface_bg();
        visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, snap.foreground());
        visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(r.min(6));
        visuals.widgets.inactive.bg_fill = snap.surface_bg();
        visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, snap.foreground());
        visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(r.min(6));
        visuals.widgets.hovered.bg_fill = snap.selection();
        visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, snap.foreground());
        visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(r.min(6));
        visuals.widgets.active.bg_fill = snap.accent();
        visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, snap.accent_foreground());
        visuals.widgets.active.corner_radius = egui::CornerRadius::same(r.min(6));
        ctx.set_visuals(visuals);
    }

    /// Renders one complete UI + canvas frame. Called by `eframe::App::update` and offscreen tests.
    pub fn ui_frame(&mut self, ctx: &egui::Context) {
        self.poll_portal(ctx);
        self.poll_agent_server(ctx);

        // Handle native window close intercept for unsaved changes.
        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_close_once
            && self.history.is_dirty(&self.doc)
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.pending_close_confirm = true;
        }

        // Expire toast if elapsed.
        if let Some(t) = &self.toast {
            if Instant::now() >= t.expires_at {
                self.toast = None;
            }
        }

        // Handle dropped files.
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() {
            let at = self.last_pointer_world;
            for df in dropped {
                if let Some(path) = df.path {
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if matches!(ext.as_str(), "omadraw" | "tldr" | "tldraw") {
                        if let Ok(d) = load_document(&path) {
                            self.doc = d;
                            self.history = History::new(&self.doc);
                            self.file_path = Some(path);
                            self.selected_ids.clear();
                            self.textures.clear();
                            self.zoom_to_fit();
                        }
                    } else if let Ok(bytes) = std::fs::read(&path) {
                        let _ = self.insert_image_bytes(bytes, at);
                    }
                }
            }
        }

        let snap = self.theme.snapshot();
        self.apply_egui_theme(ctx, &snap);

        let text_focused = self.inline_editor.is_some() || ctx.memory(|m| m.focused().is_some());
        handle_keyboard_shortcuts(self, ctx, text_focused);

        let rtl = self.translator.is_rtl();

        // Optional Comments Side Drawer
        if self.show_comments {
            panels::show_comments_panel(self, ctx, &snap, rtl);
        }

        // Central Infinite Canvas
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                self.last_canvas_rect = rect;
                let response = ui.allocate_rect(rect, Sense::click_and_drag());

                let active_cam = self.doc.active_page().map(|p| p.camera).unwrap_or_default();
                let vp = ViewportTransform::new(rect, active_cam);

                self.handle_canvas_input(ctx, &response, vp);

                let draft = self.build_draft_shape();
                if let Some(page) = self.doc.active_page().cloned() {
                    let marquee = match &self.interaction {
                        Some(DragInteraction::Marquee {
                            start_world,
                            current_world,
                            ..
                        }) => Some(Aabb::from_points(&[*start_world, *current_world]).unwrap()),
                        _ => None,
                    };
                    let eraser_trail: Vec<[f32; 2]> = match &self.interaction {
                        Some(DragInteraction::Erase { trail, .. }) => trail.clone(),
                        _ => Vec::new(),
                    };
                    let opts = RenderOptions {
                        show_grid: self.show_grid,
                        show_minimap: self.show_minimap,
                        show_selection: true,
                        show_comments: true,
                        selected_ids: &self.selected_ids,
                        hovered_shape_id: self.hovered_shape_id.as_deref(),
                        binding_target_id: self.binding_target_id.as_deref(),
                        editing_shape_id: self.editing_shape_id.as_deref(),
                        marquee,
                        snap_guides: &self.snap_guides,
                        eraser_trail: &eraser_trail,
                        draft_shape: draft.as_ref(),
                        selected_comment_id: self.selected_comment_id.as_deref(),
                        rtl_ui: rtl,
                    };
                    paint_canvas(
                        ctx,
                        ui.painter(),
                        rect,
                        &self.doc,
                        &page,
                        &snap,
                        &mut self.textures,
                        &opts,
                    );
                }

                // Inline canvas text editor overlay
                self.show_inline_editor(ctx, &snap);
            });

        // Floating HUD chrome
        panels::show_top_bar(self, ctx, &snap, rtl);
        panels::show_style_inspector(self, ctx, &snap, rtl);
        panels::show_bottom_dock(self, ctx, &snap);
        panels::show_zoom_pill(self, ctx, &snap, rtl);

        if let Some(toast) = &self.toast {
            panels::show_toast(self, ctx, &snap, &toast.message.clone(), toast.is_error);
        }
        if self.show_shortcuts {
            panels::show_shortcuts_modal(self, ctx, &snap);
        }
        if self.pending_close_confirm {
            panels::show_quit_confirm_modal(self, ctx, &snap);
        }
    }

    fn show_inline_editor(&mut self, ctx: &egui::Context, snap: &ThemeSnapshot) {
        let Some(mut ed) = self.inline_editor.take() else {
            return;
        };
        let mut commit = false;
        let area_id = Id::new("omadraw_inline_text_editor");
        egui::Area::new(area_id)
            .fixed_pos(ed.screen_rect.min)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                let frame = egui::Frame::NONE
                    .fill(snap.surface_bg())
                    .stroke(egui::Stroke::new(1.5_f32, snap.accent()))
                    .corner_radius(egui::CornerRadius::same(snap.radius.min(6)))
                    .inner_margin(egui::Margin::same(6));
                frame.show(ui, |ui| {
                    ui.set_min_size(ed.screen_rect.size());
                    let resp = ui.add(
                        TextEdit::multiline(&mut ed.text)
                            .desired_width(ed.screen_rect.width().max(110.0))
                            .font(FontId::proportional(15.0))
                            .frame(false),
                    );
                    if ed.focus_requested {
                        resp.request_focus();
                        ed.focus_requested = false;
                    }
                    if resp.lost_focus() {
                        commit = true;
                    }
                    if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter)) {
                        commit = true;
                    }
                });
            });
        self.inline_editor = Some(ed);
        if commit {
            self.commit_inline_edit();
        }
    }

    fn handle_canvas_input(
        &mut self,
        ctx: &egui::Context,
        response: &egui::Response,
        vp: ViewportTransform,
    ) {
        // Hover pointer tracking
        if let Some(pos) = ctx.pointer_hover_pos() {
            self.last_pointer_world = vp.screen_to_world(pos);
            if self.interaction.is_none() && response.hovered() {
                let tol = 6.0 / vp.camera.zoom.max(0.2);
                self.hovered_shape_id = self
                    .doc
                    .active_page()
                    .and_then(|p| hit_test_page(p, self.last_pointer_world, tol))
                    .map(|s| s.id.clone());
            }
        }

        // Scroll zoom & pinch zoom
        if response.hovered() {
            let (scroll_delta, zoom_delta) = ctx.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
            let zoom_factor = if (zoom_delta - 1.0).abs() > 0.001 {
                Some(zoom_delta)
            } else if scroll_delta.y.abs() > 0.5 {
                Some((1.0 + scroll_delta.y * 0.002).clamp(0.75, 1.35))
            } else {
                None
            };
            if let Some(factor) = zoom_factor {
                let anchor_screen = ctx.pointer_hover_pos().unwrap_or(vp.canvas_rect.center());
                let before_world = vp.screen_to_world(anchor_screen);
                if let Some(page) = self.doc.active_page_mut() {
                    page.camera.zoom = (page.camera.zoom * factor).clamp(0.1, 8.0);
                    let vp_after = ViewportTransform::new(vp.canvas_rect, page.camera);
                    let after_world = vp_after.screen_to_world(anchor_screen);
                    page.camera.x += before_world[0] - after_world[0];
                    page.camera.y += before_world[1] - after_world[1];
                }
            }
        }

        // Double click to edit inline text
        if response.double_clicked() {
            if let Some(pos) = response.interact_pointer_pos() {
                let world = vp.screen_to_world(pos);
                let tol = 6.0 / vp.camera.zoom.max(0.2);
                if let Some(sid) = self
                    .doc
                    .active_page()
                    .and_then(|p| hit_test_page(p, world, tol))
                    .map(|s| s.id.clone())
                {
                    self.selected_ids.clear();
                    self.selected_ids.insert(sid.clone());
                    self.begin_inline_edit(&sid, vp);
                    return;
                }
            }
        }

        // Cursor icon
        if self.space_panning || self.tool == Tool::Hand {
            ctx.set_cursor_icon(CursorIcon::Grab);
        } else if self.tool != Tool::Select {
            ctx.set_cursor_icon(CursorIcon::Crosshair);
        }

        // Start drag / click
        let middle_down = ctx.input(|i| i.pointer.button_pressed(PointerButton::Middle));
        let primary_down = response.drag_started_by(PointerButton::Primary)
            || (response.clicked_by(PointerButton::Primary) && self.interaction.is_none());

        if middle_down && response.hovered() {
            if let Some(pos) = ctx.pointer_interact_pos() {
                let cam = self.doc.active_page().map(|p| p.camera).unwrap_or_default();
                self.interaction = Some(DragInteraction::Pan {
                    start_screen: pos,
                    start_cam: [cam.x, cam.y],
                });
            }
        } else if response.drag_started_by(PointerButton::Primary) {
            if let Some(pos) = ctx.pointer_interact_pos() {
                self.commit_inline_edit();
                self.start_primary_drag(ctx, vp, pos);
            }
        } else if primary_down && !response.dragged() {
            if let Some(pos) = response.interact_pointer_pos() {
                self.commit_inline_edit();
                self.handle_primary_click(ctx, vp, pos);
            }
        }

        // Continue active drag
        if response.dragged() || ctx.input(|i| i.pointer.button_down(PointerButton::Middle)) {
            if let Some(pos) = ctx.pointer_interact_pos() {
                self.update_interaction(ctx, vp, pos);
            }
        }

        // Finish active drag
        if response.drag_stopped()
            || ctx.input(|i| i.pointer.button_released(PointerButton::Middle))
        {
            self.finish_interaction(vp);
        }
    }

    fn start_primary_drag(&mut self, ctx: &egui::Context, vp: ViewportTransform, pos: Pos2) {
        let world = vp.screen_to_world(pos);
        if self.space_panning || self.tool == Tool::Hand {
            let cam = self.doc.active_page().map(|p| p.camera).unwrap_or_default();
            self.interaction = Some(DragInteraction::Pan {
                start_screen: pos,
                start_cam: [cam.x, cam.y],
            });
            return;
        }

        match self.tool {
            Tool::Select => {
                // 1. Check rotation or resize handles on current selection
                if let Some((handle, shape_id, initial_bounds, initial_shape)) =
                    self.hit_test_selection_handles(vp, pos)
                {
                    if initial_shape.is_locked {
                        return;
                    }
                    self.interaction = Some(DragInteraction::Resize {
                        handle,
                        shape_id,
                        initial_bounds,
                        initial_shape,
                    });
                    return;
                }
                if let Some((shape_id, center, initial_rotation)) =
                    self.hit_test_rotation_handle(vp, pos)
                {
                    let start_angle = (world[1] - center[1]).atan2(world[0] - center[0]);
                    self.interaction = Some(DragInteraction::Rotate {
                        shape_id,
                        center,
                        start_angle,
                        initial_rotation,
                    });
                    return;
                }

                // 2. Hit test shapes
                let tol = 6.0 / vp.camera.zoom.max(0.2);
                let hit_id = self
                    .doc
                    .active_page()
                    .and_then(|p| hit_test_page(p, world, tol))
                    .map(|s| s.id.clone());
                let shift = ctx.input(|i| i.modifiers.shift);

                if let Some(id) = hit_id {
                    if !self.selected_ids.contains(&id) {
                        if !shift {
                            self.selected_ids.clear();
                        }
                        self.selected_ids.insert(id);
                    }
                    if let Some(page) = self.doc.active_page() {
                        let mut initial_origins = HashMap::new();
                        let mut combined: Option<Aabb> = None;
                        for sid in &self.selected_ids {
                            if let Some(s) = page.shape(sid) {
                                if !s.is_locked {
                                    initial_origins.insert(sid.clone(), [s.x, s.y]);
                                    let b = shape_world_bounds(page, s);
                                    combined = Some(match combined {
                                        Some(acc) => acc.union(b),
                                        None => b,
                                    });
                                }
                            }
                        }
                        if let Some(initial_bounds) = combined {
                            self.history.record(&self.doc);
                            self.interaction = Some(DragInteraction::Move {
                                start_world: world,
                                initial_origins,
                                initial_bounds,
                            });
                        }
                    }
                } else {
                    if !shift {
                        self.selected_ids.clear();
                    }
                    self.interaction = Some(DragInteraction::Marquee {
                        start_world: world,
                        current_world: world,
                        additive: shift,
                    });
                }
            }
            Tool::Draw => {
                self.interaction = Some(DragInteraction::Draw {
                    points: vec![DrawPoint {
                        x: world[0],
                        y: world[1],
                        p: 0.5,
                    }],
                });
            }
            Tool::Eraser => {
                self.interaction = Some(DragInteraction::Erase {
                    trail: vec![world],
                    hit_ids: HashSet::new(),
                });
            }
            Tool::Arrow => {
                let start_binding = self.find_binding_target(world, vp);
                self.interaction = Some(DragInteraction::CreateArrow {
                    start_world: world,
                    current_world: world,
                    start_binding,
                });
            }
            Tool::Line => {
                self.interaction = Some(DragInteraction::CreateLine {
                    start_world: world,
                    current_world: world,
                });
            }
            Tool::Geo(_) | Tool::Note | Tool::Frame | Tool::Text => {
                self.interaction = Some(DragInteraction::CreateBox {
                    start_world: world,
                    current_world: world,
                    tool: self.tool,
                });
            }
            Tool::Comment | Tool::Hand => {}
        }
    }

    fn handle_primary_click(&mut self, ctx: &egui::Context, vp: ViewportTransform, pos: Pos2) {
        let world = vp.screen_to_world(pos);
        if self.space_panning || self.tool == Tool::Hand {
            return;
        }
        let tol = 6.0 / vp.camera.zoom.max(0.2);

        match self.tool {
            Tool::Select => {
                let hit_id = self
                    .doc
                    .active_page()
                    .and_then(|p| hit_test_page(p, world, tol))
                    .map(|s| s.id.clone());
                let shift = ctx.input(|i| i.modifiers.shift);
                if let Some(id) = hit_id {
                    if shift {
                        if !self.selected_ids.remove(&id) {
                            self.selected_ids.insert(id);
                        }
                    } else {
                        self.selected_ids.clear();
                        self.selected_ids.insert(id);
                    }
                } else if !shift {
                    self.selected_ids.clear();
                }
            }
            Tool::Geo(geo) => {
                self.create_default_box_at(world, Tool::Geo(geo));
                self.tool = Tool::Select;
            }
            Tool::Note => {
                let id = self.create_default_box_at(world, Tool::Note);
                self.tool = Tool::Select;
                self.begin_inline_edit(&id, vp);
            }
            Tool::Frame => {
                self.create_default_box_at(world, Tool::Frame);
                self.tool = Tool::Select;
            }
            Tool::Text => {
                self.history.record(&self.doc);
                let id = new_id("text");
                let mut s = Shape::new(
                    id.clone(),
                    world[0],
                    world[1],
                    ShapeKind::Text {
                        text: String::new(),
                        w: 220.0,
                        auto_size: true,
                        align: TextAlign::Start,
                    },
                );
                s.style = self.current_style;
                if let Some(page) = self.doc.active_page_mut() {
                    s.z_index = page.next_z_index();
                    page.shapes.push(s);
                }
                self.selected_ids.clear();
                self.selected_ids.insert(id.clone());
                self.tool = Tool::Select;
                self.begin_inline_edit(&id, vp);
            }
            Tool::Comment => {
                let anchor = if let Some(target) = self
                    .doc
                    .active_page()
                    .and_then(|p| hit_test_page(p, world, tol))
                {
                    CommentAnchor::Shape {
                        shape_id: target.id.clone(),
                        offset: [0.0, 0.0],
                    }
                } else {
                    CommentAnchor::Page {
                        x: world[0],
                        y: world[1],
                    }
                };
                self.history.record(&self.doc);
                let cid = new_id("comment");
                let page_id = self.doc.active_page_id.clone();
                self.doc.comments.push(CommentThread {
                    id: cid.clone(),
                    page_id,
                    anchor,
                    resolved: false,
                    messages: vec![CommentMessage {
                        author: "user".into(),
                        text: self.t("comments.new_thread"),
                        created_at: now_secs(),
                    }],
                });
                self.selected_comment_id = Some(cid);
                self.show_comments = true;
                self.tool = Tool::Select;
            }
            _ => {}
        }
    }

    fn create_default_box_at(&mut self, center: [f32; 2], tool: Tool) -> String {
        self.history.record(&self.doc);
        let id = new_id("shape");
        let (w, h, kind) = match tool {
            Tool::Geo(geo) => (
                160.0,
                100.0,
                ShapeKind::Geo {
                    geo,
                    w: 160.0,
                    h: 100.0,
                    text: String::new(),
                    align: TextAlign::Middle,
                    vertical_align: VerticalAlign::Middle,
                },
            ),
            Tool::Note => (
                200.0,
                200.0,
                ShapeKind::Note {
                    text: String::new(),
                    w: 200.0,
                    h: 200.0,
                },
            ),
            Tool::Frame => (
                360.0,
                240.0,
                ShapeKind::Frame {
                    name: "Frame".into(),
                    w: 360.0,
                    h: 240.0,
                },
            ),
            _ => return id,
        };
        let mut s = Shape::new(id.clone(), center[0] - w * 0.5, center[1] - h * 0.5, kind);
        s.style = self.current_style;
        if let Some(page) = self.doc.active_page_mut() {
            s.z_index = page.next_z_index();
            page.shapes.push(s);
        }
        self.selected_ids.clear();
        self.selected_ids.insert(id.clone());
        id
    }

    fn update_interaction(&mut self, _ctx: &egui::Context, vp: ViewportTransform, pos: Pos2) {
        let world = vp.screen_to_world(pos);
        let grid_step = if self.snap_to_grid { Some(24.0) } else { None };
        let tol = 14.0 / vp.camera.zoom.max(0.2);

        // Pre-resolve binding target outside mutable borrow of `self.interaction`.
        let hover_bind = if matches!(self.interaction, Some(DragInteraction::CreateArrow { .. })) {
            self.find_binding_target(world, vp).map(|(id, _)| id)
        } else {
            None
        };
        if hover_bind.is_some()
            || matches!(self.interaction, Some(DragInteraction::CreateArrow { .. }))
        {
            self.binding_target_id = hover_bind;
        }

        let Some(interaction) = &mut self.interaction else {
            return;
        };

        match interaction {
            DragInteraction::Pan {
                start_screen,
                start_cam,
            } => {
                let dx = (pos.x - start_screen.x) / vp.camera.zoom.max(0.05);
                let dy = (pos.y - start_screen.y) / vp.camera.zoom.max(0.05);
                if let Some(page) = self.doc.active_page_mut() {
                    page.camera.x = start_cam[0] - dx;
                    page.camera.y = start_cam[1] - dy;
                }
            }
            DragInteraction::Move {
                start_world,
                initial_origins,
                initial_bounds,
            } => {
                let raw_dx = world[0] - start_world[0];
                let raw_dy = world[1] - start_world[1];
                let moved_bounds = Aabb {
                    min_x: initial_bounds.min_x + raw_dx,
                    min_y: initial_bounds.min_y + raw_dy,
                    max_x: initial_bounds.max_x + raw_dx,
                    max_y: initial_bounds.max_y + raw_dy,
                };
                let moving_ids: HashSet<String> = initial_origins.keys().cloned().collect();
                if let Some(page) = self.doc.active_page_mut() {
                    let ([snap_dx, snap_dy], guides) = compute_snap_guides(
                        page,
                        &moving_ids,
                        moved_bounds,
                        6.0 / vp.camera.zoom.max(0.2),
                        grid_step,
                    );
                    self.snap_guides = guides;
                    let dx = raw_dx + snap_dx;
                    let dy = raw_dy + snap_dy;
                    for (id, orig) in initial_origins.iter() {
                        if let Some(s) = page.shape_mut(id) {
                            s.x = orig[0] + dx;
                            s.y = orig[1] + dy;
                        }
                    }
                    recompute_bound_arrows(page);
                }
            }
            DragInteraction::Resize {
                handle,
                shape_id,
                initial_bounds,
                initial_shape,
            } => {
                let mut b = *initial_bounds;
                match handle {
                    ResizeHandle::TopLeft => {
                        b.min_x = world[0].min(b.max_x - 16.0);
                        b.min_y = world[1].min(b.max_y - 16.0);
                    }
                    ResizeHandle::Top => b.min_y = world[1].min(b.max_y - 16.0),
                    ResizeHandle::TopRight => {
                        b.max_x = world[0].max(b.min_x + 16.0);
                        b.min_y = world[1].min(b.max_y - 16.0);
                    }
                    ResizeHandle::Right => b.max_x = world[0].max(b.min_x + 16.0),
                    ResizeHandle::BottomRight => {
                        b.max_x = world[0].max(b.min_x + 16.0);
                        b.max_y = world[1].max(b.min_y + 16.0);
                    }
                    ResizeHandle::Bottom => b.max_y = world[1].max(b.min_y + 16.0),
                    ResizeHandle::BottomLeft => {
                        b.min_x = world[0].min(b.max_x - 16.0);
                        b.max_y = world[1].max(b.min_y + 16.0);
                    }
                    ResizeHandle::Left => b.min_x = world[0].min(b.max_x - 16.0),
                }
                if let Some(page) = self.doc.active_page_mut() {
                    let parent_origin = initial_shape
                        .parent_id
                        .as_deref()
                        .and_then(|pid| page.shape(pid))
                        .map(|p| shape_world_origin(page, p))
                        .unwrap_or([0.0, 0.0]);
                    if let Some(s) = page.shape_mut(shape_id) {
                        s.x = b.min_x - parent_origin[0];
                        s.y = b.min_y - parent_origin[1];
                        let nw = b.width();
                        let nh = b.height();
                        match &mut s.kind {
                            ShapeKind::Geo { w, h, .. }
                            | ShapeKind::Note { w, h, .. }
                            | ShapeKind::Frame { w, h, .. }
                            | ShapeKind::Image { w, h, .. } => {
                                *w = nw;
                                *h = nh;
                            }
                            ShapeKind::Text { w, auto_size, .. } => {
                                *w = nw;
                                *auto_size = false;
                            }
                            _ => {}
                        }
                    }
                    recompute_bound_arrows(page);
                }
            }
            DragInteraction::Rotate {
                shape_id,
                center,
                start_angle,
                initial_rotation,
            } => {
                let cur_angle = (world[1] - center[1]).atan2(world[0] - center[0]);
                let delta = cur_angle - *start_angle;
                if let Some(page) = self.doc.active_page_mut() {
                    if let Some(s) = page.shape_mut(shape_id) {
                        s.rotation = *initial_rotation + delta;
                    }
                    recompute_bound_arrows(page);
                }
            }
            DragInteraction::Marquee { current_world, .. } => {
                *current_world = world;
                if let DragInteraction::Marquee {
                    start_world,
                    current_world,
                    additive,
                } = interaction
                {
                    if let Some(page) = self.doc.active_page() {
                        let m = Aabb::from_points(&[*start_world, *current_world]).unwrap();
                        let hits = shapes_in_marquee(page, m);
                        if !*additive {
                            self.selected_ids = hits.into_iter().collect();
                        } else {
                            self.selected_ids.extend(hits);
                        }
                    }
                }
            }
            DragInteraction::CreateBox { current_world, .. }
            | DragInteraction::CreateArrow { current_world, .. }
            | DragInteraction::CreateLine { current_world, .. } => {
                *current_world = world;
            }
            DragInteraction::Draw { points } => {
                let last = points.last().copied();
                let should_push = match last {
                    Some(lp) => {
                        (world[0] - lp.x).hypot(world[1] - lp.y) >= 2.0 / vp.camera.zoom.max(0.2)
                    }
                    None => true,
                };
                if should_push {
                    points.push(DrawPoint {
                        x: world[0],
                        y: world[1],
                        p: 0.5,
                    });
                }
            }
            DragInteraction::Erase { trail, hit_ids } => {
                trail.push(world);
                if trail.len() > 24 {
                    trail.remove(0);
                }
                if let Some(page) = self.doc.active_page() {
                    if let Some(hit) = hit_test_page(page, world, tol) {
                        if !hit.is_locked {
                            hit_ids.insert(hit.id.clone());
                        }
                    }
                }
            }
        }
    }

    fn finish_interaction(&mut self, vp: ViewportTransform) {
        self.snap_guides.clear();
        self.binding_target_id = None;
        let Some(interaction) = self.interaction.take() else {
            return;
        };
        match interaction {
            DragInteraction::CreateBox {
                start_world,
                current_world,
                tool,
            } => {
                let b = Aabb::from_points(&[start_world, current_world]).unwrap();
                if b.width() < 8.0 && b.height() < 8.0 {
                    self.create_default_box_at(start_world, tool);
                } else {
                    self.history.record(&self.doc);
                    let id = new_id("shape");
                    let kind = match tool {
                        Tool::Geo(geo) => ShapeKind::Geo {
                            geo,
                            w: b.width(),
                            h: b.height(),
                            text: String::new(),
                            align: TextAlign::Middle,
                            vertical_align: VerticalAlign::Middle,
                        },
                        Tool::Note => ShapeKind::Note {
                            text: String::new(),
                            w: b.width().max(120.0),
                            h: b.height().max(120.0),
                        },
                        Tool::Frame => ShapeKind::Frame {
                            name: "Frame".into(),
                            w: b.width().max(140.0),
                            h: b.height().max(100.0),
                        },
                        Tool::Text => ShapeKind::Text {
                            text: String::new(),
                            w: b.width().max(120.0),
                            auto_size: false,
                            align: TextAlign::Start,
                        },
                        _ => return,
                    };
                    let mut s = Shape::new(id.clone(), b.min_x, b.min_y, kind);
                    s.style = self.current_style;
                    if let Some(page) = self.doc.active_page_mut() {
                        s.z_index = page.next_z_index();
                        page.shapes.push(s);
                    }
                    self.selected_ids.clear();
                    self.selected_ids.insert(id.clone());
                    if matches!(tool, Tool::Text | Tool::Note) {
                        self.begin_inline_edit(&id, vp);
                    }
                }
                self.tool = Tool::Select;
            }
            DragInteraction::CreateArrow {
                start_world,
                current_world,
                start_binding,
            } => {
                if (current_world[0] - start_world[0]).hypot(current_world[1] - start_world[1])
                    < 8.0
                {
                    return;
                }
                let end_binding = self.find_binding_target(current_world, vp);
                self.history.record(&self.doc);
                let id = new_id("arrow");
                let mut arrow = Shape::new(
                    id.clone(),
                    start_world[0],
                    start_world[1],
                    ShapeKind::Arrow {
                        start: [0.0, 0.0],
                        end: [
                            current_world[0] - start_world[0],
                            current_world[1] - start_world[1],
                        ],
                        bend: 0.0,
                        routing: ArrowRouting::Straight,
                        arrowhead_start: Arrowhead::None,
                        arrowhead_end: Arrowhead::Arrow,
                        text: String::new(),
                    },
                );
                arrow.style = self.current_style;
                if let Some(page) = self.doc.active_page_mut() {
                    arrow.z_index = page.next_z_index();
                    page.shapes.push(arrow);
                    if let Some((tid, anchor)) = start_binding {
                        page.bindings.push(Binding {
                            id: new_id("bind"),
                            arrow_id: id.clone(),
                            target_id: tid,
                            terminal: ArrowTerminal::Start,
                            normalized_anchor: anchor,
                            is_exact: false,
                        });
                    }
                    if let Some((tid, anchor)) = end_binding {
                        page.bindings.push(Binding {
                            id: new_id("bind"),
                            arrow_id: id.clone(),
                            target_id: tid,
                            terminal: ArrowTerminal::End,
                            normalized_anchor: anchor,
                            is_exact: false,
                        });
                    }
                    recompute_bound_arrows(page);
                }
                self.selected_ids.clear();
                self.selected_ids.insert(id);
                self.tool = Tool::Select;
            }
            DragInteraction::CreateLine {
                start_world,
                current_world,
            } => {
                if (current_world[0] - start_world[0]).hypot(current_world[1] - start_world[1])
                    < 6.0
                {
                    return;
                }
                self.history.record(&self.doc);
                let id = new_id("line");
                let mut s = Shape::new(
                    id.clone(),
                    start_world[0],
                    start_world[1],
                    ShapeKind::Line {
                        points: vec![
                            [0.0, 0.0],
                            [
                                current_world[0] - start_world[0],
                                current_world[1] - start_world[1],
                            ],
                        ],
                    },
                );
                s.style = self.current_style;
                if let Some(page) = self.doc.active_page_mut() {
                    s.z_index = page.next_z_index();
                    page.shapes.push(s);
                }
                self.selected_ids.clear();
                self.selected_ids.insert(id);
                self.tool = Tool::Select;
            }
            DragInteraction::Draw { points } => {
                if points.len() < 2 {
                    return;
                }
                let raw_pts: Vec<[f32; 2]> = points.iter().map(|p| [p.x, p.y]).collect();
                let b = Aabb::from_points(&raw_pts).unwrap();
                let local_pts = points
                    .into_iter()
                    .map(|p| DrawPoint {
                        x: p.x - b.min_x,
                        y: p.y - b.min_y,
                        p: p.p,
                    })
                    .collect();
                self.history.record(&self.doc);
                let id = new_id("draw");
                let mut s = Shape::new(
                    id,
                    b.min_x,
                    b.min_y,
                    ShapeKind::Draw {
                        points: local_pts,
                        is_closed: false,
                        is_complete: true,
                    },
                );
                s.style = self.current_style;
                if let Some(page) = self.doc.active_page_mut() {
                    s.z_index = page.next_z_index();
                    page.shapes.push(s);
                }
            }
            DragInteraction::Erase { hit_ids, .. } => {
                if !hit_ids.is_empty() {
                    self.history.record(&self.doc);
                    if let Some(page) = self.doc.active_page_mut() {
                        page.shapes.retain(|s| !hit_ids.contains(&s.id));
                        let remaining: HashSet<String> =
                            page.shapes.iter().map(|s| s.id.clone()).collect();
                        page.bindings.retain(|b| {
                            remaining.contains(&b.arrow_id) && remaining.contains(&b.target_id)
                        });
                        recompute_bound_arrows(page);
                    }
                    self.selected_ids.retain(|id| !hit_ids.contains(id));
                }
            }
            DragInteraction::Move { .. } => {
                // Auto-reparent non-frame shapes dropped fully inside a frame.
                let moved: Vec<String> = self.selected_ids.iter().cloned().collect();
                if let Some(page) = self.doc.active_page_mut() {
                    let frames: Vec<(String, Aabb)> = page
                        .shapes
                        .iter()
                        .filter(|s| matches!(s.kind, ShapeKind::Frame { .. }))
                        .map(|s| (s.id.clone(), shape_world_bounds(page, s)))
                        .collect();
                    for id in moved {
                        let Some(s) = page.shape(&id) else {
                            continue;
                        };
                        if matches!(
                            s.kind,
                            ShapeKind::Frame { .. } | ShapeKind::Arrow { .. } | ShapeKind::Group
                        ) {
                            continue;
                        }
                        let sb = shape_world_bounds(page, s);
                        let target_frame = frames
                            .iter()
                            .find(|(_, fb)| fb.contains_aabb(sb))
                            .map(|(fid, _)| fid.as_str());
                        if s.parent_id.as_deref() != target_frame {
                            reparent_shapes(page, &[id], target_frame);
                        }
                    }
                }
            }
            DragInteraction::Pan { .. }
            | DragInteraction::Resize { .. }
            | DragInteraction::Rotate { .. }
            | DragInteraction::Marquee { .. } => {}
        }
    }

    fn build_draft_shape(&self) -> Option<Shape> {
        let mut s = match &self.interaction {
            Some(DragInteraction::CreateBox {
                start_world,
                current_world,
                tool,
            }) => {
                let b = Aabb::from_points(&[*start_world, *current_world])?;
                let kind = match tool {
                    Tool::Geo(geo) => ShapeKind::Geo {
                        geo: *geo,
                        w: b.width().max(4.0),
                        h: b.height().max(4.0),
                        text: String::new(),
                        align: TextAlign::Middle,
                        vertical_align: VerticalAlign::Middle,
                    },
                    Tool::Note => ShapeKind::Note {
                        text: String::new(),
                        w: b.width().max(4.0),
                        h: b.height().max(4.0),
                    },
                    Tool::Frame => ShapeKind::Frame {
                        name: "Frame".into(),
                        w: b.width().max(4.0),
                        h: b.height().max(4.0),
                    },
                    Tool::Text => ShapeKind::Geo {
                        geo: GeoKind::Rectangle,
                        w: b.width().max(4.0),
                        h: b.height().max(4.0),
                        text: String::new(),
                        align: TextAlign::Start,
                        vertical_align: VerticalAlign::Start,
                    },
                    _ => return None,
                };
                Shape::new("draft", b.min_x, b.min_y, kind)
            }
            Some(DragInteraction::CreateArrow {
                start_world,
                current_world,
                ..
            }) => Shape::new(
                "draft",
                start_world[0],
                start_world[1],
                ShapeKind::Arrow {
                    start: [0.0, 0.0],
                    end: [
                        current_world[0] - start_world[0],
                        current_world[1] - start_world[1],
                    ],
                    bend: 0.0,
                    routing: ArrowRouting::Straight,
                    arrowhead_start: Arrowhead::None,
                    arrowhead_end: Arrowhead::Arrow,
                    text: String::new(),
                },
            ),
            Some(DragInteraction::CreateLine {
                start_world,
                current_world,
            }) => Shape::new(
                "draft",
                start_world[0],
                start_world[1],
                ShapeKind::Line {
                    points: vec![
                        [0.0, 0.0],
                        [
                            current_world[0] - start_world[0],
                            current_world[1] - start_world[1],
                        ],
                    ],
                },
            ),
            Some(DragInteraction::Draw { points }) => Shape::new(
                "draft",
                0.0,
                0.0,
                ShapeKind::Draw {
                    points: points.clone(),
                    is_closed: false,
                    is_complete: false,
                },
            ),
            _ => return None,
        };
        s.style = self.current_style;
        Some(s)
    }

    fn find_binding_target(
        &self,
        world: [f32; 2],
        vp: ViewportTransform,
    ) -> Option<(String, [f32; 2])> {
        let page = self.doc.active_page()?;
        let tol = 12.0 / vp.camera.zoom.max(0.2);
        let hit = hit_test_page(page, world, tol)?;
        if matches!(
            hit.kind,
            ShapeKind::Arrow { .. } | ShapeKind::Line { .. } | ShapeKind::Group
        ) {
            return None;
        }
        Some((hit.id.clone(), [0.5, 0.5]))
    }

    fn hit_test_selection_handles(
        &self,
        vp: ViewportTransform,
        pos: Pos2,
    ) -> Option<(ResizeHandle, String, Aabb, Shape)> {
        if self.selected_ids.len() != 1 {
            return None;
        }
        let sid = self.selected_ids.iter().next()?;
        let page = self.doc.active_page()?;
        let shape = page.shape(sid)?.clone();
        let bounds = shape_world_bounds(page, &shape);
        let rect = vp.world_aabb_to_screen(bounds);
        let handles = [
            (ResizeHandle::TopLeft, rect.left_top()),
            (ResizeHandle::Top, rect.center_top()),
            (ResizeHandle::TopRight, rect.right_top()),
            (ResizeHandle::Right, rect.right_center()),
            (ResizeHandle::BottomRight, rect.right_bottom()),
            (ResizeHandle::Bottom, rect.center_bottom()),
            (ResizeHandle::BottomLeft, rect.left_bottom()),
            (ResizeHandle::Left, rect.left_center()),
        ];
        for (h, hp) in handles {
            if pos.distance(hp) <= 8.0 {
                return Some((h, sid.clone(), bounds, shape));
            }
        }
        None
    }

    fn hit_test_rotation_handle(
        &self,
        vp: ViewportTransform,
        pos: Pos2,
    ) -> Option<(String, [f32; 2], f32)> {
        if self.selected_ids.len() != 1 {
            return None;
        }
        let sid = self.selected_ids.iter().next()?;
        let page = self.doc.active_page()?;
        let shape = page.shape(sid)?;
        if shape.is_locked {
            return None;
        }
        let bounds = shape_world_bounds(page, shape);
        let rect = vp.world_aabb_to_screen(bounds);
        let rot_pos = Pos2::new(rect.center_top().x, rect.center_top().y - 22.0);
        if pos.distance(rot_pos) <= 9.0 {
            let origin = shape_world_origin(page, shape);
            let lb = shape_local_bounds(page, shape);
            let center = [origin[0] + lb.center()[0], origin[1] + lb.center()[1]];
            let _ = rotate_point_around;
            return Some((sid.clone(), center, shape.rotation));
        }
        None
    }
}

impl eframe::App for OmadrawApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ui_frame(ctx);
    }
}

/// Drives the real `OmadrawApp` UI offscreen for layout warmup + optional `OMARCHY_LOOK_KEYS`
/// and returns a software-rasterized `RgbaImage`.
pub fn render_window_png(
    app: &mut OmadrawApp,
    width: u32,
    height: u32,
    keys: &[String],
) -> RgbaImage {
    let snap = app.theme.snapshot();
    let mut keys_dispatched = false;
    let total_warmups = if keys.is_empty() { 2 } else { 4 };
    let mut frame_idx = 0usize;

    render_egui_ui_png(
        width,
        height,
        1.0,
        snap.background(),
        total_warmups,
        |ctx| {
            if frame_idx == 2 && !keys_dispatched {
                for k in keys {
                    inject_look_key(app, k);
                }
                keys_dispatched = true;
            }
            app.ui_frame(ctx);
            frame_idx += 1;
        },
    )
}

fn shape_text_value(shape: &Shape) -> String {
    match &shape.kind {
        ShapeKind::Geo { text, .. }
        | ShapeKind::Arrow { text, .. }
        | ShapeKind::Text { text, .. }
        | ShapeKind::Note { text, .. } => text.clone(),
        ShapeKind::Frame { name, .. } => name.clone(),
        _ => String::new(),
    }
}

fn set_shape_text(shape: &mut Shape, new_text: String) {
    match &mut shape.kind {
        ShapeKind::Geo { text, .. }
        | ShapeKind::Arrow { text, .. }
        | ShapeKind::Text { text, .. }
        | ShapeKind::Note { text, .. } => *text = new_text,
        ShapeKind::Frame { name, .. } => *name = new_text,
        _ => {}
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
