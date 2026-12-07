use std::collections::{BTreeMap, BTreeSet, HashSet};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::agent::lint::{diff_lints, lint_page, LintDelta, LintIssue};
use crate::agent::mermaid::render_mermaid_into_page;
use crate::model::geometry::{
    align_shapes, distribute_shapes, group_shapes, recompute_bound_arrows, reorder_z,
    reparent_shapes, shape_world_bounds, shape_world_origin, stack_shapes, ungroup_shapes, AlignOp,
    Axis, ZOrderOp,
};
use crate::model::{
    new_id, ArrowRouting, ArrowTerminal, Arrowhead, Binding, CommentAnchor, CommentMessage,
    CommentThread, DashStyle, Document, FillStyle, FontFamily, History, Page, PaletteColor, Shape,
    ShapeKind, ShapeStyle, StrokeSize,
};
use crate::storage::add_image_asset;

/// Alignment direction for [`ArrangeAction::Align`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlignKind {
    Left,
    CenterX,
    Right,
    Top,
    CenterY,
    Bottom,
}

impl From<AlignKind> for AlignOp {
    fn from(value: AlignKind) -> Self {
        match value {
            AlignKind::Left => AlignOp::Left,
            AlignKind::CenterX => AlignOp::CenterX,
            AlignKind::Right => AlignOp::Right,
            AlignKind::Top => AlignOp::Top,
            AlignKind::CenterY => AlignOp::CenterY,
            AlignKind::Bottom => AlignOp::Bottom,
        }
    }
}

/// Axis for [`ArrangeAction::Distribute`] and [`ArrangeAction::Stack`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AxisKind {
    Horizontal,
    Vertical,
}

impl From<AxisKind> for Axis {
    fn from(value: AxisKind) -> Self {
        match value {
            AxisKind::Horizontal => Axis::Horizontal,
            AxisKind::Vertical => Axis::Vertical,
        }
    }
}

/// Z-order adjustment for [`ArrangeAction::ZOrder`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZOrderKind {
    Front,
    Back,
    Forward,
    Backward,
}

impl From<ZOrderKind> for ZOrderOp {
    fn from(value: ZOrderKind) -> Self {
        match value {
            ZOrderKind::Front => ZOrderOp::Front,
            ZOrderKind::Back => ZOrderOp::Back,
            ZOrderKind::Forward => ZOrderOp::Forward,
            ZOrderKind::Backward => ZOrderOp::Backward,
        }
    }
}

/// Layout, grouping, hierarchy, and z-order operations applied by [`AgentOp::Arrange`].
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ArrangeAction {
    Align {
        ids: Vec<String>,
        align: AlignKind,
    },
    Distribute {
        ids: Vec<String>,
        axis: AxisKind,
    },
    Stack {
        ids: Vec<String>,
        axis: AxisKind,
        gap: f32,
    },
    Group {
        ids: Vec<String>,
    },
    Ungroup {
        ids: Vec<String>,
    },
    Reparent {
        ids: Vec<String>,
        parent_id: Option<String>,
    },
    ZOrder {
        ids: Vec<String>,
        order: ZOrderKind,
    },
}

/// Structured mutation or viewport operation issued by an agent or CLI batch.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum AgentOp {
    AddShape {
        id: Option<String>,
        page_id: Option<String>,
        parent_id: Option<String>,
        x: f32,
        y: f32,
        rotation: Option<f32>,
        opacity: Option<f32>,
        is_locked: Option<bool>,
        style: Option<ShapeStyle>,
        meta: Option<BTreeMap<String, serde_json::Value>>,
        kind: ShapeKind,
    },
    UpdateShape {
        id: String,
        page_id: Option<String>,
        x: Option<f32>,
        y: Option<f32>,
        w: Option<f32>,
        h: Option<f32>,
        text: Option<String>,
        name: Option<String>,
        rotation: Option<f32>,
        opacity: Option<f32>,
        is_locked: Option<bool>,
        style: Option<ShapeStyle>,
        color: Option<PaletteColor>,
        fill: Option<FillStyle>,
        dash: Option<DashStyle>,
        size: Option<StrokeSize>,
        font: Option<FontFamily>,
        meta: Option<BTreeMap<String, serde_json::Value>>,
    },
    DeleteShapes {
        ids: Vec<String>,
        page_id: Option<String>,
    },
    Connect {
        id: Option<String>,
        page_id: Option<String>,
        from: String,
        to: String,
        label: Option<String>,
        routing: Option<ArrowRouting>,
        arrowhead_start: Option<Arrowhead>,
        arrowhead_end: Option<Arrowhead>,
        style: Option<ShapeStyle>,
        bend: Option<f32>,
    },
    AddImage {
        id: Option<String>,
        page_id: Option<String>,
        path: Option<String>,
        bytes_base64: Option<String>,
        x: f32,
        y: f32,
        w: Option<f32>,
        h: Option<f32>,
        alt: Option<String>,
    },
    Arrange {
        page_id: Option<String>,
        action: ArrangeAction,
    },
    Mermaid {
        page_id: Option<String>,
        source: String,
        position: Option<[f32; 2]>,
    },
    AddComment {
        id: Option<String>,
        page_id: Option<String>,
        anchor: CommentAnchor,
        author: Option<String>,
        text: String,
    },
    ReplyComment {
        id: String,
        author: Option<String>,
        text: String,
    },
    ResolveComment {
        id: String,
        resolved: bool,
    },
    AddPage {
        id: Option<String>,
        name: String,
        switch: Option<bool>,
    },
    RenamePage {
        id: String,
        name: String,
    },
    DeletePage {
        id: String,
    },
    SwitchPage {
        id: String,
    },
    ClearPage {
        page_id: Option<String>,
    },
    ZoomToFit,
}

/// Summary returned after atomically applying one or more [`AgentOp`] items.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BatchResult {
    pub created_ids: Vec<String>,
    pub updated_ids: Vec<String>,
    pub deleted_ids: Vec<String>,
    pub active_page_id: String,
    pub lints: LintDelta,
    pub zoom_to_fit_requested: bool,
}

/// Applies a single [`AgentOp`] atomically and records one undo entry on success.
pub fn apply_op(
    doc: &mut Document,
    history: &mut History,
    op: AgentOp,
) -> Result<BatchResult, String> {
    apply_batch(doc, history, vec![op])
}

/// Applies a sequence of [`AgentOp`] items atomically.
///
/// Later ops can reference IDs created by earlier ops in the same batch. If any op fails,
/// `doc` is rolled back to its pre-batch state and `history` is not modified.
pub fn apply_batch(
    doc: &mut Document,
    history: &mut History,
    ops: Vec<AgentOp>,
) -> Result<BatchResult, String> {
    let before_doc = doc.clone();
    let mut affected_page_ids: BTreeSet<String> = BTreeSet::new();
    if let Some(active) = before_doc.active_page() {
        affected_page_ids.insert(active.id.clone());
    }

    let mut result = BatchResult {
        active_page_id: doc.active_page_id.clone(),
        ..Default::default()
    };

    for op in ops {
        if let Err(err) = apply_single_op(doc, op, &mut result, &mut affected_page_ids) {
            *doc = before_doc;
            return Err(err);
        }
    }

    for page in &mut doc.pages {
        recompute_bound_arrows(page);
    }

    if let Some(active) = doc.active_page() {
        affected_page_ids.insert(active.id.clone());
        result.active_page_id = active.id.clone();
    } else {
        result.active_page_id = doc.active_page_id.clone();
    }

    if *doc != before_doc {
        history.record(&before_doc);
    }

    let before_lints = collect_lints(&before_doc, &affected_page_ids);
    let after_lints = collect_lints(doc, &affected_page_ids);
    result.lints = diff_lints(&before_lints, &after_lints);

    Ok(result)
}

fn collect_lints(doc: &Document, page_ids: &BTreeSet<String>) -> Vec<LintIssue> {
    let mut issues = Vec::new();
    for pid in page_ids {
        if let Some(page) = doc.page(pid) {
            issues.extend(lint_page(page));
        }
    }
    issues
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn push_unique(list: &mut Vec<String>, id: String) {
    if !list.iter().any(|existing| existing == &id) {
        list.push(id);
    }
}

fn resolve_page_id(doc: &Document, page_id: Option<&str>) -> Result<String, String> {
    if let Some(pid) = page_id {
        if doc.page(pid).is_some() {
            Ok(pid.to_string())
        } else {
            Err(format!("Page '{pid}' not found"))
        }
    } else {
        doc.active_page()
            .map(|p| p.id.clone())
            .ok_or_else(|| "Document has no active page".to_string())
    }
}

fn resolve_id_with_prefix(explicit: Option<String>, prefix: &str) -> Result<String, String> {
    match explicit {
        Some(id) => {
            if id.trim().is_empty() {
                Err(format!("{prefix} id cannot be empty"))
            } else {
                Ok(id)
            }
        }
        None => Ok(new_id(prefix)),
    }
}

fn validate_finite(val: f32, label: &str) -> Result<(), String> {
    if !val.is_finite() {
        return Err(format!("{label} must be a finite number"));
    }
    Ok(())
}

fn validate_non_negative(val: f32, label: &str) -> Result<(), String> {
    validate_finite(val, label)?;
    if val < 0.0 {
        return Err(format!("{label} must be non-negative"));
    }
    Ok(())
}

fn ensure_shapes_exist(page: &Page, ids: &[String]) -> Result<(), String> {
    for id in ids {
        if page.shape(id).is_none() {
            return Err(format!("Shape '{id}' not found on page '{}'", page.id));
        }
    }
    Ok(())
}

fn is_descendant(page: &Page, candidate: &str, ancestor: &str) -> bool {
    let mut cur = page.shape(candidate).and_then(|s| s.parent_id.as_deref());
    let mut guard = 0;
    while let Some(pid) = cur {
        if pid == ancestor {
            return true;
        }
        guard += 1;
        if guard > 64 {
            break;
        }
        cur = page.shape(pid).and_then(|s| s.parent_id.as_deref());
    }
    false
}

fn decode_image_input(path: Option<&str>, bytes_base64: Option<&str>) -> Result<Vec<u8>, String> {
    if let Some(b64) = bytes_base64 {
        let trimmed = b64.trim();
        let payload = if let Some((_, rest)) = trimmed.split_once(";base64,") {
            rest
        } else {
            trimmed
        };
        let cleaned: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
        return STANDARD
            .decode(cleaned)
            .map_err(|e| format!("Failed to decode base64 image data: {e}"));
    }
    if let Some(p) = path {
        return std::fs::read(p).map_err(|e| format!("Failed to read image file '{p}': {e}"));
    }
    Err("AddImage requires either 'path' or 'bytes_base64'".to_string())
}

fn compute_image_dimensions(
    nat_w: u32,
    nat_h: u32,
    req_w: Option<f32>,
    req_h: Option<f32>,
) -> Result<(f32, f32), String> {
    if let Some(w) = req_w {
        validate_finite(w, "image width")?;
        if w <= 0.0 {
            return Err("image width must be positive".to_string());
        }
    }
    if let Some(h) = req_h {
        validate_finite(h, "image height")?;
        if h <= 0.0 {
            return Err("image height must be positive".to_string());
        }
    }

    let nw = (nat_w as f32).max(1.0);
    let nh = (nat_h as f32).max(1.0);
    let mut def_w = nw;
    let mut def_h = nh;
    let max_edge = def_w.max(def_h);
    if max_edge > 520.0 {
        let scale = 520.0 / max_edge;
        def_w *= scale;
        def_h *= scale;
    }

    match (req_w, req_h) {
        (Some(w), Some(h)) => Ok((w, h)),
        (Some(w), None) => Ok((w, w * (nh / nw))),
        (None, Some(h)) => Ok((h * (nw / nh), h)),
        (None, None) => Ok((def_w, def_h)),
    }
}

fn apply_single_op(
    doc: &mut Document,
    op: AgentOp,
    result: &mut BatchResult,
    affected_page_ids: &mut BTreeSet<String>,
) -> Result<(), String> {
    match op {
        AgentOp::AddShape {
            id,
            page_id,
            parent_id,
            x,
            y,
            rotation,
            opacity,
            is_locked,
            style,
            meta,
            kind,
        } => {
            validate_finite(x, "x")?;
            validate_finite(y, "y")?;
            if let Some(r) = rotation {
                validate_finite(r, "rotation")?;
            }
            if let Some(o) = opacity {
                validate_finite(o, "opacity")?;
            }

            let target_page_id = resolve_page_id(doc, page_id.as_deref())?;
            affected_page_ids.insert(target_page_id.clone());
            let shape_id = resolve_id_with_prefix(id, "shape")?;

            let page = doc
                .page_mut(&target_page_id)
                .ok_or_else(|| format!("Page '{target_page_id}' not found"))?;
            if page.shape(&shape_id).is_some() {
                return Err(format!(
                    "Shape '{shape_id}' already exists on page '{target_page_id}'"
                ));
            }
            if let Some(ref pid) = parent_id {
                if pid == &shape_id {
                    return Err("Shape cannot be its own parent".to_string());
                }
                if page.shape(pid).is_none() {
                    return Err(format!(
                        "Parent shape '{pid}' not found on page '{target_page_id}'"
                    ));
                }
            }

            let mut shape = Shape::new(shape_id.clone(), x, y, kind);
            shape.parent_id = parent_id;
            if let Some(r) = rotation {
                shape.rotation = r;
            }
            if let Some(o) = opacity {
                shape.opacity = o.clamp(0.0, 1.0);
            }
            if let Some(locked) = is_locked {
                shape.is_locked = locked;
            }
            if let Some(st) = style {
                shape.style = st;
            }
            if let Some(m) = meta {
                shape.meta = m;
            }
            shape.z_index = page.next_z_index();
            page.shapes.push(shape);
            push_unique(&mut result.created_ids, shape_id);
        }

        AgentOp::UpdateShape {
            id,
            page_id,
            x,
            y,
            w,
            h,
            text,
            name,
            rotation,
            opacity,
            is_locked,
            style,
            color,
            fill,
            dash,
            size,
            font,
            meta,
        } => {
            if let Some(nx) = x {
                validate_finite(nx, "x")?;
            }
            if let Some(ny) = y {
                validate_finite(ny, "y")?;
            }
            if let Some(nw) = w {
                validate_non_negative(nw, "w")?;
            }
            if let Some(nh) = h {
                validate_non_negative(nh, "h")?;
            }
            if let Some(rot) = rotation {
                validate_finite(rot, "rotation")?;
            }
            if let Some(op) = opacity {
                validate_finite(op, "opacity")?;
            }

            let target_page_id = resolve_page_id(doc, page_id.as_deref())?;
            affected_page_ids.insert(target_page_id.clone());
            let page = doc
                .page_mut(&target_page_id)
                .ok_or_else(|| format!("Page '{target_page_id}' not found"))?;
            let shape = page
                .shape_mut(&id)
                .ok_or_else(|| format!("Shape '{id}' not found on page '{target_page_id}'"))?;

            if let Some(nx) = x {
                shape.x = nx;
            }
            if let Some(ny) = y {
                shape.y = ny;
            }
            if let Some(rot) = rotation {
                shape.rotation = rot;
            }
            if let Some(op) = opacity {
                shape.opacity = op.clamp(0.0, 1.0);
            }
            if let Some(locked) = is_locked {
                shape.is_locked = locked;
            }
            if let Some(st) = style {
                shape.style = st;
            }
            if let Some(c) = color {
                shape.style.color = c;
            }
            if let Some(f) = fill {
                shape.style.fill = f;
            }
            if let Some(d) = dash {
                shape.style.dash = d;
            }
            if let Some(sz) = size {
                shape.style.size = sz;
            }
            if let Some(ft) = font {
                shape.style.font = ft;
            }
            if let Some(m) = meta {
                for (k, v) in m {
                    shape.meta.insert(k, v);
                }
            }

            match &mut shape.kind {
                ShapeKind::Geo {
                    w: gw,
                    h: gh,
                    text: gt,
                    ..
                } => {
                    if let Some(nw) = w {
                        *gw = nw;
                    }
                    if let Some(nh) = h {
                        *gh = nh;
                    }
                    if let Some(ref t) = text {
                        *gt = t.clone();
                    }
                }
                ShapeKind::Note {
                    w: nw_ref,
                    h: nh_ref,
                    text: nt,
                } => {
                    if let Some(nw) = w {
                        *nw_ref = nw;
                    }
                    if let Some(nh) = h {
                        *nh_ref = nh;
                    }
                    if let Some(ref t) = text {
                        *nt = t.clone();
                    }
                }
                ShapeKind::Frame {
                    name: fn_ref,
                    w: fw,
                    h: fh,
                } => {
                    if let Some(nw) = w {
                        *fw = nw;
                    }
                    if let Some(nh) = h {
                        *fh = nh;
                    }
                    if let Some(ref n) = name {
                        *fn_ref = n.clone();
                    }
                }
                ShapeKind::Image {
                    w: iw, h: ih, alt, ..
                } => {
                    if let Some(nw) = w {
                        *iw = nw;
                    }
                    if let Some(nh) = h {
                        *ih = nh;
                    }
                    if let Some(ref t) = text {
                        *alt = t.clone();
                    }
                }
                ShapeKind::Text {
                    text: tt,
                    w: tw,
                    auto_size,
                    ..
                } => {
                    if let Some(nw) = w {
                        *tw = nw;
                        *auto_size = false;
                    }
                    if let Some(ref t) = text {
                        *tt = t.clone();
                    }
                }
                ShapeKind::Arrow { text: at, .. } => {
                    if let Some(ref t) = text {
                        *at = t.clone();
                    }
                }
                ShapeKind::Draw { .. } | ShapeKind::Line { .. } | ShapeKind::Group => {}
            }

            push_unique(&mut result.updated_ids, id);
        }

        AgentOp::DeleteShapes { ids, page_id } => {
            let target_page_id = resolve_page_id(doc, page_id.as_deref())?;
            affected_page_ids.insert(target_page_id.clone());
            let page = doc
                .page_mut(&target_page_id)
                .ok_or_else(|| format!("Page '{target_page_id}' not found"))?;
            ensure_shapes_exist(page, &ids)?;

            let del_set: HashSet<String> = ids.iter().cloned().collect();
            let orphan_worlds: Vec<(String, [f32; 2])> = page
                .shapes
                .iter()
                .filter(|s| {
                    !del_set.contains(&s.id)
                        && s.parent_id
                            .as_ref()
                            .is_some_and(|pid| del_set.contains(pid))
                })
                .map(|s| (s.id.clone(), shape_world_origin(page, s)))
                .collect();

            page.shapes.retain(|s| !del_set.contains(&s.id));
            for (oid, world) in orphan_worlds {
                if let Some(s) = page.shape_mut(&oid) {
                    s.parent_id = None;
                    s.x = world[0];
                    s.y = world[1];
                }
            }

            let remaining: HashSet<String> = page.shapes.iter().map(|s| s.id.clone()).collect();
            page.bindings
                .retain(|b| remaining.contains(&b.arrow_id) && remaining.contains(&b.target_id));
            recompute_bound_arrows(page);

            for id in ids {
                push_unique(&mut result.deleted_ids, id);
            }
        }

        AgentOp::Connect {
            id,
            page_id,
            from,
            to,
            label,
            routing,
            arrowhead_start,
            arrowhead_end,
            style,
            bend,
        } => {
            if let Some(b) = bend {
                validate_finite(b, "bend")?;
            }
            let target_page_id = resolve_page_id(doc, page_id.as_deref())?;
            affected_page_ids.insert(target_page_id.clone());
            let arrow_id = resolve_id_with_prefix(id, "arrow")?;

            let page = doc
                .page_mut(&target_page_id)
                .ok_or_else(|| format!("Page '{target_page_id}' not found"))?;
            if page.shape(&arrow_id).is_some() {
                return Err(format!(
                    "Shape '{arrow_id}' already exists on page '{target_page_id}'"
                ));
            }
            let from_center = page
                .shape(&from)
                .map(|s| shape_world_bounds(page, s).center())
                .ok_or_else(|| {
                    format!("Source shape '{from}' not found on page '{target_page_id}'")
                })?;
            let to_center = page
                .shape(&to)
                .map(|s| shape_world_bounds(page, s).center())
                .ok_or_else(|| {
                    format!("Target shape '{to}' not found on page '{target_page_id}'")
                })?;

            let mut arrow = Shape::new(
                arrow_id.clone(),
                from_center[0],
                from_center[1],
                ShapeKind::Arrow {
                    start: [0.0, 0.0],
                    end: [to_center[0] - from_center[0], to_center[1] - from_center[1]],
                    bend: bend.unwrap_or(0.0),
                    routing: routing.unwrap_or(ArrowRouting::Straight),
                    arrowhead_start: arrowhead_start.unwrap_or(Arrowhead::None),
                    arrowhead_end: arrowhead_end.unwrap_or(Arrowhead::Arrow),
                    text: label.unwrap_or_default(),
                },
            );
            if let Some(st) = style {
                arrow.style = st;
            }
            arrow.z_index = page.next_z_index();
            page.shapes.push(arrow);

            page.bindings.push(Binding {
                id: new_id("bind"),
                arrow_id: arrow_id.clone(),
                target_id: from,
                terminal: ArrowTerminal::Start,
                normalized_anchor: [0.5, 0.5],
                is_exact: false,
            });
            page.bindings.push(Binding {
                id: new_id("bind"),
                arrow_id: arrow_id.clone(),
                target_id: to,
                terminal: ArrowTerminal::End,
                normalized_anchor: [0.5, 0.5],
                is_exact: false,
            });
            recompute_bound_arrows(page);
            push_unique(&mut result.created_ids, arrow_id);
        }

        AgentOp::AddImage {
            id,
            page_id,
            path,
            bytes_base64,
            x,
            y,
            w,
            h,
            alt,
        } => {
            validate_finite(x, "x")?;
            validate_finite(y, "y")?;
            let target_page_id = resolve_page_id(doc, page_id.as_deref())?;
            affected_page_ids.insert(target_page_id.clone());
            let shape_id = resolve_id_with_prefix(id, "img")?;

            if doc
                .page(&target_page_id)
                .is_some_and(|p| p.shape(&shape_id).is_some())
            {
                return Err(format!(
                    "Shape '{shape_id}' already exists on page '{target_page_id}'"
                ));
            }

            let raw_bytes = decode_image_input(path.as_deref(), bytes_base64.as_deref())?;
            let (asset_id, nat_w, nat_h) = add_image_asset(doc, raw_bytes)?;
            let (disp_w, disp_h) = compute_image_dimensions(nat_w, nat_h, w, h)?;

            let page = doc
                .page_mut(&target_page_id)
                .ok_or_else(|| format!("Page '{target_page_id}' not found"))?;
            let mut shape = Shape::new(
                shape_id.clone(),
                x,
                y,
                ShapeKind::Image {
                    asset_id,
                    w: disp_w,
                    h: disp_h,
                    alt: alt.unwrap_or_default(),
                },
            );
            shape.z_index = page.next_z_index();
            page.shapes.push(shape);
            push_unique(&mut result.created_ids, shape_id);
        }

        AgentOp::Arrange { page_id, action } => {
            let target_page_id = resolve_page_id(doc, page_id.as_deref())?;
            affected_page_ids.insert(target_page_id.clone());
            let page = doc
                .page_mut(&target_page_id)
                .ok_or_else(|| format!("Page '{target_page_id}' not found"))?;

            match action {
                ArrangeAction::Align { ids, align } => {
                    ensure_shapes_exist(page, &ids)?;
                    if align_shapes(page, &ids, align.into()) {
                        for id in ids {
                            push_unique(&mut result.updated_ids, id);
                        }
                    }
                }
                ArrangeAction::Distribute { ids, axis } => {
                    ensure_shapes_exist(page, &ids)?;
                    if distribute_shapes(page, &ids, axis.into()) {
                        for id in ids {
                            push_unique(&mut result.updated_ids, id);
                        }
                    }
                }
                ArrangeAction::Stack { ids, axis, gap } => {
                    validate_finite(gap, "gap")?;
                    ensure_shapes_exist(page, &ids)?;
                    if stack_shapes(page, &ids, axis.into(), gap) {
                        for id in ids {
                            push_unique(&mut result.updated_ids, id);
                        }
                    }
                }
                ArrangeAction::Group { ids } => {
                    ensure_shapes_exist(page, &ids)?;
                    let gid = group_shapes(page, &ids).ok_or_else(|| {
                        "Group action requires at least 2 distinct shapes".to_string()
                    })?;
                    push_unique(&mut result.created_ids, gid);
                    for id in ids {
                        push_unique(&mut result.updated_ids, id);
                    }
                }
                ArrangeAction::Ungroup { ids } => {
                    ensure_shapes_exist(page, &ids)?;
                    let group_ids: Vec<String> = ids
                        .iter()
                        .filter(|gid| {
                            page.shape(gid)
                                .is_some_and(|s| matches!(s.kind, ShapeKind::Group))
                        })
                        .cloned()
                        .collect();
                    let freed = ungroup_shapes(page, &group_ids);
                    for gid in group_ids {
                        push_unique(&mut result.deleted_ids, gid);
                    }
                    for cid in freed {
                        push_unique(&mut result.updated_ids, cid);
                    }
                }
                ArrangeAction::Reparent { ids, parent_id } => {
                    ensure_shapes_exist(page, &ids)?;
                    if let Some(ref pid) = parent_id {
                        if page.shape(pid).is_none() {
                            return Err(format!(
                                "Parent shape '{pid}' not found on page '{target_page_id}'"
                            ));
                        }
                        for id in &ids {
                            if pid == id || is_descendant(page, pid, id) {
                                return Err(format!(
                                    "Cannot reparent '{id}' into '{pid}': would create a cycle"
                                ));
                            }
                        }
                    }
                    if reparent_shapes(page, &ids, parent_id.as_deref()) {
                        for id in ids {
                            push_unique(&mut result.updated_ids, id);
                        }
                    }
                }
                ArrangeAction::ZOrder { ids, order } => {
                    ensure_shapes_exist(page, &ids)?;
                    if reorder_z(page, &ids, order.into()) {
                        for id in ids {
                            push_unique(&mut result.updated_ids, id);
                        }
                    }
                }
            }
        }

        AgentOp::Mermaid {
            page_id,
            source,
            position,
        } => {
            if let Some([px, py]) = position {
                validate_finite(px, "position[0]")?;
                validate_finite(py, "position[1]")?;
            }
            let target_page_id = resolve_page_id(doc, page_id.as_deref())?;
            affected_page_ids.insert(target_page_id.clone());
            let page = doc
                .page_mut(&target_page_id)
                .ok_or_else(|| format!("Page '{target_page_id}' not found"))?;
            let report = render_mermaid_into_page(page, &source, position)?;
            for id in report.created_shape_ids {
                push_unique(&mut result.created_ids, id);
            }
        }

        AgentOp::AddComment {
            id,
            page_id,
            anchor,
            author,
            text,
        } => {
            let target_page_id = resolve_page_id(doc, page_id.as_deref())?;
            affected_page_ids.insert(target_page_id.clone());
            if let CommentAnchor::Shape { ref shape_id, .. } = anchor {
                if doc
                    .page(&target_page_id)
                    .is_none_or(|p| p.shape(shape_id).is_none())
                {
                    return Err(format!(
                        "Anchor shape '{shape_id}' not found on page '{target_page_id}'"
                    ));
                }
            }
            let comment_id = resolve_id_with_prefix(id, "comment")?;
            if doc.comments.iter().any(|c| c.id == comment_id) {
                return Err(format!("Comment thread '{comment_id}' already exists"));
            }
            doc.comments.push(CommentThread {
                id: comment_id.clone(),
                page_id: target_page_id,
                anchor,
                resolved: false,
                messages: vec![CommentMessage {
                    author: author.unwrap_or_else(|| "agent".to_string()),
                    text,
                    created_at: now_secs(),
                }],
            });
            push_unique(&mut result.created_ids, comment_id);
        }

        AgentOp::ReplyComment { id, author, text } => {
            let thread = doc
                .comments
                .iter_mut()
                .find(|c| c.id == id)
                .ok_or_else(|| format!("Comment thread '{id}' not found"))?;
            thread.messages.push(CommentMessage {
                author: author.unwrap_or_else(|| "agent".to_string()),
                text,
                created_at: now_secs(),
            });
            push_unique(&mut result.updated_ids, id);
        }

        AgentOp::ResolveComment { id, resolved } => {
            let thread = doc
                .comments
                .iter_mut()
                .find(|c| c.id == id)
                .ok_or_else(|| format!("Comment thread '{id}' not found"))?;
            thread.resolved = resolved;
            push_unique(&mut result.updated_ids, id);
        }

        AgentOp::AddPage { id, name, switch } => {
            let page_id = resolve_id_with_prefix(id, "page")?;
            if doc.page(&page_id).is_some() {
                return Err(format!("Page '{page_id}' already exists"));
            }
            doc.pages.push(Page::new(page_id.clone(), name));
            if switch.unwrap_or(false) {
                doc.active_page_id = page_id.clone();
            }
            affected_page_ids.insert(page_id.clone());
            push_unique(&mut result.created_ids, page_id);
        }

        AgentOp::RenamePage { id, name } => {
            let page = doc
                .page_mut(&id)
                .ok_or_else(|| format!("Page '{id}' not found"))?;
            page.name = name;
            push_unique(&mut result.updated_ids, id);
        }

        AgentOp::DeletePage { id } => {
            if doc.pages.len() <= 1 {
                return Err("Cannot delete the last remaining page".to_string());
            }
            let pos = doc
                .pages
                .iter()
                .position(|p| p.id == id)
                .ok_or_else(|| format!("Page '{id}' not found"))?;
            doc.pages.remove(pos);
            doc.comments.retain(|c| c.page_id != id);
            if doc.active_page_id == id {
                doc.active_page_id = doc.pages[0].id.clone();
            }
            push_unique(&mut result.deleted_ids, id);
        }

        AgentOp::SwitchPage { id } => {
            if doc.page(&id).is_none() {
                return Err(format!("Page '{id}' not found"));
            }
            doc.active_page_id = id.clone();
            affected_page_ids.insert(id);
        }

        AgentOp::ClearPage { page_id } => {
            let target_page_id = resolve_page_id(doc, page_id.as_deref())?;
            affected_page_ids.insert(target_page_id.clone());
            let page = doc
                .page_mut(&target_page_id)
                .ok_or_else(|| format!("Page '{target_page_id}' not found"))?;
            for s in &page.shapes {
                push_unique(&mut result.deleted_ids, s.id.clone());
            }
            page.shapes.clear();
            page.bindings.clear();
        }

        AgentOp::ZoomToFit => {
            result.zoom_to_fit_requested = true;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{GeoKind, TextAlign, VerticalAlign};

    fn rect_kind(w: f32, h: f32, text: &str) -> ShapeKind {
        ShapeKind::Geo {
            geo: GeoKind::Rectangle,
            w,
            h,
            text: text.to_string(),
            align: TextAlign::Middle,
            vertical_align: VerticalAlign::Middle,
        }
    }

    #[test]
    fn batch_is_atomic_on_error_and_single_undo() {
        let mut doc = Document::new("Test");
        let mut history = History::new(&doc);

        let err = apply_batch(
            &mut doc,
            &mut history,
            vec![
                AgentOp::AddShape {
                    id: Some("s1".into()),
                    page_id: None,
                    parent_id: None,
                    x: 10.0,
                    y: 20.0,
                    rotation: None,
                    opacity: None,
                    is_locked: None,
                    style: None,
                    meta: None,
                    kind: rect_kind(120.0, 60.0, "One"),
                },
                AgentOp::Connect {
                    id: None,
                    page_id: None,
                    from: "s1".into(),
                    to: "missing_target".into(),
                    label: None,
                    routing: None,
                    arrowhead_start: None,
                    arrowhead_end: None,
                    style: None,
                    bend: None,
                },
            ],
        )
        .unwrap_err();
        assert!(err.contains("missing_target"));
        assert!(doc.active_page().unwrap().shapes.is_empty());
        assert!(!history.can_undo());

        let res = apply_batch(
            &mut doc,
            &mut history,
            vec![
                AgentOp::AddShape {
                    id: Some("a".into()),
                    page_id: None,
                    parent_id: None,
                    x: 0.0,
                    y: 0.0,
                    rotation: None,
                    opacity: None,
                    is_locked: None,
                    style: None,
                    meta: None,
                    kind: rect_kind(120.0, 60.0, "A"),
                },
                AgentOp::AddShape {
                    id: Some("b".into()),
                    page_id: None,
                    parent_id: None,
                    x: 240.0,
                    y: 0.0,
                    rotation: None,
                    opacity: None,
                    is_locked: None,
                    style: None,
                    meta: None,
                    kind: rect_kind(120.0, 60.0, "B"),
                },
                AgentOp::Connect {
                    id: Some("arr1".into()),
                    page_id: None,
                    from: "a".into(),
                    to: "b".into(),
                    label: Some("calls".into()),
                    routing: Some(ArrowRouting::Straight),
                    arrowhead_start: None,
                    arrowhead_end: Some(Arrowhead::Arrow),
                    style: None,
                    bend: None,
                },
                AgentOp::ZoomToFit,
            ],
        )
        .unwrap();

        assert_eq!(res.created_ids, vec!["a", "b", "arr1"]);
        assert!(res.zoom_to_fit_requested);
        assert_eq!(doc.active_page().unwrap().shapes.len(), 3);
        assert_eq!(doc.active_page().unwrap().bindings.len(), 2);
        assert!(history.can_undo());

        // Single undo reverts all 3 created shapes + bindings.
        assert!(history.undo(&mut doc));
        assert!(doc.active_page().unwrap().shapes.is_empty());
        assert!(doc.active_page().unwrap().bindings.is_empty());
        assert!(!history.can_undo());
    }

    #[test]
    fn add_image_from_base64_and_aspect_scaling() {
        let mut doc = Document::new("ImgTest");
        let mut history = History::new(&doc);

        let img = image::RgbaImage::from_pixel(1040, 520, image::Rgba([10, 20, 30, 255]));
        let mut png_bytes = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(
                &mut std::io::Cursor::new(&mut png_bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        let b64 = STANDARD.encode(&png_bytes);

        let res = apply_op(
            &mut doc,
            &mut history,
            AgentOp::AddImage {
                id: Some("img1".into()),
                page_id: None,
                path: None,
                bytes_base64: Some(b64),
                x: 50.0,
                y: 60.0,
                w: None,
                h: None,
                alt: Some("sample".into()),
            },
        )
        .unwrap();

        assert_eq!(res.created_ids, vec!["img1"]);
        assert_eq!(doc.assets.len(), 1);
        let shape = doc.active_page().unwrap().shape("img1").unwrap();
        match &shape.kind {
            ShapeKind::Image { w, h, alt, .. } => {
                assert!((*w - 520.0).abs() < 0.01);
                assert!((*h - 260.0).abs() < 0.01);
                assert_eq!(alt, "sample");
            }
            other => panic!("Expected image shape, got {other:?}"),
        }
    }

    #[test]
    fn arrange_comments_pages_and_mermaid() {
        let mut doc = Document::new("Ops");
        let mut history = History::new(&doc);

        let res = apply_batch(
            &mut doc,
            &mut history,
            vec![
                AgentOp::AddPage {
                    id: Some("p2".into()),
                    name: "Architecture".into(),
                    switch: Some(true),
                },
                AgentOp::Mermaid {
                    page_id: None,
                    source: "flowchart LR\nA[Client] --> B[Server]".into(),
                    position: Some([0.0, 0.0]),
                },
                AgentOp::AddComment {
                    id: Some("c1".into()),
                    page_id: None,
                    anchor: CommentAnchor::Page { x: 10.0, y: 10.0 },
                    author: None,
                    text: "Looks good".into(),
                },
                AgentOp::ReplyComment {
                    id: "c1".into(),
                    author: Some("reviewer".into()),
                    text: "Agreed".into(),
                },
                AgentOp::ResolveComment {
                    id: "c1".into(),
                    resolved: true,
                },
            ],
        )
        .unwrap();

        assert_eq!(res.active_page_id, "p2");
        assert!(res.created_ids.contains(&"p2".to_string()));
        assert!(res.created_ids.contains(&"c1".to_string()));
        assert!(doc.page("p2").unwrap().shapes.len() >= 3);
        assert_eq!(doc.comments.len(), 1);
        assert!(doc.comments[0].resolved);
        assert_eq!(doc.comments[0].messages.len(), 2);
    }
}
