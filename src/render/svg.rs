use base64::{engine::general_purpose::STANDARD, Engine as _};
use egui::Color32;
use std::fmt::Write as _;

use crate::model::geometry::{
    arrow_curve_control, arrow_polyline_local, eval_quad_bezier, page_content_bounds,
    shape_local_bounds, shape_world_origin, Aabb,
};
use crate::model::sketch::{
    dash_lengths, dashed_draw_points, dashed_polyline, geo_fill_polygon, geo_stroke_polylines,
    hachure_lines_for_polygon, has_non_default_pressure, smooth_freehand_points,
    stroke_width_for_pressure, styled_segment, variable_stroke_outline_contours,
};
use crate::model::{
    ArrowRouting, Arrowhead, DashStyle, Document, FillStyle, FontFamily, GeoKind, PaletteColor,
    Shape, ShapeKind, TextAlign, VerticalAlign,
};
use crate::omarchy::ThemeSnapshot;

fn hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

fn polyline_d(pts: &[[f32; 2]], close: bool) -> String {
    if pts.is_empty() {
        return String::new();
    }
    let mut d = format!("M {:.2} {:.2}", pts[0][0], pts[0][1]);
    for p in &pts[1..] {
        let _ = write!(&mut d, " L {:.2} {:.2}", p[0], p[1]);
    }
    if close {
        d.push_str(" Z");
    }
    d
}

fn svg_font_family(font: FontFamily) -> &'static str {
    match font {
        FontFamily::Draw => "'L Handwriting', Caveat, Virgil, Noto Sans, sans-serif",
        FontFamily::Sans => "Noto Sans, sans-serif",
        FontFamily::Serif => "Noto Serif, Georgia, serif",
        FontFamily::Mono => "Liberation Mono, monospace",
    }
}

fn fill_attr(theme: &ThemeSnapshot, color: PaletteColor, fill: FillStyle) -> (String, f32) {
    let base = theme.palette_color(color);
    match fill {
        FillStyle::None | FillStyle::Pattern => ("none".to_string(), 0.0),
        FillStyle::Semi => (hex(base), 0.22),
        FillStyle::Solid => (hex(base), 0.92),
    }
}

/// Exports a document page (or `bounds_opt`) as a standalone SVG string using the active theme.
pub fn export_svg(
    doc: &Document,
    page_id: Option<&str>,
    theme: &ThemeSnapshot,
    bounds_opt: Option<Aabb>,
) -> Result<String, String> {
    let page = match page_id {
        Some(pid) => doc
            .page(pid)
            .ok_or_else(|| format!("Page '{pid}' not found"))?,
        None => doc
            .active_page()
            .ok_or_else(|| "Document has no active page".to_string())?,
    };

    let content = bounds_opt
        .or_else(|| page_content_bounds(page))
        .unwrap_or_else(|| Aabb::from_xywh(0.0, 0.0, 800.0, 600.0));
    let view = content.expand(32.0);
    let w = view.width().max(1.0);
    let h = view.height().max(1.0);

    let mut out = String::new();
    let _ = writeln!(
        &mut out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{:.2} {:.2} {:.2} {:.2}" width="{:.0}" height="{:.0}">"#,
        view.min_x, view.min_y, w, h, w, h
    );
    let _ = writeln!(
        &mut out,
        r#"  <rect x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" fill="{}" />"#,
        view.min_x,
        view.min_y,
        w,
        h,
        hex(theme.background())
    );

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
        write_shape_svg(&mut out, doc, page, shape, theme);
    }

    out.push_str("</svg>\n");
    Ok(out)
}

fn write_shape_svg(
    out: &mut String,
    doc: &Document,
    page: &crate::model::Page,
    shape: &Shape,
    theme: &ThemeSnapshot,
) {
    let origin = shape_world_origin(page, shape);
    let local_b = shape_local_bounds(page, shape);
    let rot_deg = shape.rotation.to_degrees();
    let cx = local_b.center()[0];
    let cy = local_b.center()[1];
    let transform = if rot_deg.abs() > 0.01 {
        format!(
            "translate({:.2} {:.2}) rotate({:.2} {:.2} {:.2})",
            origin[0], origin[1], rot_deg, cx, cy
        )
    } else {
        format!("translate({:.2} {:.2})", origin[0], origin[1])
    };

    let stroke_col = hex(theme.palette_color(shape.style.color));
    let stroke_w = shape.style.size.px();

    let _ = writeln!(
        out,
        r#"  <g transform="{transform}" opacity="{:.3}">"#,
        shape.opacity
    );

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
            let (fill_hex, fill_op) = fill_attr(theme, shape.style.color, shape.style.fill);
            if fill_op > 0.0 {
                let _ = writeln!(
                    out,
                    r#"    <path d="{}" fill="{fill_hex}" fill-opacity="{fill_op:.2}" stroke="none" />"#,
                    polyline_d(&poly, true)
                );
            } else if shape.style.fill == FillStyle::Pattern {
                for (a, b) in hachure_lines_for_polygon(&poly, 9.0) {
                    let _ = writeln!(
                        out,
                        r#"    <line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}" stroke="{stroke_col}" stroke-opacity="0.48" stroke-width="{:.2}" stroke-linecap="round" />"#,
                        a[0],
                        a[1],
                        b[0],
                        b[1],
                        (stroke_w * 0.65).max(1.0)
                    );
                }
            }
            for seg in geo_stroke_polylines(&shape.id, *geo, *w, *h, shape.style.dash, stroke_w) {
                if seg.len() >= 2 {
                    let _ = writeln!(
                        out,
                        r#"    <path d="{}" fill="none" stroke="{stroke_col}" stroke-width="{stroke_w:.2}" stroke-linecap="round" stroke-linejoin="round" />"#,
                        polyline_d(&seg, false)
                    );
                }
            }
            if !text.is_empty() {
                let text_col = if shape.style.fill == FillStyle::Solid {
                    let base = theme.palette_color(shape.style.color);
                    if crate::omarchy::theme::relative_luminance([base.r(), base.g(), base.b()])
                        > 0.22
                    {
                        "#161618".to_string()
                    } else {
                        "#f8f8fa".to_string()
                    }
                } else {
                    hex(theme.foreground())
                };
                write_svg_text_block(
                    out,
                    text,
                    12.0,
                    12.0,
                    (*w - 24.0).max(20.0),
                    (*h - 24.0).max(16.0),
                    shape.style.size.font_px(),
                    svg_font_family(shape.style.font),
                    &text_col,
                    *align,
                    *vertical_align,
                );
            }
        }
        ShapeKind::Note { text, w, h } => {
            let note_fill = hex(theme.note_bg(shape.style.color));
            let _ = writeln!(
                out,
                r#"    <rect x="0" y="0" width="{w:.2}" height="{h:.2}" rx="4" fill="{note_fill}" stroke="none" />"#,
            );
            for seg in
                geo_stroke_polylines(&shape.id, GeoKind::Rectangle, *w, *h, shape.style.dash, 1.4)
            {
                if seg.len() >= 2 {
                    let _ = writeln!(
                        out,
                        r#"    <path d="{}" fill="none" stroke="{stroke_col}" stroke-opacity="0.55" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />"#,
                        polyline_d(&seg, false)
                    );
                }
            }
            if !text.is_empty() {
                write_svg_text_block(
                    out,
                    text,
                    14.0,
                    14.0,
                    (*w - 28.0).max(20.0),
                    (*h - 28.0).max(20.0),
                    shape.style.size.font_px(),
                    svg_font_family(shape.style.font),
                    &hex(theme.foreground()),
                    TextAlign::Middle,
                    VerticalAlign::Middle,
                );
            }
        }
        ShapeKind::Frame { name, w, h } => {
            let r = theme.radius.min(10);
            let _ = writeln!(
                out,
                r#"    <rect x="0" y="0" width="{w:.2}" height="{h:.2}" rx="{r}" fill="{}" fill-opacity="0.4" stroke="{}" stroke-width="1.5" />"#,
                hex(theme.surface_bg()),
                hex(theme.surface_border())
            );
            if !name.is_empty() {
                let _ = writeln!(
                    out,
                    r#"    <text x="6" y="-6" font-family="Noto Sans, sans-serif" font-size="13" fill="{}">{}</text>"#,
                    hex(theme.muted()),
                    escape_xml(name)
                );
            }
        }
        ShapeKind::Text { text, w, align, .. } => {
            if !text.is_empty() {
                write_svg_text_block(
                    out,
                    text,
                    0.0,
                    0.0,
                    *w,
                    local_b.height(),
                    shape.style.size.font_px(),
                    svg_font_family(shape.style.font),
                    &stroke_col,
                    *align,
                    VerticalAlign::Start,
                );
            }
        }
        ShapeKind::Draw {
            points, is_closed, ..
        } => {
            if points.len() == 1 {
                let r = stroke_width_for_pressure(stroke_w, points[0].p) * 0.5;
                let _ = writeln!(
                    out,
                    r#"    <circle cx="{:.2}" cy="{:.2}" r="{:.2}" fill="{stroke_col}" />"#,
                    points[0].x, points[0].y, r
                );
            } else if points.len() >= 2 {
                let smooth = smooth_freehand_points(points, *is_closed);
                let smooth_xy: Vec<[f32; 2]> = smooth.iter().map(|p| [p.x, p.y]).collect();
                if smooth_xy.len() >= 3 {
                    let (fill_hex, fill_op) = fill_attr(theme, shape.style.color, shape.style.fill);
                    if fill_op > 0.0 {
                        let _ = writeln!(
                            out,
                            r#"    <path d="{}" fill="{fill_hex}" fill-opacity="{fill_op:.2}" stroke="none" />"#,
                            polyline_d(&smooth_xy, true)
                        );
                    } else if shape.style.fill == FillStyle::Pattern {
                        for (a, b) in hachure_lines_for_polygon(&smooth_xy, 9.0) {
                            let _ = writeln!(
                                out,
                                r#"    <line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}" stroke="{stroke_col}" stroke-opacity="0.48" stroke-width="{:.2}" stroke-linecap="round" />"#,
                                a[0],
                                a[1],
                                b[0],
                                b[1],
                                (stroke_w * 0.65).max(1.0)
                            );
                        }
                    }
                }
                if !has_non_default_pressure(&smooth) {
                    match shape.style.dash {
                        DashStyle::Dashed | DashStyle::Dotted => {
                            let (d, g) = dash_lengths(shape.style.dash, stroke_w);
                            for seg in dashed_polyline(&smooth_xy, d, g, *is_closed) {
                                if seg.len() >= 2 {
                                    let _ = writeln!(
                                        out,
                                        r#"    <path d="{}" fill="none" stroke="{stroke_col}" stroke-width="{stroke_w:.2}" stroke-linecap="round" stroke-linejoin="round" />"#,
                                        polyline_d(&seg, false)
                                    );
                                }
                            }
                        }
                        DashStyle::Draw | DashStyle::Solid => {
                            let _ = writeln!(
                                out,
                                r#"    <path d="{}" fill="none" stroke="{stroke_col}" stroke-width="{stroke_w:.2}" stroke-linecap="round" stroke-linejoin="round" />"#,
                                polyline_d(&smooth_xy, *is_closed)
                            );
                        }
                    }
                } else {
                    match shape.style.dash {
                        DashStyle::Dashed | DashStyle::Dotted => {
                            let (d, g) = dash_lengths(shape.style.dash, stroke_w);
                            for sub in dashed_draw_points(&smooth, d, g, *is_closed) {
                                if sub.len() >= 2 {
                                    let contours =
                                        variable_stroke_outline_contours(&sub, stroke_w, false);
                                    let d_attr: String = contours
                                        .iter()
                                        .map(|c| polyline_d(c, true))
                                        .collect::<Vec<_>>()
                                        .join(" ");
                                    if !d_attr.is_empty() {
                                        let _ = writeln!(
                                            out,
                                            r#"    <path d="{d_attr}" fill="{stroke_col}" stroke="none" />"#,
                                        );
                                    }
                                }
                            }
                        }
                        DashStyle::Draw | DashStyle::Solid => {
                            let contours =
                                variable_stroke_outline_contours(&smooth, stroke_w, *is_closed);
                            let d_attr: String = contours
                                .iter()
                                .map(|c| polyline_d(c, true))
                                .collect::<Vec<_>>()
                                .join(" ");
                            if !d_attr.is_empty() {
                                let _ = writeln!(
                                    out,
                                    r#"    <path d="{d_attr}" fill="{stroke_col}" stroke="none" />"#,
                                );
                            }
                        }
                    }
                }
            }
        }
        ShapeKind::Line { points } => match shape.style.dash {
            DashStyle::Dashed | DashStyle::Dotted => {
                let (d, g) = dash_lengths(shape.style.dash, stroke_w);
                for seg in dashed_polyline(points, d, g, false) {
                    if seg.len() >= 2 {
                        let _ = writeln!(
                            out,
                            r#"    <path d="{}" fill="none" stroke="{stroke_col}" stroke-width="{stroke_w:.2}" stroke-linecap="round" stroke-linejoin="round" />"#,
                            polyline_d(&seg, false)
                        );
                    }
                }
            }
            _ => {
                for (idx, w) in points.windows(2).enumerate() {
                    for seg in styled_segment(
                        &format!("{}_{idx}", shape.id),
                        w[0],
                        w[1],
                        shape.style.dash,
                        stroke_w,
                    ) {
                        let _ = writeln!(
                            out,
                            r#"    <path d="{}" fill="none" stroke="{stroke_col}" stroke-width="{stroke_w:.2}" stroke-linecap="round" stroke-linejoin="round" />"#,
                            polyline_d(&seg, false)
                        );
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
            if *routing == ArrowRouting::Straight && shape.style.dash != DashStyle::Solid {
                for seg in styled_segment(&shape.id, *start, *end, shape.style.dash, stroke_w) {
                    let _ = writeln!(
                        out,
                        r#"    <path d="{}" fill="none" stroke="{stroke_col}" stroke-width="{stroke_w:.2}" stroke-linecap="round" stroke-linejoin="round" />"#,
                        polyline_d(&seg, false)
                    );
                }
            } else if matches!(shape.style.dash, DashStyle::Dashed | DashStyle::Dotted) {
                let (d, g) = dash_lengths(shape.style.dash, stroke_w);
                for seg in dashed_polyline(&poly, d, g, false) {
                    if seg.len() >= 2 {
                        let _ = writeln!(
                            out,
                            r#"    <path d="{}" fill="none" stroke="{stroke_col}" stroke-width="{stroke_w:.2}" stroke-linecap="round" stroke-linejoin="round" />"#,
                            polyline_d(&seg, false)
                        );
                    }
                }
            } else {
                let _ = writeln!(
                    out,
                    r#"    <path d="{}" fill="none" stroke="{stroke_col}" stroke-width="{stroke_w:.2}" stroke-linecap="round" stroke-linejoin="round" />"#,
                    polyline_d(&poly, false)
                );
            }
            if poly.len() >= 2 {
                let head_sz = 11.0 + stroke_w * 1.3;
                write_svg_arrowhead(
                    out,
                    poly[1],
                    poly[0],
                    *arrowhead_start,
                    &stroke_col,
                    stroke_w,
                    head_sz,
                );
                write_svg_arrowhead(
                    out,
                    poly[poly.len() - 2],
                    poly[poly.len() - 1],
                    *arrowhead_end,
                    &stroke_col,
                    stroke_w,
                    head_sz,
                );
            }
            if !text.is_empty() {
                let mid = match *routing {
                    ArrowRouting::Curved if bend.abs() >= 0.5 => {
                        let ctrl = arrow_curve_control(*start, *end, *bend);
                        eval_quad_bezier(*start, ctrl, *end, 0.5)
                    }
                    _ => [(start[0] + end[0]) * 0.5, (start[1] + end[1]) * 0.5],
                };
                let _ = writeln!(
                    out,
                    r#"    <text x="{:.2}" y="{:.2}" text-anchor="middle" dominant-baseline="central" font-family="{}" font-size="13" fill="{stroke_col}">{}</text>"#,
                    mid[0],
                    mid[1],
                    svg_font_family(shape.style.font),
                    escape_xml(text)
                );
            }
        }
        ShapeKind::Image { asset_id, w, h, .. } => {
            if let Some(asset) = doc.assets.get(asset_id) {
                let b64 = STANDARD.encode(&asset.bytes);
                let _ = writeln!(
                    out,
                    r#"    <image x="0" y="0" width="{w:.2}" height="{h:.2}" href="data:{};base64,{b64}" />"#,
                    asset.mime
                );
            }
        }
        ShapeKind::Group => {}
    }

    out.push_str("  </g>\n");
}

#[allow(clippy::too_many_arguments)]
fn write_svg_text_block(
    out: &mut String,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    font_px: f32,
    family: &str,
    color: &str,
    align: TextAlign,
    vertical_align: VerticalAlign,
) {
    let lines: Vec<&str> = text.split('\n').collect();
    let line_h = font_px * 1.3;
    let total_h = lines.len() as f32 * line_h;
    let start_y = match vertical_align {
        VerticalAlign::Start => y + font_px,
        VerticalAlign::Middle => y + ((h - total_h) * 0.5).max(0.0) + font_px,
        VerticalAlign::End => y + (h - total_h).max(0.0) + font_px,
    };
    let (anchor, ax) = match align {
        TextAlign::Start => ("start", x),
        TextAlign::Middle => ("middle", x + w * 0.5),
        TextAlign::End => ("end", x + w),
    };
    for (i, line) in lines.iter().enumerate() {
        let ly = start_y + i as f32 * line_h;
        let _ = writeln!(
            out,
            r#"    <text x="{ax:.2}" y="{ly:.2}" text-anchor="{anchor}" font-family="{family}" font-size="{font_px:.1}" fill="{color}">{}</text>"#,
            escape_xml(line)
        );
    }
}

fn write_svg_arrowhead(
    out: &mut String,
    from: [f32; 2],
    tip: [f32; 2],
    head: Arrowhead,
    color: &str,
    stroke_w: f32,
    size: f32,
) {
    let dx = tip[0] - from[0];
    let dy = tip[1] - from[1];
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
            let p1 = [
                tip[0] - ux * size + nx * size * 0.52,
                tip[1] - uy * size + ny * size * 0.52,
            ];
            let p2 = [
                tip[0] - ux * size - nx * size * 0.52,
                tip[1] - uy * size - ny * size * 0.52,
            ];
            let _ = writeln!(
                out,
                r#"    <path d="{}" fill="none" stroke="{color}" stroke-width="{stroke_w:.2}" stroke-linecap="round" stroke-linejoin="round" />"#,
                polyline_d(&[p1, tip, p2], false)
            );
        }
        Arrowhead::Triangle => {
            let p1 = [
                tip[0] - ux * size + nx * size * 0.48,
                tip[1] - uy * size + ny * size * 0.48,
            ];
            let p2 = [
                tip[0] - ux * size - nx * size * 0.48,
                tip[1] - uy * size - ny * size * 0.48,
            ];
            let _ = writeln!(
                out,
                r#"    <path d="{}" fill="{color}" stroke="none" />"#,
                polyline_d(&[tip, p1, p2], true)
            );
        }
        Arrowhead::Dot => {
            let _ = writeln!(
                out,
                r#"    <circle cx="{:.2}" cy="{:.2}" r="{:.2}" fill="{color}" />"#,
                tip[0],
                tip[1],
                size * 0.34
            );
        }
        Arrowhead::Diamond => {
            let half = size * 0.55;
            let p_mid = [tip[0] - ux * half, tip[1] - uy * half];
            let p_back = [tip[0] - ux * half * 2.0, tip[1] - uy * half * 2.0];
            let p1 = [p_mid[0] + nx * half * 0.6, p_mid[1] + ny * half * 0.6];
            let p2 = [p_mid[0] - nx * half * 0.6, p_mid[1] - ny * half * 0.6];
            let _ = writeln!(
                out,
                r#"    <path d="{}" fill="{color}" stroke="none" />"#,
                polyline_d(&[tip, p1, p_back, p2], true)
            );
        }
    }
}
