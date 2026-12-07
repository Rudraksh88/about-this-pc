//! The device image: a user's PNG, JPEG or SVG fitted into the image box,
//! or the built-in illustration, an original flat drawing of a laptop or a
//! desktop display whose screen shows the Plasma wallpaper (cached small),
//! a gradient or a colour.
//!
//! The illustration is drawn by a few lines of supersampled shape filling
//! rather than an SVG renderer, and a user's SVG goes through rsvg-convert
//! once (cached as PNG), so no SVG library is linked into the window.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::resample;
use crate::text::cache_dir;

/// A premultiplied RGBA8 image.
pub struct Image {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
}

fn premultiply(rgba: &mut [u8]) {
    for p in rgba.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
}

pub fn decode_raster(path: &Path) -> Option<Image> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.starts_with(b"\x89PNG") {
        let mut dec = png::Decoder::new(std::io::Cursor::new(&bytes));
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA);
        let mut reader = dec.read_info().ok()?;
        let mut buf = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut buf).ok()?;
        let (w, h) = (info.width as usize, info.height as usize);
        let px = match info.color_type {
            png::ColorType::Rgba => buf[..w * h * 4].to_vec(),
            png::ColorType::GrayscaleAlpha => buf[..w * h * 2].chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
            png::ColorType::Rgb => buf[..w * h * 3].chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
            png::ColorType::Grayscale => buf[..w * h].iter().flat_map(|&g| [g, g, g, 255]).collect(),
            _ => return None,
        };
        let mut img = Image { w, h, px };
        premultiply(&mut img.px);
        return Some(img);
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        use zune_jpeg::zune_core::colorspace::ColorSpace;
        use zune_jpeg::zune_core::options::DecoderOptions;
        let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
        let mut dec = zune_jpeg::JpegDecoder::new_with_options(std::io::Cursor::new(&bytes), opts);
        let px = dec.decode().ok()?;
        let (w, h) = dec.dimensions()?;
        return Some(Image { w, h, px });
    }
    None
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

/// An SVG rendered into a `w` x `h` box by rsvg-convert, cached as PNG.
fn svg_via_rsvg(path: &Path, w: usize, h: usize) -> Option<Image> {
    let mtime = std::fs::metadata(path).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let dir = cache_dir()?;
    let out = dir.join(format!("svg-{:016x}.png", fnv(&format!("{}\t{mtime}\t{w}x{h}", path.display()))));
    if !out.exists() {
        let _ = std::fs::create_dir_all(&dir);
        let ok = Command::new("rsvg-convert")
            .args(["--keep-aspect-ratio", "-w", &w.to_string(), "-h", &h.to_string(), "-o"])
            .arg(&out)
            .arg(path)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            eprintln!("about-this-pc: {}: rsvg-convert failed (is librsvg installed?)", path.display());
            return None;
        }
    }
    decode_raster(&out)
}

/// Fits `img` into `w` x `h`, keeping its aspect, centred.
fn fit(img: Image, w: usize, h: usize) -> Image {
    let s = (w as f32 / img.w as f32).min(h as f32 / img.h as f32);
    let (dw, dh) = ((((img.w as f32 * s).round() as usize).clamp(1, w)), ((img.h as f32 * s).round() as usize).clamp(1, h));
    let small = if (dw, dh) == (img.w, img.h) { img.px } else { resample(&img.px, img.w, img.h, dw, dh) };
    let mut out = Image { w, h, px: vec![0; w * h * 4] };
    let (ox, oy) = ((w - dw) / 2, (h - dh) / 2);
    for y in 0..dh {
        let a = ((oy + y) * w + ox) * 4;
        out.px[a..a + dw * 4].copy_from_slice(&small[y * dw * 4..(y + 1) * dw * 4]);
    }
    out
}

/// The display hole of a user's image: x, y, w, h and corner radius in
/// the image's own pixels.
pub type Hole = [f32; 5];

/// What the device image shows on its display.
pub struct Screen<'a> {
    /// "wallpaper", "gradient" or a colour.
    pub spec: &'a str,
    /// Strength of the faint glare across the glass.
    pub glare: f32,
    /// Strength of a photo's frame reflection carried across its display;
    /// 0 for none (the glare then applies).
    pub reflection: f32,
}

fn to_linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// The reflection on a photo's glass, read off its bezel: the light the
/// glass adds over the bezel's black, along a strip above the display and
/// one below it, carried across the display between them. The two strips
/// are matched against each other for a shift, so a slanted reflection
/// edge (a softbox's) runs straight across instead of fading in twice.
struct Reflection {
    /// Linear-light lift per image px from the display's left edge.
    top: Vec<f32>,
    bottom: Vec<f32>,
    /// The bottom strip's offset against the top one, image px.
    shift: f32,
    /// Display's left edge and the strips' centre rows, image px.
    x0: f32,
    y_top: f32,
    y_bottom: f32,
}

impl Reflection {
    /// From the opaque bezel rows just outside the display hole `hl`,
    /// smoothed by `sigma` image px (about half a device px, so the edge
    /// stays as crisp as the photo's once scaled down).
    fn from_bezel(img: &Image, hl: Hole, sigma: f32) -> Option<Reflection> {
        let (x0, x1) = (hl[0].ceil().max(0.0) as usize, ((hl[0] + hl[2]).floor() as usize).min(img.w));
        if x1 < x0 + 16 {
            return None;
        }
        // Rows whose whole span over the display is opaque, at least a
        // pixel clear of the hole's antialiased edge, up to 8 of them.
        let row = |y: usize| -> Option<Vec<f32>> {
            let px = img.px.get(y * img.w * 4..(y + 1) * img.w * 4)?;
            let p = &px[x0 * 4..x1 * 4];
            p.chunks_exact(4).all(|c| c[3] >= 250).then(|| {
                p.chunks_exact(4).map(|c| to_linear((c[0] as f32 + c[1] as f32 + c[2] as f32) / (3.0 * 255.0))).collect()
            })
        };
        let top_start = hl[1].floor() as isize - 2;
        let bottom_start = (hl[1] + hl[3]).ceil() as isize + 1;
        let top_rows: Vec<Vec<f32>> = (0..8).map(|i| top_start - i).take_while(|&y| y >= 0).map_while(|y| row(y as usize)).collect();
        let bottom_rows: Vec<Vec<f32>> =
            (0..8).map(|i| bottom_start + i).take_while(|&y| (y as usize) < img.h).map_while(|y| row(y as usize)).collect();
        if top_rows.is_empty() || bottom_rows.is_empty() {
            return None;
        }
        // Per column, the median across the rows (a camera dot, a logo's
        // edge), then a 3-tap median along the strip.
        let profile = |rows: &[Vec<f32>]| -> Vec<f32> {
            let mut col = Vec::with_capacity(rows.len());
            let med: Vec<f32> = (0..x1 - x0)
                .map(|i| {
                    col.clear();
                    col.extend(rows.iter().map(|r| r[i]));
                    col.sort_by(f32::total_cmp);
                    col[col.len() / 2]
                })
                .collect();
            (0..med.len())
                .map(|i| {
                    let mut t = [med[i.saturating_sub(1)], med[i], med[(i + 1).min(med.len() - 1)]];
                    t.sort_by(f32::total_cmp);
                    t[1]
                })
                .collect()
        };
        let (mut top, mut bottom) = (profile(&top_rows), profile(&bottom_rows));
        // The bezel's own black: what the glass reflects nothing onto.
        let mut all: Vec<f32> = top.iter().chain(&bottom).copied().collect();
        all.sort_by(f32::total_cmp);
        let black = all[all.len() * 3 / 100];
        for v in top.iter_mut().chain(bottom.iter_mut()) {
            *v = (*v - black).max(0.0);
        }
        let (top, bottom) = (blur(&top, sigma), blur(&bottom, sigma));
        let lift = top.iter().chain(&bottom).fold(0.0f32, |m, &v| m.max(v));
        if lift < 0.000_5 {
            return None;
        }
        // The shift that best lines up the strips' edges (correlation of
        // their gradients), within a quarter of the width; none if the
        // strips have no edge in common.
        let (gt, gb): (Vec<f32>, Vec<f32>) = (top.windows(2).map(|w| w[1] - w[0]).collect(), bottom.windows(2).map(|w| w[1] - w[0]).collect());
        let n = gt.len() as isize;
        let mut best = (0.5f32, 0isize);
        for s in -n / 4..=n / 4 {
            let (a, b) = if s >= 0 { (&gt[..(n - s) as usize], &gb[s as usize..]) } else { (&gt[(-s) as usize..], &gb[..(n + s) as usize]) };
            let (mut ab, mut aa, mut bb) = (0.0f32, 0.0f32, 0.0f32);
            for (x, y) in a.iter().zip(b) {
                ab += x * y;
                aa += x * x;
                bb += y * y;
            }
            let c = ab / ((aa * bb).sqrt() + 1e-12);
            if c > best.0 {
                best = (c, s);
            }
        }
        Some(Reflection {
            top,
            bottom,
            shift: best.1 as f32,
            x0: x0 as f32,
            y_top: top_start as f32 - (top_rows.len() as f32 - 1.0) / 2.0 + 0.5,
            y_bottom: bottom_start as f32 + (bottom_rows.len() as f32 - 1.0) / 2.0 + 0.5,
        })
    }

    /// The lift at image px (x, y): the two strips sampled where a line
    /// parallel to the reflection's edge through the point meets them,
    /// mixed by height.
    fn at(&self, x: f32, y: f32) -> f32 {
        let v = ((y - self.y_top) / (self.y_bottom - self.y_top)).clamp(0.0, 1.0);
        let u = x - self.x0 - 0.5;
        (1.0 - v) * sample(&self.top, u - v * self.shift) + v * sample(&self.bottom, u + (1.0 - v) * self.shift)
    }
}

/// `v` at fractional index `x`, linear, clamped at the ends.
fn sample(v: &[f32], x: f32) -> f32 {
    let x = x.clamp(0.0, (v.len() - 1) as f32);
    let i = x as usize;
    let j = (i + 1).min(v.len() - 1);
    v[i] + (v[j] - v[i]) * (x - i as f32)
}

/// A gaussian blur along `v`, edges clamped.
fn blur(v: &[f32], sigma: f32) -> Vec<f32> {
    let r = (sigma * 3.0).ceil() as isize;
    let k: Vec<f32> = (-r..=r).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
    let sum: f32 = k.iter().sum();
    let n = v.len() as isize;
    (0..n).map(|i| (-r..=r).zip(&k).map(|(d, w)| v[(i + d).clamp(0, n - 1) as usize] * w).sum::<f32>() / sum).collect()
}

/// The image from `path` (or the illustration), fitted into a `w` x `h`
/// device px box, keeping its aspect, centred. With a `hole`, the screen
/// content is painted where the image's display is and the image laid
/// over it, so it shows through the (transparent) display.
pub fn device_image(path: &str, illustration: &str, screen: &Screen, hole: Option<Hole>, w: usize, h: usize) -> Option<Image> {
    if path == "none" || w == 0 || h == 0 {
        return None;
    }
    if !path.is_empty() {
        let p = expand_home(path);
        let is_svg = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"));
        let img = if is_svg { svg_via_rsvg(&p, w, h)? } else { decode_raster(&p)? };
        let (iw, ih) = (img.w as f32, img.h as f32);
        let reflection = match hole {
            Some(hl) if screen.reflection > 0.0 => {
                let k = (w as f32 / iw).min(h as f32 / ih);
                Reflection::from_bezel(&img, hl, (0.5 / k).max(0.5))
            }
            _ => None,
        };
        let photo = fit(img, w, h);
        let out = match hole {
            Some(hl) => {
                // Where fit() put the image: its scale and offset.
                let k = (w as f32 / iw).min(h as f32 / ih);
                let (dw, dh) = (((iw * k).round()).clamp(1.0, w as f32), ((ih * k).round()).clamp(1.0, h as f32));
                let (kx, ky) = (dw / iw, dh / ih);
                let (ox, oy) = (((w as f32 - dw) / 2.0).floor(), ((h as f32 - dh) / 2.0).floor());
                // Bled 1.5 px under the bezel: two antialiased edges meeting
                // on one pixel cover less than all of it, and the glass would
                // show through as a light hairline round the screen.
                const BLEED: f32 = 1.5;
                let rect = (
                    ox + hl[0] * kx - BLEED,
                    oy + hl[1] * ky - BLEED,
                    hl[2] * kx + 2.0 * BLEED,
                    hl[3] * ky + 2.0 * BLEED,
                    hl[4] * kx + BLEED,
                );
                let mut out = Image { w, h, px: vec![0; w * h * 4] };
                let lift = reflection.as_ref().map(|r| {
                    let strength = screen.reflection;
                    move |x: f32, y: f32| r.at((x - ox) / kx, (y - oy) / ky) * strength
                });
                paint_screen(&mut out, rect, screen, lift.as_ref().map(|f| f as &dyn Fn(f32, f32) -> f32));
                over(&mut out, &photo);
                out
            }
            None => photo,
        };
        trim_heap();
        return Some(out);
    }
    let desktop = match illustration {
        "desktop" => true,
        "laptop" => false,
        _ => !matches!(chassis().as_str(), "laptop" | "tablet"),
    };
    Some(illustration_image(desktop, screen, w, h))
}

/// `top` laid over `base` (both premultiplied, same size).
fn over(base: &mut Image, top: &Image) {
    for (b, t) in base.px.chunks_exact_mut(4).zip(top.px.chunks_exact(4)) {
        let k = 255 - t[3] as u32;
        for ch in 0..4 {
            b[ch] = (t[ch] as u32 + (b[ch] as u32 * k + 127) / 255).min(255) as u8;
        }
    }
}

/// The screen content in a rounded rect (device px: x, y, w, h, radius),
/// antialiased, with the frame's reflection added in linear light (`lift`
/// at a device px centre), or else the glare.
fn paint_screen(img: &mut Image, (x0, y0, rw, rh, r): (f32, f32, f32, f32, f32), screen: &Screen, lift: Option<&dyn Fn(f32, f32) -> f32>) {
    let (cw, ch) = ((rw.ceil() as usize).max(1), (rh.ceil() as usize).max(1));
    let content = screen_content(screen.spec, cw, ch);
    let sq = super::glass::Squircle::new(rw, rh, r, 0.5523);
    for y in (y0.floor().max(0.0) as usize)..((y0 + rh).ceil() as usize).min(img.h) {
        for x in (x0.floor().max(0.0) as usize)..((x0 + rw).ceil() as usize).min(img.w) {
            let (lx, ly) = (x as f32 + 0.5 - x0, y as f32 + 0.5 - y0);
            let cov = (sq.depth(lx, ly) + 0.5).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let (ix, iy) = ((lx as usize).min(cw - 1), (ly as usize).min(ch - 1));
            let c = &content[(iy * cw + ix) * 4..(iy * cw + ix) * 4 + 4];
            let p = &mut img.px[(y * img.w + x) * 4..(y * img.w + x) * 4 + 4];
            match lift {
                Some(f) => {
                    let l = f(x as f32 + 0.5, y as f32 + 0.5);
                    for k in 0..3 {
                        p[k] = (to_srgb(to_linear(c[k] as f32 / 255.0) + l) * cov * 255.0 + 0.5) as u8;
                    }
                }
                None => {
                    let g = ((0.62 - (lx / rw * 0.75 + ly / rh * 0.55)) * screen.glare).max(0.0);
                    for k in 0..3 {
                        p[k] = ((c[k] as f32 / 255.0 + g).min(1.0) * cov * 255.0 + 0.5) as u8;
                    }
                }
            }
            p[3] = (cov * 255.0 + 0.5) as u8;
        }
    }
}

fn chassis() -> String {
    std::fs::read_to_string("/sys/class/dmi/id/chassis_type")
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .map(|t| match t {
            8 | 9 | 10 | 14 | 31 | 32 => "laptop",
            30 => "tablet",
            _ => "desktop",
        })
        .unwrap_or("laptop")
        .to_owned()
}

pub fn expand_home(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(rest),
        None => PathBuf::from(p.strip_prefix("file://").unwrap_or(p)),
    }
}

/// glibc keeps freed decode buffers mapped; hand them back.
pub fn trim_heap() {
    unsafe {
        libc::malloc_trim(0);
    }
}

// The illustration, in a 154 x 90 design box.
const VIEW_W: f32 = 154.0;
const VIEW_H: f32 = 90.0;

/// A premultiplied float canvas the shapes are filled into, 4 x 4
/// supersampled at their edges.
struct Canvas {
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
    /// Design units to device px.
    s: f32,
    ox: f32,
    oy: f32,
}

fn rgb(hex: u32) -> [f32; 3] {
    [((hex >> 16) & 255) as f32 / 255.0, ((hex >> 8) & 255) as f32 / 255.0, (hex & 255) as f32 / 255.0]
}

/// A vertical gradient through `stops` (position, colour) over y0..y1.
fn vgrad(y: f32, y0: f32, y1: f32, stops: &[(f32, u32)]) -> [f32; 3] {
    let t = ((y - y0) / (y1 - y0)).clamp(0.0, 1.0);
    for w in stops.windows(2) {
        if t <= w[1].0 {
            let f = (t - w[0].0) / (w[1].0 - w[0].0).max(1e-6);
            let (a, b) = (rgb(w[0].1), rgb(w[1].1));
            return [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f];
        }
    }
    rgb(stops[stops.len() - 1].1)
}

/// Inside a box with independent corner ellipses (rx, ry) for its top and
/// bottom corners.
fn in_box(x: f32, y: f32, b: (f32, f32, f32, f32), top: (f32, f32), bottom: (f32, f32)) -> bool {
    let (x0, y0, x1, y1) = b;
    if x < x0 || x > x1 || y < y0 || y > y1 {
        return false;
    }
    let (rx, ry) = if y < (y0 + y1) / 2.0 { top } else { bottom };
    if rx <= 0.0 || ry <= 0.0 {
        return true;
    }
    let cx = if x < x0 + rx { x0 + rx } else if x > x1 - rx { x1 - rx } else { return true };
    let cy = if y < y0 + ry { y0 + ry } else if y > y1 - ry { y1 - ry } else { return true };
    let (dx, dy) = ((x - cx) / rx, (y - cy) / ry);
    dx * dx + dy * dy <= 1.0
}

impl Canvas {
    /// Fills where `inside` holds (design units) with `colour` (opaque
    /// sRGB) at `alpha`, within the design-space bounds `b`.
    fn fill(&mut self, b: (f32, f32, f32, f32), alpha: f32, inside: impl Fn(f32, f32) -> bool, colour: impl Fn(f32, f32) -> [f32; 3]) {
        let px0 = ((self.ox + b.0 * self.s).floor().max(0.0)) as usize;
        let py0 = ((self.oy + b.1 * self.s).floor().max(0.0)) as usize;
        let px1 = ((self.ox + b.2 * self.s).ceil() as usize).min(self.w);
        let py1 = ((self.oy + b.3 * self.s).ceil() as usize).min(self.h);
        const N: usize = 4;
        for py in py0..py1 {
            for px in px0..px1 {
                let mut hits = 0;
                for sy in 0..N {
                    for sx in 0..N {
                        let x = (px as f32 + (sx as f32 + 0.5) / N as f32 - self.ox) / self.s;
                        let y = (py as f32 + (sy as f32 + 0.5) / N as f32 - self.oy) / self.s;
                        hits += inside(x, y) as usize;
                    }
                }
                if hits == 0 {
                    continue;
                }
                let a = alpha * hits as f32 / (N * N) as f32;
                let c = colour((px as f32 + 0.5 - self.ox) / self.s, (py as f32 + 0.5 - self.oy) / self.s);
                let p = &mut self.px[py * self.w + px];
                for ch in 0..3 {
                    p[ch] = c[ch] * a + p[ch] * (1.0 - a);
                }
                p[3] = a + p[3] * (1.0 - a);
            }
        }
    }

    fn rect(&mut self, b: (f32, f32, f32, f32), top: (f32, f32), bottom: (f32, f32), alpha: f32, colour: impl Fn(f32, f32) -> [f32; 3]) {
        self.fill(b, alpha, |x, y| in_box(x, y, b, top, bottom), colour);
    }
}

/// The screen hole: x, y, w, h and corner radius, design units.
type ScreenBox = (f32, f32, f32, f32, f32);

fn draw_laptop(c: &mut Canvas) -> ScreenBox {
    // Lid: a thin light rim round a dark body, a near-black panel border
    // and a camera; a hinge shadow under it.
    c.rect((13.8, 1.6, 140.2, 80.6), (5.2, 5.2), (0.0, 0.0), 1.0, |_, _| rgb(0x5a5a60));
    c.rect((14.4, 2.2, 139.6, 80.6), (4.6, 4.6), (0.0, 0.0), 1.0, |_, y| vgrad(y, 2.2, 80.6, &[(0.0, 0x3a3a3e), (1.0, 0x2a2a2d)]));
    c.rect((16.4, 4.2, 137.6, 79.6), (2.6, 2.6), (2.6, 2.6), 1.0, |_, _| rgb(0x08080a));
    c.fill((76.0, 2.0, 78.0, 4.0), 1.0, |x, y| (x - 77.0).powi(2) + (y - 2.95).powi(2) <= 0.62 * 0.62, |_, _| rgb(0x0c0c0e));
    c.fill((76.0, 2.0, 78.0, 4.0), 1.0, |x, y| (x - 77.0).powi(2) + (y - 2.95).powi(2) <= 0.28 * 0.28, |_, _| rgb(0x3b4a5e));
    c.rect((15.6, 80.1, 138.4, 81.5), (0.0, 0.0), (0.0, 0.0), 1.0, |_, _| rgb(0x1c1c1f));
    // Base: a pale aluminium slab wider than the lid, its front edge
    // rounding into a darker lip, a thumb scoop, a lit top edge.
    c.rect((3.2, 85.0, 150.8, 89.0), (0.0, 0.0), (12.0, 2.4), 1.0, |_, y| vgrad(y, 85.0, 89.0, &[(0.0, 0x8d8d93), (1.0, 0x6e6e74)]));
    c.rect((0.4, 81.3, 153.6, 88.0), (1.6, 1.6), (13.0, 2.8), 1.0, |_, y| {
        vgrad(y, 81.3, 88.0, &[(0.0, 0xececef), (0.45, 0xd2d2d6), (1.0, 0x9c9ca2)])
    });
    c.rect((66.0, 81.3, 88.0, 83.2), (0.0, 0.0), (2.0, 1.9), 1.0, |_, _| rgb(0xb2b2b8));
    c.rect((0.9, 81.3, 153.1, 81.8), (0.0, 0.0), (0.0, 0.0), 0.55, |_, _| rgb(0xffffff));
    (17.2, 5.0, 119.6, 73.8, 2.0)
}

fn draw_desktop(c: &mut Canvas) -> ScreenBox {
    // A thin-bezel display on a neck and a flat foot.
    c.fill((63.5, 64.0, 90.5, 82.5), 1.0, |x, y| {
        let t = (y - 64.0) / 18.5;
        (64.0..=82.5).contains(&y) && x >= 66.0 - 2.5 * t && x <= 88.0 + 2.5 * t
    }, |x, _| {
        let u = ((x - 63.5) / 27.0).clamp(0.0, 1.0);
        let m = 1.0 - (2.0 * u - 1.0).abs();
        let (a, b) = (rgb(0xb0b0b6), rgb(0xdcdce0));
        [a[0] + (b[0] - a[0]) * m, a[1] + (b[1] - a[1]) * m, a[2] + (b[2] - a[2]) * m]
    });
    c.rect((50.0, 81.8, 104.0, 86.4), (2.2, 2.2), (2.2, 2.2), 1.0, |_, y| vgrad(y, 81.8, 86.4, &[(0.0, 0xe6e6ea), (1.0, 0x9a9aa0)]));
    c.rect((22.0, 1.0, 132.0, 67.0), (3.4, 3.4), (3.4, 3.4), 1.0, |_, _| rgb(0x5a5a60));
    c.rect((22.6, 1.6, 131.4, 66.4), (2.8, 2.8), (2.8, 2.8), 1.0, |_, _| rgb(0x2d2d31));
    c.rect((23.6, 2.6, 130.4, 65.4), (2.0, 2.0), (2.0, 2.0), 1.0, |_, _| rgb(0x08080a));
    (24.3, 3.3, 105.4, 61.4, 1.4)
}

fn illustration_image(is_desktop: bool, screen: &Screen, w: usize, h: usize) -> Image {
    let s = (w as f32 / VIEW_W).min(h as f32 / VIEW_H);
    let mut c = Canvas { w, h, px: vec![[0.0; 4]; w * h], s, ox: (w as f32 - VIEW_W * s) / 2.0, oy: (h as f32 - VIEW_H * s) / 2.0 };
    let (sx, sy, sw, sh, sr) = if is_desktop { draw_desktop(&mut c) } else { draw_laptop(&mut c) };
    // The screen, from content sized to it in device px.
    let (iw, ih) = (((sw * s).ceil() as usize).max(1), ((sh * s).ceil() as usize).max(1));
    let content = screen_content(screen.spec, iw, ih);
    let glare = screen.glare;
    c.rect((sx, sy, sx + sw, sy + sh), (sr, sr), (sr, sr), 1.0, |x, y| {
        let ix = (((x - sx) * s) as usize).min(iw - 1);
        let iy = (((y - sy) * s) as usize).min(ih - 1);
        let p = &content[(iy * iw + ix) * 4..(iy * iw + ix) * 4 + 4];
        // A faint glare across the glass, top left towards the middle.
        let g = ((0.62 - ((x - sx) / sw * 0.75 + (y - sy) / sh * 0.55)) * glare).max(0.0);
        [
            (p[0] as f32 / 255.0 + g).min(1.0),
            (p[1] as f32 / 255.0 + g).min(1.0),
            (p[2] as f32 / 255.0 + g).min(1.0),
        ]
    });
    let px = c.px.iter().flat_map(|p| p.map(|v| (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8)).collect();
    Image { w, h, px }
}

fn screen_content(spec: &str, w: usize, h: usize) -> Vec<u8> {
    let gradient = |a: [f32; 3], b: [f32; 3]| -> Vec<u8> {
        let mut v = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let t = (x as f32 / w.max(1) as f32 * 0.35 + y as f32 / h.max(1) as f32 * 0.65).clamp(0.0, 1.0);
                for ch in 0..3 {
                    v.push(((a[ch] + (b[ch] - a[ch]) * t) * 255.0) as u8);
                }
                v.push(255);
            }
        }
        v
    };
    if let Some(c) = crate::config::parse_color(spec) {
        return gradient(c, c);
    }
    if spec == "wallpaper"
        && let Some(px) = wallpaper(w, h)
    {
        return px;
    }
    gradient([0.29, 0.49, 0.84], [0.47, 0.72, 0.95])
}

/// The Plasma wallpaper, cropped to fill `w` x `h` and cached as a small
/// PNG keyed on the source path, its mtime and the size.
fn wallpaper(w: usize, h: usize) -> Option<Vec<u8>> {
    let src = plasma_wallpaper()?;
    let mtime = std::fs::metadata(&src).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let key = format!("{}\t{mtime}\t{w}x{h}", src.display());
    let cache = cache_dir()?;
    // One file per size: the illustration's and a photo's screens differ,
    // and one shared file made every switch decode the full wallpaper.
    let png_path = cache.join(format!("screen-{w}x{h}.png"));
    let key_path = cache.join(format!("screen-{w}x{h}.key"));
    if std::fs::read_to_string(&key_path).ok().as_deref() == Some(key.as_str())
        && let Some(img) = decode_raster(&png_path)
        && img.w == w
        && img.h == h
    {
        return Some(img.px);
    }
    let img = decode_raster(&src)?;
    let target = w as f32 / h as f32;
    let (cw, ch) = if img.w as f32 / img.h as f32 > target {
        ((img.h as f32 * target) as usize, img.h)
    } else {
        (img.w, (img.w as f32 / target) as usize)
    };
    let (cx, cy) = ((img.w - cw) / 2, (img.h - ch) / 2);
    let mut crop = Vec::with_capacity(cw * ch * 4);
    for y in cy..cy + ch {
        crop.extend_from_slice(&img.px[(y * img.w + cx) * 4..(y * img.w + cx + cw) * 4]);
    }
    drop(img);
    let small = resample(&crop, cw, ch, w, h);
    drop(crop);
    trim_heap();
    let _ = std::fs::create_dir_all(&cache);
    if write_png(&png_path, &small, w, h).is_ok() {
        let _ = std::fs::write(&key_path, key);
    }
    prune_screens(&cache, 6);
    Some(small)
}

/// Keeps the `keep` most recent screen thumbnails.
fn prune_screens(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut pngs: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("screen-")) && p.extension().is_some_and(|e| e == "png"))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    pngs.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in pngs.into_iter().skip(keep) {
        let _ = std::fs::remove_file(p.with_extension("key"));
        let _ = std::fs::remove_file(p);
    }
}

pub fn write_png(path: &Path, rgba: &[u8], w: usize, h: usize) -> std::io::Result<()> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut enc = png::Encoder::new(file, w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(std::io::Error::other)?;
    writer.write_image_data(rgba).map_err(std::io::Error::other)?;
    Ok(())
}

/// The primary screen's wallpaper in the current activity: asked of
/// plasmashell (`org.kde.PlasmaShell.wallpaper(0)`, the live config),
/// else read from its config file for the current activity, else the first
/// desktop on screen 0 there. A directory is a wallpaper package: its
/// largest image.
fn plasma_wallpaper() -> Option<PathBuf> {
    let image = live_wallpaper().or_else(|| config_wallpaper(current_activity().as_deref()))?;
    let p = expand_home(&image);
    if p.is_file() {
        return Some(p);
    }
    if p.is_dir() {
        let mut best: Option<(u64, PathBuf)> = None;
        for e in std::fs::read_dir(p.join("contents/images")).ok()?.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let px = n.split(['x', '.']).take(2).filter_map(|v| v.parse::<u64>().ok()).product::<u64>();
            if best.as_ref().is_none_or(|b| px > b.0) {
                best = Some((px, e.path()));
            }
        }
        return best.map(|b| b.1);
    }
    None
}

const BUS_WAIT: std::time::Duration = std::time::Duration::from_millis(150);

fn live_wallpaper() -> Option<String> {
    let mut bus = crate::dbus::Bus::session(BUS_WAIT).ok()?;
    let mut w = crate::dbus::Writer::default();
    w.u32(0);
    let reply = bus.call_blocking("org.kde.plasmashell", "/PlasmaShell", "org.kde.PlasmaShell", "wallpaper", "u", &w.buf, BUS_WAIT)?;
    let dict = crate::dbus::Reader::new(&reply.body).string_dict()?;
    dict.into_iter().find(|(k, _)| k == "Image").map(|(_, v)| v).filter(|v| !v.is_empty())
}

fn current_activity() -> Option<String> {
    let mut bus = crate::dbus::Bus::session(BUS_WAIT).ok()?;
    let reply = bus.call_blocking(
        "org.kde.ActivityManager",
        "/ActivityManager/Activities",
        "org.kde.ActivityManager.Activities",
        "CurrentActivity",
        "",
        &[],
        BUS_WAIT,
    )?;
    crate::dbus::Reader::new(&reply.body).str()
}

/// From plasma-org.kde.plasma.desktop-appletsrc: the `org.kde.image`
/// wallpaper of the desktop containment on screen 0 in `activity`, else of
/// the first desktop containment on screen 0.
fn config_wallpaper(activity: Option<&str>) -> Option<String> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let text = std::fs::read_to_string(home.join(".config/plasma-org.kde.plasma.desktop-appletsrc")).ok()?;
    struct C {
        activity: String,
        desktop: bool,
        screen0: bool,
        image: Option<String>,
    }
    let mut cs: std::collections::BTreeMap<String, C> = Default::default();
    let mut group = String::new();
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            group = l.to_owned();
            continue;
        }
        let Some(rest) = group.strip_prefix("[Containments][") else { continue };
        let Some((id, tail)) = rest.split_once(']') else { continue };
        let c = cs.entry(id.to_owned()).or_insert(C { activity: String::new(), desktop: false, screen0: false, image: None });
        if tail.is_empty() {
            if let Some(v) = l.strip_prefix("activityId=") {
                c.activity = v.to_owned();
            } else if l == "formfactor=0" {
                c.desktop = true;
            } else if l == "lastScreen=0" {
                c.screen0 = true;
            }
        } else if tail == "[Wallpaper][org.kde.image][General]"
            && let Some(v) = l.strip_prefix("Image=")
        {
            c.image = Some(v.to_owned());
        }
    }
    let candidates = || cs.values().filter(|c| c.desktop && c.screen0 && c.image.is_some());
    activity
        .and_then(|a| candidates().find(|c| c.activity == a))
        .or_else(|| candidates().next())
        .and_then(|c| c.image.clone())
}
