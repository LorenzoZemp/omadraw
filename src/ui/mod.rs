use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{
    Color32, CursorIcon, FontId, Id, PointerButton, Pos2, Rect, Sense, TextEdit, Vec2,
    ViewportCommand,
};
use image::RgbaImage;

use crate::agent::server::AgentServerHandle;
use crate::agent::{SharedBoard, SharedUiSnapshot};
use crate::model::geometry::{
    align_shapes, arrow_curve_control, arrow_polyline_local, compute_snap_guides,
    distribute_shapes, eval_quad_bezier, group_shapes, hit_test_page, hit_test_shape,
    page_content_bounds, recompute_bound_arrows, reparent_shapes, rotate_point_around,
    shape_local_bounds, shape_world_bounds, shape_world_origin, shapes_in_marquee, ungroup_shapes,
    Aabb, AlignOp, Axis, SnapGuide, ZOrderOp,
};
use crate::model::sketch::StrokeVelocityTracker;
use crate::model::{
    new_id, ArrowRouting, ArrowTerminal, Arrowhead, Binding, Camera, CommentAnchor, DashStyle,
    Document, DrawPoint, FillStyle, FontFamily, GeoKind, History, PaletteColor, Shape, ShapeKind,
    ShapeStyle, StrokeSize, TextAlign, VerticalAlign,
};
use crate::omarchy::{
    read_clipboard_image, read_clipboard_text, write_clipboard_image, FilePicker, OmarchyTheme,
    PortalFilePicker, SystemFont, SystemFontSnapshot, ThemeSnapshot, Translator,
    WaylandGestureListener,
};
use crate::render::headless::{install_fonts_with_system, render_canvas_png, render_egui_ui_png};
use crate::render::svg::export_svg;
use crate::render::{
    apply_opacity, egui_font_family, label_color_on_fill, paint_canvas, RenderOptions,
    TextureCache, ViewportTransform,
};
use crate::storage::{add_image_asset, load_document, save_document};

pub mod panels;
pub mod shortcuts;

use shortcuts::{handle_keyboard_shortcuts, inject_look_key, Tool};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StylePatch {
    Color(PaletteColor),
    Fill(FillStyle),
    Dash(DashStyle),
    Size(StrokeSize),
    Font(FontFamily),
}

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

pub type ResizeShapeSnapshot = (String, Shape, [f32; 2]);
pub type ResizeHandleHit = (ResizeHandle, Aabb, Vec<ResizeShapeSnapshot>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowHandle {
    Start,
    End,
    Bend,
}

pub enum DragInteraction {
    Pan {
        start_screen: Pos2,
        start_cam: [f32; 2],
    },
    Move {
        start_screen: Pos2,
        start_world: [f32; 2],
        moved: bool,
        undo_recorded: bool,
        initial_origins: HashMap<String, [f32; 2]>,
        initial_bounds: Aabb,
        collapse_to_id: Option<String>,
        shift_toggle_id: Option<String>,
    },
    Resize {
        handle: ResizeHandle,
        start_screen: Pos2,
        moved: bool,
        undo_recorded: bool,
        initial_bounds: Aabb,
        initial_shapes: Vec<(String, Shape, [f32; 2])>,
    },
    Rotate {
        shape_id: String,
        center: [f32; 2],
        start_angle: f32,
        initial_rotation: f32,
        start_screen: Pos2,
        moved: bool,
        undo_recorded: bool,
    },
    EditArrowHandle {
        arrow_id: String,
        handle: ArrowHandle,
        start_screen: Pos2,
        moved: bool,
        undo_recorded: bool,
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
        velocity: StrokeVelocityTracker,
        last_push_time: f64,
    },
    Erase {
        trail: Vec<[f32; 2]>,
        hit_ids: HashSet<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingUnsavedAction {
    Close,
    NewDocument,
    OpenDialog,
    OpenPath(PathBuf),
}

pub enum PortalResult {
    OpenDoc(Option<PathBuf>),
    SaveDoc {
        path: Option<PathBuf>,
        after: Option<PendingUnsavedAction>,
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

pub struct PendingComment {
    pub anchor: CommentAnchor,
    pub text: String,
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
    pub system_font: SystemFont,
    pub translator: Translator,
    pub textures: TextureCache,
    pub file_picker: Arc<dyn FilePicker>,

    pub tool: Tool,
    pub last_geo: GeoKind,
    pub current_style: ShapeStyle,
    pub selected_ids: HashSet<String>,
    pub hovered_shape_id: Option<String>,
    pub binding_target_id: Option<String>,
    last_synced_single_selection: Option<String>,

    pub show_grid: bool,
    pub snap_to_grid: bool,
    pub show_minimap: bool,
    pub show_shortcuts: bool,
    pub show_comments: bool,
    pub comments_open_only: bool,
    pub selected_comment_id: Option<String>,
    pub comment_draft: String,
    pub pending_comment: Option<PendingComment>,
    pub open_comment_popover: Option<String>,
    pub popover_reply_focus: bool,
    pub show_geo_picker: bool,
    pub show_menu: bool,
    pub show_page_menu: bool,
    pub page_rename_buf: Option<(String, String)>,
    pub page_rename_focus: bool,
    pub menu_index: usize,
    pub page_menu_index: usize,
    pub quit_confirm_index: usize,
    pub geo_picker_index: usize,
    pub style_panel_override: Option<bool>,
    pub hud_rects: panels::HudRects,

    pub pending_close_confirm: bool,
    pub pending_unsaved_action: Option<PendingUnsavedAction>,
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
    pub wayland_gestures: Option<WaylandGestureListener>,

    pub shared_board: Option<Arc<Mutex<SharedBoard>>>,
    pub server_handle: Option<AgentServerHandle>,
    last_synced_version: u64,
    last_gui_fingerprint: [u8; 32],
    last_gui_file_path: Option<PathBuf>,
    last_reported_meta: (String, String, Option<String>),
    was_focused: bool,
}

impl OmadrawApp {
    pub fn new(
        initial_file: Option<PathBuf>,
        theme: Option<OmarchyTheme>,
        translator: Option<Translator>,
        file_picker: Option<Arc<dyn FilePicker>>,
    ) -> Self {
        let theme = theme.unwrap_or_else(|| OmarchyTheme::new(None, None, None, None));
        let system_font = SystemFont::new(None, None, None);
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

        let initial_fp = doc.content_fingerprint();
        let initial_fp_path = file_path.clone();

        let mut app = Self {
            doc,
            history,
            file_path,
            theme,
            system_font,
            translator,
            textures: TextureCache::default(),
            file_picker,
            tool: Tool::Select,
            last_geo: GeoKind::Rectangle,
            current_style: ShapeStyle::default(),
            selected_ids: HashSet::new(),
            hovered_shape_id: None,
            binding_target_id: None,
            last_synced_single_selection: None,
            show_grid: true,
            snap_to_grid: false,
            show_minimap: false,
            show_shortcuts: false,
            show_comments: false,
            comments_open_only: false,
            selected_comment_id: None,
            comment_draft: String::new(),
            pending_comment: None,
            open_comment_popover: None,
            popover_reply_focus: false,
            show_geo_picker: false,
            show_menu: false,
            show_page_menu: false,
            page_rename_buf: None,
            page_rename_focus: false,
            menu_index: 0,
            page_menu_index: 0,
            quit_confirm_index: 2,
            geo_picker_index: 0,
            style_panel_override: None,
            hud_rects: panels::HudRects::default(),
            pending_close_confirm: false,
            pending_unsaved_action: None,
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
            wayland_gestures: None,
            shared_board: None,
            server_handle: None,
            last_synced_version: 1,
            last_gui_fingerprint: initial_fp,
            last_gui_file_path: initial_fp_path,
            last_reported_meta: (String::new(), String::new(), None),
            was_focused: false,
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

    /// Replaces the live `SystemFont` watcher (e.g., to attach a GUI repaint callback or fake font).
    pub fn with_system_font(mut self, system_font: SystemFont) -> Self {
        self.system_font = system_font;
        self
    }

    /// Attaches a native Wayland pointer-gesture listener (e.g., trackpad pinch-to-zoom).
    pub fn with_wayland_gestures(mut self, gestures: Option<WaylandGestureListener>) -> Self {
        self.wayland_gestures = gestures;
        self
    }

    /// Reinstalls egui fonts onto `ctx` whenever the resolved `SystemFontSnapshot` changes.
    pub fn apply_system_font(&self, ctx: &egui::Context) {
        let font_snap = self.system_font.snapshot();
        let applied_id = Id::new("omadraw_applied_system_font");
        let already_applied = ctx.data(|d| d.get_temp::<SystemFontSnapshot>(applied_id));
        if already_applied.as_ref() != Some(&font_snap) {
            install_fonts_with_system(ctx, &font_snap);
            ctx.data_mut(|d| d.insert_temp(applied_id, font_snap));
        }
    }

    pub fn attach_shared_board(
        &mut self,
        board: Arc<Mutex<SharedBoard>>,
        handle: AgentServerHandle,
    ) {
        if let Ok(guard) = board.lock() {
            self.last_synced_version = guard.version;
        }
        self.shared_board = Some(board);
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

    fn pull_shared_board(&mut self, ctx: &egui::Context) {
        let Some(board) = &self.shared_board else {
            return;
        };
        let mut pulled_zoom = false;
        if let Ok(mut guard) = board.lock() {
            if guard.version != self.last_synced_version {
                // Preserve live viewport camera across agent mutations unless zoom_to_fit was requested.
                let cameras: HashMap<String, Camera> = self
                    .doc
                    .pages
                    .iter()
                    .map(|p| (p.id.clone(), p.camera))
                    .collect();
                self.doc = guard.doc.clone();
                for p in &mut self.doc.pages {
                    if let Some(cam) = cameras.get(&p.id) {
                        p.camera = *cam;
                    }
                }
                self.history = guard.history.clone();
                self.file_path = guard.file_path.clone();
                self.last_synced_version = guard.version;
                self.last_gui_fingerprint = self.doc.content_fingerprint();
                self.last_gui_file_path = self.file_path.clone();
                pulled_zoom = guard.zoom_to_fit_requested;
                guard.zoom_to_fit_requested = false;
            }
        }
        if pulled_zoom {
            self.zoom_to_fit();
        }

        let focused = ctx.input(|i| i.focused);
        if focused && !self.was_focused {
            if let Some(handle) = &self.server_handle {
                handle.touch_focus();
            }
        }
        self.was_focused = focused;
    }

    fn push_shared_board(&mut self) {
        let Some(board) = &self.shared_board else {
            return;
        };
        let fp = self.doc.content_fingerprint();
        let changed = fp != self.last_gui_fingerprint || self.file_path != self.last_gui_file_path;
        if let Ok(mut guard) = board.lock() {
            guard.ui_state = SharedUiSnapshot {
                show_grid: self.show_grid,
                show_minimap: self.show_minimap,
                show_comments: self.show_comments,
                show_shortcuts: self.show_shortcuts,
                selected_ids: self.selected_ids.clone(),
            };
            if changed {
                guard.doc = self.doc.clone();
                guard.history = self.history.clone();
                guard.file_path = self.file_path.clone();
                guard.version = guard.version.wrapping_add(1);
                self.last_synced_version = guard.version;
                self.last_gui_fingerprint = fp;
                self.last_gui_file_path = self.file_path.clone();
            } else {
                for gp in &mut guard.doc.pages {
                    if let Some(lp) = self.doc.page(&gp.id) {
                        gp.camera = lp.camera;
                    }
                }
            }
        }
        self.sync_server_meta();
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

    /// Returns the raw (un-shaped) document filename for dialog prompts like `Save changes to %1 first?`.
    pub fn display_doc_filename(&self) -> String {
        if let Some(p) = &self.file_path {
            if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                return name.to_string();
            }
        }
        let base = if self.doc.name == "Untitled" || self.doc.name.trim().is_empty() {
            self.translator.tr("doc.untitled")
        } else {
            self.doc.name.clone()
        };
        format!("{base}.omadraw")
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

    /// Updates a single style attribute on `current_style` and any unlocked selected shapes
    /// without clobbering unrelated style attributes in multi-selections.
    pub fn apply_style_patch(&mut self, patch: StylePatch) {
        let apply = |s: &mut ShapeStyle| match patch {
            StylePatch::Color(c) => s.color = c,
            StylePatch::Fill(f) => s.fill = f,
            StylePatch::Dash(d) => s.dash = d,
            StylePatch::Size(sz) => s.size = sz,
            StylePatch::Font(ff) => s.font = ff,
        };
        apply(&mut self.current_style);
        if self.selected_ids.is_empty() {
            return;
        }
        let sel = &self.selected_ids;
        let would_change = self.doc.active_page().is_some_and(|p| {
            p.shapes.iter().any(|s| {
                if !sel.contains(&s.id) || s.is_locked {
                    return false;
                }
                let mut next = s.style;
                apply(&mut next);
                next != s.style
            })
        });
        if !would_change {
            return;
        }
        self.history.record(&self.doc);
        let sel = self.selected_ids.clone();
        if let Some(page) = self.doc.active_page_mut() {
            for s in &mut page.shapes {
                if sel.contains(&s.id) && !s.is_locked {
                    apply(&mut s.style);
                }
            }
        }
    }

    /// Syncs `current_style` from a newly single-selected shape so the Style Inspector reflects it.
    fn sync_style_from_selection(&mut self) {
        if self.selected_ids.len() == 1 {
            let id = self.selected_ids.iter().next().cloned();
            if self.last_synced_single_selection != id {
                if let Some(sid) = &id {
                    if let Some(shape) = self.doc.active_page().and_then(|p| p.shape(sid)) {
                        self.current_style = shape.style;
                    }
                }
                self.last_synced_single_selection = id;
            }
        } else {
            self.last_synced_single_selection = None;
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
        let layout =
            panels::HudLayout::compute(rect, self.show_comments, self.style_panel_override, rtl);
        let style_pad = if layout.style_expanded && !layout.style_is_overlay {
            255.0
        } else {
            44.0
        };
        let left_pad = if rtl { style_pad } else { 44.0 };
        let right_pad = if rtl { 44.0 } else { style_pad };
        let safe_w = (rect.width() - left_pad - right_pad).max(320.0);
        let safe_h = (rect.height() - layout.bottom_clearance - 90.0).max(200.0);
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
            after: None,
        });
    }

    pub fn trigger_save_and_quit(&mut self, ctx: &egui::Context) {
        self.pending_unsaved_action = Some(PendingUnsavedAction::Close);
        self.save_unsaved_confirm(ctx);
    }

    pub fn open_unsaved_confirm(&mut self, action: PendingUnsavedAction) {
        self.show_menu = false;
        self.show_page_menu = false;
        self.show_geo_picker = false;
        self.show_shortcuts = false;
        self.pending_comment = None;
        self.open_comment_popover = None;
        self.page_rename_buf = None;
        self.page_rename_focus = false;
        self.pending_close_confirm = true;
        self.pending_unsaved_action = Some(action);
        // Focus Save by default, matching Omawrite's UnsavedChangesDialog.
        self.quit_confirm_index = 2;
    }

    pub fn cancel_unsaved_confirm(&mut self) {
        self.pending_close_confirm = false;
        self.pending_unsaved_action = None;
    }

    pub fn complete_pending_unsaved_action(
        &mut self,
        ctx: &egui::Context,
        action: PendingUnsavedAction,
    ) {
        match action {
            PendingUnsavedAction::Close => {
                self.allow_close_once = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            PendingUnsavedAction::NewDocument => self.new_document(),
            PendingUnsavedAction::OpenDialog => self.trigger_open(ctx),
            PendingUnsavedAction::OpenPath(path) => self.load_document_from_path(path),
        }
    }

    pub fn discard_unsaved_confirm(&mut self, ctx: &egui::Context) {
        let action = self
            .pending_unsaved_action
            .take()
            .unwrap_or(PendingUnsavedAction::Close);
        self.pending_close_confirm = false;
        self.complete_pending_unsaved_action(ctx, action);
    }

    pub fn save_unsaved_confirm(&mut self, ctx: &egui::Context) {
        let action = self
            .pending_unsaved_action
            .take()
            .unwrap_or(PendingUnsavedAction::Close);
        self.pending_close_confirm = false;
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
                    self.complete_pending_unsaved_action(ctx, action);
                }
                Err(e) => {
                    let msg = self.t_args("toast.error", &[&e]);
                    self.set_toast(msg, true);
                }
            }
        } else {
            self.spawn_portal(ctx, false, move |picker, name| PortalResult::SaveDoc {
                path: picker.save_document(&name),
                after: Some(action),
            });
        }
    }

    pub fn request_new(&mut self) {
        self.commit_inline_edit();
        if self.history.is_dirty(&self.doc) {
            self.open_unsaved_confirm(PendingUnsavedAction::NewDocument);
        } else {
            self.new_document();
        }
    }

    pub fn request_open(&mut self, ctx: &egui::Context) {
        self.commit_inline_edit();
        if self.history.is_dirty(&self.doc) {
            self.open_unsaved_confirm(PendingUnsavedAction::OpenDialog);
        } else {
            self.trigger_open(ctx);
        }
    }

    pub fn request_open_path(&mut self, _ctx: &egui::Context, path: PathBuf) {
        self.commit_inline_edit();
        if self.history.is_dirty(&self.doc) {
            self.open_unsaved_confirm(PendingUnsavedAction::OpenPath(path));
        } else {
            self.load_document_from_path(path);
        }
    }

    fn load_document_from_path(&mut self, path: PathBuf) {
        match load_document(&path) {
            Ok(d) => {
                self.doc = d;
                self.history = History::new(&self.doc);
                self.file_path = Some(path);
                self.selected_ids.clear();
                self.selected_comment_id = None;
                self.textures.clear();
                self.zoom_to_fit();
            }
            Err(e) => {
                let msg = self.t_args("toast.error", &[&e]);
                self.set_toast(msg, true);
            }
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
                PortalResult::OpenDoc(Some(path)) => self.load_document_from_path(path),
                PortalResult::SaveDoc {
                    path: Some(path),
                    after,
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
                        if let Some(action) = after {
                            self.complete_pending_unsaved_action(ctx, action);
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
        self.commit_inline_edit();
        if self.history.is_dirty(&self.doc) {
            self.open_unsaved_confirm(PendingUnsavedAction::Close);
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
        let current_shape = self
            .doc
            .active_page()
            .and_then(|p| p.shape(&ed.shape_id))
            .cloned();
        if let Some(shape) = current_shape {
            if matches!(shape.kind, ShapeKind::Text { .. }) && ed.text.trim().is_empty() {
                if let Some(page) = self.doc.active_page_mut() {
                    page.shapes.retain(|s| s.id != ed.shape_id);
                }
                self.selected_ids.remove(&ed.shape_id);
                return;
            }
            if shape_text_value(&shape) != ed.text {
                self.history.record(&self.doc);
                if let Some(page) = self.doc.active_page_mut() {
                    if let Some(target) = page.shape_mut(&ed.shape_id) {
                        set_shape_text(target, ed.text);
                    }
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
        let screen_rect = vp.world_aabb_to_screen(bounds);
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
        visuals.hyperlink_color = snap.accent();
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
        visuals.widgets.active.bg_fill = snap.selection();
        visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, snap.foreground());
        visuals.widgets.active.corner_radius = egui::CornerRadius::same(r.min(6));
        ctx.set_visuals(visuals);
    }

    /// Renders one complete UI + canvas frame. Called by `eframe::App::update` and offscreen tests.
    pub fn ui_frame(&mut self, ctx: &egui::Context) {
        self.poll_portal(ctx);
        self.pull_shared_board(ctx);
        self.sync_style_from_selection();

        // Handle native window close intercept for unsaved changes.
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close_once {
            self.commit_inline_edit();
            if self.history.is_dirty(&self.doc) {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                if !self.pending_close_confirm {
                    self.open_unsaved_confirm(PendingUnsavedAction::Close);
                }
            }
        }

        // Expire toast if elapsed; otherwise schedule a single repaint when it expires.
        if let Some(t) = &self.toast {
            let now = Instant::now();
            if now >= t.expires_at {
                self.toast = None;
            } else {
                ctx.request_repaint_after(t.expires_at.saturating_duration_since(now));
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
                        self.request_open_path(ctx, path);
                    } else if let Ok(bytes) = std::fs::read(&path) {
                        let _ = self.insert_image_bytes(bytes, at);
                    }
                }
            }
        }

        let snap = self.theme.snapshot();
        self.apply_egui_theme(ctx, &snap);
        self.apply_system_font(ctx);

        let text_focused = self.inline_editor.is_some()
            || self.pending_comment.is_some()
            || self.page_rename_buf.is_some()
            || ctx.wants_keyboard_input();
        handle_keyboard_shortcuts(self, ctx, text_focused);

        let rtl = self.translator.is_rtl();
        let prev_style_panel_rect = self.hud_rects.style_panel;
        self.hud_rects = panels::HudRects::default();
        let layout = panels::HudLayout::compute(
            ctx.screen_rect(),
            self.show_comments,
            self.style_panel_override,
            rtl,
        );

        // Optional Comments Side Drawer
        if self.show_comments {
            panels::show_comments_panel(self, ctx, &snap, &layout);
        }

        // Central Infinite Canvas
        let mut canvas_vp: Option<ViewportTransform> = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                self.last_canvas_rect = rect;
                let response =
                    ui.interact(rect, Id::new("omadraw_canvas"), Sense::click_and_drag());

                let active_cam = self.doc.active_page().map(|p| p.camera).unwrap_or_default();
                let vp = ViewportTransform::new(rect, active_cam);
                canvas_vp = Some(vp);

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
                    let empty_erasing = HashSet::new();
                    let (eraser_trail, erasing_ids): (Vec<[f32; 2]>, &HashSet<String>) = match &self
                        .interaction
                    {
                        Some(DragInteraction::Erase { trail, hit_ids }) => (trail.clone(), hit_ids),
                        _ => (Vec::new(), &empty_erasing),
                    };
                    let opts = RenderOptions {
                        show_grid: self.show_grid,
                        show_minimap: self.show_minimap,
                        show_selection: true,
                        show_comments: true,
                        selected_ids: &self.selected_ids,
                        erasing_ids,
                        hovered_shape_id: if self.tool == Tool::Eraser {
                            None
                        } else {
                            self.hovered_shape_id.as_deref()
                        },
                        binding_target_id: self.binding_target_id.as_deref(),
                        editing_shape_id: self.editing_shape_id.as_deref(),
                        marquee,
                        snap_guides: &self.snap_guides,
                        eraser_trail: &eraser_trail,
                        draft_shape: draft.as_ref(),
                        selected_comment_id: self.selected_comment_id.as_deref(),
                        rtl_ui: rtl,
                        minimap_bottom_clearance: layout.minimap_bottom_clearance,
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

                    // Pending comment draft pin preview
                    if let Some(pc) = &self.pending_comment {
                        let wp = crate::render::comment_pin_world_pos(&page, &pc.anchor);
                        let sp = vp.world_to_screen(wp);
                        ui.painter().circle_filled(sp, 13.0, snap.accent());
                        ui.painter().circle_stroke(
                            sp,
                            13.0,
                            egui::Stroke::new(1.5_f32, snap.background()),
                        );
                        ui.painter().text(
                            sp,
                            egui::Align2::CENTER_CENTER,
                            "+",
                            FontId::proportional(13.0),
                            snap.accent_foreground(),
                        );
                    }
                }

                // Inline canvas text editor overlay
                self.show_inline_editor(ctx, &snap, canvas_vp, prev_style_panel_rect);
            });

        // Floating HUD chrome & comment composer / thread popovers
        if let Some(vp) = canvas_vp {
            panels::show_comment_popovers(self, ctx, &snap, vp);
        }
        panels::show_top_bar(self, ctx, &snap, &layout);
        panels::show_style_inspector(self, ctx, &snap, &layout);
        panels::show_bottom_dock(self, ctx, &snap, &layout);
        panels::show_zoom_pill(self, ctx, &snap, &layout);

        if let Some(toast) = &self.toast {
            panels::show_toast(
                self,
                ctx,
                &snap,
                &layout,
                &toast.message.clone(),
                toast.is_error,
            );
        }
        if self.show_shortcuts {
            panels::show_shortcuts_modal(self, ctx, &snap);
        }
        if self.pending_close_confirm {
            panels::show_quit_confirm_modal(self, ctx, &snap);
        }

        self.push_shared_board();
    }

    fn show_inline_editor(
        &mut self,
        ctx: &egui::Context,
        snap: &ThemeSnapshot,
        vp: Option<ViewportTransform>,
        prev_style_panel_rect: Option<Rect>,
    ) {
        let Some(mut ed) = self.inline_editor.take() else {
            return;
        };
        let shape_opt = self
            .doc
            .active_page()
            .and_then(|page| {
                page.shape(&ed.shape_id)
                    .map(|s| (page, s.clone(), shape_world_origin(page, s)))
            })
            .map(|(page, s, origin)| {
                let lb = shape_local_bounds(page, &s);
                (s, origin, lb)
            });

        let zoom = vp.map_or(1.0, |v| v.camera.zoom);
        let (font_id, text_color, halign, desired_w, editor_pos, frame, min_size) =
            if let (Some(vp), Some((shape, origin, _lb))) = (vp, shape_opt.as_ref()) {
                let accent_border = egui::Stroke::new(1.0_f32, apply_opacity(snap.accent(), 0.72));
                let radius = egui::CornerRadius::same(snap.radius.min(5));
                match &shape.kind {
                    ShapeKind::Text {
                        w,
                        auto_size,
                        align,
                        ..
                    } => {
                        let font_px = (shape.style.size.font_px() * zoom).clamp(10.0, 96.0);
                        let font_id = FontId::new(font_px, egui_font_family(shape.style.font));
                        let text_color = snap.palette_color(shape.style.color);
                        let egui_align = match align {
                            TextAlign::Start => egui::Align::LEFT,
                            TextAlign::Middle => egui::Align::Center,
                            TextAlign::End => egui::Align::RIGHT,
                        };
                        let desired_w = if *auto_size {
                            let sample = if ed.text.is_empty() {
                                " "
                            } else {
                                ed.text.as_str()
                            };
                            let galley_w = ctx.fonts(|f| {
                                f.layout_no_wrap(sample.to_string(), font_id.clone(), text_color)
                                    .size()
                                    .x
                            });
                            (galley_w + 24.0).clamp((font_px * 3.5).max(90.0), 560.0)
                        } else {
                            (*w * zoom).max(48.0)
                        };
                        let bg = snap.background();
                        let subtle_wash =
                            Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 64);
                        let frame = egui::Frame::NONE
                            .fill(subtle_wash)
                            .stroke(accent_border)
                            .corner_radius(radius)
                            .inner_margin(egui::Margin::symmetric(6, 3));
                        let pos = vp.world_to_screen(*origin) - Vec2::new(6.0, 3.0);
                        (
                            font_id,
                            text_color,
                            egui_align,
                            desired_w,
                            pos,
                            frame,
                            Vec2::ZERO,
                        )
                    }
                    ShapeKind::Geo {
                        w,
                        h,
                        align,
                        vertical_align,
                        ..
                    } => {
                        let pad = 12.0;
                        let font_px = (shape.style.size.font_px() * zoom).clamp(10.0, 96.0);
                        let font_id = FontId::new(font_px, egui_font_family(shape.style.font));
                        let text_color =
                            label_color_on_fill(snap, shape.style.color, shape.style.fill);
                        let egui_align = match align {
                            TextAlign::Start => egui::Align::LEFT,
                            TextAlign::Middle => egui::Align::Center,
                            TextAlign::End => egui::Align::RIGHT,
                        };
                        let inner_w = ((*w - pad * 2.0) * zoom).max(36.0);
                        let inner_h = ((*h - pad * 2.0) * zoom).max(20.0);
                        let content_h = {
                            let mut job = egui::text::LayoutJob::simple(
                                if ed.text.is_empty() {
                                    " ".to_string()
                                } else {
                                    ed.text.clone()
                                },
                                font_id.clone(),
                                text_color,
                                inner_w,
                            );
                            job.halign = egui_align;
                            ctx.fonts(|f| f.layout_job(job).size().y)
                        };
                        let top_left = vp.world_to_screen([origin[0] + pad, origin[1] + pad]);
                        let y_off = match vertical_align {
                            VerticalAlign::Start => 0.0,
                            VerticalAlign::Middle => ((inner_h - content_h) * 0.5).max(0.0),
                            VerticalAlign::End => (inner_h - content_h).max(0.0),
                        };
                        let frame = egui::Frame::NONE
                            .fill(Color32::TRANSPARENT)
                            .stroke(egui::Stroke::NONE)
                            .inner_margin(egui::Margin::ZERO);
                        (
                            font_id,
                            text_color,
                            egui_align,
                            inner_w,
                            Pos2::new(top_left.x, top_left.y + y_off),
                            frame,
                            Vec2::new(inner_w, 0.0),
                        )
                    }
                    ShapeKind::Note { w, h, .. } => {
                        let pad = 14.0;
                        let font_px = (shape.style.size.font_px() * zoom).clamp(10.0, 96.0);
                        let font_id = FontId::new(font_px, egui_font_family(shape.style.font));
                        let text_color = snap.foreground();
                        let inner_w = ((*w - pad * 2.0) * zoom).max(40.0);
                        let inner_h = ((*h - pad * 2.0) * zoom).max(24.0);
                        let content_h = {
                            let mut job = egui::text::LayoutJob::simple(
                                if ed.text.is_empty() {
                                    " ".to_string()
                                } else {
                                    ed.text.clone()
                                },
                                font_id.clone(),
                                text_color,
                                inner_w,
                            );
                            job.halign = egui::Align::Center;
                            ctx.fonts(|f| f.layout_job(job).size().y)
                        };
                        let top_left = vp.world_to_screen([origin[0] + pad, origin[1] + pad]);
                        let y_off = ((inner_h - content_h) * 0.5).max(0.0);
                        let frame = egui::Frame::NONE
                            .fill(Color32::TRANSPARENT)
                            .stroke(egui::Stroke::NONE)
                            .inner_margin(egui::Margin::ZERO);
                        (
                            font_id,
                            text_color,
                            egui::Align::Center,
                            inner_w,
                            Pos2::new(top_left.x, top_left.y + y_off),
                            frame,
                            Vec2::new(inner_w, 0.0),
                        )
                    }
                    ShapeKind::Frame { .. } => {
                        let font_px = (13.0 * zoom).clamp(10.0, 48.0);
                        let font_id = FontId::new(font_px, egui::FontFamily::Proportional);
                        let text_color = snap.readable_muted();
                        let top = vp.world_to_screen(*origin);
                        let pill_pos = Pos2::new(top.x, top.y - font_px - 12.0);
                        let frame = egui::Frame::NONE
                            .fill(apply_opacity(snap.surface_bg(), 0.94))
                            .stroke(accent_border)
                            .corner_radius(egui::CornerRadius::same(snap.radius.min(4)))
                            .inner_margin(egui::Margin::symmetric(6, 3));
                        (
                            font_id,
                            text_color,
                            egui::Align::LEFT,
                            160.0,
                            pill_pos,
                            frame,
                            Vec2::ZERO,
                        )
                    }
                    ShapeKind::Arrow {
                        start,
                        end,
                        bend,
                        routing,
                        ..
                    } => {
                        let font_px = (13.0 * zoom).clamp(10.0, 48.0);
                        let font_id = FontId::new(font_px, egui_font_family(shape.style.font));
                        let text_color = snap.palette_color(shape.style.color);
                        let poly = arrow_polyline_local(*start, *end, *bend, *routing);
                        let mid_local = match *routing {
                            ArrowRouting::Curved if bend.abs() >= 0.5 => {
                                let ctrl = arrow_curve_control(*start, *end, *bend);
                                eval_quad_bezier(*start, ctrl, *end, 0.5)
                            }
                            ArrowRouting::Elbow if poly.len() >= 3 => [
                                (poly[1][0] + poly[2][0]) * 0.5,
                                (poly[1][1] + poly[2][1]) * 0.5,
                            ],
                            _ => [(start[0] + end[0]) * 0.5, (start[1] + end[1]) * 0.5],
                        };
                        let mid = vp
                            .world_to_screen([origin[0] + mid_local[0], origin[1] + mid_local[1]]);
                        let w = 130.0;
                        let pos = Pos2::new(mid.x - w * 0.5, mid.y - (font_px + 8.0) * 0.5);
                        let frame = egui::Frame::NONE
                            .fill(apply_opacity(snap.surface_bg(), 0.92))
                            .stroke(accent_border)
                            .corner_radius(egui::CornerRadius::same(snap.radius.min(4)))
                            .inner_margin(egui::Margin::symmetric(6, 3));
                        (
                            font_id,
                            text_color,
                            egui::Align::Center,
                            w,
                            pos,
                            frame,
                            Vec2::ZERO,
                        )
                    }
                    _ => {
                        let frame = egui::Frame::NONE
                            .fill(apply_opacity(snap.surface_bg(), 0.92))
                            .stroke(accent_border)
                            .corner_radius(radius)
                            .inner_margin(egui::Margin::symmetric(6, 3));
                        (
                            FontId::proportional(15.0),
                            snap.foreground(),
                            egui::Align::LEFT,
                            ed.screen_rect.width().max(100.0),
                            ed.screen_rect.min,
                            frame,
                            Vec2::ZERO,
                        )
                    }
                }
            } else {
                let frame = egui::Frame::NONE
                    .fill(apply_opacity(snap.surface_bg(), 0.92))
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        apply_opacity(snap.accent(), 0.72),
                    ))
                    .corner_radius(egui::CornerRadius::same(snap.radius.min(5)))
                    .inner_margin(egui::Margin::symmetric(6, 3));
                (
                    FontId::proportional(15.0),
                    snap.foreground(),
                    egui::Align::LEFT,
                    ed.screen_rect.width().max(100.0),
                    ed.screen_rect.min,
                    frame,
                    Vec2::ZERO,
                )
            };

        let mut commit = false;
        let area_id = Id::new("omadraw_inline_text_editor");
        let area_resp = egui::Area::new(area_id)
            .fixed_pos(editor_pos)
            .fade_in(false)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                frame.show(ui, |ui| {
                    if min_size != Vec2::ZERO {
                        ui.set_min_size(min_size);
                    }
                    let resp = ui.add(
                        TextEdit::multiline(&mut ed.text)
                            .desired_rows(1)
                            .desired_width(desired_w)
                            .font(font_id)
                            .text_color(text_color)
                            .horizontal_align(halign)
                            .background_color(Color32::TRANSPARENT)
                            .frame(false),
                    );
                    if ed.focus_requested {
                        resp.request_focus();
                        ed.focus_requested = false;
                    } else if resp.lost_focus() {
                        let ptr = ctx
                            .input(|i| i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()));
                        let interacting_style = ptr
                            .is_some_and(|p| prev_style_panel_rect.is_some_and(|r| r.contains(p)));
                        if interacting_style {
                            ed.focus_requested = true;
                        } else {
                            commit = true;
                        }
                    }
                    if ctx.input(|i| {
                        i.key_pressed(egui::Key::Escape)
                            || (i.modifiers.command && i.key_pressed(egui::Key::Enter))
                    }) {
                        commit = true;
                    }
                });
            });
        ed.screen_rect = area_resp.response.rect;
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
        let canvas_hovered = response.hovered() || response.contains_pointer();

        // Hover pointer tracking
        if let Some(pos) = ctx.pointer_hover_pos() {
            self.last_pointer_world = vp.screen_to_world(pos);
            if self.interaction.is_none() && canvas_hovered {
                let tol = 6.0 / vp.camera.zoom.max(0.2);
                self.hovered_shape_id = self
                    .doc
                    .active_page()
                    .and_then(|p| hit_test_page(p, self.last_pointer_world, tol))
                    .map(|s| s.id.clone());
            }
        } else if self.interaction.is_none() {
            self.hovered_shape_id = None;
        }

        // Always drain native Wayland pinch deltas even when not hovered over canvas so stale
        // gestures never accumulate while interacting with HUD panels.
        let wl_pinch = self
            .wayland_gestures
            .as_ref()
            .map(WaylandGestureListener::take_delta)
            .unwrap_or_default();

        // Wheel & trackpad gestures:
        // - Pinch (Wayland zwp_pointer_gestures_v1 / winit Event::Zoom / multi-touch) or Ctrl/Cmd + scroll => zoom anchored at cursor
        // - Shift + scroll => horizontal pan
        // - Plain scroll / two-finger trackpad scroll => immediate, responsive pan (bypasses egui's 8px smoothing stutter and compensates for Hyprland/Omarchy's 0.4 touchpad scroll_factor)
        if canvas_hovered {
            const TRACKPAD_PAN_GAIN: f32 = 2.5;
            const LINE_PAN_STEP: f32 = 48.0;
            const TRACKPAD_ZOOM_SENSITIVITY: f32 = 0.008;
            const LINE_ZOOM_SENSITIVITY: f32 = 0.14;

            let (mut zoom_factor, mut pan_delta) = ctx.input(|i| {
                let mut zoom_factor = wl_pinch.zoom_factor;
                let mut pan_delta = Vec2::new(wl_pinch.pan_delta[0], wl_pinch.pan_delta[1]);
                if let Some(mt) = i.multi_touch() {
                    zoom_factor *= mt.zoom_delta;
                }
                for ev in &i.events {
                    match ev {
                        egui::Event::Zoom(f) => {
                            zoom_factor *= *f;
                        }
                        egui::Event::MouseWheel {
                            unit,
                            delta,
                            modifiers,
                        } => {
                            let is_ctrl = modifiers.ctrl
                                || modifiers.command
                                || i.modifiers.ctrl
                                || i.modifiers.command;
                            let is_shift = modifiers.shift || i.modifiers.shift;
                            match unit {
                                egui::MouseWheelUnit::Point => {
                                    if is_ctrl {
                                        zoom_factor *= (delta.y * TRACKPAD_ZOOM_SENSITIVITY)
                                            .exp()
                                            .clamp(0.5, 2.0);
                                    } else if is_shift {
                                        let dx = if delta.x.abs() > 0.1 {
                                            delta.x
                                        } else {
                                            delta.y
                                        };
                                        pan_delta.x += dx * TRACKPAD_PAN_GAIN;
                                    } else {
                                        pan_delta += *delta * TRACKPAD_PAN_GAIN;
                                    }
                                }
                                egui::MouseWheelUnit::Line => {
                                    if is_ctrl {
                                        zoom_factor *=
                                            (delta.y * LINE_ZOOM_SENSITIVITY).exp().clamp(0.5, 2.0);
                                    } else if is_shift {
                                        let dx = if delta.x.abs() > 0.1 {
                                            delta.x
                                        } else {
                                            delta.y
                                        };
                                        pan_delta.x += dx * LINE_PAN_STEP;
                                    } else {
                                        pan_delta += *delta * LINE_PAN_STEP;
                                    }
                                }
                                egui::MouseWheelUnit::Page => {
                                    let page_h = vp.canvas_rect.height().max(400.0);
                                    if is_ctrl {
                                        zoom_factor *= (delta.y * 0.35).exp().clamp(0.5, 2.0);
                                    } else if is_shift {
                                        pan_delta.x += (delta.x + delta.y) * page_h * 0.5;
                                    } else {
                                        pan_delta += *delta * page_h * 0.5;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                (zoom_factor, pan_delta)
            });

            if !zoom_factor.is_finite() {
                zoom_factor = 1.0;
            }
            if !pan_delta.x.is_finite() || !pan_delta.y.is_finite() {
                pan_delta = Vec2::ZERO;
            }

            if (zoom_factor - 1.0).abs() > 1e-4 {
                let anchor_screen = ctx.pointer_hover_pos().unwrap_or(vp.canvas_rect.center());
                let before_world = vp.screen_to_world(anchor_screen);
                if let Some(page) = self.doc.active_page_mut() {
                    page.camera.zoom = (page.camera.zoom * zoom_factor).clamp(0.1, 8.0);
                    let vp_after = ViewportTransform::new(vp.canvas_rect, page.camera);
                    let after_world = vp_after.screen_to_world(anchor_screen);
                    page.camera.x += before_world[0] - after_world[0];
                    page.camera.y += before_world[1] - after_world[1];
                }
            }
            if pan_delta.x.abs() > 0.01 || pan_delta.y.abs() > 0.01 {
                if let Some(page) = self.doc.active_page_mut() {
                    let zoom = page.camera.zoom.max(0.05);
                    page.camera.x -= pan_delta.x / zoom;
                    page.camera.y -= pan_delta.y / zoom;
                }
            }
        }

        // Right-click context menu (auto-select hovered shape if unselected)
        if response.secondary_clicked() {
            self.commit_inline_edit();
            if let Some(pos) = response.interact_pointer_pos() {
                let world = vp.screen_to_world(pos);
                let tol = 6.0 / vp.camera.zoom.max(0.2);
                if let Some(hit_id) = self
                    .doc
                    .active_page()
                    .and_then(|p| hit_test_page(p, world, tol))
                    .map(|s| s.id.clone())
                {
                    if !self.selected_ids.contains(&hit_id) {
                        self.selected_ids.clear();
                        self.selected_ids.insert(hit_id);
                    }
                }
            }
        }
        response.context_menu(|ui| {
            self.show_canvas_context_menu(ui);
        });

        // Double click: edit clicked shape, or create & focus Text on empty canvas
        let double_clicked = response.double_clicked_by(PointerButton::Primary)
            || (canvas_hovered
                && ctx.input(|i| i.pointer.button_double_clicked(PointerButton::Primary)));
        if double_clicked {
            self.interaction = None;
            if let Some(pos) = response
                .interact_pointer_pos()
                .or_else(|| ctx.pointer_interact_pos())
                .or_else(|| ctx.pointer_hover_pos())
            {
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
                } else if self.tool == Tool::Select {
                    self.create_text_shape_and_edit(world, vp);
                    return;
                }
            }
        }

        // Dynamic hover & drag cursor icons
        self.update_cursor_icon(ctx, canvas_hovered, vp);

        let (
            primary_pressed,
            primary_down,
            primary_released,
            middle_pressed,
            middle_down,
            middle_released,
        ) = ctx.input(|i| {
            (
                i.pointer.button_pressed(PointerButton::Primary),
                i.pointer.button_down(PointerButton::Primary),
                i.pointer.button_released(PointerButton::Primary),
                i.pointer.button_pressed(PointerButton::Middle),
                i.pointer.button_down(PointerButton::Middle),
                i.pointer.button_released(PointerButton::Middle),
            )
        });

        if middle_pressed && canvas_hovered {
            if let Some(pos) = ctx
                .pointer_interact_pos()
                .or_else(|| ctx.pointer_hover_pos())
            {
                let cam = self.doc.active_page().map(|p| p.camera).unwrap_or_default();
                self.interaction = Some(DragInteraction::Pan {
                    start_screen: pos,
                    start_cam: [cam.x, cam.y],
                });
            }
        } else if primary_pressed && canvas_hovered && self.interaction.is_none() {
            if let Some(pos) = ctx
                .pointer_interact_pos()
                .or_else(|| ctx.pointer_hover_pos())
            {
                self.commit_inline_edit();
                self.start_primary_press(ctx, vp, pos);
            }
        }

        if (primary_down || middle_down) && self.interaction.is_some() {
            if let Some(pos) = ctx
                .pointer_interact_pos()
                .or_else(|| ctx.pointer_hover_pos())
            {
                self.update_interaction(ctx, vp, pos);
            }
        }

        if (primary_released || middle_released) && self.interaction.is_some() {
            self.finish_interaction(vp);
        }
    }

    fn show_canvas_context_menu(&mut self, ui: &mut egui::Ui) {
        let has_sel = !self.selected_ids.is_empty();
        let multi = self.selected_ids.len() >= 2;
        let can_ungroup = self.doc.active_page().is_some_and(|p| {
            self.selected_ids.iter().any(|id| {
                p.shape(id)
                    .is_some_and(|s| matches!(s.kind, ShapeKind::Group))
            })
        });
        if has_sel {
            if ui.button(self.t("edit.copy")).clicked() {
                self.copy_selected_shapes();
                ui.close_menu();
            }
            if ui.button(self.t("edit.cut")).clicked() {
                self.copy_selected_shapes();
                self.delete_selected();
                ui.close_menu();
            }
            if ui.button(self.t("edit.duplicate")).clicked() {
                self.duplicate_selected();
                ui.close_menu();
            }
            ui.separator();
            if multi && ui.button(self.t("edit.group")).clicked() {
                self.group_selected();
                ui.close_menu();
            }
            if can_ungroup && ui.button(self.t("edit.ungroup")).clicked() {
                self.ungroup_selected();
                ui.close_menu();
            }
            if ui.button(self.t("edit.bring_to_front")).clicked() {
                self.apply_z_order(ZOrderOp::Front);
                ui.close_menu();
            }
            if ui.button(self.t("edit.send_to_back")).clicked() {
                self.apply_z_order(ZOrderOp::Back);
                ui.close_menu();
            }
            if ui.button(self.t("edit.lock")).clicked() {
                self.toggle_lock_selected();
                ui.close_menu();
            }
            ui.separator();
            if ui.button(self.t("edit.delete")).clicked() {
                self.delete_selected();
                ui.close_menu();
            }
        } else {
            if ui.button(self.t("edit.paste")).clicked() {
                self.paste_from_clipboard();
                ui.close_menu();
            }
            if ui.button(self.t("edit.select_all")).clicked() {
                if let Some(page) = self.doc.active_page() {
                    self.selected_ids = page.shapes.iter().map(|s| s.id.clone()).collect();
                }
                ui.close_menu();
            }
            if ui.button(self.t("view.zoom_to_fit")).clicked() {
                self.zoom_to_fit();
                ui.close_menu();
            }
        }
    }

    fn update_cursor_icon(&self, ctx: &egui::Context, canvas_hovered: bool, vp: ViewportTransform) {
        if matches!(self.interaction, Some(DragInteraction::Pan { .. })) {
            ctx.set_cursor_icon(CursorIcon::Grabbing);
            return;
        }
        if matches!(
            self.interaction,
            Some(DragInteraction::EditArrowHandle { .. })
        ) {
            ctx.set_cursor_icon(CursorIcon::Grabbing);
            return;
        }
        if !canvas_hovered {
            return;
        }
        if self.space_panning || self.tool == Tool::Hand {
            ctx.set_cursor_icon(CursorIcon::Grab);
            return;
        }
        if self.tool != Tool::Select {
            ctx.set_cursor_icon(CursorIcon::Crosshair);
            return;
        }
        if let Some(pos) = ctx.pointer_hover_pos() {
            if self.hit_test_arrow_handles(vp, pos).is_some()
                || self.hit_test_rotation_handle(vp, pos).is_some()
            {
                ctx.set_cursor_icon(CursorIcon::Grab);
                return;
            }
            if let Some((handle, _, _)) = self.hit_test_selection_handles(vp, pos) {
                let icon = match handle {
                    ResizeHandle::TopLeft | ResizeHandle::BottomRight => CursorIcon::ResizeNwSe,
                    ResizeHandle::TopRight | ResizeHandle::BottomLeft => CursorIcon::ResizeNeSw,
                    ResizeHandle::Top | ResizeHandle::Bottom => CursorIcon::ResizeVertical,
                    ResizeHandle::Left | ResizeHandle::Right => CursorIcon::ResizeHorizontal,
                };
                ctx.set_cursor_icon(icon);
                return;
            }
            if self.hovered_shape_id.is_some() {
                ctx.set_cursor_icon(CursorIcon::Move);
            }
        }
    }

    fn create_text_shape_and_edit(&mut self, world: [f32; 2], vp: ViewportTransform) {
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

    fn hit_test_comment_pin(&self, vp: ViewportTransform, pos: Pos2) -> Option<String> {
        let page = self.doc.active_page()?;
        for thread in &self.doc.comments {
            if thread.page_id != page.id {
                continue;
            }
            let wp = crate::render::comment_pin_world_pos(page, &thread.anchor);
            let sp = vp.world_to_screen(wp);
            if pos.distance(sp) <= 15.0 {
                return Some(thread.id.clone());
            }
        }
        None
    }

    fn start_primary_press(&mut self, ctx: &egui::Context, vp: ViewportTransform, pos: Pos2) {
        self.show_menu = false;
        self.show_page_menu = false;
        self.show_geo_picker = false;
        self.page_rename_buf = None;
        self.page_rename_focus = false;
        let world = vp.screen_to_world(pos);
        if self.space_panning || self.tool == Tool::Hand {
            let cam = self.doc.active_page().map(|p| p.camera).unwrap_or_default();
            self.interaction = Some(DragInteraction::Pan {
                start_screen: pos,
                start_cam: [cam.x, cam.y],
            });
            return;
        }

        if matches!(self.tool, Tool::Select | Tool::Comment) {
            if let Some(cid) = self.hit_test_comment_pin(vp, pos) {
                self.pending_comment = None;
                self.open_comment_popover = Some(cid.clone());
                self.selected_comment_id = Some(cid);
                self.popover_reply_focus = true;
                return;
            }
        }
        if self.tool != Tool::Comment {
            self.open_comment_popover = None;
            if self
                .pending_comment
                .as_ref()
                .is_some_and(|p| p.text.trim().is_empty())
            {
                self.pending_comment = None;
            }
        }

        match self.tool {
            Tool::Select => {
                // 1. Selected arrow handles (start / bend / end)
                if let Some((arrow_id, handle)) = self.hit_test_arrow_handles(vp, pos) {
                    self.interaction = Some(DragInteraction::EditArrowHandle {
                        arrow_id,
                        handle,
                        start_screen: pos,
                        moved: false,
                        undo_recorded: false,
                    });
                    return;
                }

                // 2. Selection box resize or rotation handles
                if let Some((handle, initial_bounds, initial_shapes)) =
                    self.hit_test_selection_handles(vp, pos)
                {
                    self.interaction = Some(DragInteraction::Resize {
                        handle,
                        start_screen: pos,
                        moved: false,
                        undo_recorded: false,
                        initial_bounds,
                        initial_shapes,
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
                        start_screen: pos,
                        moved: false,
                        undo_recorded: false,
                    });
                    return;
                }

                // 3. Hit test shapes (zero-lag select & immediate move readiness)
                let tol = 6.0 / vp.camera.zoom.max(0.2);
                let hit_id = self
                    .doc
                    .active_page()
                    .and_then(|p| hit_test_page(p, world, tol))
                    .map(|s| s.id.clone());
                let shift = ctx.input(|i| i.modifiers.shift);

                if let Some(id) = hit_id {
                    let mut collapse_to_id = None;
                    let mut shift_toggle_id = None;
                    if shift {
                        shift_toggle_id = Some(id.clone());
                    } else if !self.selected_ids.contains(&id) {
                        self.selected_ids.clear();
                        self.selected_ids.insert(id.clone());
                    } else if self.selected_ids.len() > 1 {
                        collapse_to_id = Some(id.clone());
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
                        self.interaction = Some(DragInteraction::Move {
                            start_screen: pos,
                            start_world: world,
                            moved: false,
                            undo_recorded: false,
                            initial_origins,
                            initial_bounds: combined
                                .unwrap_or_else(|| Aabb::from_xywh(world[0], world[1], 1.0, 1.0)),
                            collapse_to_id,
                            shift_toggle_id,
                        });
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
                let now = ctx.input(|i| i.time);
                self.interaction = Some(DragInteraction::Draw {
                    points: vec![DrawPoint {
                        x: world[0],
                        y: world[1],
                        p: 0.5,
                    }],
                    velocity: StrokeVelocityTracker::new([pos.x, pos.y], now),
                    last_push_time: now,
                });
            }
            Tool::Eraser => {
                let tol = 14.0 / vp.camera.zoom.max(0.2);
                let mut hit_ids = HashSet::new();
                if let Some(page) = self.doc.active_page() {
                    if let Some(hit) = hit_test_page(page, world, tol) {
                        if !hit.is_locked {
                            hit_ids.insert(hit.id.clone());
                        }
                    }
                }
                self.interaction = Some(DragInteraction::Erase {
                    trail: vec![world],
                    hit_ids,
                });
            }
            Tool::Arrow => {
                let start_binding = self.find_binding_target(world, vp, None);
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
            Tool::Comment => {
                let tol = 6.0 / vp.camera.zoom.max(0.2);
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
                self.open_comment_popover = None;
                self.pending_comment = Some(PendingComment {
                    anchor,
                    text: String::new(),
                    focus_requested: true,
                });
            }
            Tool::Hand => {}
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

    fn update_interaction(&mut self, ctx: &egui::Context, vp: ViewportTransform, pos: Pos2) {
        let world = vp.screen_to_world(pos);
        let grid_step = if self.snap_to_grid { Some(24.0) } else { None };
        let tol = 14.0 / vp.camera.zoom.max(0.2);
        let (shift, now) = ctx.input(|i| (i.modifiers.shift, i.time));

        // Pre-resolve binding target & record lazy undo snapshots before taking &mut self.interaction.
        let mut need_undo = false;
        let bind_lookup: Option<(bool, Option<String>)> = match &self.interaction {
            Some(DragInteraction::CreateArrow { .. }) => Some((true, None)),
            Some(DragInteraction::EditArrowHandle {
                arrow_id, handle, ..
            }) if *handle != ArrowHandle::Bend => Some((true, Some(arrow_id.clone()))),
            _ => None,
        };
        if let Some((active, excl)) = bind_lookup {
            if active {
                self.binding_target_id = self
                    .find_binding_target(world, vp, excl.as_deref())
                    .map(|(id, _)| id);
            }
        }

        let moved_past_threshold = match &self.interaction {
            Some(DragInteraction::Move {
                start_screen,
                undo_recorded,
                initial_origins,
                ..
            }) => {
                !undo_recorded && !initial_origins.is_empty() && pos.distance(*start_screen) > 2.0
            }
            Some(DragInteraction::Resize {
                start_screen,
                undo_recorded,
                ..
            })
            | Some(DragInteraction::Rotate {
                start_screen,
                undo_recorded,
                ..
            })
            | Some(DragInteraction::EditArrowHandle {
                start_screen,
                undo_recorded,
                ..
            }) => !undo_recorded && pos.distance(*start_screen) > 2.0,
            _ => false,
        };
        if moved_past_threshold {
            need_undo = true;
        }
        if need_undo {
            self.history.record(&self.doc);
        }

        let arrow_end_target = match &self.interaction {
            Some(DragInteraction::EditArrowHandle {
                arrow_id, handle, ..
            }) if *handle != ArrowHandle::Bend => {
                self.find_binding_target(world, vp, Some(arrow_id))
            }
            _ => None,
        };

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
                start_screen,
                start_world,
                moved,
                undo_recorded,
                initial_origins,
                initial_bounds,
                ..
            } => {
                if pos.distance(*start_screen) <= 2.0 && !*moved {
                    return;
                }
                *moved = true;
                if need_undo {
                    *undo_recorded = true;
                }
                if initial_origins.is_empty() {
                    return;
                }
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
                start_screen,
                moved,
                undo_recorded,
                initial_bounds,
                initial_shapes,
            } => {
                if pos.distance(*start_screen) <= 2.0 && !*moved {
                    return;
                }
                *moved = true;
                if need_undo {
                    *undo_recorded = true;
                }
                let b = compute_resized_bounds(*initial_bounds, *handle, world, shift);
                if let Some(page) = self.doc.active_page_mut() {
                    apply_resize_to_shapes(page, *initial_bounds, b, initial_shapes);
                    recompute_bound_arrows(page);
                }
            }
            DragInteraction::Rotate {
                shape_id,
                center,
                start_angle,
                initial_rotation,
                start_screen,
                moved,
                undo_recorded,
            } => {
                if pos.distance(*start_screen) <= 2.0 && !*moved {
                    return;
                }
                *moved = true;
                if need_undo {
                    *undo_recorded = true;
                }
                let cur_angle = (world[1] - center[1]).atan2(world[0] - center[0]);
                let mut rot = *initial_rotation + (cur_angle - *start_angle);
                if shift {
                    let step = std::f32::consts::PI / 12.0;
                    rot = (rot / step).round() * step;
                }
                if let Some(page) = self.doc.active_page_mut() {
                    if let Some(s) = page.shape_mut(shape_id) {
                        s.rotation = rot;
                    }
                    recompute_bound_arrows(page);
                }
            }
            DragInteraction::EditArrowHandle {
                arrow_id,
                handle,
                start_screen,
                moved,
                undo_recorded,
            } => {
                if pos.distance(*start_screen) <= 2.0 && !*moved {
                    return;
                }
                *moved = true;
                if need_undo {
                    *undo_recorded = true;
                }
                if let Some(page) = self.doc.active_page_mut() {
                    apply_arrow_handle_drag(
                        page,
                        arrow_id,
                        *handle,
                        world,
                        shift,
                        arrow_end_target,
                    );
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
            DragInteraction::CreateBox { current_world, .. } => {
                *current_world = world;
            }
            DragInteraction::CreateArrow {
                start_world,
                current_world,
                ..
            }
            | DragInteraction::CreateLine {
                start_world,
                current_world,
            } => {
                *current_world = if shift {
                    snap_point_45_deg(*start_world, world)
                } else {
                    world
                };
            }
            DragInteraction::Draw {
                points,
                velocity,
                last_push_time,
            } => {
                velocity.observe([pos.x, pos.y], now);
                let last = points.last().copied();
                let should_push = match last {
                    Some(lp) => {
                        (world[0] - lp.x).hypot(world[1] - lp.y) >= 2.5 / vp.camera.zoom.max(0.2)
                    }
                    None => true,
                };
                if should_push {
                    let dt = (now - *last_push_time).max(0.0) as f32;
                    let (p, just_init) = velocity.sample_pressure(dt);
                    if just_init {
                        if let Some(first) = points.first_mut() {
                            first.p = p;
                        }
                    }
                    points.push(DrawPoint {
                        x: world[0],
                        y: world[1],
                        p,
                    });
                    *last_push_time = now;
                }
            }
            DragInteraction::Erase { trail, hit_ids } => {
                let prev = trail.last().copied().unwrap_or(world);
                trail.push(world);
                if trail.len() > 24 {
                    trail.remove(0);
                }
                if let Some(page) = self.doc.active_page() {
                    let dist = (world[0] - prev[0]).hypot(world[1] - prev[1]);
                    let step = (tol * 0.5).max(4.0);
                    let steps = (dist / step).ceil().max(1.0) as usize;
                    for i in 0..=steps {
                        let t = i as f32 / steps as f32;
                        let sample = [
                            prev[0] + (world[0] - prev[0]) * t,
                            prev[1] + (world[1] - prev[1]) * t,
                        ];
                        if let Some(hit) = hit_test_page(page, sample, tol) {
                            if !hit.is_locked {
                                hit_ids.insert(hit.id.clone());
                            }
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
                    if tool == Tool::Text {
                        self.create_text_shape_and_edit(start_world, vp);
                        return;
                    }
                    let id = self.create_default_box_at(start_world, tool);
                    if tool == Tool::Note {
                        self.begin_inline_edit(&id, vp);
                    }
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
                let end_binding = self.find_binding_target(current_world, vp, None);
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
            DragInteraction::Draw { points, .. } => {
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
            DragInteraction::Move {
                moved,
                collapse_to_id,
                shift_toggle_id,
                ..
            } => {
                if !moved {
                    if let Some(tid) = shift_toggle_id {
                        if !self.selected_ids.remove(&tid) {
                            self.selected_ids.insert(tid);
                        }
                    } else if let Some(cid) = collapse_to_id {
                        self.selected_ids.clear();
                        self.selected_ids.insert(cid);
                    }
                    return;
                }
                // Auto-reparent non-frame shapes dropped fully inside a frame.
                let moved_ids: Vec<String> = self.selected_ids.iter().cloned().collect();
                if let Some(page) = self.doc.active_page_mut() {
                    let frames: Vec<(String, Aabb)> = page
                        .shapes
                        .iter()
                        .filter(|s| matches!(s.kind, ShapeKind::Frame { .. }))
                        .map(|s| (s.id.clone(), shape_world_bounds(page, s)))
                        .collect();
                    for id in moved_ids {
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
            | DragInteraction::EditArrowHandle { .. }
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
            Some(DragInteraction::Draw { points, .. }) => Shape::new(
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
        exclude_id: Option<&str>,
    ) -> Option<(String, [f32; 2])> {
        let page = self.doc.active_page()?;
        let tol = 12.0 / vp.camera.zoom.max(0.2);
        let mut sorted = page.sorted_shapes();
        sorted.reverse();
        let is_eligible = |s: &Shape| {
            Some(s.id.as_str()) != exclude_id
                && !matches!(
                    s.kind,
                    ShapeKind::Arrow { .. } | ShapeKind::Line { .. } | ShapeKind::Group
                )
        };
        for s in &sorted {
            if is_eligible(s)
                && !matches!(s.kind, ShapeKind::Frame { .. })
                && hit_test_shape(page, s, world, tol)
            {
                return Some((s.id.clone(), [0.5, 0.5]));
            }
        }
        for s in &sorted {
            if is_eligible(s)
                && matches!(s.kind, ShapeKind::Frame { .. })
                && hit_test_shape(page, s, world, tol)
            {
                return Some((s.id.clone(), [0.5, 0.5]));
            }
        }
        None
    }

    fn hit_test_arrow_handles(
        &self,
        vp: ViewportTransform,
        pos: Pos2,
    ) -> Option<(String, ArrowHandle)> {
        if self.selected_ids.len() != 1 {
            return None;
        }
        let sid = self.selected_ids.iter().next()?;
        let page = self.doc.active_page()?;
        let shape = page.shape(sid)?;
        if shape.is_locked {
            return None;
        }
        let ShapeKind::Arrow {
            start,
            end,
            bend,
            routing,
            ..
        } = &shape.kind
        else {
            return None;
        };
        let origin = shape_world_origin(page, shape);
        let p_start = vp.world_to_screen([origin[0] + start[0], origin[1] + start[1]]);
        let p_end = vp.world_to_screen([origin[0] + end[0], origin[1] + end[1]]);
        let mid_local = if matches!(routing, ArrowRouting::Curved) && bend.abs() >= 0.5 {
            let ctrl = arrow_curve_control(*start, *end, *bend);
            eval_quad_bezier(*start, ctrl, *end, 0.5)
        } else {
            [(start[0] + end[0]) * 0.5, (start[1] + end[1]) * 0.5]
        };
        let p_mid = vp.world_to_screen([origin[0] + mid_local[0], origin[1] + mid_local[1]]);

        for (h, hp) in [
            (ArrowHandle::End, p_end),
            (ArrowHandle::Start, p_start),
            (ArrowHandle::Bend, p_mid),
        ] {
            if pos.distance(hp) <= 10.0 {
                return Some((sid.clone(), h));
            }
        }
        None
    }

    fn hit_test_selection_handles(
        &self,
        vp: ViewportTransform,
        pos: Pos2,
    ) -> Option<ResizeHandleHit> {
        if self.selected_ids.is_empty() {
            return None;
        }
        let page = self.doc.active_page()?;
        if self.selected_ids.len() == 1 {
            if let Some(sid) = self.selected_ids.iter().next() {
                if let Some(s) = page.shape(sid) {
                    if matches!(s.kind, ShapeKind::Arrow { .. }) {
                        return None;
                    }
                }
            }
        }
        let mut combined: Option<Aabb> = None;
        let mut shapes_info = Vec::new();
        for sid in &self.selected_ids {
            if let Some(s) = page.shape(sid) {
                let b = shape_world_bounds(page, s);
                combined = Some(match combined {
                    Some(acc) => acc.union(b),
                    None => b,
                });
                if !s.is_locked {
                    let origin = shape_world_origin(page, s);
                    shapes_info.push((sid.clone(), s.clone(), origin));
                }
            }
        }
        if shapes_info.is_empty() {
            return None;
        }
        let bounds = combined?;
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
            if pos.distance(hp) <= 9.0 {
                return Some((h, bounds, shapes_info));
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
        if shape.is_locked || matches!(shape.kind, ShapeKind::Arrow { .. }) {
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

fn snap_point_45_deg(origin: [f32; 2], pt: [f32; 2]) -> [f32; 2] {
    let dx = pt[0] - origin[0];
    let dy = pt[1] - origin[1];
    let len = dx.hypot(dy);
    if len < 1e-3 {
        return pt;
    }
    let step = std::f32::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / step).round() * step;
    [origin[0] + angle.cos() * len, origin[1] + angle.sin() * len]
}

fn compute_resized_bounds(
    initial: Aabb,
    handle: ResizeHandle,
    world: [f32; 2],
    keep_aspect: bool,
) -> Aabb {
    let mut b = initial;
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
    if keep_aspect
        && matches!(
            handle,
            ResizeHandle::TopLeft
                | ResizeHandle::TopRight
                | ResizeHandle::BottomRight
                | ResizeHandle::BottomLeft
        )
    {
        let aspect = (initial.width() / initial.height().max(1.0)).max(0.05);
        let cur_w = b.width();
        let cur_h = b.height();
        let (target_w, target_h) = if cur_w / cur_h.max(1.0) > aspect {
            (cur_w, (cur_w / aspect).max(16.0))
        } else {
            ((cur_h * aspect).max(16.0), cur_h)
        };
        match handle {
            ResizeHandle::TopLeft => {
                b.min_x = initial.max_x - target_w;
                b.min_y = initial.max_y - target_h;
            }
            ResizeHandle::TopRight => {
                b.max_x = initial.min_x + target_w;
                b.min_y = initial.max_y - target_h;
            }
            ResizeHandle::BottomRight => {
                b.max_x = initial.min_x + target_w;
                b.max_y = initial.min_y + target_h;
            }
            ResizeHandle::BottomLeft => {
                b.min_x = initial.max_x - target_w;
                b.max_y = initial.min_y + target_h;
            }
            _ => {}
        }
    }
    b
}

fn apply_resize_to_shapes(
    page: &mut crate::model::Page,
    initial_bounds: Aabb,
    new_bounds: Aabb,
    initial_shapes: &[(String, Shape, [f32; 2])],
) {
    let sx = new_bounds.width() / initial_bounds.width().max(1.0);
    let sy = new_bounds.height() / initial_bounds.height().max(1.0);
    for (sid, init_s, init_origin) in initial_shapes {
        let parent_origin = init_s
            .parent_id
            .as_deref()
            .and_then(|pid| page.shape(pid))
            .map(|p| shape_world_origin(page, p))
            .unwrap_or([0.0, 0.0]);
        let new_wx = new_bounds.min_x + (init_origin[0] - initial_bounds.min_x) * sx;
        let new_wy = new_bounds.min_y + (init_origin[1] - initial_bounds.min_y) * sy;
        let Some(s) = page.shape_mut(sid) else {
            continue;
        };
        s.x = new_wx - parent_origin[0];
        s.y = new_wy - parent_origin[1];
        match (&init_s.kind, &mut s.kind) {
            (ShapeKind::Geo { w: iw, h: ih, .. }, ShapeKind::Geo { w, h, .. })
            | (ShapeKind::Note { w: iw, h: ih, .. }, ShapeKind::Note { w, h, .. })
            | (ShapeKind::Frame { w: iw, h: ih, .. }, ShapeKind::Frame { w, h, .. })
            | (ShapeKind::Image { w: iw, h: ih, .. }, ShapeKind::Image { w, h, .. }) => {
                *w = (*iw * sx).max(8.0);
                *h = (*ih * sy).max(8.0);
            }
            (ShapeKind::Text { w: iw, .. }, ShapeKind::Text { w, auto_size, .. }) => {
                *w = (*iw * sx).max(24.0);
                *auto_size = false;
            }
            (
                ShapeKind::Arrow {
                    start: is,
                    end: ie,
                    bend: ib,
                    ..
                },
                ShapeKind::Arrow {
                    start, end, bend, ..
                },
            ) => {
                *start = [is[0] * sx, is[1] * sy];
                *end = [ie[0] * sx, ie[1] * sy];
                *bend = *ib * ((sx + sy) * 0.5);
            }
            (ShapeKind::Line { points: ip }, ShapeKind::Line { points }) => {
                *points = ip.iter().map(|p| [p[0] * sx, p[1] * sy]).collect();
            }
            (ShapeKind::Draw { points: ip, .. }, ShapeKind::Draw { points, .. }) => {
                *points = ip
                    .iter()
                    .map(|p| DrawPoint {
                        x: p.x * sx,
                        y: p.y * sy,
                        p: p.p,
                    })
                    .collect();
            }
            _ => {}
        }
    }
}

fn apply_arrow_handle_drag(
    page: &mut crate::model::Page,
    arrow_id: &str,
    handle: ArrowHandle,
    world: [f32; 2],
    shift: bool,
    bind_target: Option<(String, [f32; 2])>,
) {
    let Some(origin) = page.shape(arrow_id).map(|s| shape_world_origin(page, s)) else {
        return;
    };

    match handle {
        ArrowHandle::Bend => {
            if let Some(s) = page.shape_mut(arrow_id) {
                if let ShapeKind::Arrow {
                    start,
                    end,
                    bend,
                    routing,
                    ..
                } = &mut s.kind
                {
                    let p0 = [origin[0] + start[0], origin[1] + start[1]];
                    let p1 = [origin[0] + end[0], origin[1] + end[1]];
                    let mx = (p0[0] + p1[0]) * 0.5;
                    let my = (p0[1] + p1[1]) * 0.5;
                    let dx = p1[0] - p0[0];
                    let dy = p1[1] - p0[1];
                    let len = dx.hypot(dy).max(1.0);
                    let nx = -dy / len;
                    let ny = dx / len;
                    let proj = (world[0] - mx) * nx + (world[1] - my) * ny;
                    let raw_bend = 2.0 * proj;
                    if raw_bend.abs() < 12.0 {
                        *bend = 0.0;
                        *routing = ArrowRouting::Straight;
                    } else {
                        *bend = raw_bend;
                        *routing = ArrowRouting::Curved;
                    }
                }
            }
        }
        ArrowHandle::Start | ArrowHandle::End => {
            let terminal = if handle == ArrowHandle::Start {
                ArrowTerminal::Start
            } else {
                ArrowTerminal::End
            };
            page.bindings
                .retain(|b| !(b.arrow_id == arrow_id && b.terminal == terminal));

            if let Some(s) = page.shape_mut(arrow_id) {
                if let ShapeKind::Arrow { start, end, .. } = &mut s.kind {
                    if handle == ArrowHandle::Start {
                        let fixed_end = [origin[0] + end[0], origin[1] + end[1]];
                        let target = if shift {
                            snap_point_45_deg(fixed_end, world)
                        } else {
                            world
                        };
                        *start = [target[0] - origin[0], target[1] - origin[1]];
                    } else {
                        let fixed_start = [origin[0] + start[0], origin[1] + start[1]];
                        let target = if shift {
                            snap_point_45_deg(fixed_start, world)
                        } else {
                            world
                        };
                        *end = [target[0] - origin[0], target[1] - origin[1]];
                    }
                }
            }

            if let Some((tid, anchor)) = bind_target {
                page.bindings.push(Binding {
                    id: new_id("bind"),
                    arrow_id: arrow_id.to_string(),
                    target_id: tid,
                    terminal,
                    normalized_anchor: anchor,
                    is_exact: false,
                });
            }
        }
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
