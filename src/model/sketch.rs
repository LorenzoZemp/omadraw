use std::collections::VecDeque;

use super::{DashStyle, DrawPoint, GeoKind};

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

#[inline]
fn eval_quad_bezier(a: [f32; 2], c: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    let u = 1.0 - t;
    [
        u * u * a[0] + 2.0 * u * t * c[0] + t * t * b[0],
        u * u * a[1] + 2.0 * u * t * c[1] + t * t * b[1],
    ]
}

#[inline]
fn eval_cubic_bezier(p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], t: f32) -> [f32; 2] {
    let u = 1.0 - t;
    let u2 = u * u;
    let t2 = t * t;
    let b0 = u2 * u;
    let b1 = 3.0 * u2 * t;
    let b2 = 3.0 * u * t2;
    let b3 = t2 * t;
    [
        b0 * p0[0] + b1 * p1[0] + b2 * p2[0] + b3 * p3[0],
        b0 * p0[1] + b1 * p1[1] + b2 * p2[1] + b3 * p3[1],
    ]
}

#[inline]
fn dist_pt(a: [f32; 2], b: [f32; 2]) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

/// Smooths a raw freehand pointer polyline into a `C^1`-continuous ballpoint-pen spline.
pub fn smooth_freehand_polyline(pts: &[[f32; 2]], closed: bool) -> Vec<[f32; 2]> {
    let mut raw: Vec<[f32; 2]> = Vec::with_capacity(pts.len());
    for &p in pts {
        if raw.last().is_none_or(|&prev| dist_pt(prev, p) >= 0.5) {
            raw.push(p);
        }
    }
    if closed && raw.len() > 2 && dist_pt(raw[0], *raw.last().unwrap()) < 0.5 {
        raw.pop();
    }
    let n = raw.len();
    if n <= 2 {
        return raw;
    }

    let mut filtered = raw.clone();
    if n >= 4 {
        for i in 0..n {
            if !closed && (i == 0 || i == n - 1) {
                continue;
            }
            let prev = raw[(i + n - 1) % n];
            let cur = raw[i];
            let next = raw[(i + 1) % n];
            filtered[i] = [
                0.2 * prev[0] + 0.6 * cur[0] + 0.2 * next[0],
                0.2 * prev[1] + 0.6 * cur[1] + 0.2 * next[1],
            ];
        }
    }

    let mids: Vec<[f32; 2]> = (0..n)
        .map(|i| {
            let a = filtered[i];
            let b = filtered[(i + 1) % n];
            [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
        })
        .collect();

    let append_quad = |out: &mut Vec<[f32; 2]>, a: [f32; 2], c: [f32; 2], b: [f32; 2]| {
        let mid_ab = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        let dev = dist_pt(c, mid_ab);
        let chord = dist_pt(a, b);
        let steps = ((dev / 0.25).sqrt().ceil() as usize)
            .max((chord / 10.0).ceil() as usize)
            .clamp(2, 14);
        for s in 1..=steps {
            let t = s as f32 / steps as f32;
            out.push(eval_quad_bezier(a, c, b, t));
        }
    };

    let mut out = Vec::with_capacity(n * 4);
    if closed {
        out.push(mids[n - 1]);
        for i in 0..n {
            let a = mids[(i + n - 1) % n];
            let c = filtered[i];
            let b = mids[i];
            append_quad(&mut out, a, c, b);
        }
    } else {
        out.push(filtered[0]);
        out.push(mids[0]);
        for i in 1..(n - 1) {
            append_quad(&mut out, mids[i - 1], filtered[i], mids[i]);
        }
        out.push(filtered[n - 1]);
    }
    out
}

/// Maps pointer speed in logical screen points/sec to a stroke pressure in `[0.05, 1.0]`.
/// Slow/deliberate movement approaches `1.0` (thick); fast flicks drop toward `0.05` (thin).
pub fn velocity_to_pressure(speed_pts_per_sec: f32) -> f32 {
    let v = speed_pts_per_sec.max(0.0);
    (1.0 / (1.0 + (v / 250.0_f32).powf(1.4))).clamp(0.05, 1.0)
}

/// Sliding-window arc-length velocity tracker for responsive mid-stroke flicks at any frame rate.
#[derive(Debug, Clone)]
pub struct StrokeVelocityTracker {
    samples: VecDeque<([f32; 2], f64)>,
    smoothed_pressure: f32,
    initialized: bool,
}

impl StrokeVelocityTracker {
    pub fn new(start_screen: [f32; 2], now: f64) -> Self {
        let mut samples = VecDeque::with_capacity(16);
        samples.push_back((start_screen, now));
        Self {
            samples,
            smoothed_pressure: 0.5,
            initialized: false,
        }
    }

    pub fn observe(&mut self, screen_pos: [f32; 2], now: f64) {
        if let Some(&(back_pos, back_t)) = self.samples.back() {
            let moved = dist_pt(back_pos, screen_pos) >= 0.1;
            if moved {
                if now > back_t {
                    self.samples.push_back((screen_pos, now));
                } else if let Some(back) = self.samples.back_mut() {
                    back.0 = screen_pos;
                }
            } else if now - back_t >= 0.016 {
                self.samples.push_back((screen_pos, now));
            }
        } else {
            self.samples.push_back((screen_pos, now));
        }

        while self.samples.len() > 2 && now - self.samples[0].1 > 0.040 {
            self.samples.pop_front();
        }
        while self.samples.len() > 64 {
            self.samples.pop_front();
        }
    }

    pub fn current_speed(&self) -> f32 {
        if self.samples.len() < 2 {
            return 0.0;
        }
        let dt = (self.samples.back().unwrap().1 - self.samples.front().unwrap().1) as f32;
        if !dt.is_finite() || dt < 1e-4 {
            return 0.0;
        }
        let mut path_len = 0.0_f32;
        for i in 1..self.samples.len() {
            path_len += dist_pt(self.samples[i - 1].0, self.samples[i].0);
        }
        path_len / dt
    }

    /// Computes the next smoothed pressure and returns `(pressure, just_initialized)`.
    pub fn sample_pressure(&mut self, dt_since_last_push: f32) -> (f32, bool) {
        let target_p = velocity_to_pressure(self.current_speed());
        if !self.initialized {
            self.smoothed_pressure = target_p;
            self.initialized = true;
            (self.smoothed_pressure, true)
        } else {
            let dt = dt_since_last_push.clamp(0.001, 0.25);
            let alpha = 1.0 - (-dt / 0.015_f32).exp();
            self.smoothed_pressure += (target_p - self.smoothed_pressure) * alpha;
            (self.smoothed_pressure, false)
        }
    }
}

/// Maps normalized pressure `p` in `[0.0, 1.0]` to stroke width relative to `base_width`.
/// `p = 0.5` maps to `1.0x`, `p = 0.0` maps to `0.50x`, and `p = 1.0` maps to `1.40x`.
pub fn stroke_width_for_pressure(base_width: f32, p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    let scale = if p >= 0.5 {
        1.0 + 0.40 * (2.0 * p - 1.0)
    } else {
        1.0 + 0.50 * (2.0 * p - 1.0)
    };
    base_width * scale
}

/// Returns true if any point has a non-default pressure (`p != 0.5`).
pub fn has_non_default_pressure(pts: &[DrawPoint]) -> bool {
    pts.iter().any(|pt| (pt.p - 0.5).abs() > 1e-3)
}

/// Smooths a raw freehand `DrawPoint` stroke into a `C^1`-continuous spline while interpolating `p`.
pub fn smooth_freehand_points(pts: &[DrawPoint], closed: bool) -> Vec<DrawPoint> {
    let mut raw: Vec<DrawPoint> = Vec::with_capacity(pts.len());
    for &pt in pts {
        if raw
            .last()
            .is_none_or(|prev| dist_pt([prev.x, prev.y], [pt.x, pt.y]) >= 0.5)
        {
            raw.push(pt);
        }
    }
    if closed
        && raw.len() > 2
        && dist_pt(
            [raw[0].x, raw[0].y],
            [raw.last().unwrap().x, raw.last().unwrap().y],
        ) < 0.5
    {
        raw.pop();
    }
    let n = raw.len();
    if n <= 2 {
        return raw;
    }

    let mut filtered = raw.clone();
    if n >= 4 {
        for i in 0..n {
            if !closed && (i == 0 || i == n - 1) {
                continue;
            }
            let prev = raw[(i + n - 1) % n];
            let cur = raw[i];
            let next = raw[(i + 1) % n];
            filtered[i] = DrawPoint {
                x: 0.2 * prev.x + 0.6 * cur.x + 0.2 * next.x,
                y: 0.2 * prev.y + 0.6 * cur.y + 0.2 * next.y,
                p: 0.2 * prev.p + 0.6 * cur.p + 0.2 * next.p,
            };
        }
    }

    let mids: Vec<DrawPoint> = (0..n)
        .map(|i| {
            let a = filtered[i];
            let b = filtered[(i + 1) % n];
            DrawPoint {
                x: (a.x + b.x) * 0.5,
                y: (a.y + b.y) * 0.5,
                p: (a.p + b.p) * 0.5,
            }
        })
        .collect();

    let append_quad = |out: &mut Vec<DrawPoint>, a: DrawPoint, c: DrawPoint, b: DrawPoint| {
        let mid_ab = [(a.x + b.x) * 0.5, (a.y + b.y) * 0.5];
        let dev = dist_pt([c.x, c.y], mid_ab);
        let chord = dist_pt([a.x, a.y], [b.x, b.y]);
        let steps = ((dev / 0.25).sqrt().ceil() as usize)
            .max((chord / 10.0).ceil() as usize)
            .clamp(2, 14);
        for s in 1..=steps {
            let t = s as f32 / steps as f32;
            let u = 1.0 - t;
            let [x, y] = eval_quad_bezier([a.x, a.y], [c.x, c.y], [b.x, b.y], t);
            let p = u * u * a.p + 2.0 * u * t * c.p + t * t * b.p;
            out.push(DrawPoint { x, y, p });
        }
    };

    let mut out = Vec::with_capacity(n * 4);
    if closed {
        out.push(mids[n - 1]);
        for i in 0..n {
            let a = mids[(i + n - 1) % n];
            let c = filtered[i];
            let b = mids[i];
            append_quad(&mut out, a, c, b);
        }
    } else {
        out.push(filtered[0]);
        out.push(mids[0]);
        for i in 1..(n - 1) {
            append_quad(&mut out, mids[i - 1], filtered[i], mids[i]);
        }
        out.push(filtered[n - 1]);
    }
    out
}

/// Walks continuous arc length along `pts` and splits it into dash/gap sub-strokes while interpolating `p`.
pub fn dashed_draw_points(
    pts: &[DrawPoint],
    dash_len: f32,
    gap_len: f32,
    closed: bool,
) -> Vec<Vec<DrawPoint>> {
    if pts.len() < 2 {
        return Vec::new();
    }
    let dash_len = dash_len.max(0.25);
    let gap_len = gap_len.max(1.0);

    let mut out = Vec::new();
    let mut cur: Vec<DrawPoint> = Vec::new();
    let mut in_dash = true;
    let mut remaining = dash_len;
    let mut dash_start_dir: Option<[f32; 2]> = None;

    let push_finished_dash =
        |cur: &mut Vec<DrawPoint>, dir: Option<[f32; 2]>, out: &mut Vec<Vec<DrawPoint>>| {
            if cur.is_empty() {
                return;
            }
            if cur.len() == 1 {
                let d = dir.unwrap_or([1.0, 0.0]);
                let p0 = cur[0];
                cur.push(DrawPoint {
                    x: p0.x + d[0] * 0.25,
                    y: p0.y + d[1] * 0.25,
                    p: p0.p,
                });
            }
            out.push(std::mem::take(cur));
        };

    let edge_count = if closed && pts.len() >= 3 {
        pts.len()
    } else {
        pts.len() - 1
    };

    for i in 0..edge_count {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let len = dx.hypot(dy);
        if len < 1e-4 {
            continue;
        }
        let ux = dx / len;
        let uy = dy / len;
        let mut pos = 0.0;

        while pos < len - 1e-4 {
            let take = (len - pos).min(remaining);
            let t0 = pos / len;
            let t1 = (pos + take) / len;
            let p0 = DrawPoint {
                x: a.x + dx * t0,
                y: a.y + dy * t0,
                p: a.p + (b.p - a.p) * t0,
            };
            let p1 = DrawPoint {
                x: a.x + dx * t1,
                y: a.y + dy * t1,
                p: a.p + (b.p - a.p) * t1,
            };
            if in_dash {
                if cur.is_empty() {
                    cur.push(p0);
                    dash_start_dir = Some([ux, uy]);
                }
                if cur
                    .last()
                    .is_none_or(|prev| dist_pt([prev.x, prev.y], [p1.x, p1.y]) >= 1e-3)
                {
                    cur.push(p1);
                }
            }
            pos += take;
            remaining -= take;
            if remaining <= 1e-4 {
                if in_dash {
                    push_finished_dash(&mut cur, dash_start_dir.take(), &mut out);
                    in_dash = false;
                    remaining = gap_len;
                } else {
                    in_dash = true;
                    remaining = dash_len;
                }
            }
        }
    }

    if in_dash && !cur.is_empty() {
        push_finished_dash(&mut cur, dash_start_dir.take(), &mut out);
    }

    out
}

/// Computes closed filled outline contour(s) for a variable-width `DrawPoint` stroke (used by SVG export).
pub fn variable_stroke_outline_contours(
    pts: &[DrawPoint],
    base_width: f32,
    closed: bool,
) -> Vec<Vec<[f32; 2]>> {
    let mut clean: Vec<DrawPoint> = Vec::with_capacity(pts.len());
    for &pt in pts {
        if clean
            .last()
            .is_none_or(|prev| dist_pt([prev.x, prev.y], [pt.x, pt.y]) >= 0.25)
        {
            clean.push(pt);
        }
    }
    if closed
        && clean.len() > 2
        && dist_pt(
            [clean[0].x, clean[0].y],
            [clean.last().unwrap().x, clean.last().unwrap().y],
        ) < 0.25
    {
        clean.pop();
    }
    if clean.is_empty() {
        return Vec::new();
    }
    if clean.len() == 1 {
        let r = (stroke_width_for_pressure(base_width, clean[0].p) * 0.5).max(0.25);
        let steps = 16usize;
        let circle = (0..steps)
            .map(|i| {
                let a = (i as f32 / steps as f32) * std::f32::consts::TAU;
                [clean[0].x + r * a.cos(), clean[0].y + r * a.sin()]
            })
            .collect();
        return vec![circle];
    }

    let n_pts = clean.len();
    let seg_count = if closed { n_pts } else { n_pts - 1 };
    let radii: Vec<f32> = clean
        .iter()
        .map(|pt| (stroke_width_for_pressure(base_width, pt.p) * 0.5).max(0.25))
        .collect();

    struct SegInfo {
        u: [f32; 2],
        n: [f32; 2],
        phi: f32,
        n_pos: [f32; 2],
        n_neg: [f32; 2],
    }

    let mut segs = Vec::with_capacity(seg_count);
    for i in 0..seg_count {
        let a = clean[i];
        let b = clean[(i + 1) % n_pts];
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let d = dx.hypot(dy).max(1e-4);
        let u = [dx / d, dy / d];
        let n = [-u[1], u[0]];
        let sin_phi = ((radii[i] - radii[(i + 1) % n_pts]) / d).clamp(-0.95, 0.95);
        let phi = sin_phi.asin();
        let cos_phi = (1.0 - sin_phi * sin_phi).sqrt();
        let n_pos = [
            n[0] * cos_phi + u[0] * sin_phi,
            n[1] * cos_phi + u[1] * sin_phi,
        ];
        let n_neg = [
            -n[0] * cos_phi + u[0] * sin_phi,
            -n[1] * cos_phi + u[1] * sin_phi,
        ];
        segs.push(SegInfo {
            u,
            n,
            phi,
            n_pos,
            n_neg,
        });
    }

    let cross = |a: [f32; 2], b: [f32; 2]| a[0] * b[1] - a[1] * b[0];
    let dot = |a: [f32; 2], b: [f32; 2]| a[0] * b[0] + a[1] * b[1];

    let push_rotated_arc =
        |out: &mut Vec<[f32; 2]>, center: [f32; 2], r: f32, from_n: [f32; 2], delta_angle: f32| {
            let steps = ((delta_angle.abs() * r / 1.5).ceil() as usize).clamp(2, 20);
            for k in 0..=steps {
                let a = delta_angle * (k as f32 / steps as f32);
                let (s, c) = a.sin_cos();
                let dir = [from_n[0] * c - from_n[1] * s, from_n[0] * s + from_n[1] * c];
                out.push([center[0] + dir[0] * r, center[1] + dir[1] * r]);
            }
        };

    if !closed {
        let mut contour = Vec::with_capacity(n_pts * 4);
        contour.push([
            clean[0].x + segs[0].n_pos[0] * radii[0],
            clean[0].y + segs[0].n_pos[1] * radii[0],
        ]);
        for i in 1..(n_pts - 1) {
            let prev = &segs[i - 1];
            let next = &segs[i];
            let r = radii[i];
            let c = [clean[i].x, clean[i].y];
            if dot(prev.u, next.u) < -0.999 {
                push_rotated_arc(&mut contour, c, r, prev.n_pos, -std::f32::consts::PI);
            } else {
                let turn = cross(prev.u, next.u).atan2(dot(prev.u, next.u));
                let delta_pos = turn + prev.phi - next.phi;
                if delta_pos < -1e-4 {
                    push_rotated_arc(&mut contour, c, r, prev.n_pos, delta_pos);
                } else {
                    contour.push([c[0] + prev.n_pos[0] * r, c[1] + prev.n_pos[1] * r]);
                    contour.push([c[0] + next.n_pos[0] * r, c[1] + next.n_pos[1] * r]);
                }
            }
        }
        let last = &segs[seg_count - 1];
        let r_last = radii[n_pts - 1];
        let c_last = [clean[n_pts - 1].x, clean[n_pts - 1].y];
        let a_start = std::f32::consts::FRAC_PI_2 - last.phi;
        let a_end = -a_start;
        let cap_steps = ((r_last * 1.5).ceil() as usize).clamp(6, 16);
        for k in 0..=cap_steps {
            let t = k as f32 / cap_steps as f32;
            let a = a_start + (a_end - a_start) * t;
            let dir = [
                last.u[0] * a.cos() + last.n[0] * a.sin(),
                last.u[1] * a.cos() + last.n[1] * a.sin(),
            ];
            contour.push([c_last[0] + dir[0] * r_last, c_last[1] + dir[1] * r_last]);
        }

        for i in (1..(n_pts - 1)).rev() {
            let prev = &segs[i - 1];
            let next = &segs[i];
            let r = radii[i];
            let c = [clean[i].x, clean[i].y];
            if dot(prev.u, next.u) < -0.999 {
                contour.push([c[0] + next.n_neg[0] * r, c[1] + next.n_neg[1] * r]);
                contour.push([c[0] + prev.n_neg[0] * r, c[1] + prev.n_neg[1] * r]);
            } else {
                let turn = cross(prev.u, next.u).atan2(dot(prev.u, next.u));
                let delta_neg = turn + next.phi - prev.phi;
                if delta_neg > 1e-4 {
                    push_rotated_arc(&mut contour, c, r, next.n_neg, -delta_neg);
                } else {
                    contour.push([c[0] + next.n_neg[0] * r, c[1] + next.n_neg[1] * r]);
                    contour.push([c[0] + prev.n_neg[0] * r, c[1] + prev.n_neg[1] * r]);
                }
            }
        }
        let first = &segs[0];
        let r_0 = radii[0];
        let c_0 = [clean[0].x, clean[0].y];
        let a0_start = 3.0 * std::f32::consts::FRAC_PI_2 + first.phi;
        let a0_end = std::f32::consts::FRAC_PI_2 - first.phi;
        let cap_steps0 = ((r_0 * 1.5).ceil() as usize).clamp(6, 16);
        for k in 0..=cap_steps0 {
            let t = k as f32 / cap_steps0 as f32;
            let a = a0_start + (a0_end - a0_start) * t;
            let dir = [
                first.u[0] * a.cos() + first.n[0] * a.sin(),
                first.u[1] * a.cos() + first.n[1] * a.sin(),
            ];
            contour.push([c_0[0] + dir[0] * r_0, c_0[1] + dir[1] * r_0]);
        }

        vec![contour]
    } else {
        let mut pos_loop = Vec::with_capacity(n_pts * 2);
        for i in 0..n_pts {
            let prev = &segs[(i + seg_count - 1) % seg_count];
            let next = &segs[i];
            let r = radii[i];
            let c = [clean[i].x, clean[i].y];
            if dot(prev.u, next.u) < -0.999 {
                push_rotated_arc(&mut pos_loop, c, r, prev.n_pos, -std::f32::consts::PI);
            } else {
                let turn = cross(prev.u, next.u).atan2(dot(prev.u, next.u));
                let delta_pos = turn + prev.phi - next.phi;
                if delta_pos < -1e-4 {
                    push_rotated_arc(&mut pos_loop, c, r, prev.n_pos, delta_pos);
                } else {
                    pos_loop.push([c[0] + prev.n_pos[0] * r, c[1] + prev.n_pos[1] * r]);
                    pos_loop.push([c[0] + next.n_pos[0] * r, c[1] + next.n_pos[1] * r]);
                }
            }
        }

        let mut neg_loop = Vec::with_capacity(n_pts * 2);
        for i in (0..n_pts).rev() {
            let prev = &segs[(i + seg_count - 1) % seg_count];
            let next = &segs[i];
            let r = radii[i];
            let c = [clean[i].x, clean[i].y];
            if dot(prev.u, next.u) < -0.999 {
                neg_loop.push([c[0] + next.n_neg[0] * r, c[1] + next.n_neg[1] * r]);
                neg_loop.push([c[0] + prev.n_neg[0] * r, c[1] + prev.n_neg[1] * r]);
            } else {
                let turn = cross(prev.u, next.u).atan2(dot(prev.u, next.u));
                let delta_neg = turn + next.phi - prev.phi;
                if delta_neg > 1e-4 {
                    push_rotated_arc(&mut neg_loop, c, r, next.n_neg, -delta_neg);
                } else {
                    neg_loop.push([c[0] + next.n_neg[0] * r, c[1] + next.n_neg[1] * r]);
                    neg_loop.push([c[0] + prev.n_neg[0] * r, c[1] + prev.n_neg[1] * r]);
                }
            }
        }

        vec![pos_loop, neg_loop]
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
        DashStyle::Dotted => dashed_segment(a, b, stroke_px * 0.15, stroke_px * 2.2),
        DashStyle::Draw => {
            let mut rng = Rng::from_seed(seed);
            let p1 = sketchy_line(&mut rng, a, b, 0.95);
            let p2 = sketchy_line(&mut rng, a, b, 0.55);
            vec![p1, p2]
        }
    }
}

pub fn dashed_segment(a: [f32; 2], b: [f32; 2], dash_len: f32, gap_len: f32) -> Vec<Vec<[f32; 2]>> {
    dashed_polyline(&[a, b], dash_len, gap_len, false)
}

/// Walks continuous arc length along `pts` and splits it into dash/gap sub-polylines.
/// Works seamlessly across curved/approximated closed polygons (e.g. Ellipse, Pill, Cloud)
/// whose individual edges are shorter than `dash_len`.
pub fn dashed_polyline(
    pts: &[[f32; 2]],
    dash_len: f32,
    gap_len: f32,
    closed: bool,
) -> Vec<Vec<[f32; 2]>> {
    if pts.len() < 2 {
        return Vec::new();
    }
    let dash_len = dash_len.max(0.25);
    let gap_len = gap_len.max(1.0);

    let mut out = Vec::new();
    let mut cur: Vec<[f32; 2]> = Vec::new();
    let mut in_dash = true;
    let mut remaining = dash_len;
    let mut dash_start_dir: Option<[f32; 2]> = None;

    let push_finished_dash =
        |cur: &mut Vec<[f32; 2]>, dir: Option<[f32; 2]>, out: &mut Vec<Vec<[f32; 2]>>| {
            if cur.is_empty() {
                return;
            }
            if cur.len() == 1 {
                let d = dir.unwrap_or([1.0, 0.0]);
                let p0 = cur[0];
                cur.push([p0[0] + d[0] * 0.25, p0[1] + d[1] * 0.25]);
            }
            out.push(std::mem::take(cur));
        };

    let edge_count = if closed && pts.len() >= 3 {
        pts.len()
    } else {
        pts.len() - 1
    };

    for i in 0..edge_count {
        let a = pts[i];
        let b = pts[(i + 1) % pts.len()];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = dx.hypot(dy);
        if len < 1e-4 {
            continue;
        }
        let ux = dx / len;
        let uy = dy / len;
        let mut pos = 0.0;

        while pos < len - 1e-4 {
            let take = (len - pos).min(remaining);
            let p0 = [a[0] + ux * pos, a[1] + uy * pos];
            let p1 = [a[0] + ux * (pos + take), a[1] + uy * (pos + take)];
            if in_dash {
                if cur.is_empty() {
                    cur.push(p0);
                    dash_start_dir = Some([ux, uy]);
                }
                if cur.last().is_none_or(|&prev| dist_pt(prev, p1) >= 1e-3) {
                    cur.push(p1);
                }
            }
            pos += take;
            remaining -= take;
            if remaining <= 1e-4 {
                if in_dash {
                    push_finished_dash(&mut cur, dash_start_dir.take(), &mut out);
                    in_dash = false;
                    remaining = gap_len;
                } else {
                    in_dash = true;
                    remaining = dash_len;
                }
            }
        }
    }

    if in_dash && !cur.is_empty() {
        push_finished_dash(&mut cur, dash_start_dir.take(), &mut out);
    }

    out
}

/// Subdivides a line segment into a smooth, ballpoint-pen cubic Bezier curve with subtle organic bow.
pub fn sketchy_line(rng: &mut Rng, a: [f32; 2], b: [f32; 2], roughness: f32) -> Vec<[f32; 2]> {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = (dx * dx + dy * dy).sqrt();
    if len < 2.0 {
        return vec![a, b];
    }
    let ux = dx / len;
    let uy = dy / len;
    let nx = -uy;
    let ny = ux;

    let amp = (len * 0.0065).clamp(0.4, 2.0) * roughness;
    let bow = rng.signed() * amp;
    let skew = rng.signed() * amp * 0.35;

    let start_n = rng.signed() * 0.35 * roughness;
    let start_t = rng.signed() * 0.45 * roughness;
    let end_n = rng.signed() * 0.35 * roughness;
    let end_t = rng.signed() * 0.45 * roughness;

    let p0 = [
        a[0] + nx * start_n + ux * start_t,
        a[1] + ny * start_n + uy * start_t,
    ];
    let p3 = [
        b[0] + nx * end_n + ux * end_t,
        b[1] + ny * end_n + uy * end_t,
    ];

    let t1 = 0.32 + rng.signed() * 0.05;
    let t2 = 0.68 + rng.signed() * 0.05;
    let off1 = bow + skew;
    let off2 = bow - skew;

    let p1 = [a[0] + dx * t1 + nx * off1, a[1] + dy * t1 + ny * off1];
    let p2 = [a[0] + dx * t2 + nx * off2, a[1] + dy * t2 + ny * off2];

    let steps = ((len / 12.0).ceil() as usize).clamp(8, 28);
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        pts.push(eval_cubic_bezier(p0, p1, p2, p3, t));
    }
    pts
}

fn draw_corner_radius(geo: GeoKind, w: f32, h: f32) -> f32 {
    let m = w.min(h);
    match geo {
        GeoKind::Rectangle => (m * 0.08).clamp(3.0, 8.0),
        GeoKind::Diamond | GeoKind::Triangle => (m * 0.06).clamp(2.5, 6.0),
        GeoKind::Star => (m * 0.035).clamp(1.5, 3.5),
        GeoKind::Ellipse | GeoKind::Pill | GeoKind::Cloud => 0.0,
    }
}

/// Fillets every corner of a closed polygon with tangent-continuous quadratic Bezier arcs.
pub fn round_polygon_corners(
    poly: &[[f32; 2]],
    max_radius: f32,
    arc_steps: usize,
) -> Vec<[f32; 2]> {
    let n = poly.len();
    if n < 3 || max_radius < 0.5 || arc_steps == 0 {
        return poly.to_vec();
    }
    let mut out = Vec::with_capacity(n * (arc_steps + 2));
    for i in 0..n {
        let prev = poly[(i + n - 1) % n];
        let cur = poly[i];
        let next = poly[(i + 1) % n];
        let len_in = dist_pt(prev, cur);
        let len_out = dist_pt(cur, next);
        if len_in < 1e-3 || len_out < 1e-3 {
            out.push(cur);
            continue;
        }
        let r = max_radius.min(len_in * 0.25).min(len_out * 0.25);
        if r < 0.5 {
            out.push(cur);
            continue;
        }
        let ux_in = (cur[0] - prev[0]) / len_in;
        let uy_in = (cur[1] - prev[1]) / len_in;
        let ux_out = (next[0] - cur[0]) / len_out;
        let uy_out = (next[1] - cur[1]) / len_out;

        let p_enter = [cur[0] - ux_in * r, cur[1] - uy_in * r];
        let p_exit = [cur[0] + ux_out * r, cur[1] + uy_out * r];

        out.push(p_enter);
        for s in 1..=arc_steps {
            let t = s as f32 / arc_steps as f32;
            out.push(eval_quad_bezier(p_enter, cur, p_exit, t));
        }
    }
    out
}

/// Polygon used for solid/semi/pattern fills of a `GeoKind` so fills match rounded `DashStyle::Draw` strokes.
pub fn geo_fill_polygon(geo: GeoKind, w: f32, h: f32, dash: DashStyle) -> Vec<[f32; 2]> {
    let base = geo_outline_polygon(geo, w, h);
    if dash == DashStyle::Draw {
        let r = draw_corner_radius(geo, w, h);
        if r > 0.5 {
            return round_polygon_corners(&base, r, 5);
        }
    }
    base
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
            let (d, g) = dash_lengths(dash, stroke_px);
            out.extend(dashed_polyline(&base, d, g, true));
        }
        DashStyle::Draw => {
            let mut rng = Rng::from_seed(seed);
            match geo {
                GeoKind::Ellipse => {
                    out.push(sketchy_ellipse(&mut rng, w, h, 0.95));
                    out.push(sketchy_ellipse(&mut rng, w, h, 0.55));
                }
                GeoKind::Pill | GeoKind::Cloud => {
                    out.push(sketchy_closed_curve(&mut rng, &base, 0.95));
                    out.push(sketchy_closed_curve(&mut rng, &base, 0.55));
                }
                GeoKind::Rectangle | GeoKind::Diamond | GeoKind::Triangle | GeoKind::Star => {
                    let corner_r = draw_corner_radius(geo, w, h);
                    out.push(sketchy_rounded_polygon(&mut rng, &base, corner_r, 0.95));
                    out.push(sketchy_rounded_polygon(&mut rng, &base, corner_r, 0.55));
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
    let steps = 72;
    let overlap = 4;
    let start_angle = rng.signed() * 0.35;
    let amp_r = (w.min(h) * 0.008).clamp(0.45, 1.5) * roughness;
    let p1 = rng.signed() * std::f32::consts::PI;
    let p2 = rng.signed() * std::f32::consts::PI;
    let p3 = rng.signed() * std::f32::consts::PI;
    let c1 = rng.signed() * 0.65;
    let c2 = rng.signed() * 0.45;
    let c3 = rng.signed() * 0.55;

    let mut pts = Vec::with_capacity(steps + overlap + 1);
    for i in 0..=(steps + overlap) {
        let a = (i as f32 / steps as f32) * std::f32::consts::TAU + start_angle;
        let mod_r =
            amp_r * (c1 * (2.0 * a + p1).sin() + c2 * (3.0 * a + p2).sin() + c3 * (a + p3).sin());
        pts.push([cx + (rx + mod_r) * a.cos(), cy + (ry + mod_r) * a.sin()]);
    }
    pts
}

fn sketchy_closed_curve(rng: &mut Rng, base: &[[f32; 2]], roughness: f32) -> Vec<[f32; 2]> {
    let n = base.len();
    if n < 3 {
        return base.to_vec();
    }
    let mut cum_len = Vec::with_capacity(n);
    let mut total_len = 0.0_f32;
    for i in 0..n {
        cum_len.push(total_len);
        total_len += dist_pt(base[i], base[(i + 1) % n]);
    }
    total_len = total_len.max(1.0);

    let amp = (total_len * 0.0022).clamp(0.4, 1.35) * roughness;
    let p1 = rng.signed() * std::f32::consts::PI;
    let p2 = rng.signed() * std::f32::consts::PI;
    let p3 = rng.signed() * std::f32::consts::PI;
    let c1 = rng.signed() * 0.65;
    let c2 = rng.signed() * 0.45;
    let c3 = rng.signed() * 0.55;
    let start_idx = ((rng.next_u64() as usize) % n).min(n - 1);
    let overlap = 3;

    let mut pts = Vec::with_capacity(n + overlap + 1);
    for k in 0..=(n + overlap) {
        let i = (start_idx + k) % n;
        let prev = base[(i + n - 1) % n];
        let next = base[(i + 1) % n];
        let tx = next[0] - prev[0];
        let ty = next[1] - prev[1];
        let tlen = tx.hypot(ty).max(1e-3);
        let nx = ty / tlen;
        let ny = -tx / tlen;

        let theta = (cum_len[i] / total_len) * std::f32::consts::TAU;
        let off = amp
            * (c1 * (2.0 * theta + p1).sin()
                + c2 * (3.0 * theta + p2).sin()
                + c3 * (theta + p3).sin());
        pts.push([base[i][0] + nx * off, base[i][1] + ny * off]);
    }
    pts
}

fn sketchy_rounded_polygon(
    rng: &mut Rng,
    base: &[[f32; 2]],
    max_radius: f32,
    roughness: f32,
) -> Vec<[f32; 2]> {
    let n = base.len();
    if n < 3 {
        return base.to_vec();
    }
    let perturbed: Vec<[f32; 2]> = base
        .iter()
        .map(|&p| {
            [
                p[0] + rng.signed() * 0.5 * roughness,
                p[1] + rng.signed() * 0.5 * roughness,
            ]
        })
        .collect();

    let mut enters = Vec::with_capacity(n);
    let mut exits = Vec::with_capacity(n);
    for i in 0..n {
        let prev = perturbed[(i + n - 1) % n];
        let cur = perturbed[i];
        let next = perturbed[(i + 1) % n];
        let len_in = dist_pt(prev, cur).max(1e-3);
        let len_out = dist_pt(cur, next).max(1e-3);
        let r = max_radius.min(len_in * 0.25).min(len_out * 0.25);
        let ux_in = (cur[0] - prev[0]) / len_in;
        let uy_in = (cur[1] - prev[1]) / len_in;
        let ux_out = (next[0] - cur[0]) / len_out;
        let uy_out = (next[1] - cur[1]) / len_out;
        enters.push([cur[0] - ux_in * r, cur[1] - uy_in * r]);
        exits.push([cur[0] + ux_out * r, cur[1] + uy_out * r]);
    }

    let mut pts = Vec::with_capacity(n * 16);
    let arc_steps = 6usize;
    pts.push(enters[0]);

    for i in 0..n {
        // Corner i fillet arc from enters[i] -> exits[i] around perturbed[i]
        for s in 1..=arc_steps {
            let t = s as f32 / arc_steps as f32;
            pts.push(eval_quad_bezier(enters[i], perturbed[i], exits[i], t));
        }

        // Smooth ballpoint cubic edge from exits[i] -> enters[(i + 1) % n]
        let a = exits[i];
        let b = enters[(i + 1) % n];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let edge_len = dx.hypot(dy);
        if edge_len >= 2.0 {
            let nx = -dy / edge_len;
            let ny = dx / edge_len;
            let amp = (edge_len * 0.0055).clamp(0.3, 1.4) * roughness;
            let bow = rng.signed() * amp;
            let skew = rng.signed() * amp * 0.35;
            let c1 = [
                a[0] + dx * 0.33 + nx * (bow + skew),
                a[1] + dy * 0.33 + ny * (bow + skew),
            ];
            let c2 = [
                a[0] + dx * 0.67 + nx * (bow - skew),
                a[1] + dy * 0.67 + ny * (bow - skew),
            ];
            let edge_steps = ((edge_len / 14.0).ceil() as usize).clamp(4, 20);
            for s in 1..=edge_steps {
                let t = s as f32 / edge_steps as f32;
                pts.push(eval_cubic_bezier(a, c1, c2, b, t));
            }
        } else {
            pts.push(b);
        }
    }

    // Subtle smooth pen-lift overlap along the first corner arc
    for s in 1..=(arc_steps / 2).max(1) {
        let t = s as f32 / arc_steps as f32;
        pts.push(eval_quad_bezier(enters[0], perturbed[0], exits[0], t));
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
        GeoKind::Ellipse => (0..64)
            .map(|i| {
                let a = (i as f32 / 64.0) * std::f32::consts::TAU;
                [w * 0.5 + w * 0.5 * a.cos(), h * 0.5 + h * 0.5 * a.sin()]
            })
            .collect(),
        GeoKind::Pill => {
            let r = (w.min(h) * 0.5).min(36.0);
            rounded_rect_polygon(w, h, r, 14)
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
            let steps = 96;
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

/// Returns `(dash_len, gap_len)` in world pixels for `DashStyle::Dashed` or `DashStyle::Dotted`.
pub fn dash_lengths(dash: DashStyle, stroke_px: f32) -> (f32, f32) {
    match dash {
        DashStyle::Dotted => (stroke_px * 0.25, stroke_px * 2.2),
        _ => (stroke_px * 3.5, stroke_px * 2.5),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashed_polyline_splits_curved_ellipse_into_dashes() {
        let ellipse = geo_outline_polygon(GeoKind::Ellipse, 200.0, 140.0);
        let dashes =
            geo_stroke_polylines("e1", GeoKind::Ellipse, 200.0, 140.0, DashStyle::Dashed, 3.0);
        assert!(
            dashes.len() >= 10,
            "expected multiple distinct dashes around 64-vertex ellipse, got {} (vertices {})",
            dashes.len(),
            ellipse.len()
        );
        let dots =
            geo_stroke_polylines("e1", GeoKind::Ellipse, 200.0, 140.0, DashStyle::Dotted, 3.0);
        assert!(
            dots.len() >= 25,
            "expected many dots around 64-vertex ellipse, got {}",
            dots.len()
        );
    }
}
