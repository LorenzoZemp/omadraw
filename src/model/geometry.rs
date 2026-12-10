use std::collections::{HashMap, HashSet};

use super::sketch::stroke_width_for_pressure;
use super::{new_id, ArrowRouting, ArrowTerminal, GeoKind, Page, Shape, ShapeKind};

/// Axis-aligned bounding box in local or world coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

impl Aabb {
    pub fn from_xywh(x: f32, y: f32, w: f32, h: f32) -> Self {
        let (min_x, max_x) = if w >= 0.0 { (x, x + w) } else { (x + w, x) };
        let (min_y, max_y) = if h >= 0.0 { (y, y + h) } else { (y + h, y) };
        Self {
            min_x,
            min_y,
            max_x,
            max_y,
        }
    }

    pub fn from_points(pts: &[[f32; 2]]) -> Option<Self> {
        let first = pts.first()?;
        let mut b = Self {
            min_x: first[0],
            min_y: first[1],
            max_x: first[0],
            max_y: first[1],
        };
        for p in &pts[1..] {
            b.min_x = b.min_x.min(p[0]);
            b.min_y = b.min_y.min(p[1]);
            b.max_x = b.max_x.max(p[0]);
            b.max_y = b.max_y.max(p[1]);
        }
        Some(b)
    }

    pub fn width(self) -> f32 {
        (self.max_x - self.min_x).max(0.0)
    }

    pub fn height(self) -> f32 {
        (self.max_y - self.min_y).max(0.0)
    }

    pub fn area(self) -> f32 {
        self.width() * self.height()
    }

    pub fn center(self) -> [f32; 2] {
        [
            (self.min_x + self.max_x) * 0.5,
            (self.min_y + self.max_y) * 0.5,
        ]
    }

    pub fn expand(self, margin: f32) -> Self {
        Self {
            min_x: self.min_x - margin,
            min_y: self.min_y - margin,
            max_x: self.max_x + margin,
            max_y: self.max_y + margin,
        }
    }

    pub fn union(self, other: Self) -> Self {
        Self {
            min_x: self.min_x.min(other.min_x),
            min_y: self.min_y.min(other.min_y),
            max_x: self.max_x.max(other.max_x),
            max_y: self.max_y.max(other.max_y),
        }
    }

    pub fn intersects(self, other: Self) -> bool {
        self.min_x <= other.max_x
            && self.max_x >= other.min_x
            && self.min_y <= other.max_y
            && self.max_y >= other.min_y
    }

    pub fn contains_point(self, p: [f32; 2]) -> bool {
        p[0] >= self.min_x && p[0] <= self.max_x && p[1] >= self.min_y && p[1] <= self.max_y
    }

    pub fn contains_aabb(self, inner: Self) -> bool {
        inner.min_x >= self.min_x
            && inner.max_x <= self.max_x
            && inner.min_y >= self.min_y
            && inner.max_y <= self.max_y
    }

    pub fn intersection_area(self, other: Self) -> f32 {
        let ix = (self.max_x.min(other.max_x) - self.min_x.max(other.min_x)).max(0.0);
        let iy = (self.max_y.min(other.max_y) - self.min_y.max(other.min_y)).max(0.0);
        ix * iy
    }
}

/// Resolves the world-space `(x, y)` origin of a shape by walking its `parent_id` chain.
pub fn shape_world_origin(page: &Page, shape: &Shape) -> [f32; 2] {
    let mut ox = shape.x;
    let mut oy = shape.y;
    let mut cur = shape.parent_id.as_deref();
    let mut guard = 0;
    while let Some(pid) = cur {
        guard += 1;
        if guard > 32 {
            break;
        }
        if let Some(parent) = page.shape(pid) {
            ox += parent.x;
            oy += parent.y;
            cur = parent.parent_id.as_deref();
        } else {
            break;
        }
    }
    [ox, oy]
}

/// Estimates text box dimensions when `auto_size` is active.
pub fn estimate_text_size(text: &str, font_px: f32, w: f32, auto_size: bool) -> [f32; 2] {
    let line_h = (font_px * 1.35).max(16.0);
    if text.is_empty() {
        return [w.max(24.0), line_h];
    }
    let char_w = font_px * 0.56;
    if auto_size {
        let mut max_line_w = 24.0_f32;
        let mut lines = 0usize;
        for line in text.split('\n') {
            lines += 1;
            let lw = (line.chars().count() as f32 * char_w).max(16.0);
            max_line_w = max_line_w.max(lw);
        }
        [max_line_w + 8.0, (lines.max(1) as f32) * line_h + 4.0]
    } else {
        let usable_w = w.max(40.0);
        let chars_per_line = (usable_w / char_w).floor().max(1.0) as usize;
        let mut lines = 0usize;
        for para in text.split('\n') {
            let count = para.chars().count();
            lines += count.div_ceil(chars_per_line).max(1);
        }
        [usable_w, (lines.max(1) as f32) * line_h + 4.0]
    }
}

/// Unrotated bounds relative to the shape's own `(x, y)` origin.
pub fn shape_local_bounds(page: &Page, shape: &Shape) -> Aabb {
    match &shape.kind {
        ShapeKind::Geo { w, h, .. }
        | ShapeKind::Note { w, h, .. }
        | ShapeKind::Frame { w, h, .. }
        | ShapeKind::Image { w, h, .. } => Aabb::from_xywh(0.0, 0.0, *w, *h),
        ShapeKind::Text {
            text, w, auto_size, ..
        } => {
            let [tw, th] = estimate_text_size(text, shape.style.size.font_px(), *w, *auto_size);
            Aabb::from_xywh(0.0, 0.0, tw, th)
        }
        ShapeKind::Draw { points, .. } => {
            let pts: Vec<[f32; 2]> = points.iter().map(|p| [p.x, p.y]).collect();
            Aabb::from_points(&pts).unwrap_or_else(|| Aabb::from_xywh(0.0, 0.0, 4.0, 4.0))
        }
        ShapeKind::Line { points } => {
            Aabb::from_points(points).unwrap_or_else(|| Aabb::from_xywh(0.0, 0.0, 4.0, 4.0))
        }
        ShapeKind::Arrow {
            start,
            end,
            bend,
            routing,
            ..
        } => {
            let mut pts = vec![*start, *end];
            if *routing == ArrowRouting::Curved && bend.abs() > 0.01 {
                let mid = arrow_curve_control(*start, *end, *bend);
                pts.push(mid);
            }
            Aabb::from_points(&pts).unwrap_or_else(|| Aabb::from_xywh(0.0, 0.0, 4.0, 4.0))
        }
        ShapeKind::Group => {
            let mut combined: Option<Aabb> = None;
            for child in page
                .shapes
                .iter()
                .filter(|s| s.parent_id.as_deref() == Some(&shape.id))
            {
                let cb = shape_local_bounds(page, child);
                let shifted = Aabb {
                    min_x: cb.min_x + child.x,
                    min_y: cb.min_y + child.y,
                    max_x: cb.max_x + child.x,
                    max_y: cb.max_y + child.y,
                };
                combined = Some(match combined {
                    Some(acc) => acc.union(shifted),
                    None => shifted,
                });
            }
            combined.unwrap_or_else(|| Aabb::from_xywh(0.0, 0.0, 1.0, 1.0))
        }
    }
}

pub fn rotate_point_around(p: [f32; 2], center: [f32; 2], angle: f32) -> [f32; 2] {
    if angle.abs() < 1e-6 {
        return p;
    }
    let (s, c) = angle.sin_cos();
    let dx = p[0] - center[0];
    let dy = p[1] - center[1];
    [center[0] + dx * c - dy * s, center[1] + dx * s + dy * c]
}

/// World-space bounding box of a shape (accounting for parent offset and rotation).
pub fn shape_world_bounds(page: &Page, shape: &Shape) -> Aabb {
    let origin = shape_world_origin(page, shape);
    let local = shape_local_bounds(page, shape);
    let unrotated = Aabb {
        min_x: origin[0] + local.min_x,
        min_y: origin[1] + local.min_y,
        max_x: origin[0] + local.max_x,
        max_y: origin[1] + local.max_y,
    };
    if shape.rotation.abs() < 1e-6 {
        return unrotated;
    }
    let center = unrotated.center();
    let corners = [
        rotate_point_around([unrotated.min_x, unrotated.min_y], center, shape.rotation),
        rotate_point_around([unrotated.max_x, unrotated.min_y], center, shape.rotation),
        rotate_point_around([unrotated.max_x, unrotated.max_y], center, shape.rotation),
        rotate_point_around([unrotated.min_x, unrotated.max_y], center, shape.rotation),
    ];
    Aabb::from_points(&corners).unwrap_or(unrotated)
}

pub fn page_content_bounds(page: &Page) -> Option<Aabb> {
    let mut acc: Option<Aabb> = None;
    for s in &page.shapes {
        if matches!(s.kind, ShapeKind::Group) {
            continue;
        }
        let b = shape_world_bounds(page, s);
        acc = Some(match acc {
            Some(prev) => prev.union(b),
            None => b,
        });
    }
    acc
}

pub fn dist_point_to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let vx = b[0] - a[0];
    let vy = b[1] - a[1];
    let wx = p[0] - a[0];
    let wy = p[1] - a[1];
    let len2 = vx * vx + vy * vy;
    if len2 < 1e-6 {
        return (wx * wx + wy * wy).sqrt();
    }
    let t = ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0);
    let px = a[0] + t * vx;
    let py = a[1] + t * vy;
    let dx = p[0] - px;
    let dy = p[1] - py;
    (dx * dx + dy * dy).sqrt()
}

pub fn arrow_curve_control(start: [f32; 2], end: [f32; 2], bend: f32) -> [f32; 2] {
    let mx = (start[0] + end[0]) * 0.5;
    let my = (start[1] + end[1]) * 0.5;
    let dx = end[0] - start[0];
    let dy = end[1] - start[1];
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let nx = -dy / len;
    let ny = dx / len;
    [mx + nx * bend, my + ny * bend]
}

pub fn eval_quad_bezier(p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], t: f32) -> [f32; 2] {
    let u = 1.0 - t;
    [
        u * u * p0[0] + 2.0 * u * t * p1[0] + t * t * p2[0],
        u * u * p0[1] + 2.0 * u * t * p1[1] + t * t * p2[1],
    ]
}

/// Samples polyline points along an arrow in shape-local coordinates.
pub fn arrow_polyline_local(
    start: [f32; 2],
    end: [f32; 2],
    bend: f32,
    routing: ArrowRouting,
) -> Vec<[f32; 2]> {
    match routing {
        ArrowRouting::Straight => vec![start, end],
        ArrowRouting::Curved => {
            if bend.abs() < 0.5 {
                vec![start, end]
            } else {
                let ctrl = arrow_curve_control(start, end, bend);
                (0..=32)
                    .map(|i| eval_quad_bezier(start, ctrl, end, i as f32 / 32.0))
                    .collect()
            }
        }
        ArrowRouting::Elbow => {
            let dx = (end[0] - start[0]).abs();
            let dy = (end[1] - start[1]).abs();
            if dx >= dy {
                let mid_x = (start[0] + end[0]) * 0.5 + bend;
                vec![start, [mid_x, start[1]], [mid_x, end[1]], end]
            } else {
                let mid_y = (start[1] + end[1]) * 0.5 + bend;
                vec![start, [start[0], mid_y], [end[0], mid_y], end]
            }
        }
    }
}

/// Hit-tests a single shape in world coordinates with a stroke tolerance (in world units).
pub fn hit_test_shape(page: &Page, shape: &Shape, world_pt: [f32; 2], tolerance: f32) -> bool {
    let origin = shape_world_origin(page, shape);
    let local_bounds = shape_local_bounds(page, shape);
    let world_center = [
        origin[0] + local_bounds.center()[0],
        origin[1] + local_bounds.center()[1],
    ];
    let unrot_world = rotate_point_around(world_pt, world_center, -shape.rotation);
    let local_pt = [unrot_world[0] - origin[0], unrot_world[1] - origin[1]];

    match &shape.kind {
        ShapeKind::Geo { geo, w, h, .. } => {
            let rect = Aabb::from_xywh(0.0, 0.0, *w, *h).expand(tolerance);
            if !rect.contains_point(local_pt) {
                return false;
            }
            match geo {
                GeoKind::Ellipse => {
                    let rx = (*w * 0.5 + tolerance).max(1.0);
                    let ry = (*h * 0.5 + tolerance).max(1.0);
                    let nx = (local_pt[0] - *w * 0.5) / rx;
                    let ny = (local_pt[1] - *h * 0.5) / ry;
                    nx * nx + ny * ny <= 1.0
                }
                GeoKind::Diamond => {
                    let rx = (*w * 0.5 + tolerance).max(1.0);
                    let ry = (*h * 0.5 + tolerance).max(1.0);
                    let nx = ((local_pt[0] - *w * 0.5) / rx).abs();
                    let ny = ((local_pt[1] - *h * 0.5) / ry).abs();
                    nx + ny <= 1.0
                }
                _ => true,
            }
        }
        ShapeKind::Note { w, h, .. } | ShapeKind::Image { w, h, .. } => {
            Aabb::from_xywh(0.0, 0.0, *w, *h)
                .expand(tolerance)
                .contains_point(local_pt)
        }
        ShapeKind::Frame { w, h, .. } => {
            let title_hit = Aabb::from_xywh(0.0, -24.0, (*w).min(180.0), 26.0)
                .expand(tolerance)
                .contains_point(local_pt);
            let outer = Aabb::from_xywh(0.0, 0.0, *w, *h).expand(tolerance);
            let inner = Aabb::from_xywh(0.0, 0.0, *w, *h).expand(-tolerance.max(6.0));
            title_hit || (outer.contains_point(local_pt) && !inner.contains_point(local_pt))
        }
        ShapeKind::Text { .. } => local_bounds.expand(tolerance).contains_point(local_pt),
        ShapeKind::Draw { points, .. } => {
            let base_w = shape.style.size.px();
            if points.len() == 1 {
                let dx = local_pt[0] - points[0].x;
                let dy = local_pt[1] - points[0].y;
                let r = (stroke_width_for_pressure(base_w, points[0].p) * 0.5).max(4.0);
                return (dx * dx + dy * dy).sqrt() <= tolerance + r;
            }
            points.windows(2).any(|w| {
                let r = (stroke_width_for_pressure(base_w, w[0].p.max(w[1].p)) * 0.5).max(4.0);
                dist_point_to_segment(local_pt, [w[0].x, w[0].y], [w[1].x, w[1].y]) <= tolerance + r
            })
        }
        ShapeKind::Line { points } => points
            .windows(2)
            .any(|w| dist_point_to_segment(local_pt, w[0], w[1]) <= tolerance + 4.0),
        ShapeKind::Arrow {
            start,
            end,
            bend,
            routing,
            ..
        } => {
            let poly = arrow_polyline_local(*start, *end, *bend, *routing);
            poly.windows(2)
                .any(|w| dist_point_to_segment(local_pt, w[0], w[1]) <= tolerance + 5.0)
        }
        ShapeKind::Group => false,
    }
}

/// Returns the topmost non-group shape at `world_pt`, preferring non-frame shapes over frames.
pub fn hit_test_page(page: &Page, world_pt: [f32; 2], tolerance: f32) -> Option<&Shape> {
    let mut sorted = page.sorted_shapes();
    sorted.reverse();
    for s in &sorted {
        if !matches!(s.kind, ShapeKind::Frame { .. } | ShapeKind::Group)
            && hit_test_shape(page, s, world_pt, tolerance)
        {
            return Some(*s);
        }
    }
    for s in &sorted {
        if matches!(s.kind, ShapeKind::Frame { .. }) && hit_test_shape(page, s, world_pt, tolerance)
        {
            return Some(*s);
        }
    }
    None
}

pub fn shapes_in_marquee(page: &Page, marquee: Aabb) -> Vec<String> {
    page.shapes
        .iter()
        .filter(|s| !matches!(s.kind, ShapeKind::Group))
        .filter(|s| shape_world_bounds(page, s).intersects(marquee))
        .map(|s| s.id.clone())
        .collect()
}

/// Computes the outline intersection point on `target` in world space along a ray from
/// `target`'s anchor toward `from_world`.
pub fn outline_anchor_point(
    page: &Page,
    target: &Shape,
    normalized_anchor: [f32; 2],
    is_exact: bool,
    from_world: [f32; 2],
) -> [f32; 2] {
    let origin = shape_world_origin(page, target);
    let local_b = shape_local_bounds(page, target);
    let w = local_b.width().max(1.0);
    let h = local_b.height().max(1.0);

    let local_anchor = [
        local_b.min_x + normalized_anchor[0].clamp(0.0, 1.0) * w,
        local_b.min_y + normalized_anchor[1].clamp(0.0, 1.0) * h,
    ];
    let local_center = local_b.center();
    let world_center = [origin[0] + local_center[0], origin[1] + local_center[1]];

    if is_exact {
        let p = [origin[0] + local_anchor[0], origin[1] + local_anchor[1]];
        return rotate_point_around(p, world_center, target.rotation);
    }

    // Transform `from_world` into target's unrotated local coordinates.
    let unrot_from = rotate_point_around(from_world, world_center, -target.rotation);
    let local_from = [unrot_from[0] - origin[0], unrot_from[1] - origin[1]];

    let dx = local_from[0] - local_anchor[0];
    let dy = local_from[1] - local_anchor[1];
    if dx.abs() < 1e-4 && dy.abs() < 1e-4 {
        let p = [origin[0] + local_anchor[0], origin[1] + local_anchor[1]];
        return rotate_point_around(p, world_center, target.rotation);
    }

    let hit_local = match &target.kind {
        ShapeKind::Geo {
            geo: GeoKind::Ellipse,
            ..
        } => {
            let rx = w * 0.5;
            let ry = h * 0.5;
            let ox = local_anchor[0] - local_center[0];
            let oy = local_anchor[1] - local_center[1];
            let a = (dx * dx) / (rx * rx) + (dy * dy) / (ry * ry);
            let b = 2.0 * ((ox * dx) / (rx * rx) + (oy * dy) / (ry * ry));
            let c = (ox * ox) / (rx * rx) + (oy * oy) / (ry * ry) - 1.0;
            let disc = (b * b - 4.0 * a * c).max(0.0).sqrt();
            let t = if a > 1e-8 {
                (-b + disc) / (2.0 * a)
            } else {
                0.0
            };
            [
                local_anchor[0] + dx * t.max(0.0),
                local_anchor[1] + dy * t.max(0.0),
            ]
        }
        ShapeKind::Geo {
            geo: GeoKind::Diamond,
            ..
        } => {
            let vertices = [
                [local_b.min_x + w * 0.5, local_b.min_y],
                [local_b.max_x, local_b.min_y + h * 0.5],
                [local_b.min_x + w * 0.5, local_b.max_y],
                [local_b.min_x, local_b.min_y + h * 0.5],
            ];
            ray_polygon_intersection(local_anchor, [dx, dy], &vertices).unwrap_or(local_anchor)
        }
        ShapeKind::Geo {
            geo: GeoKind::Triangle,
            ..
        } => {
            let vertices = [
                [local_b.min_x + w * 0.5, local_b.min_y],
                [local_b.max_x, local_b.max_y],
                [local_b.min_x, local_b.max_y],
            ];
            ray_polygon_intersection(local_anchor, [dx, dy], &vertices).unwrap_or(local_anchor)
        }
        _ => {
            // Axis-aligned rectangle intersection from `local_anchor` in direction `(dx, dy)`.
            let mut t_min = f32::INFINITY;
            if dx > 1e-6 {
                t_min = t_min.min((local_b.max_x - local_anchor[0]) / dx);
            } else if dx < -1e-6 {
                t_min = t_min.min((local_b.min_x - local_anchor[0]) / dx);
            }
            if dy > 1e-6 {
                t_min = t_min.min((local_b.max_y - local_anchor[1]) / dy);
            } else if dy < -1e-6 {
                t_min = t_min.min((local_b.min_y - local_anchor[1]) / dy);
            }
            if t_min.is_finite() && t_min >= 0.0 {
                [local_anchor[0] + dx * t_min, local_anchor[1] + dy * t_min]
            } else {
                local_anchor
            }
        }
    };

    let world_hit = [origin[0] + hit_local[0], origin[1] + hit_local[1]];
    rotate_point_around(world_hit, world_center, target.rotation)
}

fn ray_polygon_intersection(
    origin: [f32; 2],
    dir: [f32; 2],
    vertices: &[[f32; 2]],
) -> Option<[f32; 2]> {
    let mut best_t = f32::INFINITY;
    for i in 0..vertices.len() {
        let a = vertices[i];
        let b = vertices[(i + 1) % vertices.len()];
        let sx = b[0] - a[0];
        let sy = b[1] - a[1];
        let denom = dir[0] * sy - dir[1] * sx;
        if denom.abs() < 1e-6 {
            continue;
        }
        let qpx = a[0] - origin[0];
        let qpy = a[1] - origin[1];
        let t = (qpx * sy - qpy * sx) / denom;
        let u = (qpx * dir[1] - qpy * dir[0]) / denom;
        if t >= 0.0 && (-1e-4..=1.0 + 1e-4).contains(&u) && t < best_t {
            best_t = t;
        }
    }
    if best_t.is_finite() {
        Some([origin[0] + dir[0] * best_t, origin[1] + dir[1] * best_t])
    } else {
        None
    }
}

/// Recomputes start/end coordinates of all arrows bound to target shapes on the page.
pub fn recompute_bound_arrows(page: &mut Page) {
    // Prune orphaned bindings whose arrow or target no longer exists.
    let existing: HashSet<String> = page.shapes.iter().map(|s| s.id.clone()).collect();
    page.bindings
        .retain(|b| existing.contains(&b.arrow_id) && existing.contains(&b.target_id));

    let shape_map: HashMap<String, Shape> = page
        .shapes
        .iter()
        .map(|s| (s.id.clone(), s.clone()))
        .collect();

    let mut arrow_bindings: HashMap<String, (Option<super::Binding>, Option<super::Binding>)> =
        HashMap::new();
    for b in &page.bindings {
        let entry = arrow_bindings
            .entry(b.arrow_id.clone())
            .or_insert((None, None));
        match b.terminal {
            ArrowTerminal::Start => entry.0 = Some(b.clone()),
            ArrowTerminal::End => entry.1 = Some(b.clone()),
        }
    }

    // Read-only view for resolving world coordinates.
    let snapshot = page.clone();

    for shape in &mut page.shapes {
        let Some((start_b, end_b)) = arrow_bindings.get(&shape.id) else {
            continue;
        };
        let arrow_origin = shape_world_origin(&snapshot, shape);
        let ShapeKind::Arrow { start, end, .. } = &mut shape.kind else {
            continue;
        };

        let mut world_start = [arrow_origin[0] + start[0], arrow_origin[1] + start[1]];
        let mut world_end = [arrow_origin[0] + end[0], arrow_origin[1] + end[1]];

        let start_center = start_b
            .as_ref()
            .and_then(|b| shape_map.get(&b.target_id))
            .map(|t| shape_world_bounds(&snapshot, t).center());
        let end_center = end_b
            .as_ref()
            .and_then(|b| shape_map.get(&b.target_id))
            .map(|t| shape_world_bounds(&snapshot, t).center());

        if let Some(sb) = start_b {
            if let Some(target) = shape_map.get(&sb.target_id) {
                let ref_pt = end_center.unwrap_or(world_end);
                world_start = outline_anchor_point(
                    &snapshot,
                    target,
                    sb.normalized_anchor,
                    sb.is_exact,
                    ref_pt,
                );
            }
        }
        if let Some(eb) = end_b {
            if let Some(target) = shape_map.get(&eb.target_id) {
                let ref_pt = if start_b.is_some() {
                    world_start
                } else {
                    start_center.unwrap_or(world_start)
                };
                world_end = outline_anchor_point(
                    &snapshot,
                    target,
                    eb.normalized_anchor,
                    eb.is_exact,
                    ref_pt,
                );
            }
        }

        // Re-pass start if both ends are bound so both point cleanly along the line between outlines.
        if let (Some(sb), Some(_)) = (start_b, end_b) {
            if let Some(target) = shape_map.get(&sb.target_id) {
                world_start = outline_anchor_point(
                    &snapshot,
                    target,
                    sb.normalized_anchor,
                    sb.is_exact,
                    world_end,
                );
            }
        }

        // Normalize arrow origin to world_start so local `start` stays `[0, 0]`.
        let parent_offset = [arrow_origin[0] - shape.x, arrow_origin[1] - shape.y];
        shape.x = world_start[0] - parent_offset[0];
        shape.y = world_start[1] - parent_offset[1];
        *start = [0.0, 0.0];
        *end = [world_end[0] - world_start[0], world_end[1] - world_start[1]];
    }
}

/// Visual smart alignment guide emitted while dragging shapes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SnapGuide {
    Vertical { x: f32, y1: f32, y2: f32 },
    Horizontal { y: f32, x1: f32, x2: f32 },
}

/// Computes `(dx, dy)` snap delta and visual guide lines for a moving bounding box.
pub fn compute_snap_guides(
    page: &Page,
    moving_ids: &HashSet<String>,
    moving_bounds: Aabb,
    threshold: f32,
    grid_step: Option<f32>,
) -> ([f32; 2], Vec<SnapGuide>) {
    let mut best_dx: Option<(f32, SnapGuide)> = None;
    let mut best_dy: Option<(f32, SnapGuide)> = None;

    let m_xs = [
        moving_bounds.min_x,
        moving_bounds.center()[0],
        moving_bounds.max_x,
    ];
    let m_ys = [
        moving_bounds.min_y,
        moving_bounds.center()[1],
        moving_bounds.max_y,
    ];

    for other in &page.shapes {
        if moving_ids.contains(&other.id) || matches!(other.kind, ShapeKind::Group) {
            continue;
        }
        let ob = shape_world_bounds(page, other);
        let o_xs = [ob.min_x, ob.center()[0], ob.max_x];
        let o_ys = [ob.min_y, ob.center()[1], ob.max_y];

        for &mx in &m_xs {
            for &ox in &o_xs {
                let diff = ox - mx;
                if diff.abs() <= threshold
                    && best_dx
                        .as_ref()
                        .is_none_or(|(cur, _)| diff.abs() < cur.abs())
                {
                    best_dx = Some((
                        diff,
                        SnapGuide::Vertical {
                            x: ox,
                            y1: moving_bounds.min_y.min(ob.min_y) - 16.0,
                            y2: moving_bounds.max_y.max(ob.max_y) + 16.0,
                        },
                    ));
                }
            }
        }

        for &my in &m_ys {
            for &oy in &o_ys {
                let diff = oy - my;
                if diff.abs() <= threshold
                    && best_dy
                        .as_ref()
                        .is_none_or(|(cur, _)| diff.abs() < cur.abs())
                {
                    best_dy = Some((
                        diff,
                        SnapGuide::Horizontal {
                            y: oy,
                            x1: moving_bounds.min_x.min(ob.min_x) - 16.0,
                            x2: moving_bounds.max_x.max(ob.max_x) + 16.0,
                        },
                    ));
                }
            }
        }
    }

    let mut dx = 0.0;
    let mut dy = 0.0;
    let mut guides = Vec::new();
    if let Some((d, g)) = best_dx {
        dx = d;
        guides.push(g);
    } else if let Some(step) = grid_step {
        if step > 1.0 {
            let snapped = (moving_bounds.min_x / step).round() * step;
            dx = snapped - moving_bounds.min_x;
        }
    }

    if let Some((d, g)) = best_dy {
        dy = d;
        guides.push(g);
    } else if let Some(step) = grid_step {
        if step > 1.0 {
            let snapped = (moving_bounds.min_y / step).round() * step;
            dy = snapped - moving_bounds.min_y;
        }
    }

    ([dx, dy], guides)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignOp {
    Left,
    CenterX,
    Right,
    Top,
    CenterY,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZOrderOp {
    Front,
    Back,
    Forward,
    Backward,
}

pub fn align_shapes(page: &mut Page, ids: &[String], op: AlignOp) -> bool {
    let items: Vec<(String, Aabb)> = ids
        .iter()
        .filter_map(|id| {
            page.shape(id)
                .map(|s| (id.clone(), shape_world_bounds(page, s)))
        })
        .collect();
    if items.len() < 2 {
        return false;
    }

    let mut overall = items[0].1;
    for (_, b) in &items[1..] {
        overall = overall.union(*b);
    }

    for (id, b) in items {
        let (dx, dy) = match op {
            AlignOp::Left => (overall.min_x - b.min_x, 0.0),
            AlignOp::CenterX => (overall.center()[0] - b.center()[0], 0.0),
            AlignOp::Right => (overall.max_x - b.max_x, 0.0),
            AlignOp::Top => (0.0, overall.min_y - b.min_y),
            AlignOp::CenterY => (0.0, overall.center()[1] - b.center()[1]),
            AlignOp::Bottom => (0.0, overall.max_y - b.max_y),
        };
        if let Some(s) = page.shape_mut(&id) {
            s.x += dx;
            s.y += dy;
        }
    }
    recompute_bound_arrows(page);
    true
}

pub fn distribute_shapes(page: &mut Page, ids: &[String], axis: Axis) -> bool {
    let mut items: Vec<(String, Aabb)> = ids
        .iter()
        .filter_map(|id| {
            page.shape(id)
                .map(|s| (id.clone(), shape_world_bounds(page, s)))
        })
        .collect();
    if items.len() < 3 {
        return false;
    }

    match axis {
        Axis::Horizontal => {
            items.sort_by(|a, b| a.1.min_x.total_cmp(&b.1.min_x));
            let first = items.first().unwrap().1.min_x;
            let last = items.last().unwrap().1.max_x;
            let total_w: f32 = items.iter().map(|(_, b)| b.width()).sum();
            let gap = ((last - first) - total_w) / ((items.len() - 1) as f32);
            let mut cursor = first;
            for (id, b) in items {
                let dx = cursor - b.min_x;
                if let Some(s) = page.shape_mut(&id) {
                    s.x += dx;
                }
                cursor += b.width() + gap;
            }
        }
        Axis::Vertical => {
            items.sort_by(|a, b| a.1.min_y.total_cmp(&b.1.min_y));
            let first = items.first().unwrap().1.min_y;
            let last = items.last().unwrap().1.max_y;
            let total_h: f32 = items.iter().map(|(_, b)| b.height()).sum();
            let gap = ((last - first) - total_h) / ((items.len() - 1) as f32);
            let mut cursor = first;
            for (id, b) in items {
                let dy = cursor - b.min_y;
                if let Some(s) = page.shape_mut(&id) {
                    s.y += dy;
                }
                cursor += b.height() + gap;
            }
        }
    }
    recompute_bound_arrows(page);
    true
}

pub fn stack_shapes(page: &mut Page, ids: &[String], axis: Axis, gap: f32) -> bool {
    let mut items: Vec<(String, Aabb)> = ids
        .iter()
        .filter_map(|id| {
            page.shape(id)
                .map(|s| (id.clone(), shape_world_bounds(page, s)))
        })
        .collect();
    if items.len() < 2 {
        return false;
    }

    match axis {
        Axis::Horizontal => {
            items.sort_by(|a, b| a.1.min_x.total_cmp(&b.1.min_x));
            let mut cursor = items[0].1.min_x;
            let align_y = items[0].1.center()[1];
            for (id, b) in items {
                let dx = cursor - b.min_x;
                let dy = align_y - b.center()[1];
                if let Some(s) = page.shape_mut(&id) {
                    s.x += dx;
                    s.y += dy;
                }
                cursor += b.width() + gap;
            }
        }
        Axis::Vertical => {
            items.sort_by(|a, b| a.1.min_y.total_cmp(&b.1.min_y));
            let mut cursor = items[0].1.min_y;
            let align_x = items[0].1.center()[0];
            for (id, b) in items {
                let dx = align_x - b.center()[0];
                let dy = cursor - b.min_y;
                if let Some(s) = page.shape_mut(&id) {
                    s.x += dx;
                    s.y += dy;
                }
                cursor += b.height() + gap;
            }
        }
    }
    recompute_bound_arrows(page);
    true
}

/// Reparents `ids` into `target_parent_id` (or root when `None`) while preserving world position.
pub fn reparent_shapes(page: &mut Page, ids: &[String], target_parent_id: Option<&str>) -> bool {
    let parent_origin = target_parent_id
        .and_then(|pid| page.shape(pid))
        .map(|p| shape_world_origin(page, p))
        .unwrap_or([0.0, 0.0]);

    let mut changed = false;
    for id in ids {
        if target_parent_id == Some(id.as_str()) {
            continue;
        }
        let Some(cur_world) = page.shape(id).map(|s| shape_world_origin(page, s)) else {
            continue;
        };
        if let Some(s) = page.shape_mut(id) {
            s.parent_id = target_parent_id.map(str::to_string);
            s.x = cur_world[0] - parent_origin[0];
            s.y = cur_world[1] - parent_origin[1];
            changed = true;
        }
    }
    if changed {
        recompute_bound_arrows(page);
    }
    changed
}

pub fn group_shapes(page: &mut Page, ids: &[String]) -> Option<String> {
    if ids.len() < 2 {
        return None;
    }
    let gid = new_id("group");
    let mut group = Shape::new(gid.clone(), 0.0, 0.0, ShapeKind::Group);
    group.z_index = page.next_z_index();
    page.shapes.push(group);
    reparent_shapes(page, ids, Some(&gid));
    Some(gid)
}

pub fn ungroup_shapes(page: &mut Page, group_ids: &[String]) -> Vec<String> {
    let mut freed = Vec::new();
    for gid in group_ids {
        let Some(is_group) = page.shape(gid).map(|s| matches!(s.kind, ShapeKind::Group)) else {
            continue;
        };
        if !is_group {
            continue;
        }
        let children: Vec<String> = page
            .shapes
            .iter()
            .filter(|s| s.parent_id.as_deref() == Some(gid.as_str()))
            .map(|s| s.id.clone())
            .collect();
        let parent_of_group = page.shape(gid).and_then(|s| s.parent_id.clone());
        reparent_shapes(page, &children, parent_of_group.as_deref());
        freed.extend(children);
        page.shapes.retain(|s| s.id != *gid);
    }
    freed
}

pub fn reorder_z(page: &mut Page, ids: &[String], op: ZOrderOp) -> bool {
    let id_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
    if id_set.is_empty() {
        return false;
    }
    let min_z = page.shapes.iter().map(|s| s.z_index).min().unwrap_or(0);
    let max_z = page.shapes.iter().map(|s| s.z_index).max().unwrap_or(0);

    match op {
        ZOrderOp::Front => {
            let mut next = max_z + 1;
            let mut order: Vec<String> = page
                .sorted_shapes()
                .into_iter()
                .filter(|s| id_set.contains(s.id.as_str()))
                .map(|s| s.id.clone())
                .collect();
            for id in order.drain(..) {
                if let Some(s) = page.shape_mut(&id) {
                    s.z_index = next;
                    next += 1;
                }
            }
        }
        ZOrderOp::Back => {
            let mut next = min_z - (id_set.len() as i64);
            let mut order: Vec<String> = page
                .sorted_shapes()
                .into_iter()
                .filter(|s| id_set.contains(s.id.as_str()))
                .map(|s| s.id.clone())
                .collect();
            for id in order.drain(..) {
                if let Some(s) = page.shape_mut(&id) {
                    s.z_index = next;
                    next += 1;
                }
            }
        }
        ZOrderOp::Forward => {
            for s in &mut page.shapes {
                if id_set.contains(s.id.as_str()) {
                    s.z_index += 2;
                }
            }
        }
        ZOrderOp::Backward => {
            for s in &mut page.shapes {
                if id_set.contains(s.id.as_str()) {
                    s.z_index -= 2;
                }
            }
        }
    }
    true
}
