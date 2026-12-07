//! CPU painting into premultiplied RGBA (or BGRA) bytes, in place: a
//! [`Frame`] borrows the shared-memory buffer the compositor will read, so
//! the window keeps no copy of its own pixels.
//!
//! The frame breaks premultiplied's rgb <= alpha rule on purpose: light the
//! window adds to what is behind it (the glass rim, vibrant text) is stored
//! as colour with little or no alpha. KWin composites premultiplied
//! src-over, `out = src.rgb + (1 - src.a) * dst`, so with alpha 0 that is a
//! plain addition onto the blurred backdrop: plus-lighter, exactly as the
//! user's QML surfaces get it from `fragColor = vec4(light, 0.0)`.

pub mod art;
pub mod glass;
pub mod lights;
pub mod shadow;

use crate::config::Ink;

pub struct Frame<'a> {
    pub w: usize,
    pub h: usize,
    /// Premultiplied (rgb may exceed alpha: added light).
    pub px: &'a mut [u8],
    /// Bytes are B, G, R, A (wl_shm ARGB8888 on little-endian) instead of
    /// R, G, B, A.
    pub bgr: bool,
}

#[inline]
fn to8(v: f32) -> u8 {
    (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

impl<'a> Frame<'a> {
    pub fn new(w: usize, h: usize, px: &'a mut [u8], bgr: bool) -> Frame<'a> {
        Frame { w, h, px, bgr }
    }

    pub fn clear(&mut self) {
        self.px.fill(0);
    }

    /// Composite a premultiplied RGBA colour (0..1, rgb may exceed a) over
    /// a pixel.
    #[inline]
    pub fn over(&mut self, x: i32, y: i32, c: [f32; 4]) {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h {
            return;
        }
        let i = (y as usize * self.w + x as usize) * 4;
        let p = &mut self.px[i..i + 4];
        let k = 1.0 - c[3].clamp(0.0, 1.0);
        let (r, b) = if self.bgr { (2, 0) } else { (0, 2) };
        p[r] = to8(c[0] + p[r] as f32 / 255.0 * k);
        p[1] = to8(c[1] + p[1] as f32 / 255.0 * k);
        p[b] = to8(c[2] + p[b] as f32 / 255.0 * k);
        p[3] = to8(c[3] + p[3] as f32 / 255.0 * k);
    }

    /// Text and other coverage masks in an [`Ink`] at `strength`: added
    /// light under a veil, or black for plus-darker.
    pub fn ink_mask(&mut self, left: i32, top: i32, w: usize, h: usize, mask: &[u8], ink: Ink, strength: f32) {
        for my in 0..h {
            let y = top + my as i32;
            if y < 0 || y as usize >= self.h {
                continue;
            }
            for mx in 0..w {
                let c = mask[my * w + mx] as f32 / 255.0 * strength;
                if c <= 0.0 {
                    continue;
                }
                self.over(left + mx as i32, y, ink_color(ink, c));
            }
        }
    }

    /// Premultiplied RGBA image over the frame at (x, y).
    pub fn blit(&mut self, x: i32, y: i32, w: usize, h: usize, data: &[u8]) {
        for iy in 0..h {
            for ix in 0..w {
                let s = &data[(iy * w + ix) * 4..(iy * w + ix) * 4 + 4];
                if s == [0, 0, 0, 0] {
                    continue;
                }
                let c = [s[0] as f32 / 255.0, s[1] as f32 / 255.0, s[2] as f32 / 255.0, s[3] as f32 / 255.0];
                self.over(x + ix as i32, y + iy as i32, c);
            }
        }
    }

    /// The pixels of a rectangle, row by row.
    pub fn read_rect(&self, r: [usize; 4]) -> Vec<u8> {
        let (x0, y0, x1, y1) = (r[0], r[1], r[2].min(self.w), r[3].min(self.h));
        let mut v = Vec::with_capacity(x1.saturating_sub(x0) * y1.saturating_sub(y0) * 4);
        for y in y0..y1 {
            if x0 < x1 {
                v.extend_from_slice(&self.px[(y * self.w + x0) * 4..(y * self.w + x1) * 4]);
            }
        }
        v
    }

    /// Puts back what read_rect took.
    pub fn write_rect(&mut self, r: [usize; 4], px: &[u8]) {
        let (x0, y0, x1, y1) = (r[0], r[1], r[2].min(self.w), r[3].min(self.h));
        if x0 >= x1 {
            return;
        }
        let row = (x1 - x0) * 4;
        for (i, y) in (y0..y1).enumerate() {
            self.px[(y * self.w + x0) * 4..(y * self.w + x1) * 4].copy_from_slice(&px[i * row..(i + 1) * row]);
        }
    }

    pub fn fill_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, c: [f32; 4]) {
        let (ix0, iy0) = (x0.floor() as i32, y0.floor() as i32);
        let (ix1, iy1) = (x1.ceil() as i32, y1.ceil() as i32);
        for y in iy0..iy1 {
            let cy = (y1.min(y as f32 + 1.0) - y0.max(y as f32)).clamp(0.0, 1.0);
            for x in ix0..ix1 {
                let cx = (x1.min(x as f32 + 1.0) - x0.max(x as f32)).clamp(0.0, 1.0);
                let a = cx * cy;
                if a > 0.0 {
                    self.over(x, y, [c[0] * a, c[1] * a, c[2] * a, c[3] * a]);
                }
            }
        }
    }
}

pub fn ink_color(ink: Ink, c: f32) -> [f32; 4] {
    if ink.dark > 0.0 {
        [0.0, 0.0, 0.0, ink.dark * c]
    } else {
        let l = ink.light * c;
        [l, l, l, ink.veil * c]
    }
}

/// Byte-wise linear mix of two frames into `out`, t in 0..1.
pub fn mix(a: &[u8], b: &[u8], t: f32, out: &mut [u8]) {
    let t = (t.clamp(0.0, 1.0) * 256.0) as u32;
    for ((o, a), b) in out.iter_mut().zip(a).zip(b) {
        *o = ((*a as u32 * (256 - t) + *b as u32 * t) >> 8) as u8;
    }
}

/// Area-average resample of premultiplied RGBA8 to an exact size (box
/// filter when shrinking, bilinear when growing): an image fitted into the
/// device box keeps its detail without aliasing.
pub fn resample(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 {
        return vec![0; dw * dh * 4];
    }
    let weights = |s: usize, d: usize| -> Vec<Vec<(usize, f32)>> {
        let ratio = s as f32 / d as f32;
        (0..d)
            .map(|i| {
                if ratio >= 1.0 {
                    let a = i as f32 * ratio;
                    let b = a + ratio;
                    let mut w = Vec::new();
                    let mut j = a.floor() as usize;
                    while (j as f32) < b && j < s {
                        let lo = a.max(j as f32);
                        let hi = b.min(j as f32 + 1.0);
                        if hi > lo {
                            w.push((j, (hi - lo) / ratio));
                        }
                        j += 1;
                    }
                    w
                } else {
                    let c = (i as f32 + 0.5) * ratio - 0.5;
                    let j = c.floor().max(0.0) as usize;
                    let f = (c - j as f32).clamp(0.0, 1.0);
                    let j1 = (j + 1).min(s - 1);
                    vec![(j, 1.0 - f), (j1, f)]
                }
            })
            .collect()
    };
    let wx = weights(sw, dw);
    let wy = weights(sh, dh);
    let mut mid = vec![0f32; dw * sh * 4];
    for y in 0..sh {
        for (x, ws) in wx.iter().enumerate() {
            let mut acc = [0f32; 4];
            for &(j, w) in ws {
                let s = &src[(y * sw + j) * 4..(y * sw + j) * 4 + 4];
                for c in 0..4 {
                    acc[c] += s[c] as f32 * w;
                }
            }
            mid[(y * dw + x) * 4..(y * dw + x) * 4 + 4].copy_from_slice(&acc);
        }
    }
    let mut out = vec![0u8; dw * dh * 4];
    for (y, ws) in wy.iter().enumerate() {
        for x in 0..dw {
            let mut acc = [0f32; 4];
            for &(j, w) in ws {
                let s = &mid[(j * dw + x) * 4..(j * dw + x) * 4 + 4];
                for c in 0..4 {
                    acc[c] += s[c] * w;
                }
            }
            for c in 0..4 {
                out[(y * dw + x) * 4 + c] = acc[c].round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// Straight-edge pixel coverage of `distance < 0`, from its slope in device
/// px per pixel step (the dock's glassblob.frag `coverage()`).
#[inline]
pub fn coverage(distance: f32, sx: f32, sy: f32) -> f32 {
    let major = sx.abs().max(sy.abs()).max(0.00001);
    let minor = sx.abs().min(sy.abs());
    let x = distance.abs();
    let tail = if x >= 0.5 * (major + minor) {
        0.0
    } else if x <= 0.5 * (major - minor) {
        0.5 - x / major
    } else {
        let e = 0.5 * (major + minor) - x;
        e * e / (2.0 * major * minor.max(0.00001))
    };
    if distance < 0.0 { 1.0 - tail } else { tail }
}

/// Triangular dither in (-1, 1) code values, fixed per device pixel
/// (Dave Hoskins' hash12, as the shaders use).
#[inline]
pub fn dither(x: f32, y: f32) -> f32 {
    fn hash12(x: f32, y: f32) -> f32 {
        let fr = |v: f32| v - v.floor();
        let (mut a, mut b, mut c) = (fr(x * 0.1031), fr(y * 0.1031), fr(x * 0.1031));
        let d = a * (b + 33.33) + b * (c + 33.33) + c * (a + 33.33);
        a += d;
        b += d;
        c += d;
        fr((a + b) * c)
    }
    hash12(x, y) + hash12(x + 17.0, y + 59.0) - 1.0
}
