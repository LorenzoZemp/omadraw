use super::{DashStyle, GeoKind};

/// Deterministic SplitMix64 PRNG seeded from shape ID so hand-drawn strokes stay rock-steady across frames.
#[derive(Debug, Clone)]
pub struct Rng {
    state: u64,
}

impl Rng {
    pub fn from_seed(seed_str: &str) -> Self {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in seed_str.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        Self { state: h | 1 }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    /// Returns a deterministic float in `[-1.0, 1.0]`.
    pub fn signed(&mut self) -> f32 {
        let v = (self.next_u64() >> 40) as f32 / ((1u64 << 24) as f32);
        v * 2.0 - 1.0
    }
}

/// Generates one or two organic polylines for a straight segment when `DashStyle::Draw` is active,
/// or clean segments for `Solid`, `Dashed`, and `Dotted`.
pub fn styled_segment(
    seed: &str,
    a: [f32; 2],
    b: [f32; 2],
    dash: DashStyle,
    stroke_px: f32,
) -> Vec<Vec<[f32; 2]>> {
    match dash {
        DashStyle::Solid => vec![vec![a, b]],
        DashStyle::Dashed => dashed_segment(a, b, stroke_px * 3.5, stroke_px * 2.5),
        DashStyle::Dotted => dashed_segment(a, b, stroke_px * 0.7, stroke_px * 2.2),
        DashStyle::Draw => {
            let mut rng = Rng::from_seed(seed);
            let p1 = sketchy_line(&mut rng, a, b, 1.15);
            let p2 = sketchy_line(&mut rng, a, b, 0.75);
            vec![p1, p2]
        }
    }
}

pub fn dashed_segment(a: [f32; 2], b: [f32; 2], dash_len: f32, gap_len: f32) -> Vec<Vec<[f32; 2]>> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let total = (dx * dx + dy * dy).sqrt();
    if total < 1e-3 {
        return vec![];
    }
    let ux = dx / total;
    let uy = dy / total;
    let step = (dash_len + gap_len).max(2.0);
    let mut out = Vec::new();
    let mut dist = 0.0;
    while dist < total {
        let end = (dist + dash_len).min(total);
        out.push(vec![
            [a[0] + ux * dist, a[1] + uy * dist],
            [a[0] + ux * end, a[1] + uy * end],
        ]);
        dist += step;
    }
    out
}

/// Subdivides a line segment into a slightly bowed, hand-jittered polyline.
pub fn sketchy_line(rng: &mut Rng, a: [f32; 2], b: [f32; 2], roughness: f32) -> Vec<[f32; 2]> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = (dx * dx + dy * dy).sqrt();
    if len < 2.0 {
        return vec![a, b];
    }
    let nx = -dy / len;
    let ny = dx / len;
    let amp = (len * 0.008).clamp(0.5, 2.2) * roughness;
    let bow = rng.signed() * amp;
    let segments = ((len / 28.0).ceil() as usize).clamp(3, 14);
    let mut pts = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let t = i as f32 / segments as f32;
        let envelope = (t * std::f32::consts::PI).sin();
        let jitter = if i == 0 || i == segments {
            rng.signed() * 0.45 * roughness
        } else {
            rng.signed() * 0.65 * roughness
        };
        let offset = bow * envelope + jitter;
        pts.push([a[0] + dx * t + nx * offset, a[1] + dy * t + ny * offset]);
    }
    pts
}

/// Generates styled stroke polylines for any `GeoKind` inside `(0, 0) .. (w, h)`.
pub fn geo_stroke_polylines(
    seed: &str,
    geo: GeoKind,
    w: f32,
    h: f32,
    dash: DashStyle,
    stroke_px: f32,
) -> Vec<Vec<[f32; 2]>> {
    let base = geo_outline_polygon(geo, w, h);
    let mut out = Vec::new();
    match dash {
        DashStyle::Solid => {
            let mut closed = base;
            if let Some(first) = closed.first().copied() {
                closed.push(first);
            }
            out.push(closed);
        }
        DashStyle::Dashed | DashStyle::Dotted => {
            let d = if dash == DashStyle::Dashed {
                stroke_px * 3.5
            } else {
                stroke_px * 0.7
            };
            let g = if dash == DashStyle::Dashed {
                stroke_px * 2.5
            } else {
                stroke_px * 2.2
            };
            for i in 0..base.len() {
                let a = base[i];
                let b = base[(i + 1) % base.len()];
                out.extend(dashed_segment(a, b, d, g));
            }
        }
        DashStyle::Draw => {
            let mut rng = Rng::from_seed(seed);
            match geo {
                GeoKind::Ellipse => {
                    out.push(sketchy_ellipse(&mut rng, w, h, 1.0));
                    out.push(sketchy_ellipse(&mut rng, w, h, 0.7));
                }
                _ => {
                    for pass in [1.0_f32, 0.65] {
                        for i in 0..base.len() {
                            let a = base[i];
                            let b = base[(i + 1) % base.len()];
                            // Subdivide only long edges so curves (pill/cloud) stay smooth.
                            let dist = ((b[0] - a[0]).hypot(b[1] - a[1])).max(0.0);
                            if dist > 26.0 {
                                out.push(sketchy_line(&mut rng, a, b, pass));
                            } else {
                                let j = rng.signed() * 0.55 * pass;
                                out.push(vec![[a[0] + j, a[1] - j], [b[0] - j, b[1] + j]]);
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

fn sketchy_ellipse(rng: &mut Rng, w: f32, h: f32, roughness: f32) -> Vec<[f32; 2]> {
    let cx = w * 0.5;
    let cy = h * 0.5;
    let rx = (w * 0.5).max(1.0);
    let ry = (h * 0.5).max(1.0);
    let steps = 36;
    let start_angle = rng.signed() * 0.35;
    let overlap = 2;
    let mut pts = Vec::with_capacity(steps + overlap + 1);
    for i in 0..=(steps + overlap) {
        let t = (i as f32 / steps as f32) * std::f32::consts::TAU + start_angle;
        let wobble_x = rng.signed() * 1.1 * roughness;
        let wobble_y = rng.signed() * 1.1 * roughness;
        pts.push([cx + rx * t.cos() + wobble_x, cy + ry * t.sin() + wobble_y]);
    }
    pts
}

/// Clean closed polygon approximation of a `GeoKind` in local `(0..w, 0..h)` space.
pub fn geo_outline_polygon(geo: GeoKind, w: f32, h: f32) -> Vec<[f32; 2]> {
    let w = w.max(2.0);
    let h = h.max(2.0);
    match geo {
        GeoKind::Rectangle => vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]],
        GeoKind::Diamond => vec![[w * 0.5, 0.0], [w, h * 0.5], [w * 0.5, h], [0.0, h * 0.5]],
        GeoKind::Triangle => vec![[w * 0.5, 0.0], [w, h], [0.0, h]],
        GeoKind::Ellipse => (0..32)
            .map(|i| {
                let a = (i as f32 / 32.0) * std::f32::consts::TAU;
                [w * 0.5 + w * 0.5 * a.cos(), h * 0.5 + h * 0.5 * a.sin()]
            })
            .collect(),
        GeoKind::Pill => {
            let r = (w.min(h) * 0.5).min(36.0);
            rounded_rect_polygon(w, h, r, 6)
        }
        GeoKind::Star => {
            let cx = w * 0.5;
            let cy = h * 0.5;
            let rx = w * 0.5;
            let ry = h * 0.5;
            (0..10)
                .map(|i| {
                    let a = (i as f32 / 10.0) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                    let scale = if i % 2 == 0 { 1.0 } else { 0.44 };
                    [cx + rx * scale * a.cos(), cy + ry * scale * a.sin()]
                })
                .collect()
        }
        GeoKind::Cloud => {
            let cx = w * 0.5;
            let cy = h * 0.5;
            let rx = w * 0.44;
            let ry = h * 0.42;
            let lobes = 8.0_f32;
            let steps = 48;
            (0..steps)
                .map(|i| {
                    let a = (i as f32 / steps as f32) * std::f32::consts::TAU;
                    let bump = 1.0 + 0.14 * (a * lobes).sin().abs();
                    [cx + rx * bump * a.cos(), cy + ry * bump * a.sin()]
                })
                .collect()
        }
    }
}

pub fn rounded_rect_polygon(w: f32, h: f32, radius: f32, arc_steps: usize) -> Vec<[f32; 2]> {
    let r = radius.clamp(0.0, w.min(h) * 0.5);
    if r < 1.0 {
        return vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
    }
    let corners = [
        (w - r, r, -std::f32::consts::FRAC_PI_2, 0.0),
        (w - r, h - r, 0.0, std::f32::consts::FRAC_PI_2),
        (r, h - r, std::f32::consts::FRAC_PI_2, std::f32::consts::PI),
        (r, r, std::f32::consts::PI, std::f32::consts::PI * 1.5),
    ];
    let mut pts = Vec::with_capacity(corners.len() * (arc_steps + 1));
    for (cx, cy, a0, a1) in corners {
        for i in 0..=arc_steps {
            let a = a0 + (a1 - a0) * (i as f32 / arc_steps as f32);
            pts.push([cx + r * a.cos(), cy + r * a.sin()]);
        }
    }
    pts
}

/// Generates 45-degree hachure fill lines clipped inside an arbitrary closed polygon.
pub fn hachure_lines_for_polygon(poly: &[[f32; 2]], spacing: f32) -> Vec<([f32; 2], [f32; 2])> {
    if poly.len() < 3 || spacing < 2.0 {
        return Vec::new();
    }
    // Rotate polygon -45 degrees, intersect with horizontal scanlines `y = k * spacing`, rotate back +45 degrees.
    let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;
    let rot = |p: [f32; 2]| -> [f32; 2] { [(p[0] + p[1]) * inv_sqrt2, (-p[0] + p[1]) * inv_sqrt2] };
    let unrot =
        |p: [f32; 2]| -> [f32; 2] { [(p[0] - p[1]) * inv_sqrt2, (p[0] + p[1]) * inv_sqrt2] };

    let rpoly: Vec<[f32; 2]> = poly.iter().copied().map(rot).collect();
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for p in &rpoly {
        min_y = min_y.min(p[1]);
        max_y = max_y.max(p[1]);
    }

    let mut out = Vec::new();
    let mut y = (min_y / spacing).ceil() * spacing;
    while y < max_y {
        let mut xs = Vec::new();
        for i in 0..rpoly.len() {
            let a = rpoly[i];
            let b = rpoly[(i + 1) % rpoly.len()];
            if (a[1] <= y && b[1] > y) || (b[1] <= y && a[1] > y) {
                let t = (y - a[1]) / (b[1] - a[1]);
                xs.push(a[0] + t * (b[0] - a[0]));
            }
        }
        xs.sort_by(f32::total_cmp);
        for &[x0, x1] in xs.as_chunks::<2>().0 {
            if (x1 - x0).abs() > 1.0 {
                out.push((unrot([x0, y]), unrot([x1, y])));
            }
        }
        y += spacing;
    }
    out
}
