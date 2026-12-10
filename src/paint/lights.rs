//! Traffic lights: the glass faces of the user's Sierra Breeze Enhanced
//! decoration (`drawMacSierraButtonFace` / `macGlass` in breezebutton.cpp,
//! mirrored by Ghostty's glassgen.py and the Chromium title buttons), so
//! this window's buttons match every server-side decorated window.
//!
//! Evaluated per device pixel, layer by layer as QPainter stacks them: the
//! fill's vertical hue shift, the pooled light in the lower half, the soft
//! glow inside the upper edge, the hover light (plus) or press shade, and
//! the crisp rims along the top and bottom (plus). A disabled button, or
//! every button of an inactive window, is the muted glass `whiteTint()`
//! makes of it: translucent white fading downwards under white rims.
//!
//! On light glass the lights are macOS 27's light-appearance ones instead,
//! fitted to its screenshots (`face_on_light`).

use super::Frame;

#[derive(Clone, Copy)]
struct EdgeLight {
    offset: f32,
    width: f32,
    min_px: f32,
    falloff: f32,
}

const GLOW_EDGE: EdgeLight = EdgeLight { offset: 0.486, width: 0.438, min_px: 0.0, falloff: 0.518 };
const RIM_EDGE: EdgeLight = EdgeLight { offset: 0.568, width: 0.165, min_px: 2.31, falloff: 0.73 };
const MUTED_RIM_EDGE: EdgeLight = EdgeLight { offset: 0.343, width: 0.2915, min_px: 0.0, falloff: 2.237 };
const MUTED_RIM_PEAK_EDGE: EdgeLight = EdgeLight { offset: 2.309, width: 0.1364, min_px: 0.0, falloff: 0.475 };
const GLOW_STRENGTH: f32 = 0.348;
const RIM_LIGHT: f32 = 0.339;
const MUTED_RIM_STRENGTH: f32 = 0.375;
const MUTED_RIM_PEAK_STRENGTH: f32 = 0.33;
const HOVER_LIGHT: f32 = 0.16;
const PRESS_SHADE: f32 = 0.08;
const MUTED_OPACITY: f32 = 0.2;
const MUTED_HOVER_LIGHT: f32 = 0.47;
const MUTED_PRESS_SHADE: f32 = 0.25;
/// A muted light's glyph: white at this alpha in place of the face, as
/// SBE's whiteTint() lifts a hovered glyph of an inactive window to white.
const MUTED_GLYPH_ALPHA: f32 = 0.7;
/// A live light's glyph (and, on light glass, a muted one's) is its
/// light-glass ring colour, this much of it (5% darker), so it carries the
/// ring's tint: deep red, red-brown, green, or the disabled grey.
const GLYPH_SHADE: f32 = 0.95;
/// On dark glass the red face is close to its glyph's tint, so the red
/// glyph is darker still: this much with only the group hovered, and
/// `RED_GLYPH_HOVER` with its own light hovered (and lit).
const RED_GLYPH_GROUP: f32 = 0.85;
const RED_GLYPH_HOVER: f32 = 0.95;
const BLOOM_OFFSET: f32 = 0.692;
const BLOOM_RADIUS: f32 = 0.771;
const BLOOM_CORE: f32 = 0.452;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hue {
    Red,
    Yellow,
    Green,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Glyph {
    #[default]
    None,
    Close,
    Minimize,
    Zoom,
}

#[derive(Clone, Copy, Debug)]
pub struct Light {
    pub hue: Hue,
    /// Muted: disabled, or the window is inactive.
    pub muted: bool,
    /// SBE's glass light, animated: 1 lit by hover, -1 dimmed by a press.
    pub light: f32,
    pub glyph: Glyph,
    /// The glyph's fade, 0..1.
    pub glyph_opacity: f32,
    /// Flat discs instead of glass.
    pub flat: bool,
    /// Over light glass: macOS 27's light-appearance lights
    /// (`face_on_light`), with a translucent grey disc for a muted one (the
    /// white muted glass is for dark title bars and vanishes here).
    pub on_light: bool,
}

fn rgb(r: u8, g: u8, b: u8) -> [f32; 3] {
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
}

struct Palette {
    top: [f32; 3],
    bottom: [f32; 3],
    bloom: [f32; 3],
    glow: [f32; 3],
}

fn palette(h: Hue) -> Palette {
    match h {
        Hue::Red => Palette { top: rgb(253, 68, 56), bottom: rgb(233, 80, 72), bloom: rgb(231, 94, 87), glow: rgb(183, 168, 164) },
        Hue::Yellow => Palette { top: rgb(255, 159, 5), bottom: rgb(246, 197, 0), bloom: rgb(243, 196, 29), glow: rgb(162, 198, 26) },
        Hue::Green => Palette { top: rgb(0, 183, 0), bottom: rgb(19, 178, 0), bloom: rgb(71, 187, 43), glow: rgb(255, 206, 127) },
    }
}

/// fillMacGlassEdgeLight's gradient strength (0..1 of its colour's alpha) at
/// a point (logical, relative to the circle centre). The gradient is centred
/// offset radii below the centre (above it when mirrored), touches the circle
/// at its top (bottom), and has 9 stops: piecewise linear, padded outside.
fn edge_alpha(e: EdgeLight, r: f32, scale: f32, mirrored: bool, x: f32, y: f32) -> f32 {
    let mut w = e.width * r;
    if e.min_px > 0.0 {
        w = w.max(e.min_px / scale);
    }
    let lr = r * (1.0 + e.offset);
    let start = (1.0 - w / lr).max(0.0);
    let cy = if mirrored { -e.offset * r } else { e.offset * r };
    let t = ((x * x + (y - cy) * (y - cy)).sqrt() / lr).clamp(0.0, 1.0);
    if t <= start {
        return 0.0;
    }
    const STOPS: f32 = 8.0;
    let p = (t - start) / (1.0 - start) * STOPS;
    let i = p.floor().min(STOPS - 1.0);
    let f = p - i;
    let a0 = (i / STOPS).powf(e.falloff);
    let a1 = ((i + 1.0) / STOPS).powf(e.falloff);
    a0 + (a1 - a0) * f
}

/// A light in macOS 27's light appearance, fitted per pixel to its 2x
/// screenshots over white (TextEdit; iPhone Mirroring Settings for the
/// disabled grey): a vertical gradient, a dark ring just inside the edge
/// that is strongest at the sides, and a soft glow of the light's own
/// colour spilling out below it. Colours are sRGB over white.
struct OnLight {
    /// The gradient at `ON_LIGHT_STOPS` down the disc (0 top, 1 bottom).
    stops: [[u8; 3]; 7],
    ring: [u8; 3],
    /// None for the disabled grey, which is translucent.
    glow: Option<[u8; 3]>,
    ring_geometry: Ring,
}

/// The ring's strength: full to `full` of the radius in from the edge,
/// none by `none`; times the angle weight, 1 at the sides falling to
/// `floor_top` / `floor_bottom` by `fade_deg` up or down.
struct Ring {
    full: f32,
    none: f32,
    fade_deg: f32,
    floor_top: f32,
    floor_bottom: f32,
}

const ON_LIGHT_STOPS: [f32; 7] = [0.08, 0.2, 0.35, 0.5, 0.65, 0.8, 0.92];
const HUE_RING: Ring = Ring { full: 0.063, none: 0.1266, fade_deg: 51.2, floor_top: 0.085, floor_bottom: 0.157 };
const ON_LIGHT_RED: OnLight = OnLight {
    stops: [[254, 111, 101], [253, 111, 101], [251, 113, 104], [250, 125, 116], [248, 135, 128], [247, 142, 135], [247, 140, 132]],
    ring: [188, 0, 0],
    glow: Some([249, 119, 111]),
    ring_geometry: HUE_RING,
};
const ON_LIGHT_YELLOW: OnLight = OnLight {
    stops: [[252, 186, 42], [252, 188, 42], [253, 192, 42], [254, 200, 52], [254, 207, 63], [255, 212, 68], [255, 211, 66]],
    ring: [146, 34, 0],
    glow: Some([247, 182, 104]),
    ring_geometry: HUE_RING,
};
const ON_LIGHT_GREEN: OnLight = OnLight {
    stops: [[96, 207, 41], [102, 208, 51], [112, 210, 66], [129, 214, 89], [146, 219, 111], [156, 222, 124], [154, 221, 121]],
    ring: [1, 78, 0],
    glow: Some([133, 197, 106]),
    ring_geometry: HUE_RING,
};
const ON_LIGHT_MUTED: OnLight = OnLight {
    stops: [[245, 246, 248], [242, 242, 246], [239, 240, 241], [241, 242, 245], [244, 245, 247], [245, 246, 248], [244, 245, 247]],
    ring: [165, 165, 170],
    glow: None,
    ring_geometry: Ring { full: 0.0651, none: 0.1303, fade_deg: 63.4, floor_top: 0.151, floor_bottom: 0.225 },
};

/// The glow under a light on light glass: the disc, `GLOW_RADIUS` radii
/// wide and `GLOW_OFFSET` radii lower, blurred by `GLOW_SIGMA` radii, at
/// `GLOW_ALPHA`.
const GLOW_ALPHA: f32 = 0.196;
const GLOW_OFFSET: f32 = 0.0949;
const GLOW_SIGMA: f32 = 0.1054;
const GLOW_RADIUS: f32 = 1.0653;
/// How far a light's paint reaches, in radii (the glow fades out by here).
pub const REACH: f32 = 1.5;

fn on_light(l: &Light) -> &'static OnLight {
    if l.muted {
        return &ON_LIGHT_MUTED;
    }
    match l.hue {
        Hue::Red => &ON_LIGHT_RED,
        Hue::Yellow => &ON_LIGHT_YELLOW,
        Hue::Green => &ON_LIGHT_GREEN,
    }
}

/// erfc, Abramowitz and Stegun 7.1.26 (error under 1.5e-7).
fn erfc(x: f32) -> f32 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let poly = t * (0.254_829_6 + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152_1 + t * 1.061_405_4))));
    let r = poly * (-z * z).exp();
    if x >= 0.0 { r } else { 2.0 - r }
}

/// A light on light glass, as macOS 27 draws them, with `glyph` (its
/// coverage times its fade) in the ring's colour laid over it.
fn face_on_light(l: &Light, r: f32, x: f32, y: f32, glyph: f32) -> [f32; 4] {
    let spec = on_light(l);
    let t = ((y + r) / (2.0 * r)).clamp(0.0, 1.0);
    let i = ON_LIGHT_STOPS.iter().position(|&s| s >= t).unwrap_or(ON_LIGHT_STOPS.len());
    let (a, b, u) = match i {
        0 => (0, 0, 0.0),
        n if n == ON_LIGHT_STOPS.len() => (n - 1, n - 1, 0.0),
        n => (n - 1, n, (t - ON_LIGHT_STOPS[n - 1]) / (ON_LIGHT_STOPS[n] - ON_LIGHT_STOPS[n - 1])),
    };
    let mut c = [0.0f32; 3];
    for ch in 0..3 {
        let (p, q) = (spec.stops[a][ch] as f32, spec.stops[b][ch] as f32);
        c[ch] = (p + (q - p) * u) / 255.0;
    }
    if !l.muted {
        if l.light < 0.0 {
            for ch in c.iter_mut() {
                *ch *= 1.0 + PRESS_SHADE * l.light;
            }
        } else if l.light > 0.0 {
            for ch in c.iter_mut() {
                *ch = (*ch + HOVER_LIGHT * 0.6 * l.light).min(1.0);
            }
        }
    }
    if !l.flat {
        let g = &spec.ring_geometry;
        let e = 1.0 - (x * x + y * y).sqrt() / r; // share of the radius in from the edge
        let band = (1.0 - (e - g.full) / (g.none - g.full)).clamp(0.0, 1.0);
        let angle = y.abs().atan2(x.abs()).to_degrees();
        let floor = if y < 0.0 { g.floor_top } else { g.floor_bottom };
        let k = band * (floor + (1.0 - floor) * (1.0 - angle / g.fade_deg).clamp(0.0, 1.0));
        for ch in 0..3 {
            c[ch] += (spec.ring[ch] as f32 / 255.0 - c[ch]) * k;
        }
    }
    if glyph > 0.0 {
        // Before the muted light turns translucent, so its glyph is the
        // same see-through grey and lights up with it on hover.
        for ch in 0..3 {
            c[ch] += (spec.ring[ch] as f32 / 255.0 * GLYPH_SHADE - c[ch]) * glyph;
        }
    }
    if l.muted {
        // A grey over white made translucent: black (with the blue it
        // leans to) at the alpha that darkens white to it, so the glass
        // shows through. Hover and press scale it.
        let gain = if l.light >= 0.0 { 1.0 + MUTED_HOVER_LIGHT * l.light } else { 1.0 + MUTED_PRESS_SHADE * l.light };
        let a = ((1.0 - c[0]) * gain).min(1.0);
        let s = a / (1.0 - c[0]).max(1e-4);
        return [0.0, (c[1] - c[0]).max(0.0) * s, (c[2] - c[0]).max(0.0) * s, a];
    }
    [c[0], c[1], c[2], 1.0]
}

/// The premultiplied glow under a light on light glass, at a point
/// relative to the light's centre (logical px).
fn glow_on_light(l: &Light, r: f32, x: f32, y: f32) -> [f32; 4] {
    let Some(col) = on_light(l).glow else { return [0.0; 4] };
    if l.flat {
        return [0.0; 4];
    }
    let dy = y - GLOW_OFFSET * r;
    let d = (x * x + dy * dy).sqrt();
    let a = GLOW_ALPHA * 0.5 * erfc((d - GLOW_RADIUS * r) / (GLOW_SIGMA * r * std::f32::consts::SQRT_2));
    [col[0] as f32 / 255.0 * a, col[1] as f32 / 255.0 * a, col[2] as f32 / 255.0 * a, a]
}

/// The face's premultiplied colour at a point inside the circle.
fn face(l: &Light, r: f32, scale: f32, x: f32, y: f32) -> [f32; 4] {
    let t = ((y + r) / (2.0 * r)).clamp(0.0, 1.0);
    let muted_gain = if l.light >= 0.0 { 1.0 + MUTED_HOVER_LIGHT * l.light } else { 1.0 + MUTED_PRESS_SHADE * l.light };
    if l.muted {
        // whiteTint(): white at the muted opacity times the fill's alpha,
        // lit or dimmed by hover and press, with white rims laid over.
        let o = MUTED_OPACITY * muted_gain;
        let a = o * (0.85 + (0.575 - 0.85) * t);
        let mut c = [a, a, a, a];
        if l.flat {
            return c;
        }
        for (edge, strength) in [(MUTED_RIM_EDGE, MUTED_RIM_STRENGTH), (MUTED_RIM_PEAK_EDGE, MUTED_RIM_PEAK_STRENGTH)] {
            for mirrored in [false, true] {
                let s = strength * edge_alpha(edge, r, scale, mirrored, x, y);
                for ch in 0..4 {
                    c[ch] = s + c[ch] * (1.0 - s);
                }
            }
        }
        return c;
    }
    let p = palette(l.hue);
    let mix3 = |a: [f32; 3], b: [f32; 3], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
    let mut c = mix3(p.top, p.bottom, t);
    if l.flat {
        let flat = mix3(p.top, p.bottom, 0.5);
        let k = 1.0 + PRESS_SHADE * l.light.min(0.0);
        return [flat[0] * k, flat[1] * k, flat[2] * k, 1.0];
    }
    let over = |c: &mut [f32; 3], col: [f32; 3], a: f32| {
        for ch in 0..3 {
            c[ch] = col[ch] * a + c[ch] * (1.0 - a);
        }
    };
    // Bloom: radial, opaque to BLOOM_CORE, fading to 0 at its radius.
    let by = BLOOM_OFFSET * r;
    let bt = ((x * x + (y - by) * (y - by)).sqrt() / (BLOOM_RADIUS * r)).clamp(0.0, 1.0);
    let ba = if bt <= BLOOM_CORE { 1.0 } else { 1.0 - (bt - BLOOM_CORE) / (1.0 - BLOOM_CORE) };
    over(&mut c, p.bloom, ba);
    over(&mut c, p.glow, GLOW_STRENGTH * edge_alpha(GLOW_EDGE, r, scale, false, x, y));
    if l.light < 0.0 {
        over(&mut c, [0.0; 3], PRESS_SHADE * -l.light);
    } else if l.light > 0.0 {
        for ch in c.iter_mut() {
            *ch = (*ch + HOVER_LIGHT * l.light).min(1.0);
        }
    }
    for mirrored in [false, true] {
        let s = RIM_LIGHT * edge_alpha(RIM_EDGE, r, scale, mirrored, x, y);
        for ch in c.iter_mut() {
            *ch = (*ch + s).min(1.0);
        }
    }
    [c[0], c[1], c[2], 1.0]
}

/// The zoom glyph: each triangle's tip radius, and how far both move in
/// towards the centre along the diagonal through their tips, glyph units.
const ZOOM_TIP: f32 = 0.8;
const ZOOM_INSET: f32 = 0.3;
/// The minimise dash end to end, glyph units, on light glass and dark (no
/// dark ring at the sides there, so it reads shorter).
const DASH_ON_LIGHT: f32 = 8.82;
const DASH_ON_DARK: f32 = 9.26;

/// Exact signed distance to a triangle of either winding (Inigo Quilez's
/// sdTriangle), logical px.
fn sd_triangle(x: f32, y: f32, v: [(f32, f32); 3]) -> f32 {
    let sub = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0, a.1 - b.1);
    let dot = |a: (f32, f32), b: (f32, f32)| a.0 * b.0 + a.1 * b.1;
    let p = (x, y);
    let e = [sub(v[1], v[0]), sub(v[2], v[1]), sub(v[0], v[2])];
    let s = (e[0].0 * e[2].1 - e[0].1 * e[2].0).signum();
    let mut best = (f32::MAX, f32::MAX);
    for i in 0..3 {
        let w = sub(p, v[i]);
        let t = (dot(w, e[i]) / dot(e[i], e[i])).clamp(0.0, 1.0);
        let q = (w.0 - e[i].0 * t, w.1 - e[i].1 * t);
        best.0 = best.0.min(dot(q, q));
        best.1 = best.1.min(s * (w.0 * e[i].1 - w.1 * e[i].0));
    }
    -best.0.sqrt() * best.1.signum()
}

/// A right triangle with its right-angle corner (its tip) at `tip`, legs
/// `leg` long along the unit vectors `e1` and `e2`; only the tip is
/// rounded, by `rho`, so the other two corners stay sharp.
fn sd_tip_triangle(x: f32, y: f32, tip: (f32, f32), e1: (f32, f32), e2: (f32, f32), leg: f32, rho: f32) -> f32 {
    let (wx, wy) = (x - tip.0, y - tip.1);
    let (s, t) = (wx * e1.0 + wy * e1.1, wx * e2.0 + wy * e2.1);
    if s < rho && t < rho {
        // Round the tip: the quarter circle tangent to both legs.
        return ((rho - s).powi(2) + (rho - t).powi(2)).sqrt() - rho;
    }
    let b = (tip.0 + e1.0 * leg, tip.1 + e1.1 * leg);
    let c = (tip.0 + e2.0 * leg, tip.1 + e2.1 * leg);
    sd_triangle(x, y, [tip, b, c])
}

/// Signed distance to a stroke with round caps (a capsule): the segment
/// through the centre along `dir`, `half_len` each way, `radius` wide on
/// either side. Logical px.
fn sd_capsule(x: f32, y: f32, dir: (f32, f32), half_len: f32, radius: f32) -> f32 {
    let t = (x * dir.0 + y * dir.1).clamp(-half_len, half_len);
    let (dx, dy) = (x - t * dir.0, y - t * dir.1);
    (dx * dx + dy * dy).sqrt() - radius
}

/// The SBE glyphs in its 18-unit box, scaled 7/9 about the centre, a
/// 1.7-unit pen with round caps. Returns coverage. They are drawn in the
/// light-glass ring's colour (`GLYPH_SHADE`), or white at 0.7 on a muted
/// light over dark glass.
fn glyph(g: Glyph, on_light: bool, r: f32, scale: f32, x: f32, y: f32) -> f32 {
    let u = r / 7.0 * 7.0 / 9.0; // logical px per glyph unit
    let pen = 9.0 / 7.0 * 1.7 * u;
    let aa = |d: f32| (0.5 - d * scale).clamp(0.0, 1.0);
    match g {
        Glyph::None => 0.0,
        Glyph::Close => {
            // The strokes run corner to corner of a 6-unit square; the
            // round caps reach as far as SBE's square ones did.
            let half = 3.0 * std::f32::consts::SQRT_2 * u;
            let s = std::f32::consts::FRAC_1_SQRT_2;
            let a = sd_capsule(x, y, (s, s), half, pen * 0.5);
            let b = sd_capsule(x, y, (s, -s), half, pen * 0.5);
            aa(a.min(b))
        }
        // Wider than SBE's 8 units end to end, caps included: the round
        // caps make it read short, and more so without a dark ring.
        Glyph::Minimize => {
            let len = if on_light { DASH_ON_LIGHT } else { DASH_ON_DARK };
            aa(sd_capsule(x, y, (1.0, 0.0), len / 2.0 * u - pen * 0.5, pen * 0.5))
        }
        Glyph::Zoom => {
            // Two right triangles pointing apart, to the top left and the
            // bottom right (SBE's unchecked maximise, mirrored), tips on
            // the diagonal through the centre and rounded; the corners at
            // each end of the long side stay sharp.
            let m = |p: (f32, f32)| ((p.0 - 9.0) * u, (p.1 - 9.0) * u);
            let k = 5.0 + ZOOM_INSET;
            let t1 = sd_tip_triangle(x, y, m((k, k)), (1.0, 0.0), (0.0, 1.0), 6.0 * u, ZOOM_TIP * u);
            let t2 = sd_tip_triangle(x, y, m((18.0 - k, 18.0 - k)), (-1.0, 0.0), (0.0, -1.0), 6.0 * u, ZOOM_TIP * u);
            aa(t1.min(t2))
        }
    }
}

/// Paints a light centred at device (`cx`, `cy`), radius `r` logical px.
pub fn paint(frame: &mut Frame, cx: f32, cy: f32, r: f32, scale: f32, l: &Light) {
    let rd = r * scale;
    let glows = l.on_light && !l.muted && !l.flat;
    let reach = if glows { rd * REACH } else { rd } + 1.0;
    let x0 = (cx - reach).floor() as i32;
    let x1 = (cx + reach).ceil() as i32;
    let y0 = (cy - reach).floor() as i32;
    let y1 = (cy + reach).ceil() as i32;
    for py in y0..y1 {
        for px in x0..x1 {
            let dxd = px as f32 + 0.5 - cx;
            let dyd = py as f32 + 0.5 - cy;
            let dist = (dxd * dxd + dyd * dyd).sqrt();
            let cov = (rd - dist + 0.5).clamp(0.0, 1.0);
            let (x, y) = (dxd / scale, dyd / scale);
            let glow = if glows { glow_on_light(l, r, x, y) } else { [0.0; 4] };
            if cov <= 0.0 {
                if glow[3] > 0.0 {
                    frame.over(px, py, glow);
                }
                continue;
            }
            let g = if l.glyph_opacity > 0.0 { glyph(l.glyph, l.on_light, r, scale, x, y) } else { 0.0 };
            let mut c = if l.on_light { face_on_light(l, r, x, y, g * l.glyph_opacity) } else { face(l, r, scale, x, y) };
            if l.on_light {
                // The glyph is in the face already.
            } else if g > 0.0 && l.muted {
                let k = g * l.glyph_opacity;
                for ch in c.iter_mut() {
                    *ch = MUTED_GLYPH_ALPHA * k + *ch * (1.0 - k);
                }
            } else if g > 0.0 {
                // The same tinted glyph as on light glass, in place of the
                // face (which is opaque here).
                let k = g * l.glyph_opacity;
                let ring = on_light(l).ring;
                let lit = l.light.max(0.0);
                let shade = GLYPH_SHADE * if l.hue == Hue::Red { RED_GLYPH_GROUP + (RED_GLYPH_HOVER - RED_GLYPH_GROUP) * lit } else { 1.0 };
                for ch in 0..3 {
                    c[ch] += (ring[ch] as f32 / 255.0 * shade - c[ch]) * k;
                }
            }
            // The disc over its glow, then over the frame.
            let k = 1.0 - c[3] * cov;
            frame.over(px, py, [c[0] * cov + glow[0] * k, c[1] * cov + glow[1] * k, c[2] * cov + glow[2] * k, c[3] * cov + glow[3] * k]);
        }
    }
}

/// Every light in every state, for reference and porting: dark glass on
/// the left, light glass on the right; close, minimise and zoom across
/// each; down: at rest, the group hovered (glyphs), hovered, pressed,
/// inactive, inactive and hovered. Opaque premultiplied RGBA.
pub fn sheet(scale: f32) -> (Vec<u8>, usize, usize) {
    let r = 7.0 * 1.155; // the window's lights: 14 pt at window.zoom
    let pitch = 22.0 * 1.155;
    let (cols, rows) = (3usize, 6usize);
    let pad = 14.0;
    let panel_w = pad * 2.0 + pitch * (cols as f32 - 1.0) + 2.0 * r;
    let panel_h = pad * 2.0 + pitch * (rows as f32 - 1.0) + 2.0 * r;
    let (w, h) = (((panel_w * 2.0) * scale).round() as usize, (panel_h * scale).round() as usize);
    let mut px = vec![0u8; w * h * 4];
    let half = w / 2;
    for (i, p) in px.chunks_exact_mut(4).enumerate() {
        let c = if i % w < half { [0x29, 0x29, 0x2c] } else { [0xec, 0xec, 0xee] };
        p.copy_from_slice(&[c[0], c[1], c[2], 255]);
    }
    let mut frame = Frame::new(w, h, &mut px, false);
    // (muted, light, glyph fade)
    let states = [(false, 0.0, 0.0), (false, 0.0, 1.0), (false, 1.0, 1.0), (false, -1.0, 1.0), (true, 0.0, 0.0), (true, 1.0, 1.0)];
    for (panel, on_light) in [false, true].into_iter().enumerate() {
        for (row, &(muted, light, glyph_opacity)) in states.iter().enumerate() {
            for (col, (hue, glyph)) in [(Hue::Red, Glyph::Close), (Hue::Yellow, Glyph::Minimize), (Hue::Green, Glyph::Zoom)].into_iter().enumerate() {
                let l = Light { hue, muted, light, glyph, glyph_opacity, flat: false, on_light };
                let cx = panel as f32 * panel_w + pad + r + pitch * col as f32;
                let cy = pad + r + pitch * row as f32;
                paint(&mut frame, (cx * scale).round(), (cy * scale).round(), (r * scale).round() / scale, scale, &l);
            }
        }
    }
    (px, w, h)
}
