use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use egui::{
    epaint::{Mesh, Vertex},
    Align, Color32, CornerRadius, FontFamily as EguiFontFamily, FontId, Painter, Pos2, Rect,
    Stroke, StrokeKind, Vec2,
};

use crate::model::geometry::{
    arrow_curve_control, arrow_polyline_local, estimate_text_size, eval_quad_bezier,
    rotate_point_around, shape_local_bounds, shape_world_bounds, shape_world_origin, Aabb,
    SnapGuide,
};
use crate::model::sketch::{
    dash_lengths, dashed_draw_points, dashed_polyline, geo_fill_polygon, geo_stroke_polylines,
    hachure_lines_for_polygon, smooth_freehand_points, stroke_width_for_pressure, styled_segment,
};
use crate::model::{
    ArrowRouting, Arrowhead, Camera, CommentAnchor, DashStyle, Document, FillStyle, FontFamily,
    GeoKind, Page, PaletteColor, Shape, ShapeKind, TextAlign, VerticalAlign,
};
use crate::omarchy::i18n::visual_text_auto;
use crate::omarchy::ThemeSnapshot;

pub mod headless;
pub mod svg;

/// Caches decoded `egui::TextureHandle` instances keyed by `(asset_id, byte_len)`.
#[derive(Default)]
pub struct TextureCache {
    textures: HashMap<String, (egui::TextureHandle, [u32; 2])>,
}

impl TextureCache {
    pub fn get_or_load(
        &mut self,
        ctx: &egui::Context,
        asset_id: &str,
        bytes: &[u8],
    ) -> Option<&egui::TextureHandle> {
        if !self.textures.contains_key(asset_id) {
            let img = image::load_from_memory(bytes).ok()?.to_rgba8();
            let (w, h) = img.dimensions();
            let color_image =
                egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
            let handle = ctx.load_texture(
                format!("omadraw_asset_{asset_id}"),
                color_image,
                egui::TextureOptions::LINEAR,
            );
            self.textures.insert(asset_id.to_string(), (handle, [w, h]));
        }
        self.textures.get(asset_id).map(|(h, _)| h)
    }

    pub fn clear(&mut self) {
        self.textures.clear();
    }
}

/// Maps between world coordinates and screen coordinates inside `canvas_rect`.
#[derive(Debug, Clone, Copy)]
pub struct ViewportTransform {
    pub canvas_rect: Rect,
    pub camera: Camera,
}

impl ViewportTransform {
    pub fn new(canvas_rect: Rect, camera: Camera) -> Self {
        Self {
            canvas_rect,
            camera,
        }
    }

    pub fn world_to_screen(self, p: [f32; 2]) -> Pos2 {
        let c = self.canvas_rect.center();
        Pos2::new(
            c.x + (p[0] - self.camera.x) * self.camera.zoom,
            c.y + (p[1] - self.camera.y) * self.camera.zoom,
        )
    }

    pub fn screen_to_world(self, pos: Pos2) -> [f32; 2] {
        let c = self.canvas_rect.center();
        let z = self.camera.zoom.max(0.05);
        [
            self.camera.x + (pos.x - c.x) / z,
            self.camera.y + (pos.y - c.y) / z,
        ]
    }

    pub fn world_aabb_to_screen(self, aabb: Aabb) -> Rect {
        let min = self.world_to_screen([aabb.min_x, aabb.min_y]);
        let max = self.world_to_screen([aabb.max_x, aabb.max_y]);
        Rect::from_two_pos(min, max)
    }
}

static EMPTY_SELECTED: LazyLock<HashSet<String>> = LazyLock::new(HashSet::new);
const ERASING_OPACITY_FACTOR: f32 = 0.22;

/// Interactive overlays and visibility toggles passed to `paint_canvas`.
pub struct RenderOptions<'a> {
    pub show_grid: bool,
    pub show_minimap: bool,
    pub show_selection: bool,
    pub show_comments: bool,
    pub selected_ids: &'a HashSet<String>,
    pub erasing_ids: &'a HashSet<String>,
    pub hovered_shape_id: Option<&'a str>,
    pub binding_target_id: Option<&'a str>,
    pub editing_shape_id: Option<&'a str>,
    pub marquee: Option<Aabb>,
    pub snap_guides: &'a [SnapGuide],
    pub eraser_trail: &'a [[f32; 2]],
    pub draft_shape: Option<&'a Shape>,
    pub selected_comment_id: Option<&'a str>,
    pub rtl_ui: bool,
    pub minimap_bottom_clearance: f32,
}

impl<'a> Default for RenderOptions<'a> {
    fn default() -> Self {
        Self {
            show_grid: false,
            show_minimap: false,
            show_selection: false,
            show_comments: false,
            selected_ids: &EMPTY_SELECTED,
            erasing_ids: &EMPTY_SELECTED,
            hovered_shape_id: None,
            binding_target_id: None,
            editing_shape_id: None,
            marquee: None,
            snap_guides: &[],
            eraser_trail: &[],
            draft_shape: None,
            selected_comment_id: None,
            rtl_ui: false,
            minimap_bottom_clearance: 62.0,
        }
    }
}

pub fn egui_font_family(font: FontFamily) -> EguiFontFamily {
    match font {
        FontFamily::Draw => EguiFontFamily::Name("draw".into()),
        FontFamily::Sans => EguiFontFamily::Name("sans".into()),
        FontFamily::Serif => EguiFontFamily::Name("serif".into()),
        FontFamily::Mono => EguiFontFamily::Monospace,
    }
}

pub fn apply_opacity(c: Color32, opacity: f32) -> Color32 {
    let a = ((c.a() as f32) * opacity.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

fn fill_color_for(
    theme: &ThemeSnapshot,
    color: PaletteColor,
    fill: FillStyle,
    opacity: f32,
) -> Option<Color32> {
    let base = theme.palette_color(color);
    match fill {
        FillStyle::None | FillStyle::Pattern => None,
        FillStyle::Semi => Some(apply_opacity(base, 0.22 * opacity)),
        FillStyle::Solid => Some(apply_opacity(base, 0.92 * opacity)),
    }
}

pub fn label_color_on_fill(theme: &ThemeSnapshot, color: PaletteColor, fill: FillStyle) -> Color32 {
    if fill == FillStyle::Solid {
        let base = theme.palette_color(color);
        let lum = crate::omarchy::theme::relative_luminance([base.r(), base.g(), base.b()]);
        if lum > 0.22 {
            Color32::from_rgb(0x16, 0x16, 0x18)
        } else {
            Color32::from_rgb(0xf8, 0xf8, 0xfa)
        }
    } else {
        theme.foreground()
    }
}

/// Paints the infinite canvas, grid, shapes, comments, selection handles, and minimap.
/// Used identically by both the interactive GUI and the headless PNG exporter.
#[allow(clippy::too_many_arguments)]
pub fn paint_canvas(
    ctx: &egui::Context,
    painter: &Painter,
    canvas_rect: Rect,
    doc: &Document,
    page: &Page,
    theme: &ThemeSnapshot,
    textures: &mut TextureCache,
    opts: &RenderOptions<'_>,
) {
    let vp = ViewportTransform::new(canvas_rect, page.camera);
    let clipped = painter.with_clip_rect(canvas_rect);

    // 1. Background
    clipped.rect_filled(canvas_rect, CornerRadius::ZERO, theme.background());

    // 2. Dot grid
    if opts.show_grid {
        paint_dot_grid(&clipped, vp, theme);
    }

    // 3. Shapes in z-order (Frames first if equal z, preserving explicit z-order)
    let mut ordered = page.sorted_shapes();
    ordered.sort_by(|a, b| {
        let a_frame = matches!(a.kind, ShapeKind::Frame { .. });
        let b_frame = matches!(b.kind, ShapeKind::Frame { .. });
        match a.z_index.cmp(&b.z_index) {
            std::cmp::Ordering::Equal => b_frame.cmp(&a_frame),
            other => other,
        }
    });

    for shape in ordered {
        if matches!(shape.kind, ShapeKind::Group) {
            continue;
        }
        let is_editing = opts.editing_shape_id == Some(shape.id.as_str());
        let opacity_scale = if opts.erasing_ids.contains(&shape.id) {
            ERASING_OPACITY_FACTOR
        } else {
            1.0
        };
        paint_shape(
            &clipped,
            ctx,
            vp,
            doc,
            page,
            shape,
            theme,
            textures,
            is_editing,
            opacity_scale,
        );
    }

    if let Some(draft) = opts.draft_shape {
        paint_shape(
            &clipped, ctx, vp, doc, page, draft, theme, textures, false, 1.0,
        );
    }

    // 4. Binding target highlight halo
    if let Some(target_id) = opts.binding_target_id {
        if let Some(target) = page.shape(target_id) {
            let b = shape_world_bounds(page, target).expand(6.0 / page.camera.zoom.max(0.2));
            let r = vp.world_aabb_to_screen(b);
            let accent = apply_opacity(theme.accent(), 0.9);
            clipped.rect_stroke(
                r,
                CornerRadius::same(theme.radius.min(8)),
                Stroke::new(2.5_f32, accent),
                StrokeKind::Outside,
            );
        }
    }

    // 5. Hovered outline
    if opts.show_selection {
        if let Some(hid) = opts.hovered_shape_id {
            if opts.editing_shape_id != Some(hid)
                && !opts.selected_ids.contains(hid)
                && !opts.erasing_ids.contains(hid)
            {
                if let Some(hs) = page.shape(hid) {
                    let r = vp.world_aabb_to_screen(shape_world_bounds(page, hs));
                    clipped.rect_stroke(
                        r,
                        CornerRadius::same(2),
                        Stroke::new(1.2_f32, apply_opacity(theme.accent(), 0.55)),
                        StrokeKind::Outside,
                    );
                }
            }
        }
    }

    // 6. Selection box + 8 resize handles + rotation handle (suppressed for actively edited shape)
    if opts.show_selection && !opts.selected_ids.is_empty() {
        if let Some(eid) = opts.editing_shape_id {
            let filtered: HashSet<String> = opts
                .selected_ids
                .iter()
                .filter(|id| id.as_str() != eid)
                .cloned()
                .collect();
            if !filtered.is_empty() {
                paint_selection_overlay(&clipped, vp, page, theme, &filtered);
            }
        } else {
            paint_selection_overlay(&clipped, vp, page, theme, opts.selected_ids);
        }
    }

    // 7. Smart alignment guides
    for guide in opts.snap_guides {
        let guide_color = theme.palette_color(PaletteColor::Red);
        match *guide {
            SnapGuide::Vertical { x, y1, y2 } => {
                let p1 = vp.world_to_screen([x, y1]);
                let p2 = vp.world_to_screen([x, y2]);
                paint_dashed_screen_line(
                    &clipped,
                    p1,
                    p2,
                    Stroke::new(1.2_f32, guide_color),
                    5.0,
                    4.0,
                );
            }
            SnapGuide::Horizontal { y, x1, x2 } => {
                let p1 = vp.world_to_screen([x1, y]);
                let p2 = vp.world_to_screen([x2, y]);
                paint_dashed_screen_line(
                    &clipped,
                    p1,
                    p2,
                    Stroke::new(1.2_f32, guide_color),
                    5.0,
                    4.0,
                );
            }
        }
    }

    // 8. Marquee selection box
    if let Some(m) = opts.marquee {
        let r = vp.world_aabb_to_screen(m);
        clipped.rect_filled(r, CornerRadius::ZERO, apply_opacity(theme.accent(), 0.12));
        clipped.rect_stroke(
            r,
            CornerRadius::ZERO,
            Stroke::new(1.2_f32, theme.accent()),
            StrokeKind::Inside,
        );
    }

    // 9. Eraser trail
    if opts.eraser_trail.len() >= 2 {
        let pts: Vec<Pos2> = opts
            .eraser_trail
            .iter()
            .map(|p| vp.world_to_screen(*p))
            .collect();
        paint_rounded_stroke(
            &clipped,
            &pts,
            Stroke::new(
                4.0_f32,
                apply_opacity(theme.palette_color(PaletteColor::Red), 0.55),
            ),
            false,
        );
    }

    // 10. Anchored comment pins
    if opts.show_comments {
        paint_comment_pins(&clipped, vp, doc, page, theme, opts.selected_comment_id);
    }

    // 11. Corner minimap
    if opts.show_minimap {
        paint_minimap(
            &clipped,
            canvas_rect,
            vp,
            page,
            theme,
            opts.rtl_ui,
            opts.minimap_bottom_clearance,
        );
    }
}

fn paint_dot_grid(painter: &Painter, vp: ViewportTransform, theme: &ThemeSnapshot) {
    let top_left = vp.screen_to_world(vp.canvas_rect.min);
    let bottom_right = vp.screen_to_world(vp.canvas_rect.max);
    let world_w = (bottom_right[0] - top_left[0]).max(1.0);
    let world_h = (bottom_right[1] - top_left[1]).max(1.0);

    let mut step = 24.0_f32;
    while step * vp.camera.zoom < 18.0 {
        step *= 2.0;
    }
    while step * vp.camera.zoom > 96.0 && step > 6.0 {
        step *= 0.5;
    }
    // Guarantee full viewport coverage across ultrawide displays and extreme zoom-outs.
    while ((world_w / step).ceil() + 2.0) * ((world_h / step).ceil() + 2.0) > 12_000.0 {
        step *= 2.0;
    }

    let start_x = (top_left[0] / step).floor() * step;
    let start_y = (top_left[1] / step).floor() * step;
    let cols = ((bottom_right[0] - start_x) / step).floor().max(0.0) as usize + 1;
    let rows = ((bottom_right[1] - start_y) / step).floor().max(0.0) as usize + 1;

    let dot_color = apply_opacity(theme.muted(), if theme.light { 0.42 } else { 0.36 });
    let r = (1.15 * vp.camera.zoom.clamp(0.85, 1.35)).max(1.0);

    let mut mesh = egui::Mesh::default();
    mesh.vertices.reserve(cols * rows * 4);
    mesh.indices.reserve(cols * rows * 6);

    for ix in 0..cols {
        let wx = start_x + ix as f32 * step;
        for iy in 0..rows {
            let wy = start_y + iy as f32 * step;
            let sp = vp.world_to_screen([wx, wy]);
            let base = mesh.vertices.len() as u32;
            mesh.vertices.extend_from_slice(&[
                egui::epaint::Vertex {
                    pos: Pos2::new(sp.x - r, sp.y - r),
                    uv: egui::epaint::WHITE_UV,
                    color: dot_color,
                },
                egui::epaint::Vertex {
                    pos: Pos2::new(sp.x + r, sp.y - r),
                    uv: egui::epaint::WHITE_UV,
                    color: dot_color,
                },
                egui::epaint::Vertex {
                    pos: Pos2::new(sp.x + r, sp.y + r),
                    uv: egui::epaint::WHITE_UV,
                    color: dot_color,
                },
                egui::epaint::Vertex {
                    pos: Pos2::new(sp.x - r, sp.y + r),
                    uv: egui::epaint::WHITE_UV,
                    color: dot_color,
                },
            ]);
            mesh.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }

    if !mesh.is_empty() {
        painter.add(egui::Shape::mesh(mesh));
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_shape(
    painter: &Painter,
    ctx: &egui::Context,
    vp: ViewportTransform,
    doc: &Document,
    page: &Page,
    shape: &Shape,
    theme: &ThemeSnapshot,
    textures: &mut TextureCache,
    is_editing: bool,
    opacity_scale: f32,
) {
    let origin = shape_world_origin(page, shape);
    let local_b = shape_local_bounds(page, shape);
    let world_center = [
        origin[0] + local_b.center()[0],
        origin[1] + local_b.center()[1],
    ];
    let to_screen = |lx: f32, ly: f32| -> Pos2 {
        let wp = rotate_point_around(
            [origin[0] + lx, origin[1] + ly],
            world_center,
            shape.rotation,
        );
        vp.world_to_screen(wp)
    };
    let to_screen_pt = |lp: [f32; 2]| to_screen(lp[0], lp[1]);

    let opacity = (shape.opacity * opacity_scale).clamp(0.0, 1.0);
    let stroke_col = apply_opacity(theme.palette_color(shape.style.color), opacity);
    let stroke_w = (shape.style.size.px() * vp.camera.zoom).max(1.0);
    let stroke = Stroke::new(stroke_w, stroke_col);

    match &shape.kind {
        ShapeKind::Geo {
            geo,
            w,
            h,
            text,
            align,
            vertical_align,
        } => {
            let poly = geo_fill_polygon(*geo, *w, *h, shape.style.dash);
            let screen_poly: Vec<Pos2> = poly.iter().copied().map(to_screen_pt).collect();

            if let Some(fill) = fill_color_for(theme, shape.style.color, shape.style.fill, opacity)
            {
                paint_polygon_filled(
                    painter,
                    &screen_poly,
                    fill,
                    to_screen_pt([*w * 0.5, *h * 0.5]),
                );
            } else if shape.style.fill == FillStyle::Pattern {
                let hachure = hachure_lines_for_polygon(&poly, 9.0);
                let h_stroke =
                    Stroke::new((stroke_w * 0.65).max(1.0), apply_opacity(stroke_col, 0.48));
                for (a, b) in hachure {
                    paint_rounded_stroke(
                        painter,
                        &[to_screen_pt(a), to_screen_pt(b)],
                        h_stroke,
                        false,
                    );
                }
            }

            let strokes = geo_stroke_polylines(
                &shape.id,
                *geo,
                *w,
                *h,
                shape.style.dash,
                shape.style.size.px(),
            );
            let is_closed_solid = shape.style.dash == DashStyle::Solid;
            for line in strokes {
                if line.len() >= 2 {
                    let spts: Vec<Pos2> = line.into_iter().map(to_screen_pt).collect();
                    paint_rounded_stroke(painter, &spts, stroke, is_closed_solid);
                }
            }

            if !is_editing && !text.is_empty() {
                let text_col = apply_opacity(
                    label_color_on_fill(theme, shape.style.color, shape.style.fill),
                    opacity,
                );
                let pad = 12.0;
                let box_w = ((*w - pad * 2.0) * vp.camera.zoom).max(20.0);
                let font_px = (shape.style.size.font_px() * vp.camera.zoom).max(8.0);
                paint_aligned_text(
                    painter,
                    ctx,
                    text,
                    to_screen_pt([pad, pad]),
                    box_w,
                    ((*h - pad * 2.0) * vp.camera.zoom).max(12.0),
                    font_px,
                    egui_font_family(shape.style.font),
                    text_col,
                    *align,
                    *vertical_align,
                );
            }
        }
        ShapeKind::Note { text, w, h } => {
            let note_poly = [[0.0, 0.0], [*w, 0.0], [*w, *h], [0.0, *h]];
            let screen_poly: Vec<Pos2> = note_poly.iter().copied().map(to_screen_pt).collect();
            let shadow_poly: Vec<Pos2> = note_poly
                .iter()
                .map(|p| to_screen_pt([p[0] + 4.0, p[1] + 5.0]))
                .collect();
            let shadow_alpha = ((if theme.light { 35.0 } else { 85.0 }) * opacity).round() as u8;
            paint_polygon_filled(
                painter,
                &shadow_poly,
                Color32::from_rgba_unmultiplied(0, 0, 0, shadow_alpha),
                to_screen_pt([*w * 0.5 + 4.0, *h * 0.5 + 5.0]),
            );

            let bg = apply_opacity(theme.note_bg(shape.style.color), opacity);
            paint_polygon_filled(
                painter,
                &screen_poly,
                bg,
                to_screen_pt([*w * 0.5, *h * 0.5]),
            );
            let border = Stroke::new(
                (1.4 * vp.camera.zoom).max(1.0),
                apply_opacity(theme.palette_color(shape.style.color), 0.55 * opacity),
            );
            let border_strokes =
                geo_stroke_polylines(&shape.id, GeoKind::Rectangle, *w, *h, shape.style.dash, 1.4);
            let is_closed_solid = shape.style.dash == DashStyle::Solid;
            for line in border_strokes {
                if line.len() >= 2 {
                    let spts: Vec<Pos2> = line.into_iter().map(to_screen_pt).collect();
                    paint_rounded_stroke(painter, &spts, border, is_closed_solid);
                }
            }

            if !is_editing && !text.is_empty() {
                let pad = 14.0;
                paint_aligned_text(
                    painter,
                    ctx,
                    text,
                    to_screen_pt([pad, pad]),
                    ((*w - pad * 2.0) * vp.camera.zoom).max(20.0),
                    ((*h - pad * 2.0) * vp.camera.zoom).max(20.0),
                    (shape.style.size.font_px() * vp.camera.zoom).max(8.0),
                    egui_font_family(shape.style.font),
                    apply_opacity(theme.foreground(), opacity),
                    TextAlign::Middle,
                    VerticalAlign::Middle,
                );
            }
        }
        ShapeKind::Frame { name, w, h } => {
            let min = vp.world_to_screen(origin);
            let max = vp.world_to_screen([origin[0] + *w, origin[1] + *h]);
            let rect = Rect::from_two_pos(min, max);
            let r = CornerRadius::same(theme.radius.min(10));
            let frame_bg = apply_opacity(
                theme.surface_bg(),
                if theme.light { 0.35 } else { 0.45 } * opacity,
            );
            let frame_border = apply_opacity(theme.surface_border(), opacity);
            painter.rect_filled(rect, r, frame_bg);
            painter.rect_stroke(
                rect,
                r,
                Stroke::new((1.5 * vp.camera.zoom).max(1.0), frame_border),
                StrokeKind::Inside,
            );

            if !is_editing && !name.is_empty() {
                let label = visual_text_auto(name);
                let font = FontId::new(
                    (13.0 * vp.camera.zoom).max(9.0),
                    EguiFontFamily::Proportional,
                );
                let label_col = apply_opacity(theme.readable_muted(), opacity);
                let galley = painter.layout_no_wrap(label, font, label_col);
                let pill_rect = Rect::from_min_size(
                    Pos2::new(rect.min.x, rect.min.y - galley.size().y - 8.0),
                    Vec2::new(galley.size().x + 12.0, galley.size().y + 4.0),
                );
                painter.rect_filled(
                    pill_rect,
                    CornerRadius::same(theme.radius.min(4)),
                    apply_opacity(theme.surface_bg(), opacity),
                );
                painter.galley(
                    Pos2::new(pill_rect.min.x + 6.0, pill_rect.min.y + 2.0),
                    galley,
                    label_col,
                );
            }
        }
        ShapeKind::Text {
            text,
            w,
            auto_size,
            align,
        } => {
            if !is_editing && !text.is_empty() {
                let [tw, th] = estimate_text_size(text, shape.style.size.font_px(), *w, *auto_size);
                paint_aligned_text(
                    painter,
                    ctx,
                    text,
                    to_screen_pt([0.0, 0.0]),
                    (tw * vp.camera.zoom).max(20.0),
                    (th * vp.camera.zoom).max(14.0),
                    (shape.style.size.font_px() * vp.camera.zoom).max(8.0),
                    egui_font_family(shape.style.font),
                    stroke_col,
                    *align,
                    VerticalAlign::Start,
                );
            }
        }
        ShapeKind::Draw {
            points, is_closed, ..
        } => {
            let base_screen_w = shape.style.size.px() * vp.camera.zoom;
            if points.len() == 1 {
                let pt = points[0];
                let w = stroke_width_for_pressure(base_screen_w, pt.p).max(0.5);
                paint_variable_stroke(painter, &[(to_screen(pt.x, pt.y), w)], stroke_col, false);
            } else if points.len() >= 2 {
                let smooth = smooth_freehand_points(points, *is_closed);
                let smooth_xy: Vec<[f32; 2]> = smooth.iter().map(|p| [p.x, p.y]).collect();
                let screen_pts: Vec<Pos2> = smooth_xy.iter().copied().map(to_screen_pt).collect();
                if smooth_xy.len() >= 3 {
                    if let Some(fill) =
                        fill_color_for(theme, shape.style.color, shape.style.fill, opacity)
                    {
                        let center = to_screen_pt(local_b.center());
                        paint_polygon_filled(painter, &screen_pts, fill, center);
                    } else if shape.style.fill == FillStyle::Pattern {
                        let hachure = hachure_lines_for_polygon(&smooth_xy, 9.0);
                        let h_stroke = Stroke::new(
                            (stroke_w * 0.65).max(1.0),
                            apply_opacity(stroke_col, 0.48),
                        );
                        for (a, b) in hachure {
                            paint_rounded_stroke(
                                painter,
                                &[to_screen_pt(a), to_screen_pt(b)],
                                h_stroke,
                                false,
                            );
                        }
                    }
                }
                let to_width_pts = |sub: &[crate::model::DrawPoint]| -> Vec<(Pos2, f32)> {
                    sub.iter()
                        .map(|pt| {
                            (
                                to_screen(pt.x, pt.y),
                                stroke_width_for_pressure(base_screen_w, pt.p).max(0.5),
                            )
                        })
                        .collect()
                };
                match shape.style.dash {
                    DashStyle::Dashed | DashStyle::Dotted => {
                        let (d, g) = dash_lengths(shape.style.dash, shape.style.size.px());
                        for sub in dashed_draw_points(&smooth, d, g, *is_closed) {
                            if sub.len() >= 2 {
                                let wpts = to_width_pts(&sub);
                                paint_variable_stroke(painter, &wpts, stroke_col, false);
                            }
                        }
                    }
                    DashStyle::Draw | DashStyle::Solid => {
                        let wpts = to_width_pts(&smooth);
                        paint_variable_stroke(painter, &wpts, stroke_col, *is_closed);
                    }
                }
            }
        }
        ShapeKind::Line { points } => match shape.style.dash {
            DashStyle::Solid => {
                let spts: Vec<Pos2> = points.iter().copied().map(to_screen_pt).collect();
                paint_rounded_stroke(painter, &spts, stroke, false);
            }
            DashStyle::Dashed | DashStyle::Dotted => {
                let (d, g) = dash_lengths(shape.style.dash, shape.style.size.px());
                for sub in dashed_polyline(points, d, g, false) {
                    if sub.len() >= 2 {
                        let spts: Vec<Pos2> = sub.into_iter().map(to_screen_pt).collect();
                        paint_rounded_stroke(painter, &spts, stroke, false);
                    }
                }
            }
            DashStyle::Draw => {
                for (idx, w) in points.windows(2).enumerate() {
                    let seg_seed = format!("{}_{idx}", shape.id);
                    for poly in styled_segment(
                        &seg_seed,
                        w[0],
                        w[1],
                        shape.style.dash,
                        shape.style.size.px(),
                    ) {
                        if poly.len() >= 2 {
                            let spts: Vec<Pos2> = poly.into_iter().map(to_screen_pt).collect();
                            paint_rounded_stroke(painter, &spts, stroke, false);
                        }
                    }
                }
            }
        },
        ShapeKind::Arrow {
            start,
            end,
            bend,
            routing,
            arrowhead_start,
            arrowhead_end,
            text,
        } => {
            let poly = arrow_polyline_local(*start, *end, *bend, *routing);
            let spts: Vec<Pos2> = if *routing == ArrowRouting::Straight
                && shape.style.dash != DashStyle::Solid
            {
                for sub in styled_segment(
                    &shape.id,
                    *start,
                    *end,
                    shape.style.dash,
                    shape.style.size.px(),
                ) {
                    if sub.len() >= 2 {
                        let pts: Vec<Pos2> = sub.into_iter().map(to_screen_pt).collect();
                        paint_rounded_stroke(painter, &pts, stroke, false);
                    }
                }
                Vec::new()
            } else {
                match shape.style.dash {
                    DashStyle::Dashed | DashStyle::Dotted => {
                        let (d, g) = dash_lengths(shape.style.dash, shape.style.size.px());
                        for sub in dashed_polyline(&poly, d, g, false) {
                            if sub.len() >= 2 {
                                let pts: Vec<Pos2> = sub.into_iter().map(to_screen_pt).collect();
                                paint_rounded_stroke(painter, &pts, stroke, false);
                            }
                        }
                        Vec::new()
                    }
                    _ => poly.iter().copied().map(to_screen_pt).collect(),
                }
            };

            if spts.len() >= 2 {
                paint_rounded_stroke(painter, &spts, stroke, false);
            }

            if poly.len() >= 2 {
                let s0 = to_screen_pt(poly[0]);
                let s1 = to_screen_pt(poly[1]);
                let e0 = to_screen_pt(poly[poly.len() - 2]);
                let e1 = to_screen_pt(poly[poly.len() - 1]);
                let head_sz = (11.0 + shape.style.size.px() * 1.3) * vp.camera.zoom.clamp(0.4, 2.0);
                paint_arrowhead(
                    painter,
                    s1,
                    s0,
                    *arrowhead_start,
                    stroke_col,
                    stroke_w,
                    head_sz,
                );
                paint_arrowhead(
                    painter,
                    e0,
                    e1,
                    *arrowhead_end,
                    stroke_col,
                    stroke_w,
                    head_sz,
                );
            }

            if !is_editing && !text.is_empty() {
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
                let mid = to_screen_pt(mid_local);
                let label = visual_text_auto(text);
                let font = FontId::new(
                    (13.0 * vp.camera.zoom).max(9.0),
                    egui_font_family(shape.style.font),
                );
                let galley = painter.layout_no_wrap(label, font, stroke_col);
                let pill = Rect::from_center_size(mid, galley.size() + Vec2::new(12.0, 6.0));
                painter.rect_filled(
                    pill,
                    CornerRadius::same(theme.radius.min(4)),
                    apply_opacity(theme.background(), 0.92 * opacity),
                );
                painter.rect_stroke(
                    pill,
                    CornerRadius::same(theme.radius.min(4)),
                    Stroke::new(1.0_f32, apply_opacity(stroke_col, 0.35)),
                    StrokeKind::Inside,
                );
                painter.galley(pill.min + Vec2::new(6.0, 3.0), galley, stroke_col);
            }
        }
        ShapeKind::Image {
            asset_id,
            w,
            h,
            alt,
        } => {
            let min = vp.world_to_screen(origin);
            let max = vp.world_to_screen([origin[0] + *w, origin[1] + *h]);
            let rect = Rect::from_two_pos(min, max);
            if let Some(asset) = doc.assets.get(asset_id) {
                if let Some(tex) = textures.get_or_load(ctx, asset_id, &asset.bytes) {
                    painter.image(
                        tex.id(),
                        rect,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        apply_opacity(Color32::WHITE, opacity),
                    );
                    return;
                }
            }
            painter.rect_filled(
                rect,
                CornerRadius::same(theme.radius.min(6)),
                apply_opacity(theme.surface_bg(), opacity),
            );
            painter.rect_stroke(
                rect,
                CornerRadius::same(theme.radius.min(6)),
                Stroke::new(1.0_f32, apply_opacity(theme.muted(), opacity)),
                StrokeKind::Inside,
            );
            let label = if alt.is_empty() {
                "Image"
            } else {
                alt.as_str()
            };
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                FontId::proportional(13.0),
                apply_opacity(theme.readable_muted(), opacity),
            );
        }
        ShapeKind::Group => {}
    }
}

fn paint_rounded_stroke(painter: &Painter, pts: &[Pos2], stroke: Stroke, closed: bool) {
    if pts.is_empty() || stroke.width <= 0.0 || stroke.color == Color32::TRANSPARENT {
        return;
    }

    let mut clean: Vec<Pos2> = Vec::with_capacity(pts.len());
    for &p in pts {
        if clean.last().is_none_or(|&prev| prev.distance(p) >= 0.25) {
            clean.push(p);
        }
    }
    if closed && clean.len() > 2 && clean[0].distance(*clean.last().unwrap()) < 0.25 {
        clean.pop();
    }
    if clean.is_empty() {
        return;
    }

    let ppp = painter.ctx().pixels_per_point().max(1.0);
    let aa = 1.0 / ppp;
    let (color, r_in, r_out) = if stroke.width < aa {
        let alpha = (stroke.width / aa).clamp(0.0, 1.0);
        (apply_opacity(stroke.color, alpha), 0.0_f32, aa)
    } else {
        (
            stroke.color,
            (stroke.width * 0.5 - aa * 0.5).max(0.0),
            stroke.width * 0.5 + aa * 0.5,
        )
    };

    let mut mesh = Mesh::default();

    let emit_fan = |mesh: &mut Mesh, center: Pos2, dirs: &[Vec2]| {
        if dirs.len() < 2 {
            return;
        }
        let c_idx = mesh.vertices.len() as u32;
        mesh.vertices.push(Vertex {
            pos: center,
            uv: egui::epaint::WHITE_UV,
            color,
        });
        if r_in > 0.0 {
            let in_base = mesh.vertices.len() as u32;
            for &d in dirs {
                mesh.vertices.push(Vertex {
                    pos: center + d * r_in,
                    uv: egui::epaint::WHITE_UV,
                    color,
                });
            }
            let out_base = mesh.vertices.len() as u32;
            for &d in dirs {
                mesh.vertices.push(Vertex {
                    pos: center + d * r_out,
                    uv: egui::epaint::WHITE_UV,
                    color: Color32::TRANSPARENT,
                });
            }
            for i in 0..(dirs.len() as u32 - 1) {
                mesh.indices
                    .extend_from_slice(&[c_idx, in_base + i, in_base + i + 1]);
                mesh.indices.extend_from_slice(&[
                    in_base + i,
                    out_base + i,
                    out_base + i + 1,
                    in_base + i,
                    out_base + i + 1,
                    in_base + i + 1,
                ]);
            }
        } else {
            let out_base = mesh.vertices.len() as u32;
            for &d in dirs {
                mesh.vertices.push(Vertex {
                    pos: center + d * r_out,
                    uv: egui::epaint::WHITE_UV,
                    color: Color32::TRANSPARENT,
                });
            }
            for i in 0..(dirs.len() as u32 - 1) {
                mesh.indices
                    .extend_from_slice(&[c_idx, out_base + i, out_base + i + 1]);
            }
        }
    };

    if clean.len() == 1 {
        let steps = ((r_out * 2.0).ceil() as usize).clamp(12, 24);
        let dirs: Vec<Vec2> = (0..=steps)
            .map(|i| {
                let a = (i as f32 / steps as f32) * std::f32::consts::TAU;
                Vec2::new(a.cos(), a.sin())
            })
            .collect();
        emit_fan(&mut mesh, clean[0], &dirs);
        painter.add(mesh);
        return;
    }

    let n_pts = clean.len();
    let seg_count = if closed { n_pts } else { n_pts - 1 };
    let mut dirs = Vec::with_capacity(seg_count);
    let mut norms = Vec::with_capacity(seg_count);
    for i in 0..seg_count {
        let a = clean[i];
        let b = clean[(i + 1) % n_pts];
        let d = (b - a).normalized();
        dirs.push(d);
        norms.push(Vec2::new(-d.y, d.x));
    }

    // Segments: solid core + top/bottom 1px AA feather quads
    for i in 0..seg_count {
        let a = clean[i];
        let b = clean[(i + 1) % n_pts];
        let n = norms[i];
        let base = mesh.vertices.len() as u32;

        if r_in > 0.0 {
            let a_in_p = a + n * r_in;
            let b_in_p = b + n * r_in;
            let b_in_n = b - n * r_in;
            let a_in_n = a - n * r_in;
            let a_out_p = a + n * r_out;
            let b_out_p = b + n * r_out;
            let b_out_n = b - n * r_out;
            let a_out_n = a - n * r_out;

            for pos in [a_in_p, b_in_p, b_in_n, a_in_n] {
                mesh.vertices.push(Vertex {
                    pos,
                    uv: egui::epaint::WHITE_UV,
                    color,
                });
            }
            for pos in [a_out_p, b_out_p, b_out_n, a_out_n] {
                mesh.vertices.push(Vertex {
                    pos,
                    uv: egui::epaint::WHITE_UV,
                    color: Color32::TRANSPARENT,
                });
            }
            // Core quad
            mesh.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            // Top AA quad
            mesh.indices
                .extend_from_slice(&[base, base + 4, base + 5, base, base + 5, base + 1]);
            // Bottom AA quad
            mesh.indices.extend_from_slice(&[
                base + 3,
                base + 2,
                base + 6,
                base + 3,
                base + 6,
                base + 7,
            ]);
        } else {
            for pos in [a, b] {
                mesh.vertices.push(Vertex {
                    pos,
                    uv: egui::epaint::WHITE_UV,
                    color,
                });
            }
            for pos in [a + n * r_out, b + n * r_out, b - n * r_out, a - n * r_out] {
                mesh.vertices.push(Vertex {
                    pos,
                    uv: egui::epaint::WHITE_UV,
                    color: Color32::TRANSPARENT,
                });
            }
            // Top AA quad
            mesh.indices
                .extend_from_slice(&[base, base + 2, base + 3, base, base + 3, base + 1]);
            // Bottom AA quad
            mesh.indices
                .extend_from_slice(&[base, base + 1, base + 4, base, base + 4, base + 5]);
        }
    }

    // Semicircle end caps for open paths
    if !closed {
        let cap_steps = ((r_out * 1.5).ceil() as usize).clamp(8, 20);
        let d0 = dirs[0];
        let n0 = norms[0];
        let start_dirs: Vec<Vec2> = (0..=cap_steps)
            .map(|k| {
                let theta = (k as f32 / cap_steps as f32) * std::f32::consts::PI;
                n0 * theta.cos() - d0 * theta.sin()
            })
            .collect();
        emit_fan(&mut mesh, clean[0], &start_dirs);

        let dl = dirs[seg_count - 1];
        let nl = norms[seg_count - 1];
        let end_dirs: Vec<Vec2> = (0..=cap_steps)
            .map(|k| {
                let theta = (k as f32 / cap_steps as f32) * std::f32::consts::PI;
                -nl * theta.cos() + dl * theta.sin()
            })
            .collect();
        emit_fan(&mut mesh, clean[n_pts - 1], &end_dirs);
    }

    // Round joins at vertices
    let join_start = if closed { 0 } else { 1 };
    let join_end = if closed { n_pts } else { n_pts - 1 };
    for (i, &center_pt) in clean.iter().enumerate().take(join_end).skip(join_start) {
        let prev_seg = if i == 0 { seg_count - 1 } else { i - 1 };
        let next_seg = i;
        let d_in = dirs[prev_seg];
        let d_out = dirs[next_seg];
        let n_in = norms[prev_seg];
        let n_out = norms[next_seg];
        let dot = d_in.dot(d_out);
        if dot > 0.9999 {
            continue;
        }
        if dot < -0.999 {
            let cap_steps = ((r_out * 1.5).ceil() as usize).clamp(8, 20);
            let dirs_180: Vec<Vec2> = (0..=cap_steps)
                .map(|k| {
                    let theta = (k as f32 / cap_steps as f32) * std::f32::consts::PI;
                    -n_in * theta.cos() + d_in * theta.sin()
                })
                .collect();
            emit_fan(&mut mesh, center_pt, &dirs_180);
            continue;
        }
        let cross = d_in.x * d_out.y - d_in.y * d_out.x;
        let (start_n, end_n) = if cross > 0.0 {
            (-n_in, -n_out)
        } else {
            (n_in, n_out)
        };
        let angle = dot.clamp(-1.0, 1.0).acos();
        let sin_a = angle.sin();
        let steps = ((angle * r_out / 1.5).ceil() as usize).clamp(2, 16);
        let join_dirs: Vec<Vec2> = (0..=steps)
            .map(|k| {
                let t = k as f32 / steps as f32;
                if sin_a > 1e-3 {
                    let w0 = ((1.0 - t) * angle).sin() / sin_a;
                    let w1 = (t * angle).sin() / sin_a;
                    (start_n * w0 + end_n * w1).normalized()
                } else {
                    (start_n * (1.0 - t) + end_n * t).normalized()
                }
            })
            .collect();
        emit_fan(&mut mesh, center_pt, &join_dirs);
    }

    painter.add(mesh);
}

fn paint_variable_stroke(painter: &Painter, pts: &[(Pos2, f32)], color: Color32, closed: bool) {
    if pts.is_empty() || color == Color32::TRANSPARENT {
        return;
    }

    let mut clean: Vec<(Pos2, f32)> = Vec::with_capacity(pts.len());
    for &(p, w) in pts {
        if clean
            .last()
            .is_none_or(|&(prev, _)| prev.distance(p) >= 0.25)
        {
            clean.push((p, w));
        }
    }
    if closed && clean.len() > 2 && clean[0].0.distance(clean.last().unwrap().0) < 0.25 {
        clean.pop();
    }
    if clean.is_empty() {
        return;
    }

    let ppp = painter.ctx().pixels_per_point().max(1.0);
    let aa = 1.0 / ppp;
    struct PtStyle {
        col: Color32,
        r_in: f32,
        r_out: f32,
        r_nom: f32,
    }
    let styles: Vec<PtStyle> = clean
        .iter()
        .map(|&(_, w)| {
            let w = w.max(0.0);
            if w < aa {
                let alpha = (w / aa).clamp(0.0, 1.0);
                PtStyle {
                    col: apply_opacity(color, alpha),
                    r_in: 0.0,
                    r_out: aa,
                    r_nom: aa * 0.5,
                }
            } else {
                PtStyle {
                    col: color,
                    r_in: (w * 0.5 - aa * 0.5).max(0.0),
                    r_out: w * 0.5 + aa * 0.5,
                    r_nom: w * 0.5,
                }
            }
        })
        .collect();

    let mut mesh = Mesh::default();

    let emit_fan = |mesh: &mut Mesh, center: Pos2, st: &PtStyle, dirs: &[Vec2]| {
        if dirs.len() < 2 {
            return;
        }
        let c_idx = mesh.vertices.len() as u32;
        mesh.vertices.push(Vertex {
            pos: center,
            uv: egui::epaint::WHITE_UV,
            color: st.col,
        });
        if st.r_in > 0.0 {
            let in_base = mesh.vertices.len() as u32;
            for &d in dirs {
                mesh.vertices.push(Vertex {
                    pos: center + d * st.r_in,
                    uv: egui::epaint::WHITE_UV,
                    color: st.col,
                });
            }
            let out_base = mesh.vertices.len() as u32;
            for &d in dirs {
                mesh.vertices.push(Vertex {
                    pos: center + d * st.r_out,
                    uv: egui::epaint::WHITE_UV,
                    color: Color32::TRANSPARENT,
                });
            }
            for i in 0..(dirs.len() as u32 - 1) {
                mesh.indices
                    .extend_from_slice(&[c_idx, in_base + i, in_base + i + 1]);
                mesh.indices.extend_from_slice(&[
                    in_base + i,
                    out_base + i,
                    out_base + i + 1,
                    in_base + i,
                    out_base + i + 1,
                    in_base + i + 1,
                ]);
            }
        } else {
            let out_base = mesh.vertices.len() as u32;
            for &d in dirs {
                mesh.vertices.push(Vertex {
                    pos: center + d * st.r_out,
                    uv: egui::epaint::WHITE_UV,
                    color: Color32::TRANSPARENT,
                });
            }
            for i in 0..(dirs.len() as u32 - 1) {
                mesh.indices
                    .extend_from_slice(&[c_idx, out_base + i, out_base + i + 1]);
            }
        }
    };

    if clean.len() == 1 {
        let st = &styles[0];
        let steps = ((st.r_out * 2.0).ceil() as usize).clamp(12, 24);
        let dirs: Vec<Vec2> = (0..=steps)
            .map(|i| {
                let a = (i as f32 / steps as f32) * std::f32::consts::TAU;
                Vec2::new(a.cos(), a.sin())
            })
            .collect();
        emit_fan(&mut mesh, clean[0].0, st, &dirs);
        painter.add(mesh);
        return;
    }

    let n_pts = clean.len();
    let seg_count = if closed { n_pts } else { n_pts - 1 };

    struct SegGeom {
        u: Vec2,
        n: Vec2,
        phi: f32,
        n_pos: Vec2,
        n_neg: Vec2,
        swallowed: bool,
    }

    let mut segs = Vec::with_capacity(seg_count);
    for i in 0..seg_count {
        let j = (i + 1) % n_pts;
        let a = clean[i].0;
        let b = clean[j].0;
        let diff = b - a;
        let d = diff.length().max(1e-4);
        let u = diff / d;
        let n = Vec2::new(-u.y, u.x);
        let raw_sin = (styles[i].r_nom - styles[j].r_nom) / d;
        let swallowed = raw_sin.abs() >= 0.95;
        let sin_phi = raw_sin.clamp(-0.95, 0.95);
        let phi = sin_phi.asin();
        let cos_phi = (1.0 - sin_phi * sin_phi).sqrt();
        let n_pos = n * cos_phi + u * sin_phi;
        let n_neg = -n * cos_phi + u * sin_phi;
        segs.push(SegGeom {
            u,
            n,
            phi,
            n_pos,
            n_neg,
            swallowed,
        });
    }

    let emit_full_disc = |mesh: &mut Mesh, center: Pos2, st: &PtStyle| {
        let steps = ((st.r_out * 2.0).ceil() as usize).clamp(12, 24);
        let dirs: Vec<Vec2> = (0..=steps)
            .map(|k| {
                let a = (k as f32 / steps as f32) * std::f32::consts::TAU;
                Vec2::new(a.cos(), a.sin())
            })
            .collect();
        emit_fan(mesh, center, st, &dirs);
    };

    let emit_rotated_fan =
        |mesh: &mut Mesh, center: Pos2, st: &PtStyle, from_n: Vec2, delta_angle: f32| {
            let steps = ((delta_angle.abs() * st.r_out / 1.5).ceil() as usize).clamp(2, 24);
            let dirs: Vec<Vec2> = (0..=steps)
                .map(|k| {
                    let a = delta_angle * (k as f32 / steps as f32);
                    let (s, c) = a.sin_cos();
                    Vec2::new(from_n.x * c - from_n.y * s, from_n.x * s + from_n.y * c).normalized()
                })
                .collect();
            emit_fan(mesh, center, st, &dirs);
        };

    for (i, sg) in segs.iter().enumerate() {
        let j = (i + 1) % n_pts;
        let a = clean[i].0;
        let b = clean[j].0;
        let sa = &styles[i];
        let sb = &styles[j];
        if sg.swallowed {
            emit_full_disc(&mut mesh, a, sa);
            emit_full_disc(&mut mesh, b, sb);
            continue;
        }
        let base = mesh.vertices.len() as u32;

        // Spine-split 10-vertex segment: endpoints `a` and `b` are included on the centerline
        // so tapered trapezoids always meet cleanly at segment boundaries with zero slits.
        let inner = [
            (a, sa.col),
            (b, sb.col),
            (a + sg.n_pos * sa.r_in, sa.col),
            (b + sg.n_pos * sb.r_in, sb.col),
            (b + sg.n_neg * sb.r_in, sb.col),
            (a + sg.n_neg * sa.r_in, sa.col),
        ];
        for (pos, col) in inner {
            mesh.vertices.push(Vertex {
                pos,
                uv: egui::epaint::WHITE_UV,
                color: col,
            });
        }
        let outer = [
            a + sg.n_pos * sa.r_out,
            b + sg.n_pos * sb.r_out,
            b + sg.n_neg * sb.r_out,
            a + sg.n_neg * sb.r_out,
        ];
        for pos in outer {
            mesh.vertices.push(Vertex {
                pos,
                uv: egui::epaint::WHITE_UV,
                color: Color32::TRANSPARENT,
            });
        }

        // Top core quad (`a -> a_pos -> b_pos -> b`)
        mesh.indices
            .extend_from_slice(&[base, base + 2, base + 3, base, base + 3, base + 1]);
        // Bottom core quad (`a -> b -> b_neg -> a_neg`)
        mesh.indices
            .extend_from_slice(&[base, base + 1, base + 4, base, base + 4, base + 5]);
        // Top AA feather quad
        mesh.indices.extend_from_slice(&[
            base + 2,
            base + 6,
            base + 7,
            base + 2,
            base + 7,
            base + 3,
        ]);
        // Bottom AA feather quad
        mesh.indices.extend_from_slice(&[
            base + 5,
            base + 4,
            base + 8,
            base + 5,
            base + 8,
            base + 9,
        ]);
    }

    if !closed {
        let s0 = &styles[0];
        let sg0 = &segs[0];
        if sg0.swallowed {
            emit_full_disc(&mut mesh, clean[0].0, s0);
        } else {
            let cap_steps0 = ((s0.r_out * 1.5).ceil() as usize).clamp(8, 20);
            let a0_start = std::f32::consts::FRAC_PI_2 - sg0.phi;
            let a0_end = 3.0 * std::f32::consts::FRAC_PI_2 + sg0.phi;
            let start_dirs: Vec<Vec2> = (0..=cap_steps0)
                .map(|k| {
                    let t = k as f32 / cap_steps0 as f32;
                    let a = a0_start + (a0_end - a0_start) * t;
                    sg0.u * a.cos() + sg0.n * a.sin()
                })
                .collect();
            emit_fan(&mut mesh, clean[0].0, s0, &start_dirs);
        }

        let sl = &styles[n_pts - 1];
        let sgl = &segs[seg_count - 1];
        if sgl.swallowed {
            emit_full_disc(&mut mesh, clean[n_pts - 1].0, sl);
        } else {
            let cap_stepsl = ((sl.r_out * 1.5).ceil() as usize).clamp(8, 20);
            let al_end = std::f32::consts::FRAC_PI_2 - sgl.phi;
            let al_start = -al_end;
            let end_dirs: Vec<Vec2> = (0..=cap_stepsl)
                .map(|k| {
                    let t = k as f32 / cap_stepsl as f32;
                    let a = al_start + (al_end - al_start) * t;
                    sgl.u * a.cos() + sgl.n * a.sin()
                })
                .collect();
            emit_fan(&mut mesh, clean[n_pts - 1].0, sl, &end_dirs);
        }
    }

    let join_start = if closed { 0 } else { 1 };
    let join_end = if closed { n_pts } else { n_pts - 1 };
    for i in join_start..join_end {
        let prev_seg = if i == 0 { seg_count - 1 } else { i - 1 };
        let next_seg = i;
        let prev = &segs[prev_seg];
        let next = &segs[next_seg];
        let st = &styles[i];
        let center_pt = clean[i].0;

        if prev.swallowed || next.swallowed || prev.u.dot(next.u) < -0.999 {
            emit_full_disc(&mut mesh, center_pt, st);
            continue;
        }

        let turn = (prev.u.x * next.u.y - prev.u.y * next.u.x).atan2(prev.u.dot(next.u));
        let delta_pos = turn + prev.phi - next.phi;
        if delta_pos < -1e-4 {
            emit_rotated_fan(&mut mesh, center_pt, st, prev.n_pos, delta_pos);
        }
        let delta_neg = turn + next.phi - prev.phi;
        if delta_neg > 1e-4 {
            emit_rotated_fan(&mut mesh, center_pt, st, prev.n_neg, delta_neg);
        }
    }

    painter.add(mesh);
}

fn paint_polygon_filled(painter: &Painter, pts: &[Pos2], fill: Color32, center: Pos2) {
    if pts.len() < 3 {
        return;
    }
    let mut mesh = Mesh::default();
    let center_idx = mesh.vertices.len() as u32;
    mesh.vertices.push(Vertex {
        pos: center,
        uv: egui::epaint::WHITE_UV,
        color: fill,
    });
    for &p in pts {
        mesh.vertices.push(Vertex {
            pos: p,
            uv: egui::epaint::WHITE_UV,
            color: fill,
        });
    }
    let n = pts.len() as u32;
    for i in 0..n {
        let a = center_idx + 1 + i;
        let b = center_idx + 1 + ((i + 1) % n);
        mesh.indices.extend_from_slice(&[center_idx, a, b]);
    }
    painter.add(mesh);
}

#[allow(clippy::too_many_arguments)]
fn paint_aligned_text(
    painter: &Painter,
    _ctx: &egui::Context,
    text: &str,
    top_left: Pos2,
    box_w: f32,
    box_h: f32,
    font_px: f32,
    family: EguiFontFamily,
    color: Color32,
    align: TextAlign,
    vertical_align: VerticalAlign,
) {
    let visual = visual_text_auto(text);
    let egui_align = match align {
        TextAlign::Start => Align::LEFT,
        TextAlign::Middle => Align::Center,
        TextAlign::End => Align::RIGHT,
    };
    let mut job = egui::text::LayoutJob::simple(visual, FontId::new(font_px, family), color, box_w);
    job.halign = egui_align;
    let galley = painter.layout_job(job);
    let gsize = galley.size();

    let x = match align {
        TextAlign::Start => top_left.x,
        TextAlign::Middle => top_left.x + (box_w - gsize.x) * 0.5,
        TextAlign::End => top_left.x + (box_w - gsize.x),
    };
    let y = match vertical_align {
        VerticalAlign::Start => top_left.y,
        VerticalAlign::Middle => top_left.y + ((box_h - gsize.y) * 0.5).max(0.0),
        VerticalAlign::End => top_left.y + (box_h - gsize.y).max(0.0),
    };
    // Note: `painter.galley` renders already-aligned `galley` relative to `pos` for left-aligned,
    // and when `job.halign` is `Center` / `RIGHT` in egui, galley rows are positioned relative to `wrap_width` [0..box_w]!
    let draw_x = match align {
        TextAlign::Start => top_left.x,
        TextAlign::Middle => top_left.x + box_w * 0.5,
        TextAlign::End => top_left.x + box_w,
    };
    let _ = x;
    painter.galley(Pos2::new(draw_x, y), galley, color);
}

fn paint_arrowhead(
    painter: &Painter,
    from: Pos2,
    tip: Pos2,
    head: Arrowhead,
    color: Color32,
    stroke_w: f32,
    size: f32,
) {
    let dx = tip.x - from.x;
    let dy = tip.y - from.y;
    let len = dx.hypot(dy);
    if len < 1e-3 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let nx = -uy;
    let ny = ux;

    match head {
        Arrowhead::None => {}
        Arrowhead::Arrow => {
            let p1 = Pos2::new(
                tip.x - ux * size + nx * size * 0.52,
                tip.y - uy * size + ny * size * 0.52,
            );
            let p2 = Pos2::new(
                tip.x - ux * size - nx * size * 0.52,
                tip.y - uy * size - ny * size * 0.52,
            );
            paint_rounded_stroke(painter, &[p1, tip, p2], Stroke::new(stroke_w, color), false);
        }
        Arrowhead::Triangle => {
            let p1 = Pos2::new(
                tip.x - ux * size + nx * size * 0.48,
                tip.y - uy * size + ny * size * 0.48,
            );
            let p2 = Pos2::new(
                tip.x - ux * size - nx * size * 0.48,
                tip.y - uy * size - ny * size * 0.48,
            );
            paint_polygon_filled(painter, &[tip, p1, p2], color, tip);
        }
        Arrowhead::Dot => {
            painter.circle_filled(tip, size * 0.34, color);
        }
        Arrowhead::Diamond => {
            let half = size * 0.55;
            let p_mid = Pos2::new(tip.x - ux * half, tip.y - uy * half);
            let p_back = Pos2::new(tip.x - ux * half * 2.0, tip.y - uy * half * 2.0);
            let p1 = Pos2::new(p_mid.x + nx * half * 0.6, p_mid.y + ny * half * 0.6);
            let p2 = Pos2::new(p_mid.x - nx * half * 0.6, p_mid.y - ny * half * 0.6);
            paint_polygon_filled(painter, &[tip, p1, p_back, p2], color, p_mid);
        }
    }
}

fn paint_selection_overlay(
    painter: &Painter,
    vp: ViewportTransform,
    page: &Page,
    theme: &ThemeSnapshot,
    selected_ids: &HashSet<String>,
) {
    let accent = theme.accent();
    let bg = theme.background();

    if selected_ids.len() == 1 {
        if let Some(id) = selected_ids.iter().next() {
            if let Some(s) = page.shape(id) {
                if let ShapeKind::Arrow {
                    start,
                    end,
                    bend,
                    routing,
                    ..
                } = &s.kind
                {
                    let origin = shape_world_origin(page, s);
                    let p_start = vp.world_to_screen([origin[0] + start[0], origin[1] + start[1]]);
                    let p_end = vp.world_to_screen([origin[0] + end[0], origin[1] + end[1]]);
                    let mid_local = if matches!(routing, ArrowRouting::Curved) && bend.abs() >= 0.5
                    {
                        let ctrl = arrow_curve_control(*start, *end, *bend);
                        eval_quad_bezier(*start, ctrl, *end, 0.5)
                    } else {
                        [(start[0] + end[0]) * 0.5, (start[1] + end[1]) * 0.5]
                    };
                    let p_mid =
                        vp.world_to_screen([origin[0] + mid_local[0], origin[1] + mid_local[1]]);

                    for ep in [p_start, p_end] {
                        painter.circle_filled(ep, 5.5, bg);
                        painter.circle_stroke(ep, 5.5, Stroke::new(1.8_f32, accent));
                    }
                    painter.circle_filled(p_mid, 4.5, bg);
                    painter.circle_stroke(p_mid, 4.5, Stroke::new(1.6_f32, accent));
                    return;
                }
            }
        }
    }

    let mut combined: Option<Aabb> = None;
    for id in selected_ids {
        if let Some(s) = page.shape(id) {
            let b = shape_world_bounds(page, s);
            combined = Some(match combined {
                Some(acc) => acc.union(b),
                None => b,
            });
        }
    }
    let Some(bounds) = combined else {
        return;
    };
    let rect = vp.world_aabb_to_screen(bounds);
    painter.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.5_f32, accent),
        StrokeKind::Outside,
    );

    let handle_points = [
        rect.left_top(),
        rect.center_top(),
        rect.right_top(),
        rect.right_center(),
        rect.right_bottom(),
        rect.center_bottom(),
        rect.left_bottom(),
        rect.left_center(),
    ];
    for p in handle_points {
        let hr = Rect::from_center_size(p, Vec2::splat(8.0));
        painter.rect_filled(hr, CornerRadius::same(2), bg);
        painter.rect_stroke(
            hr,
            CornerRadius::same(2),
            Stroke::new(1.5_f32, accent),
            StrokeKind::Outside,
        );
    }

    // Rotation handle above top center.
    let top = rect.center_top();
    let rot_pos = Pos2::new(top.x, top.y - 22.0);
    painter.line_segment([top, rot_pos], Stroke::new(1.2_f32, accent));
    painter.circle_filled(rot_pos, 4.5, bg);
    painter.circle_stroke(rot_pos, 4.5, Stroke::new(1.5_f32, accent));
}

fn paint_dashed_screen_line(
    painter: &Painter,
    a: Pos2,
    b: Pos2,
    stroke: Stroke,
    dash: f32,
    gap: f32,
) {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let total = dx.hypot(dy);
    if total < 1.0 {
        return;
    }
    let ux = dx / total;
    let uy = dy / total;
    let mut d = 0.0;
    while d < total {
        let end = (d + dash).min(total);
        painter.line_segment(
            [
                Pos2::new(a.x + ux * d, a.y + uy * d),
                Pos2::new(a.x + ux * end, a.y + uy * end),
            ],
            stroke,
        );
        d += dash + gap;
    }
}

pub fn comment_pin_world_pos(page: &Page, anchor: &CommentAnchor) -> [f32; 2] {
    match anchor {
        CommentAnchor::Page { x, y } => [*x, *y],
        CommentAnchor::Shape { shape_id, offset } => {
            if let Some(s) = page.shape(shape_id) {
                let b = shape_world_bounds(page, s);
                [b.max_x + offset[0], b.min_y + offset[1]]
            } else {
                *offset
            }
        }
    }
}

fn paint_comment_pins(
    painter: &Painter,
    vp: ViewportTransform,
    doc: &Document,
    page: &Page,
    theme: &ThemeSnapshot,
    selected_comment_id: Option<&str>,
) {
    for (idx, thread) in doc
        .comments
        .iter()
        .filter(|c| c.page_id == page.id)
        .enumerate()
    {
        let wp = comment_pin_world_pos(page, &thread.anchor);
        let sp = vp.world_to_screen(wp);
        let is_selected = selected_comment_id == Some(thread.id.as_str());
        let fill = if thread.resolved {
            apply_opacity(theme.muted(), 0.7)
        } else if is_selected {
            theme.accent()
        } else {
            theme.palette_color(PaletteColor::Blue)
        };
        let fg = ThemeSnapshot::contrast_fg_for(fill);
        let r = if is_selected { 13.0 } else { 11.0 };
        painter.circle_filled(sp, r, fill);
        painter.circle_stroke(sp, r, Stroke::new(1.5_f32, theme.background()));
        painter.text(
            sp,
            egui::Align2::CENTER_CENTER,
            format!("{}", idx + 1),
            FontId::proportional(11.0),
            fg,
        );
    }
}

fn paint_minimap(
    painter: &Painter,
    canvas_rect: Rect,
    vp: ViewportTransform,
    page: &Page,
    theme: &ThemeSnapshot,
    rtl_ui: bool,
    bottom_clearance: f32,
) {
    let compact = canvas_rect.width() < 760.0;
    let map_w = if compact { 136.0 } else { 172.0 };
    let map_h = if compact { 88.0 } else { 112.0 };
    let margin = 16.0;
    let bottom_pad = bottom_clearance.max(60.0);
    if canvas_rect.height() < bottom_pad + map_h + 72.0 || canvas_rect.width() < map_w + 48.0 {
        return;
    }
    let min_x = if rtl_ui {
        canvas_rect.right() - margin - map_w
    } else {
        canvas_rect.left() + margin
    };
    let min_y = canvas_rect.bottom() - bottom_pad - map_h;
    let map_rect = Rect::from_min_size(Pos2::new(min_x, min_y), Vec2::new(map_w, map_h));

    let radius = CornerRadius::same(theme.radius.min(8));
    painter.rect_filled(map_rect, radius, apply_opacity(theme.surface_bg(), 0.92));
    painter.rect_stroke(
        map_rect,
        radius,
        Stroke::new(1.0_f32, theme.surface_border()),
        StrokeKind::Inside,
    );

    let view_tl = vp.screen_to_world(canvas_rect.min);
    let view_br = vp.screen_to_world(canvas_rect.max);
    let view_aabb = Aabb::from_xywh(
        view_tl[0],
        view_tl[1],
        view_br[0] - view_tl[0],
        view_br[1] - view_tl[1],
    );
    let world_bounds = crate::model::geometry::page_content_bounds(page)
        .map(|b| b.union(view_aabb).expand(120.0))
        .unwrap_or_else(|| view_aabb.expand(200.0));

    let pad = 8.0;
    let inner = map_rect.shrink(pad);
    let scale = (inner.width() / world_bounds.width().max(1.0))
        .min(inner.height() / world_bounds.height().max(1.0));
    let world_center = world_bounds.center();
    let map_center = inner.center();

    let to_map = |wp: [f32; 2]| -> Pos2 {
        Pos2::new(
            map_center.x + (wp[0] - world_center[0]) * scale,
            map_center.y + (wp[1] - world_center[1]) * scale,
        )
    };

    for s in &page.shapes {
        if matches!(s.kind, ShapeKind::Group) {
            continue;
        }
        let b = shape_world_bounds(page, s);
        let r = Rect::from_two_pos(to_map([b.min_x, b.min_y]), to_map([b.max_x, b.max_y]));
        let c = apply_opacity(theme.palette_color(s.style.color), 0.7);
        painter.rect_filled(r, CornerRadius::ZERO, c);
    }

    let vr = Rect::from_two_pos(
        to_map([view_aabb.min_x, view_aabb.min_y]),
        to_map([view_aabb.max_x, view_aabb.max_y]),
    )
    .intersect(inner);
    painter.rect_filled(vr, CornerRadius::ZERO, apply_opacity(theme.accent(), 0.14));
    painter.rect_stroke(
        vr,
        CornerRadius::ZERO,
        Stroke::new(1.2_f32, theme.accent()),
        StrokeKind::Inside,
    );
}
