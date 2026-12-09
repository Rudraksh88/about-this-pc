//! The glass surface: a squircle (straight edges, one cubic per corner with
//! handles `k * radius`) filled, outlined and lit at its edge.
//!
//! A CPU port of the glass-light shader (`am_glassedge.frag`, the MusiK
//! card; its lineage is macdialog's `bellrim.frag` and the dock's
//! `paintBellLight`): a dark outline eased across the top and bottom, a thin
//! rim light and an exponential glow under it whose top and bottom light
//! swells to mid-edge in a cosine bell, a side rim fading out by mid-height,
//! contours solved on the shape's own cubic corner (so outline and light are
//! concentric with the fill), even 1 px lines round the corners, and the
//! light dithered so a faint glow has no bands. Light is white (vibrancy 0):
//! what is beneath is the compositor's blur, which a client cannot sample.

use super::{Frame, coverage, dither};

#[derive(Debug, Clone, Copy)]
pub struct Squircle {
    pub w: f32,
    pub h: f32,
    pub r: f32,
    pub k: f32,
    /// corner(t).x by target = corner.x - corner.y (see depth), sampled
    /// uniformly over -1..1: the bisection done once per handle factor.
    lut: &'static [f32],
}

const LUT_N: usize = 2048;

fn corner_k(k: f32, t: f32) -> (f32, f32) {
    let u = 1.0 - t;
    let b = 3.0 * u * u * t;
    let c = 3.0 * u * t * t;
    (-(u * u * u) - b - c * k, -b * k - c - t * t * t)
}

fn lut_for(k: f32) -> &'static [f32] {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<u32, &'static [f32]>>> = OnceLock::new();
    let mut map = CACHE.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap();
    map.entry(k.to_bits()).or_insert_with(|| {
        let v: Vec<f32> = (0..=LUT_N)
            .map(|i| {
                let target = -1.0 + 2.0 * i as f32 / LUT_N as f32;
                let (mut lo, mut hi) = (0.0f32, 1.0f32);
                for _ in 0..30 {
                    let mid = 0.5 * (lo + hi);
                    let (bx, by) = corner_k(k, mid);
                    if bx - by < target {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                corner_k(k, 0.5 * (lo + hi)).0
            })
            .collect();
        Box::leak(v.into_boxed_slice())
    })
}

impl Squircle {
    pub fn new(w: f32, h: f32, r: f32, k: f32) -> Squircle {
        Squircle { w, h, r: r.clamp(0.0, 0.5 * w.min(h)), k, lut: lut_for(k) }
    }

    /// The top-left corner about its centre, radius 1: from the side's end
    /// (-1, 0) to the top's (0, -1), handles along both edges.
    #[inline]
    fn corner(&self, t: f32) -> (f32, f32) {
        corner_k(self.k, t)
    }

    /// Never more than the true depth: depth lies within r of min(q).
    #[inline]
    pub fn depth_lower_bound(&self, x: f32, y: f32) -> f32 {
        x.min(self.w - x).min(y).min(self.h - y) - self.r
    }

    /// How far in the contour through (x, y) lies (negative outside). The
    /// contour at inset i is the outline of the box shrunk by i with the
    /// same corner radius, so a corner point is (i + r, i + r) + r corner(t):
    /// q.x - q.y fixes t, and i follows.
    pub fn depth(&self, x: f32, y: f32) -> f32 {
        let qx = x.min(self.w - x);
        let qy = y.min(self.h - y);
        let r = self.r;
        let diff = qx - qy;
        if r <= 0.0 || diff.abs() >= r {
            return qx.min(qy);
        }
        let f = (diff / r + 1.0) * 0.5 * LUT_N as f32;
        let i = (f as usize).min(LUT_N - 1);
        let a = self.lut[i];
        let cx = a + (self.lut[i + 1] - a) * (f - i as f32);
        qx - r - r * cx
    }

    /// Left inset of the outline at height y (for the 1-bit blur region):
    /// the largest x of the curve across the row [y, y + 1), so a rect
    /// starting there stays inside the painted edge.
    pub fn row_inset(&self, y: f32) -> f32 {
        let r = self.r;
        let yy = y.min(self.h - y - 1.0).max(0.0);
        if yy >= r {
            return 0.0;
        }
        // Inside the corner: solve x on the curve for this y by bisection on t.
        let target = r - yy; // distance up from the corner centre, as r * -corner.y
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..24 {
            let mid = 0.5 * (lo + hi);
            if -self.corner(mid).1 < target / r {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        r + r * self.corner(0.5 * (lo + hi)).0
    }
}

/// Edge light and outline parameters, logical px and 0..1 strengths.
#[derive(Debug, Clone, Copy)]
pub struct Edge {
    pub inner_edge: f32,
    pub rim_depth: f32,
    pub rim_light: f32,
    pub glow_depth: f32,
    pub glow_light: f32,
    pub glow_falloff: f32,
    pub bell_ends: f32,
    pub bell_peak: f32,
    /// Premultiplied outline colour.
    pub outline: [f32; 4],
    pub outline_width: f32,
    pub outline_center: f32,
    pub outline_corner_reach: f32,
    /// The rim's level where a side begins (below the corner), as a share
    /// of the rim light, and the share of the height by which the side's
    /// rim has faded out (0.5: by mid-height).
    pub side_rim: f32,
    pub side_fade: f32,
    /// How the sharp rim and the soft glow (with any whole-fill lift) meet
    /// what is beneath them.
    pub rim_blend: Blend,
    pub glow_blend: Blend,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Blend {
    /// Light added: brightens whatever is beneath.
    PlusLighter,
    /// Black at the light's strength: darkens what is beneath, which still
    /// shows through.
    PlusDarker,
    /// White at the light's strength: a light line whatever is beneath,
    /// even over a darkened glow.
    White,
}

impl Blend {
    /// "plus-lighter", "plus-darker" or "white"; anything else adds light.
    pub fn parse(s: &str) -> Blend {
        match s {
            "plus-darker" => Blend::PlusDarker,
            "white" => Blend::White,
            _ => Blend::PlusLighter,
        }
    }
}

/// Lays `light` over a premultiplied pixel: added (plus-lighter), or as
/// black or white at that alpha, which scales everything beneath, backdrop
/// included, by 1 - light.
fn apply_light(c: &mut [f32; 4], light: f32, blend: Blend) {
    match blend {
        Blend::PlusLighter => {
            c[0] += light;
            c[1] += light;
            c[2] += light;
        }
        Blend::PlusDarker | Blend::White => {
            let k = 1.0 - light;
            let w = if blend == Blend::White { light } else { 0.0 };
            c[0] = w + c[0] * k;
            c[1] = w + c[1] * k;
            c[2] = w + c[2] * k;
            c[3] = light + c[3] * k;
        }
    }
}

struct Lit<'a> {
    e: &'a Edge,
    s: Squircle,
    glow_rows: Vec<f32>,
}

impl<'a> Lit<'a> {
    fn new(e: &'a Edge, s: Squircle) -> Lit<'a> {
        let rows = (e.inner_edge + e.glow_depth + 6.0).ceil() as usize;
        let glow_rows = (0..rows).map(|r| bands_added(e, r as f32, r as f32 + 1.0, e.glow_depth, true)).collect();
        Lit { e, s, glow_rows }
    }

    fn bell(&self, x: f32) -> f32 {
        let r = self.s.r.min(0.5 * self.s.w);
        let t = ((x - r) / (self.s.w - 2.0 * r).max(1.0)).clamp(0.0, 1.0);
        let (p, e) = (self.e.bell_peak, self.e.bell_ends);
        (p + e) * 0.5 + (p - e) * 0.5 * (std::f32::consts::TAU * (t - 0.5)).cos()
    }

    fn glow(&self, depth: f32) -> f32 {
        if self.e.glow_light <= 0.0 {
            return 0.0;
        }
        let f = depth - 0.5;
        let row = f.floor();
        let at = |r: f32| if r < 0.0 { 0.0 } else { self.glow_rows.get(r as usize).copied().unwrap_or(0.0) };
        self.e.glow_light * (at(row) + (at(row + 1.0) - at(row)) * (f - row))
    }

    /// The rim over this pixel: the exact share of the pixel its band
    /// [inner_edge, inner_edge + rim_depth] covers, from `cov` (straight-edge
    /// coverage of "past this distance", which knows the edge's angle).
    /// Deeper than a device pixel, it is cut into pixel-deep sub-bands that
    /// fall off linearly, as the painter's bands do.
    ///
    /// This replaced the painter's own banding (a stroke `step + 0.5` px
    /// wide sampled along the normal at the pixel centre): at 1.5 that band
    /// is 1.75 device px wide, and round a corner it fell on the pixel grid
    /// unevenly, so the arc beaded and the side's first straight pixels lit
    /// up again after the fade.
    fn rim(&self, dist: f32, unit: f32, cov: &dyn Fn(f32) -> f32) -> f32 {
        let e = self.e;
        if e.rim_light <= 0.0 || e.rim_depth <= 0.0 {
            return 0.0;
        }
        let n = (e.rim_depth / unit).round().max(1.0);
        let step = e.rim_depth / n;
        let mut sum = 0.0;
        for i in 0..n as usize {
            let a = e.inner_edge + i as f32 * step;
            let band = (cov(a - dist) - cov(a + step - dist)).max(0.0);
            sum += band * (1.0 - i as f32 / n);
        }
        e.rim_light * sum
    }

    /// The rim's level along the contour, decaying all the way: the bell
    /// across the top and bottom (bell_ends where a corner begins), blended
    /// round the corner by the edge's angle (`gx`, `gy`: the depth's
    /// gradient) down to the side level, which then fades out smoothly by
    /// side_fade of the height.
    ///
    /// It replaces max(top fade, side rim): once the top's fade dropped
    /// under the side rim's constant level it stopped decaying halfway round
    /// the corner, held, and started over down the side, which read as the
    /// light picking up again after the corner.
    fn rim_level(&self, x: f32, y: f32, gx: f32, gy: f32) -> f32 {
        let e = self.e;
        let angle = gy.abs().atan2(gx.abs()) / std::f32::consts::FRAC_PI_2; // 1 top/bottom, 0 sides
        let w = angle * angle * (3.0 - 2.0 * angle);
        let yy = y.min(self.s.h - y);
        let span = (self.s.h * e.side_fade - self.s.r).max(1.0);
        let v = ((yy - self.s.r) / span).clamp(0.0, 1.0);
        let side = e.side_rim * (1.0 - v) * (1.0 - v);
        side + (self.bell(x) - side) * w
    }

    fn vertical_mask(&self, y: f32, band: f32) -> f32 {
        let h = self.s.h.max(1.0);
        let fade = ((self.e.inner_edge + self.s.r * 0.5 + band) / h).clamp(0.0, 0.5);
        if fade <= 0.0 {
            return 0.0;
        }
        let t = y / h;
        (1.0 - t / fade).max((t - (1.0 - fade)) / fade).clamp(0.0, 1.0)
    }
}

fn glow_shape(e: &Edge, u: f32) -> f32 {
    let end = (-e.glow_falloff).exp();
    ((-e.glow_falloff * u).exp() - end) / (1.0 - end)
}

/// The bands' added light over depths lo .. hi, per unit of depth: each
/// band a stroke of width step + 0.5 on its contour, at its shape's value.
fn bands_added(e: &Edge, lo: f32, hi: f32, depth: f32, exponential: bool) -> f32 {
    if depth <= 0.0 {
        return 0.0;
    }
    let steps = depth.ceil().max(1.0);
    let step = depth / steps;
    let half = (step + 0.5) * 0.5;
    let mut sum = 0.0;
    for i in 0..(steps as usize).min(64) {
        let centre = e.inner_edge + i as f32 * step;
        let u = i as f32 / steps;
        let shape = if exponential { glow_shape(e, u) } else { 1.0 - u };
        sum += shape * (hi.min(centre + half) - lo.max(centre - half)).clamp(0.0, hi - lo);
    }
    sum / (hi - lo)
}

/// Paints the squircle `s` with its top-left at device (`ox`, `oy`) at
/// `scale` device px per logical px: `fill` (premultiplied), then the
/// outline, then the edge light added on top (plus `extra_light` across
/// the whole fill, for hover and press). Returns nothing; writes `frame`.
pub fn paint(frame: &mut Frame, ox: f32, oy: f32, s: Squircle, scale: f32, fill: [f32; 4], e: Option<&Edge>, extra_light: f32) {
    let unit = 1.0 / scale;
    let rim_blend = e.map_or(Blend::PlusLighter, |e| e.rim_blend);
    let glow_blend = e.map_or(Blend::PlusLighter, |e| e.glow_blend);
    let lit = e.map(|e| Lit::new(e, s));
    let band_limit = e.map_or(0.0, |e| e.inner_edge + e.rim_depth.max(e.glow_depth) + 2.0).max(2.0);
    let x0 = ox.floor() as i32;
    let y0 = oy.floor() as i32;
    let x1 = (ox + s.w * scale).ceil() as i32;
    let y1 = (oy + s.h * scale).ceil() as i32;
    let side_stop = e.map_or(0.25, |e| ((s.r * e.outline_corner_reach + 1.0) / s.w.max(1.0)).clamp(0.005, 0.25));
    for py in y0.max(0)..y1.min(frame.h as i32) {
        for px in x0.max(0)..x1.min(frame.w as i32) {
            let x = (px as f32 + 0.5 - ox) * unit;
            let y = (py as f32 + 0.5 - oy) * unit;
            let interior = s.depth_lower_bound(x, y) > band_limit + 2.0 * unit;
            let d = if interior { f32::MAX } else { s.depth(x, y) };
            if d < -2.0 * unit {
                continue;
            }
            let mut c;
            if d > band_limit + 2.0 * unit {
                // Interior: flat fill, nothing else.
                c = fill;
                apply_light(&mut c, extra_light, glow_blend);
                frame.over(px, py, c);
                continue;
            }
            // Derivatives per device px, as dFdx/dFdy would give them.
            let dx = 0.5 * (s.depth(x + unit, y) - s.depth(x - unit, y));
            let dy = 0.5 * (s.depth(x, y + unit) - s.depth(x, y - unit));
            // How tightly the contours pack (1 on the straight edges).
            let packing = ((dx * dx + dy * dy).sqrt() / unit).clamp(0.0, 1.0);
            let div = packing.max(0.3);
            // Distance in from the edge for thin lines, even round corners.
            let dist = d / div;
            let (sx, sy) = (dx / div / unit, dy / div / unit);
            // coverage() takes distances in device px.
            let cov = |v: f32| coverage(v * scale, sx, sy);
            let inside_fill = cov(-dist);
            c = [fill[0] * inside_fill, fill[1] * inside_fill, fill[2] * inside_fill, fill[3] * inside_fill];
            let mut light = extra_light * inside_fill;
            let mut rim_light = 0.0;
            if let (Some(e), Some(lit)) = (e, lit.as_ref()) {
                // Outline band: covered between distance 0 and its width.
                let band = (cov(dist - e.outline_width) - cov(dist)).clamp(0.0, 1.0);
                let xs = (x / s.w.max(1.0)).clamp(0.0, 1.0);
                let side = xs.min(1.0 - xs);
                let strength = 1.0 + (e.outline_center - 1.0) * (side / side_stop).clamp(0.0, 1.0);
                let a = band * strength;
                if a > 0.0 {
                    let k = 1.0 - e.outline[3] * a;
                    for ch in 0..4 {
                        c[ch] = e.outline[ch] * a + c[ch] * k;
                    }
                }
                let inside = cov(e.inner_edge - dist);
                if inside > 0.0 && d < band_limit {
                    let across = lit.bell(x);
                    let glow = lit.glow(d) * lit.vertical_mask(y, e.glow_depth) * across * packing * inside;
                    let rim = lit.rim(dist, unit, &cov) * lit.rim_level(x, y, dx, dy);
                    let quantise = |l: f32| ((l * 255.0 + dither(px as f32 + 0.5, py as f32 + 0.5) + 0.5).floor().max(0.0)) / 255.0;
                    if rim_blend == glow_blend && rim_blend == Blend::PlusLighter {
                        if glow + rim > 0.0 {
                            light += quantise(glow + rim);
                        }
                    } else {
                        if glow > 0.0 {
                            light += quantise(glow);
                        }
                        if rim > 0.0 {
                            rim_light = quantise(rim);
                        }
                    }
                }
            }
            // The glow first, then the rim over it.
            apply_light(&mut c, light, glow_blend);
            apply_light(&mut c, rim_light, rim_blend);
            if c[3] > 0.0 || light > 0.0 || rim_light > 0.0 {
                frame.over(px, py, c);
            }
        }
    }
}

/// Coverage of the squircle at each device pixel of a `w` x `h` surface
/// whose shape sits at device (`ox`, `oy`): the shadow's silhouette.
pub fn coverage_mask(w: usize, h: usize, ox: f32, oy: f32, s: Squircle, scale: f32) -> Vec<f32> {
    let unit = 1.0 / scale;
    let mut m = vec![0f32; w * h];
    let x0 = ox.floor().max(0.0) as usize;
    let y0 = oy.floor().max(0.0) as usize;
    let x1 = ((ox + s.w * scale).ceil() as usize).min(w);
    let y1 = ((oy + s.h * scale).ceil() as usize).min(h);
    for py in y0..y1 {
        for px in x0..x1 {
            let x = (px as f32 + 0.5 - ox) * unit;
            let y = (py as f32 + 0.5 - oy) * unit;
            let d = if s.depth_lower_bound(x, y) > 2.0 * unit { f32::MAX } else { s.depth(x, y) };
            m[py * w + px] = if d > 2.0 * unit {
                1.0
            } else if d < -2.0 * unit {
                0.0
            } else {
                let dx = 0.5 * (s.depth(x + unit, y) - s.depth(x - unit, y));
                let dy = 0.5 * (s.depth(x, y + unit) - s.depth(x, y - unit));
                let g = (dx * dx + dy * dy).sqrt().max(1e-6);
                let div = (g / unit).clamp(0.3, 1.0);
                coverage(-d / div * scale, dx / div / unit, dy / div / unit)
            };
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_is_distance_on_straight_edges() {
        let s = Squircle::new(100.0, 60.0, 10.0, 0.757);
        assert!((s.depth(50.0, 3.0) - 3.0).abs() < 1e-5);
        assert!((s.depth(2.0, 30.0) - 2.0).abs() < 1e-5);
        assert!((s.depth(98.0, 30.0) - 2.0).abs() < 1e-5);
        assert!(s.depth(-1.0, 30.0) < 0.0);
    }

    #[test]
    fn corner_point_has_zero_depth() {
        let s = Squircle::new(100.0, 60.0, 10.0, 0.757);
        let (cx, cy) = s.corner(0.5);
        let (x, y) = (10.0 + 10.0 * cx, 10.0 + 10.0 * cy);
        assert!(s.depth(x, y).abs() < 1e-3, "{}", s.depth(x, y));
    }

    #[test]
    fn row_inset_on_the_curve() {
        let s = Squircle::new(100.0, 60.0, 10.0, 0.757);
        assert_eq!(s.row_inset(30.0), 0.0);
        let i = s.row_inset(0.0);
        assert!(i > 0.0 && i <= 10.0);
        // A point just inside the inset on that row is inside the shape.
        assert!(s.depth(i + 0.01, 0.5) >= -1e-3);
    }
}
