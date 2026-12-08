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
    /// Over light glass: a muted light is a grey disc with a darker ring,
    /// as macOS draws disabled buttons in its light appearance (the white
    /// muted glass is for dark title bars and vanishes here).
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

/// The ring macOS draws round its lights in the light appearance: a dark
/// band about a device pixel and a half wide just inside the edge, whose
/// strength runs from full at the sides to a floor by 65 degrees up or
/// down, a little more below than above (measured off macOS 27: 0.7 at 20
/// degrees, 0.5 at 40, 0.2 at 60; 0.1 at the top, 0.2 at the bottom).
fn light_ring(r: f32, scale: f32, x: f32, y: f32) -> f32 {
    let e = r * scale - (x * x + y * y).sqrt() * scale; // device px inside the edge
    let band = (1.0 - (e - 0.7).abs() / 0.85).clamp(0.0, 1.0);
    if band <= 0.0 {
        return 0.0;
    }
    let angle = y.abs().atan2(x.abs()).to_degrees();
    let floor = if y > 0.0 { 0.22 } else { 0.1 };
    band * (floor + (1.0 - floor) * (1.0 - angle / 65.0).clamp(0.0, 1.0))
}

/// A light on light glass, as macOS 27 draws them: a soft coral red (or a
/// pale grey disc when muted) under the dark side-weighted ring.
fn face_on_light(l: &Light, r: f32, scale: f32, x: f32, y: f32) -> [f32; 4] {
    let t = ((y + r) / (2.0 * r)).clamp(0.0, 1.0);
    let ring = if l.flat { 0.0 } else { light_ring(r, scale, x, y) };
    if l.muted {
        let gain = if l.light >= 0.0 { 1.0 + MUTED_HOVER_LIGHT * l.light } else { 1.0 + MUTED_PRESS_SHADE * l.light };
        // Black with a breath of blue, 0.075 at the top to 0.05 below.
        let a = 0.088 * gain * (0.85 + (0.45 - 0.85) * t);
        let mut c = [0.0, 0.0, 0.1 * a, a];
        let k = 0.27 * ring;
        for ch in 0..4 {
            c[ch] = [0.0, 0.0, 0.0, 1.0][ch] * k + c[ch] * (1.0 - k);
        }
        return c;
    }
    // Coral, lighter towards the bottom (top, middle, bottom).
    let (top, mid, bottom) = (rgb(235, 116, 104), rgb(233, 126, 115), rgb(232, 158, 149));
    let mut c = if t < 0.5 {
        let u = t / 0.5;
        [top[0] + (mid[0] - top[0]) * u, top[1] + (mid[1] - top[1]) * u, top[2] + (mid[2] - top[2]) * u]
    } else {
        let u = (t - 0.5) / 0.5;
        [mid[0] + (bottom[0] - mid[0]) * u, mid[1] + (bottom[1] - mid[1]) * u, mid[2] + (bottom[2] - mid[2]) * u]
    };
    if l.light < 0.0 {
        for ch in c.iter_mut() {
            *ch *= 1.0 + PRESS_SHADE * l.light;
        }
    } else if l.light > 0.0 {
        for ch in c.iter_mut() {
            *ch = (*ch + HOVER_LIGHT * 0.6 * l.light).min(1.0);
        }
    }
    // The ring: a deep red over the coral at up to 0.62.
    let k = 0.8 * ring;
    let deep = rgb(165, 5, 5);
    for ch in 0..3 {
        c[ch] = deep[ch] * k + c[ch] * (1.0 - k);
    }
    [c[0], c[1], c[2], 1.0]
}

/// The face's premultiplied colour at a point inside the circle.
fn face(l: &Light, r: f32, scale: f32, x: f32, y: f32) -> [f32; 4] {
    if l.on_light && (l.muted || l.hue == Hue::Red) {
        return face_on_light(l, r, scale, x, y);
    }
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

/// Signed distance to an oriented box (centre, half length, half width,
/// direction), logical px.
fn sd_box(x: f32, y: f32, dir: (f32, f32), half_len: f32, half_w: f32) -> f32 {
    let u = (x * dir.0 + y * dir.1).abs() - half_len;
    let v = (-x * dir.1 + y * dir.0).abs() - half_w;
    let ou = u.max(0.0);
    let ov = v.max(0.0);
    (ou * ou + ov * ov).sqrt() + u.max(v).min(0.0)
}

/// The SBE glyphs in its 18-unit box, scaled 7/9 about the centre: black
/// at 0.5 (white on a muted light), a 1.7-unit pen with square caps.
/// Returns coverage.
fn glyph(g: Glyph, r: f32, scale: f32, x: f32, y: f32) -> f32 {
    let u = r / 7.0 * 7.0 / 9.0; // logical px per glyph unit
    let pen = 9.0 / 7.0 * 1.7 * u;
    let aa = |d: f32| (0.5 - d * scale).clamp(0.0, 1.0);
    match g {
        Glyph::None => 0.0,
        Glyph::Close => {
            let half = 3.0 * std::f32::consts::SQRT_2 * u + pen * 0.5;
            let s = std::f32::consts::FRAC_1_SQRT_2;
            let a = sd_box(x, y, (s, s), half, pen * 0.5);
            let b = sd_box(x, y, (s, -s), half, pen * 0.5);
            aa(a.min(b))
        }
        // 5% wider than SBE's 8 units, which reads a touch short here.
        Glyph::Minimize => aa(sd_box(x, y, (1.0, 0.0), 4.2 * u, pen * 0.5)),
        Glyph::Zoom => {
            // Two triangles pointing apart (SBE's unchecked maximise).
            // Signed distance to a triangle of either winding.
            let tri = |px: f32, py: f32, a: (f32, f32), b: (f32, f32), c: (f32, f32)| -> f32 {
                let edge = |p0: (f32, f32), p1: (f32, f32)| {
                    let (ex, ey) = (p1.0 - p0.0, p1.1 - p0.1);
                    let len = (ex * ex + ey * ey).sqrt();
                    ((px - p0.0) * ey - (py - p0.1) * ex) / len
                };
                let (e1, e2, e3) = (edge(a, b), edge(b, c), edge(c, a));
                e1.max(e2).max(e3).min((-e1).max(-e2).max(-e3))
            };
            let m = |p: (f32, f32)| ((p.0 - 9.0) * u, (p.1 - 9.0) * u);
            let t1 = tri(x, y, m((5.0, 13.0)), m((11.0, 13.0)), m((5.0, 7.0)));
            let t2 = tri(x, y, m((13.0, 5.0)), m((7.0, 5.0)), m((13.0, 11.0)));
            aa(t1.min(t2))
        }
    }
}

/// Paints a light centred at device (`cx`, `cy`), radius `r` logical px.
pub fn paint(frame: &mut Frame, cx: f32, cy: f32, r: f32, scale: f32, l: &Light) {
    let rd = r * scale;
    let x0 = (cx - rd - 1.0).floor() as i32;
    let x1 = (cx + rd + 1.0).ceil() as i32;
    let y0 = (cy - rd - 1.0).floor() as i32;
    let y1 = (cy + rd + 1.0).ceil() as i32;
    for py in y0..y1 {
        for px in x0..x1 {
            let dxd = px as f32 + 0.5 - cx;
            let dyd = py as f32 + 0.5 - cy;
            let dist = (dxd * dxd + dyd * dyd).sqrt();
            let cov = (rd - dist + 0.5).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let (x, y) = (dxd / scale, dyd / scale);
            let mut c = face(l, r, scale, x, y);
            let g = if l.glyph_opacity > 0.0 { glyph(l.glyph, r, scale, x, y) } else { 0.0 };
            if g > 0.0 && l.muted {
                let k = g * l.glyph_opacity;
                for ch in c.iter_mut() {
                    *ch = MUTED_GLYPH_ALPHA * k + *ch * (1.0 - k);
                }
            } else if g > 0.0 {
                let a = 0.5 * g * l.glyph_opacity;
                for ch in 0..3 {
                    c[ch] *= 1.0 - a;
                }
                c[3] = a + c[3] * (1.0 - a);
            }
            frame.over(px, py, [c[0] * cov, c[1] * cov, c[2] * cov, c[3] * cov]);
        }
    }
}
