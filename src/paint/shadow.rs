//! The window's drop shadow: the card's silhouette, moved down and blurred
//! (three box blurs, a close Gaussian), in two layers, macOS style. Pure
//! black, so Better Blur DX's `alpha-keyed` blur shape leaves it unblurred,
//! and cut out under the card, so it never darkens the glass from beneath.

use super::Frame;

/// Box sizes whose three passes approximate a Gaussian of `sigma`
/// (Kovesi, "Fast almost-Gaussian filtering").
fn boxes(sigma: f32) -> [usize; 3] {
    let n = 3.0f32;
    let ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut wl = ideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wu = wl + 2;
    let m = ((12.0 * sigma * sigma - n * (wl * wl) as f32 - 4.0 * n * wl as f32 - 3.0 * n) / (-4.0 * wl as f32 - 4.0)).round();
    let mut out = [0usize; 3];
    for (i, o) in out.iter_mut().enumerate() {
        *o = (if (i as f32) < m { wl } else { wu }).max(1) as usize;
    }
    out
}

fn box_h(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    let norm = 1.0 / (2 * r + 1) as f32;
    for y in 0..h {
        let row = &src[y * w..(y + 1) * w];
        let out = &mut dst[y * w..(y + 1) * w];
        let mut acc: f32 = row[..(r + 1).min(w)].iter().sum();
        for x in 0..w {
            out[x] = acc * norm;
            if x + r + 1 < w {
                acc += row[x + r + 1];
            }
            if x >= r {
                acc -= row[x - r];
            }
        }
    }
}

/// The vertical pass with a row of running sums: memory stays sequential.
fn box_v(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    let norm = 1.0 / (2 * r + 1) as f32;
    let mut acc = vec![0f32; w];
    for y in 0..(r + 1).min(h) {
        for (a, v) in acc.iter_mut().zip(&src[y * w..(y + 1) * w]) {
            *a += v;
        }
    }
    for y in 0..h {
        for (o, a) in dst[y * w..(y + 1) * w].iter_mut().zip(&acc) {
            *o = a * norm;
        }
        if y + r + 1 < h {
            for (a, v) in acc.iter_mut().zip(&src[(y + r + 1) * w..(y + r + 2) * w]) {
                *a += v;
            }
        }
        if y >= r {
            for (a, v) in acc.iter_mut().zip(&src[(y - r) * w..(y - r + 1) * w]) {
                *a -= v;
            }
        }
    }
}

pub fn blur(mask: &mut Vec<f32>, w: usize, h: usize, sigma: f32) {
    if sigma < 0.3 {
        return;
    }
    let sizes = boxes(sigma);
    let mut tmp = vec![0f32; w * h];
    for &b in &sizes {
        box_h(mask, &mut tmp, w, h, (b - 1) / 2);
        std::mem::swap(mask, &mut tmp);
    }
    for &b in &sizes {
        box_v(mask, &mut tmp, w, h, (b - 1) / 2);
        std::mem::swap(mask, &mut tmp);
    }
}

pub struct Layer {
    pub sigma: f32,
    pub dy: f32,
    pub opacity: f32,
}

/// Shadow alpha per pixel (0..1) for `silhouette` (the card's coverage).
pub fn shadow(silhouette: &[f32], w: usize, h: usize, layers: &[Layer]) -> Vec<f32> {
    let mut total = vec![0f32; w * h];
    for l in layers {
        if l.opacity <= 0.0 {
            continue;
        }
        // Shift down by dy (fractional: linear between rows).
        let mut m = vec![0f32; w * h];
        let whole = l.dy.floor() as isize;
        let f = l.dy - whole as f32;
        for y in 0..h as isize {
            let s0 = y - whole;
            let s1 = s0 - 1;
            for x in 0..w {
                let a = if s0 >= 0 && (s0 as usize) < h { silhouette[s0 as usize * w + x] } else { 0.0 };
                let b = if s1 >= 0 && (s1 as usize) < h { silhouette[s1 as usize * w + x] } else { 0.0 };
                m[y as usize * w + x] = a * (1.0 - f) + b * f;
            }
        }
        // A wide blur loses nothing at a fraction of the resolution: blur
        // there and come back up bilinearly.
        let f = ((l.sigma / 4.0) as usize).clamp(1, 4);
        if f > 1 {
            let (sw, sh) = (w.div_ceil(f), h.div_ceil(f));
            let mut small = vec![0f32; sw * sh];
            for y in 0..h {
                for x in 0..w {
                    small[(y / f) * sw + x / f] += m[y * w + x];
                }
            }
            let norm = 1.0 / (f * f) as f32;
            small.iter_mut().for_each(|v| *v *= norm);
            blur(&mut small, sw, sh, l.sigma / f as f32);
            for y in 0..h {
                let fy = ((y as f32 + 0.5) / f as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
                let (y0, ty) = (fy as usize, fy.fract());
                let y1 = (y0 + 1).min(sh - 1);
                for x in 0..w {
                    let fx = ((x as f32 + 0.5) / f as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
                    let (x0, tx) = (fx as usize, fx.fract());
                    let x1 = (x0 + 1).min(sw - 1);
                    let a = small[y0 * sw + x0] + (small[y0 * sw + x1] - small[y0 * sw + x0]) * tx;
                    let b = small[y1 * sw + x0] + (small[y1 * sw + x1] - small[y1 * sw + x0]) * tx;
                    m[y * w + x] = a + (b - a) * ty;
                }
            }
        } else {
            blur(&mut m, w, h, l.sigma);
        }
        for (t, v) in total.iter_mut().zip(&m) {
            let a = v * l.opacity;
            *t = *t + a - *t * a;
        }
    }
    for (t, s) in total.iter_mut().zip(silhouette) {
        *t *= 1.0 - s;
    }
    total
}

/// Quantised for keeping: a quarter of the f32 buffer.
pub fn quantise(alpha: &[f32]) -> Vec<u8> {
    alpha.iter().map(|a| (a * 255.0 + 0.5).clamp(0.0, 255.0) as u8).collect()
}

pub fn paint(frame: &mut Frame, alpha: &[u8], strength: f32) {
    for (p, a) in frame.px.chunks_exact_mut(4).zip(alpha) {
        if *a == 0 {
            continue;
        }
        let a = *a as f32 / 255.0 * strength;
        if a <= 0.0 {
            continue;
        }
        let k = 1.0 - a;
        p[0] = (p[0] as f32 * k).round() as u8;
        p[1] = (p[1] as f32 * k).round() as u8;
        p[2] = (p[2] as f32 * k).round() as u8;
        p[3] = ((a + p[3] as f32 / 255.0 * k) * 255.0).round().min(255.0) as u8;
    }
}
