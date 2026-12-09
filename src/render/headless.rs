use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use egui::{
    epaint::{ClippedPrimitive, ImageData, Primitive},
    Color32, FontData, FontDefinitions, FontFamily, Pos2, Rect, TextureId,
};
use image::RgbaImage;

use crate::model::geometry::{page_content_bounds, Aabb};
use crate::model::{Camera, Document};
use crate::omarchy::{resolve_system_font, SystemFontSnapshot, ThemeSnapshot};

use super::{paint_canvas, RenderOptions, TextureCache};

static HAS_NERD_FONT: AtomicBool = AtomicBool::new(false);

/// Returns true when a system Nerd Font was found and loaded into egui's font fallback/icon family.
pub fn has_nerd_font() -> bool {
    HAS_NERD_FONT.load(Ordering::Relaxed)
}

/// Bundled default Hand (`draw_hand`) TrueType font (`L Handwriting`).
const BUNDLED_HAND_FONT: &[u8] = include_bytes!("../../share/l-handwriting.ttf");

/// Returns user-configured custom Hand (`draw_hand`) font candidate paths in priority order.
fn user_hand_font_candidates() -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    if let Ok(env_path) = std::env::var("OMADRAW_HAND_FONT") {
        let trimmed = env_path.trim();
        if !trimmed.is_empty() {
            out.push(std::path::PathBuf::from(trimmed));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let home = std::path::PathBuf::from(home);
        out.push(home.join(".config/omadraw/hand.ttf"));
        out.push(home.join(".config/omadraw/hand.otf"));
        out.push(home.join(".local/share/omadraw/hand.ttf"));
    }
    out
}

/// Installs the bundled Hand font (with user override support), system Noto / Liberation / Nerd
/// fonts, and the user's active system UI font resolved via Fontconfig.
pub fn install_fonts(ctx: &egui::Context) {
    install_fonts_with_system(ctx, &resolve_system_font(None, None));
}

/// Installs fonts into `ctx` using an explicit `SystemFontSnapshot` for the UI default family.
pub fn install_fonts_with_system(ctx: &egui::Context, system_font: &SystemFontSnapshot) {
    let mut defs = FontDefinitions::default();
    let mut loaded = Vec::new();

    for path in user_hand_font_candidates() {
        if let Ok(bytes) = std::fs::read(&path) {
            defs.font_data.insert(
                "draw_hand".to_string(),
                Arc::new(FontData::from_owned(bytes)),
            );
            loaded.push("draw_hand");
            break;
        }
    }
    if !loaded.contains(&"draw_hand") {
        defs.font_data.insert(
            "draw_hand".to_string(),
            Arc::new(FontData::from_static(BUNDLED_HAND_FONT)),
        );
        loaded.push("draw_hand");
    }

    let candidates: &[(&str, &[&str])] = &[
        (
            "noto_sans",
            &[
                "/usr/share/fonts/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
                "/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf",
                "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            ],
        ),
        (
            "noto_arabic",
            &[
                "/usr/share/fonts/noto/NotoSansArabic-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
                "/usr/share/fonts/noto/NotoNaskhArabicUI-Regular.ttf",
            ],
        ),
        (
            "noto_serif",
            &[
                "/usr/share/fonts/noto/NotoSerif-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSerif-Regular.ttf",
                "/usr/share/fonts/liberation/LiberationSerif-Regular.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
            ],
        ),
        (
            "liberation_mono",
            &[
                "/usr/share/fonts/TTF/IBMPlexMono-Regular.ttf",
                "/usr/share/fonts/ibm-plex/IBMPlexMono-Regular.ttf",
                "/usr/share/fonts/liberation/LiberationMono-Regular.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
                "/usr/share/fonts/Adwaita/AdwaitaMono-Regular.ttf",
                "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            ],
        ),
        (
            "mono_bold",
            &[
                "/usr/share/fonts/TTF/IBMPlexMono-Bold.ttf",
                "/usr/share/fonts/ibm-plex/IBMPlexMono-Bold.ttf",
                "/usr/share/fonts/liberation/LiberationMono-Bold.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationMono-Bold.ttf",
                "/usr/share/fonts/TTF/JetBrainsMonoNerdFont-Bold.ttf",
                "/usr/share/fonts/noto/NotoSansMono-Bold.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansMono-Bold.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
            ],
        ),
        (
            "nerd_font",
            &[
                "/usr/share/fonts/TTF/JetBrainsMonoNerdFont-Regular.ttf",
                "/usr/share/fonts/TTF/JetBrainsMonoNerdFontPropo-Regular.ttf",
                "/usr/share/fonts/TTF/CaskaydiaMonoNerdFont-Regular.ttf",
                "/usr/share/fonts/TTF/SymbolsNerdFont-Regular.ttf",
                "/usr/share/fonts/nerd-fonts/JetBrainsMonoNerdFont-Regular.ttf",
            ],
        ),
    ];

    for (name, paths) in candidates {
        if loaded.contains(name) {
            continue;
        }
        for p in *paths {
            if let Ok(bytes) = std::fs::read(p) {
                defs.font_data
                    .insert((*name).to_string(), Arc::new(FontData::from_owned(bytes)));
                loaded.push(*name);
                break;
            }
        }
    }

    if let Some(path) = &system_font.regular_path {
        if let Ok(bytes) = std::fs::read(path) {
            defs.font_data.insert(
                "system_ui".to_string(),
                Arc::new(FontData::from_owned(bytes)),
            );
            loaded.push("system_ui");
        }
    }
    if let Some(path) = &system_font.bold_path {
        if let Ok(bytes) = std::fs::read(path) {
            defs.font_data.insert(
                "system_ui_bold".to_string(),
                Arc::new(FontData::from_owned(bytes)),
            );
            loaded.push("system_ui_bold");
        }
    }

    let has = |n: &str| loaded.contains(&n);

    // Canvas `FontFamily::Sans` keeps its dedicated `sans` family unaffected by the system UI font.
    let mut sans_family = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    if has("noto_sans") {
        sans_family.insert(0, "noto_sans".to_string());
    }
    if has("noto_arabic") && !sans_family.iter().any(|f| f == "noto_arabic") {
        sans_family.push("noto_arabic".to_string());
    }
    if has("nerd_font") {
        HAS_NERD_FONT.store(true, Ordering::Relaxed);
        if !sans_family.iter().any(|f| f == "nerd_font") {
            sans_family.push("nerd_font".to_string());
        }
    }

    let mut draw_family = sans_family.clone();
    if has("draw_hand") {
        draw_family.insert(0, "draw_hand".to_string());
    }
    let mut serif_family = sans_family.clone();
    if has("noto_serif") {
        serif_family.insert(0, "noto_serif".to_string());
    }

    if has("noto_sans") {
        defs.families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "noto_sans".to_string());
    }
    if has("system_ui") {
        defs.families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "system_ui".to_string());
    }
    if has("liberation_mono") {
        defs.families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "liberation_mono".to_string());
    }
    if has("system_ui") {
        defs.families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "system_ui".to_string());
    }

    if has("noto_arabic") {
        for key in [FontFamily::Proportional, FontFamily::Monospace] {
            if let Some(fam) = defs.families.get_mut(&key) {
                if !fam.iter().any(|f| f == "noto_arabic") {
                    fam.push("noto_arabic".to_string());
                }
            }
        }
    }

    let mut icons_family = sans_family.clone();
    if has("nerd_font") {
        icons_family.insert(0, "nerd_font".to_string());
        for key in [FontFamily::Proportional, FontFamily::Monospace] {
            if let Some(fam) = defs.families.get_mut(&key) {
                if !fam.iter().any(|f| f == "nerd_font") {
                    fam.push("nerd_font".to_string());
                }
            }
        }
    }

    let mut mono_bold_family = defs
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();
    if has("mono_bold") {
        mono_bold_family.insert(0, "mono_bold".to_string());
    }
    if has("system_ui_bold") {
        mono_bold_family.insert(0, "system_ui_bold".to_string());
    }

    defs.families
        .insert(FontFamily::Name("sans".into()), sans_family);
    defs.families
        .insert(FontFamily::Name("draw".into()), draw_family);
    defs.families
        .insert(FontFamily::Name("serif".into()), serif_family);
    defs.families
        .insert(FontFamily::Name("icons".into()), icons_family);
    defs.families
        .insert(FontFamily::Name("mono_bold".into()), mono_bold_family);

    ctx.set_fonts(defs);
}

/// CPU-side texture storage updated from `egui::TexturesDelta`.
#[derive(Default)]
pub struct SoftwareTextureAtlas {
    textures: HashMap<TextureId, (usize, usize, Vec<Color32>)>,
}

impl SoftwareTextureAtlas {
    pub fn apply_delta(&mut self, delta: &egui::TexturesDelta) {
        for (id, img_delta) in &delta.set {
            let (src_w, src_h, src_pixels): (usize, usize, Vec<Color32>) = match &img_delta.image {
                ImageData::Color(c) => (c.size[0], c.size[1], c.pixels.clone()),
                ImageData::Font(f) => (f.size[0], f.size[1], f.srgba_pixels(None).collect()),
            };

            if let Some([ox, oy]) = img_delta.pos {
                if let Some((tw, th, dst)) = self.textures.get_mut(id) {
                    for y in 0..src_h {
                        let dy = oy + y;
                        if dy >= *th {
                            continue;
                        }
                        for x in 0..src_w {
                            let dx = ox + x;
                            if dx < *tw {
                                dst[dy * *tw + dx] = src_pixels[y * src_w + x];
                            }
                        }
                    }
                    continue;
                }
            }
            self.textures.insert(*id, (src_w, src_h, src_pixels));
        }
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    #[inline]
    fn sample(&self, id: TextureId, u: f32, v: f32) -> [f32; 4] {
        let Some((w, h, pixels)) = self.textures.get(&id) else {
            return [1.0, 1.0, 1.0, 1.0];
        };
        if *w == 0 || *h == 0 || pixels.is_empty() {
            return [1.0, 1.0, 1.0, 1.0];
        }
        let fx = u.clamp(0.0, 1.0) * (*w as f32 - 1.0).max(0.0);
        let fy = v.clamp(0.0, 1.0) * (*h as f32 - 1.0).max(0.0);
        let x0 = (fx.floor() as usize).min(w - 1);
        let y0 = (fy.floor() as usize).min(h - 1);
        let x1 = (x0 + 1).min(w - 1);
        let y1 = (y0 + 1).min(h - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let p00 = pixels[y0 * *w + x0];
        let p10 = pixels[y0 * *w + x1];
        let p01 = pixels[y1 * *w + x0];
        let p11 = pixels[y1 * *w + x1];

        let bilerp = |a: u8, b: u8, c: u8, d: u8| -> f32 {
            let top = (a as f32) * (1.0 - tx) + (b as f32) * tx;
            let bot = (c as f32) * (1.0 - tx) + (d as f32) * tx;
            (top * (1.0 - ty) + bot * ty) / 255.0
        };

        [
            bilerp(p00.r(), p10.r(), p01.r(), p11.r()),
            bilerp(p00.g(), p10.g(), p01.g(), p11.g()),
            bilerp(p00.b(), p10.b(), p01.b(), p11.b()),
            bilerp(p00.a(), p10.a(), p01.a(), p11.a()),
        ]
    }
}

/// Software-rasterizes `egui::FullOutput` into an `RgbaImage` of size `width x height`.
pub fn rasterize_egui_output(
    ctx: &egui::Context,
    output: egui::FullOutput,
    width: u32,
    height: u32,
    atlas: &mut SoftwareTextureAtlas,
    clear_color: Color32,
) -> RgbaImage {
    atlas.apply_delta(&output.textures_delta);
    let ppp = output.pixels_per_point.max(0.5);
    let primitives = ctx.tessellate(output.shapes, ppp);

    let w = width.max(1) as usize;
    let h = height.max(1) as usize;
    let clear = [
        clear_color.r() as f32 / 255.0,
        clear_color.g() as f32 / 255.0,
        clear_color.b() as f32 / 255.0,
        clear_color.a() as f32 / 255.0,
    ];
    let mut fb = vec![clear; w * h];

    for ClippedPrimitive {
        clip_rect,
        primitive,
    } in primitives
    {
        let Primitive::Mesh(mesh) = primitive else {
            continue;
        };
        let clip_min_x = (clip_rect.min.x * ppp).floor().max(0.0) as i32;
        let clip_min_y = (clip_rect.min.y * ppp).floor().max(0.0) as i32;
        let clip_max_x = (clip_rect.max.x * ppp).ceil().min(w as f32) as i32;
        let clip_max_y = (clip_rect.max.y * ppp).ceil().min(h as f32) as i32;
        if clip_min_x >= clip_max_x || clip_min_y >= clip_max_y {
            continue;
        }

        for &[i0, i1, i2] in mesh.indices.as_chunks::<3>().0 {
            let Some(v0) = mesh.vertices.get(i0 as usize) else {
                continue;
            };
            let Some(v1) = mesh.vertices.get(i1 as usize) else {
                continue;
            };
            let Some(v2) = mesh.vertices.get(i2 as usize) else {
                continue;
            };

            let p0 = [v0.pos.x * ppp, v0.pos.y * ppp];
            let p1 = [v1.pos.x * ppp, v1.pos.y * ppp];
            let p2 = [v2.pos.x * ppp, v2.pos.y * ppp];

            let area = edge(p0, p1, p2);
            if area.abs() < 1e-4 {
                continue;
            }
            let inv_area = 1.0 / area;

            let min_x = p0[0].min(p1[0]).min(p2[0]).floor().max(clip_min_x as f32) as i32;
            let max_x = p0[0]
                .max(p1[0])
                .max(p2[0])
                .ceil()
                .min((clip_max_x - 1) as f32) as i32;
            let min_y = p0[1].min(p1[1]).min(p2[1]).floor().max(clip_min_y as f32) as i32;
            let max_y = p0[1]
                .max(p1[1])
                .max(p2[1])
                .ceil()
                .min((clip_max_y - 1) as f32) as i32;
            if min_x > max_x || min_y > max_y {
                continue;
            }

            let c0 = color32_f32(v0.color);
            let c1 = color32_f32(v1.color);
            let c2 = color32_f32(v2.color);

            let same_color = v0.color == v1.color && v1.color == v2.color;
            let white_uv = v0.uv == egui::epaint::WHITE_UV
                && v1.uv == egui::epaint::WHITE_UV
                && v2.uv == egui::epaint::WHITE_UV;

            for py in min_y..=max_y {
                let cy = py as f32 + 0.5;
                for px in min_x..=max_x {
                    let cx = px as f32 + 0.5;
                    let pt = [cx, cy];
                    let w0 = edge(p1, p2, pt) * inv_area;
                    let w1 = edge(p2, p0, pt) * inv_area;
                    let w2 = edge(p0, p1, pt) * inv_area;
                    if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                        continue;
                    }

                    let vc = if same_color {
                        c0
                    } else {
                        [
                            (c0[0] * w0 + c1[0] * w1 + c2[0] * w2).clamp(0.0, 1.0),
                            (c0[1] * w0 + c1[1] * w1 + c2[1] * w2).clamp(0.0, 1.0),
                            (c0[2] * w0 + c1[2] * w1 + c2[2] * w2).clamp(0.0, 1.0),
                            (c0[3] * w0 + c1[3] * w1 + c2[3] * w2).clamp(0.0, 1.0),
                        ]
                    };

                    let tc = if white_uv {
                        [1.0, 1.0, 1.0, 1.0]
                    } else {
                        let u = v0.uv.x * w0 + v1.uv.x * w1 + v2.uv.x * w2;
                        let v = v0.uv.y * w0 + v1.uv.y * w1 + v2.uv.y * w2;
                        atlas.sample(mesh.texture_id, u, v)
                    };

                    let sr = vc[0] * tc[0];
                    let sg = vc[1] * tc[1];
                    let sb = vc[2] * tc[2];
                    let sa = vc[3] * tc[3];
                    if sa <= 0.001 && sr <= 0.001 && sg <= 0.001 && sb <= 0.001 {
                        continue;
                    }

                    let idx = (py as usize) * w + (px as usize);
                    let dst = fb[idx];
                    let inv_a = (1.0 - sa).max(0.0);
                    fb[idx] = [
                        (sr + dst[0] * inv_a).clamp(0.0, 1.0),
                        (sg + dst[1] * inv_a).clamp(0.0, 1.0),
                        (sb + dst[2] * inv_a).clamp(0.0, 1.0),
                        (sa + dst[3] * inv_a).clamp(0.0, 1.0),
                    ];
                }
            }
        }
    }

    let mut rgba = vec![0u8; w * h * 4];
    for (i, px) in fb.iter().enumerate() {
        let a = px[3];
        let (r, g, b) = if a > 1e-4 && a < 0.999 {
            (
                (px[0] / a).clamp(0.0, 1.0),
                (px[1] / a).clamp(0.0, 1.0),
                (px[2] / a).clamp(0.0, 1.0),
            )
        } else {
            (px[0], px[1], px[2])
        };
        rgba[i * 4] = (r * 255.0).round() as u8;
        rgba[i * 4 + 1] = (g * 255.0).round() as u8;
        rgba[i * 4 + 2] = (b * 255.0).round() as u8;
        rgba[i * 4 + 3] = (a * 255.0).round() as u8;
    }

    RgbaImage::from_raw(width.max(1), height.max(1), rgba)
        .expect("framebuffer size matches RgbaImage")
}

#[inline]
fn edge(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (c[0] - a[0]) * (b[1] - a[1]) - (c[1] - a[1]) * (b[0] - a[0])
}

#[inline]
fn color32_f32(c: Color32) -> [f32; 4] {
    [
        c.r() as f32 / 255.0,
        c.g() as f32 / 255.0,
        c.b() as f32 / 255.0,
        c.a() as f32 / 255.0,
    ]
}

/// Drives an `egui::Context` offscreen for `warmup_frames + 1` passes and rasterizes the last frame.
pub fn render_egui_ui_png(
    width: u32,
    height: u32,
    pixels_per_point: f32,
    clear_color: Color32,
    warmup_frames: usize,
    mut ui_fn: impl FnMut(&egui::Context),
) -> RgbaImage {
    let ctx = egui::Context::default();
    install_fonts(&ctx);
    let mut atlas = SoftwareTextureAtlas::default();

    let raw_input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(
            Pos2::ZERO,
            egui::Vec2::new(
                width as f32 / pixels_per_point,
                height as f32 / pixels_per_point,
            ),
        )),
        ..Default::default()
    };

    let total = warmup_frames + 1;
    let mut last_output = None;
    for frame_idx in 0..total {
        let mut input = raw_input.clone();
        input.viewport_id = egui::ViewportId::ROOT;
        input.time = Some(frame_idx as f64 * 0.5);
        let out = ctx.run(input, |c| {
            ui_fn(c);
        });
        atlas.apply_delta(&out.textures_delta);
        last_output = Some(out);
    }

    rasterize_egui_output(
        &ctx,
        last_output.unwrap(),
        width,
        height,
        &mut atlas,
        clear_color,
    )
}

/// Renders a document page (or requested `bounds`) to an offscreen PNG using `paint_canvas`.
pub fn render_canvas_png(
    doc: &Document,
    page_id: Option<&str>,
    theme: &ThemeSnapshot,
    bounds_opt: Option<Aabb>,
    width: u32,
    height: u32,
    padding: f32,
) -> Result<RgbaImage, String> {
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
        .unwrap_or_else(|| Aabb::from_xywh(-200.0, -150.0, 400.0, 300.0));
    let padded = content.expand(padding.max(16.0));
    let zoom = ((width as f32 / padded.width().max(1.0))
        .min(height as f32 / padded.height().max(1.0)))
    .clamp(0.05, 4.0);

    let mut page_copy = page.clone();
    let center = padded.center();
    page_copy.camera = Camera {
        x: center[0],
        y: center[1],
        zoom,
    };

    let empty_selected = HashSet::new();
    let mut textures = TextureCache::default();

    let img = render_egui_ui_png(width, height, 1.0, theme.background(), 1, |ctx| {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let opts = RenderOptions {
                    show_grid: false,
                    show_minimap: false,
                    show_selection: false,
                    show_comments: true,
                    selected_ids: &empty_selected,
                    ..Default::default()
                };
                paint_canvas(
                    ctx,
                    ui.painter(),
                    rect,
                    doc,
                    &page_copy,
                    theme,
                    &mut textures,
                    &opts,
                );
            });
    });

    Ok(img)
}
