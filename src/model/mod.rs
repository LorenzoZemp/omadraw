use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

pub mod geometry;
pub mod sketch;

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Generates a short, collision-resistant local identifier with the given prefix.
pub fn new_id(prefix: &str) -> String {
    let n = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    format!("{prefix}_{:x}_{n:x}", nanos & 0xffff_ffff)
}

/// Top-level omadraw document containing pages, content-addressed assets, and comment threads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub version: u32,
    pub id: String,
    pub name: String,
    pub pages: Vec<Page>,
    pub active_page_id: String,
    #[serde(default)]
    pub assets: BTreeMap<String, Asset>,
    #[serde(default)]
    pub comments: Vec<CommentThread>,
}

impl Default for Document {
    fn default() -> Self {
        Self::new("Untitled")
    }
}

impl Document {
    /// Creates a new document with one empty page (`Page 1`).
    pub fn new(name: impl Into<String>) -> Self {
        let page = Page::new(new_id("page"), "Page 1");
        let active_page_id = page.id.clone();
        Self {
            version: 1,
            id: new_id("doc"),
            name: name.into(),
            pages: vec![page],
            active_page_id,
            assets: BTreeMap::new(),
            comments: Vec::new(),
        }
    }

    pub fn active_page(&self) -> Option<&Page> {
        self.pages
            .iter()
            .find(|p| p.id == self.active_page_id)
            .or_else(|| self.pages.first())
    }

    pub fn active_page_mut(&mut self) -> Option<&mut Page> {
        let id = self.active_page_id.clone();
        if let Some(idx) = self.pages.iter().position(|p| p.id == id) {
            self.pages.get_mut(idx)
        } else {
            self.pages.first_mut()
        }
    }

    pub fn page(&self, page_id: &str) -> Option<&Page> {
        self.pages.iter().find(|p| p.id == page_id)
    }

    pub fn page_mut(&mut self, page_id: &str) -> Option<&mut Page> {
        self.pages.iter_mut().find(|p| p.id == page_id)
    }

    /// Computes a deterministic SHA-256 fingerprint of document content for dirty tracking.
    /// Excludes transient camera pan/zoom unless desired? Wait: camera is part of Page,
    /// wait — panning/zooming shouldn't mark a saved document dirty! So fingerprint hashes
    /// document name, active_page_id, page ids/names/shapes/bindings, comments, and asset hashes.
    pub fn content_fingerprint(&self) -> [u8; 32] {
        #[derive(Serialize)]
        struct PageContent<'a> {
            id: &'a str,
            name: &'a str,
            shapes: &'a [Shape],
            bindings: &'a [Binding],
        }
        #[derive(Serialize)]
        struct AssetMeta<'a> {
            id: &'a str,
            mime: &'a str,
            width: u32,
            height: u32,
            bytes_sha256: [u8; 32],
        }
        #[derive(Serialize)]
        struct Canonical<'a> {
            version: u32,
            name: &'a str,
            pages: Vec<PageContent<'a>>,
            comments: &'a [CommentThread],
            assets: Vec<AssetMeta<'a>>,
        }

        let pages = self
            .pages
            .iter()
            .map(|p| PageContent {
                id: &p.id,
                name: &p.name,
                shapes: &p.shapes,
                bindings: &p.bindings,
            })
            .collect();

        let assets = self
            .assets
            .values()
            .map(|a| {
                let mut h = Sha256::new();
                h.update(&a.bytes);
                let digest: [u8; 32] = h.finalize().into();
                AssetMeta {
                    id: &a.id,
                    mime: &a.mime,
                    width: a.width,
                    height: a.height,
                    bytes_sha256: digest,
                }
            })
            .collect();

        let canonical = Canonical {
            version: self.version,
            name: &self.name,
            pages,
            comments: &self.comments,
            assets,
        };

        let json = serde_json::to_vec(&canonical).unwrap_or_default();
        let mut hasher = Sha256::new();
        hasher.update(json);
        hasher.finalize().into()
    }
}

/// A single canvas page with shapes, arrow bindings, and camera viewport.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub shapes: Vec<Shape>,
    #[serde(default)]
    pub bindings: Vec<Binding>,
    #[serde(default)]
    pub camera: Camera,
}

impl Page {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            shapes: Vec::new(),
            bindings: Vec::new(),
            camera: Camera::default(),
        }
    }

    pub fn shape(&self, id: &str) -> Option<&Shape> {
        self.shapes.iter().find(|s| s.id == id)
    }

    pub fn shape_mut(&mut self, id: &str) -> Option<&mut Shape> {
        self.shapes.iter_mut().find(|s| s.id == id)
    }

    pub fn next_z_index(&self) -> i64 {
        self.shapes.iter().map(|s| s.z_index).max().unwrap_or(0) + 1
    }

    pub fn sorted_shapes(&self) -> Vec<&Shape> {
        let mut list: Vec<&Shape> = self.shapes.iter().collect();
        list.sort_by_key(|s| s.z_index);
        list
    }
}

/// Canvas camera state in world coordinates (`x`, `y` at viewport center or top-left offset) and `zoom`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub x: f32,
    pub y: f32,
    pub zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
        }
    }
}

/// A single drawable element on a page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    pub id: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    pub x: f32,
    pub y: f32,
    #[serde(default)]
    pub rotation: f32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default)]
    pub is_locked: bool,
    #[serde(default)]
    pub z_index: i64,
    #[serde(default)]
    pub style: ShapeStyle,
    #[serde(default)]
    pub meta: BTreeMap<String, serde_json::Value>,
    pub kind: ShapeKind,
}

fn default_opacity() -> f32 {
    1.0
}

impl Shape {
    pub fn new(id: impl Into<String>, x: f32, y: f32, kind: ShapeKind) -> Self {
        Self {
            id: id.into(),
            parent_id: None,
            x,
            y,
            rotation: 0.0,
            opacity: 1.0,
            is_locked: false,
            z_index: 1,
            style: ShapeStyle::default(),
            meta: BTreeMap::new(),
            kind,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ShapeKind {
    Geo {
        geo: GeoKind,
        w: f32,
        h: f32,
        #[serde(default)]
        text: String,
        #[serde(default)]
        align: TextAlign,
        #[serde(default)]
        vertical_align: VerticalAlign,
    },
    Draw {
        points: Vec<DrawPoint>,
        #[serde(default)]
        is_closed: bool,
        #[serde(default = "default_true")]
        is_complete: bool,
    },
    Arrow {
        start: [f32; 2],
        end: [f32; 2],
        #[serde(default)]
        bend: f32,
        #[serde(default)]
        routing: ArrowRouting,
        #[serde(default)]
        arrowhead_start: Arrowhead,
        #[serde(default = "default_arrowhead")]
        arrowhead_end: Arrowhead,
        #[serde(default)]
        text: String,
    },
    Line {
        points: Vec<[f32; 2]>,
    },
    Text {
        text: String,
        w: f32,
        #[serde(default = "default_true")]
        auto_size: bool,
        #[serde(default)]
        align: TextAlign,
    },
    Note {
        #[serde(default)]
        text: String,
        #[serde(default = "default_note_size")]
        w: f32,
        #[serde(default = "default_note_size")]
        h: f32,
    },
    Frame {
        name: String,
        w: f32,
        h: f32,
    },
    Image {
        asset_id: String,
        w: f32,
        h: f32,
        #[serde(default)]
        alt: String,
    },
    Group,
}

fn default_true() -> bool {
    true
}

fn default_arrowhead() -> Arrowhead {
    Arrowhead::Arrow
}

fn default_note_size() -> f32 {
    200.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeoKind {
    #[default]
    Rectangle,
    Ellipse,
    Diamond,
    Triangle,
    Pill,
    Cloud,
    Star,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DrawPoint {
    pub x: f32,
    pub y: f32,
    #[serde(default = "default_pressure")]
    pub p: f32,
}

fn default_pressure() -> f32 {
    0.5
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowRouting {
    #[default]
    Straight,
    Curved,
    Elbow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arrowhead {
    #[default]
    None,
    Arrow,
    Triangle,
    Dot,
    Diamond,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    Start,
    #[default]
    Middle,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerticalAlign {
    Start,
    #[default]
    Middle,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct ShapeStyle {
    #[serde(default)]
    pub color: PaletteColor,
    #[serde(default)]
    pub fill: FillStyle,
    #[serde(default)]
    pub dash: DashStyle,
    #[serde(default)]
    pub size: StrokeSize,
    #[serde(default)]
    pub font: FontFamily,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaletteColor {
    #[default]
    Foreground,
    Accent,
    Red,
    Orange,
    Yellow,
    Green,
    Cyan,
    Blue,
    Magenta,
    Muted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FillStyle {
    #[default]
    None,
    Semi,
    Solid,
    Pattern,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DashStyle {
    #[default]
    Draw,
    Solid,
    Dashed,
    Dotted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokeSize {
    S,
    #[default]
    M,
    L,
    XL,
}

impl StrokeSize {
    pub fn px(self) -> f32 {
        match self {
            StrokeSize::S => 2.0,
            StrokeSize::M => 3.5,
            StrokeSize::L => 5.5,
            StrokeSize::XL => 9.0,
        }
    }

    pub fn font_px(self) -> f32 {
        match self {
            StrokeSize::S => 15.0,
            StrokeSize::M => 19.0,
            StrokeSize::L => 26.0,
            StrokeSize::XL => 36.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontFamily {
    #[default]
    Draw,
    Sans,
    Serif,
    Mono,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    pub id: String,
    pub arrow_id: String,
    pub target_id: String,
    pub terminal: ArrowTerminal,
    /// Normalized anchor within the target's local bounds ([0.5, 0.5] = center).
    #[serde(default = "default_anchor")]
    pub normalized_anchor: [f32; 2],
    #[serde(default)]
    pub is_exact: bool,
}

fn default_anchor() -> [f32; 2] {
    [0.5, 0.5]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowTerminal {
    Start,
    End,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub id: String,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    #[serde(default, with = "base64_bytes")]
    pub bytes: Vec<u8>,
}

mod base64_bytes {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let encoded = String::deserialize(d)?;
        STANDARD.decode(encoded).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommentThread {
    pub id: String,
    pub page_id: String,
    pub anchor: CommentAnchor,
    #[serde(default)]
    pub resolved: bool,
    #[serde(default)]
    pub messages: Vec<CommentMessage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CommentAnchor {
    Page { x: f32, y: f32 },
    Shape { shape_id: String, offset: [f32; 2] },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommentMessage {
    pub author: String,
    pub text: String,
    pub created_at: u64,
}

/// Content snapshot used by undo/redo without duplicating heavy binary image blobs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Snapshot {
    name: String,
    pages: Vec<Page>,
    active_page_id: String,
    comments: Vec<CommentThread>,
}

impl Snapshot {
    fn from_doc(doc: &Document) -> Self {
        Self {
            name: doc.name.clone(),
            pages: doc.pages.clone(),
            active_page_id: doc.active_page_id.clone(),
            comments: doc.comments.clone(),
        }
    }

    fn apply_to(&self, doc: &mut Document) {
        doc.name = self.name.clone();
        doc.pages = self.pages.clone();
        doc.active_page_id = self.active_page_id.clone();
        doc.comments = self.comments.clone();
    }
}

/// Undo/redo stack paired with content-based dirty tracking against the last saved state.
#[derive(Debug, Clone)]
pub struct History {
    undo_stack: Vec<Snapshot>,
    redo_stack: Vec<Snapshot>,
    saved_fingerprint: [u8; 32],
    max_entries: usize,
}

impl History {
    pub fn new(doc: &Document) -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            saved_fingerprint: doc.content_fingerprint(),
            max_entries: 200,
        }
    }

    /// Captures the pre-edit state before mutating `doc`. Clears redo history.
    pub fn record(&mut self, before_doc: &Document) {
        let snap = Snapshot::from_doc(before_doc);
        if self.undo_stack.last() == Some(&snap) {
            return;
        }
        self.undo_stack.push(snap);
        if self.undo_stack.len() > self.max_entries {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    /// Restores the previous snapshot, preserving the live camera.
    pub fn undo(&mut self, doc: &mut Document) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        let cameras: BTreeMap<String, Camera> =
            doc.pages.iter().map(|p| (p.id.clone(), p.camera)).collect();
        self.redo_stack.push(Snapshot::from_doc(doc));
        prev.apply_to(doc);
        for page in &mut doc.pages {
            if let Some(cam) = cameras.get(&page.id) {
                page.camera = *cam;
            }
        }
        true
    }

    /// Re-applies an undone snapshot, preserving the live camera.
    pub fn redo(&mut self, doc: &mut Document) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        let cameras: BTreeMap<String, Camera> =
            doc.pages.iter().map(|p| (p.id.clone(), p.camera)).collect();
        self.undo_stack.push(Snapshot::from_doc(doc));
        next.apply_to(doc);
        for page in &mut doc.pages {
            if let Some(cam) = cameras.get(&page.id) {
                page.camera = *cam;
            }
        }
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn mark_saved(&mut self, doc: &Document) {
        self.saved_fingerprint = doc.content_fingerprint();
    }

    pub fn is_dirty(&self, doc: &Document) -> bool {
        doc.content_fingerprint() != self.saved_fingerprint
    }
}
