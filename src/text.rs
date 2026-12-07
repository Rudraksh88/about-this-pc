//! Fonts and text: fontconfig picks the file once (cached), swash shapes
//! and rasterises from a memory map. Variable fonts get their weight and
//! optical size as axis values, so SF Pro is "Text" at 13 pt and "Display"
//! at 24 pt from one file, as on macOS.
//!
//! Sizes come in two parts: the design size in pt (what macOS would ask
//! for: it picks the optical size and Apple's tracking) and the zoom that
//! turns pt into logical px. Shaping happens once; the map is dropped after
//! each full render ([`Fonts::release`]) and reopened when text is drawn
//! again, so a window at rest holds none of a 23 MB font file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use memmap2::Mmap;
use swash::scale::{Render, ScaleContext, Source, image::Content};
use swash::shape::ShapeContext;
use swash::zeno::{Format, Vector};
use swash::{FontRef, Setting, Tag};

use crate::config::Ink;
use crate::paint::Frame;

fn tag(s: &[u8; 4]) -> Tag {
    swash::tag_from_bytes(s)
}

struct FontFile {
    path: PathBuf,
    index: usize,
    data: Option<Arc<Mmap>>,
    /// (min, max) of the wght and opsz axes when the font has them.
    wght: Option<(f32, f32)>,
    opsz: Option<(f32, f32)>,
}

impl FontFile {
    fn open(path: &Path, index: usize) -> Option<FontFile> {
        let mut f = FontFile { path: path.to_owned(), index, data: None, wght: None, opsz: None };
        let data = f.map()?;
        let font = FontRef::from_index(&data, index)?;
        for axis in font.variations() {
            let range = (axis.min_value(), axis.max_value());
            if axis.tag() == tag(b"wght") {
                f.wght = Some(range);
            } else if axis.tag() == tag(b"opsz") {
                f.opsz = Some(range);
            }
        }
        Some(f)
    }

    fn map(&mut self) -> Option<Arc<Mmap>> {
        if self.data.is_none() {
            let file = std::fs::File::open(&self.path).ok()?;
            self.data = Some(Arc::new(unsafe { Mmap::map(&file) }.ok()?));
        }
        self.data.clone()
    }
}

/// Where fontconfig found a family at a weight, cached in
/// ~/.cache/about-this-pc/fonts so a launch spawns no fc-match.
fn resolve(family: &str, weight: f32) -> Option<(PathBuf, usize, String)> {
    let cache = cache_dir().map(|d| d.join("fonts"));
    let key = format!("{family}\t{}", weight.round());
    if let Some(text) = cache.as_ref().and_then(|c| std::fs::read_to_string(c).ok()) {
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() == 5 && format!("{}\t{}", f[0], f[1]) == key && Path::new(f[2]).exists() {
                return Some((PathBuf::from(f[2]), f[3].parse().ok()?, f[4].to_owned()));
            }
        }
    }
    // fontconfig weights: 80 regular, 100 medium, 180 semibold, 200 bold.
    let fcw = match weight.round() as i32 {
        ..=150 => 0,
        151..=250 => 40,
        251..=350 => 50,
        351..=450 => 80,
        451..=550 => 100,
        551..=650 => 180,
        651..=750 => 200,
        751..=850 => 205,
        _ => 210,
    };
    let out = Command::new("fc-match")
        .args(["-f", "%{file}\n%{index}\n%{family[0]}\n", &format!("{family}:weight={fcw}")])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines();
    let path = PathBuf::from(lines.next()?);
    let index: usize = lines.next()?.parse().ok()?;
    let found = lines.next().unwrap_or("").to_owned();
    if let Some(cache) = cache {
        let _ = std::fs::create_dir_all(cache.parent().unwrap());
        let mut old = std::fs::read_to_string(&cache).unwrap_or_default();
        old.push_str(&format!("{key}\t{}\t{index}\t{found}\n", path.display()));
        let _ = std::fs::write(&cache, old);
    }
    Some((path, index, found))
}

pub fn cache_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .map(|d| d.join("about-this-pc"))
}

/// The Plasma UI font's family from kdeglobals (`font=GitLab Sans,11,...`).
fn plasma_font() -> Option<String> {
    let home = std::env::var_os("HOME")?;
    let text = std::fs::read_to_string(PathBuf::from(home).join(".config/kdeglobals")).ok()?;
    let mut in_general = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_general = l == "[General]";
        } else if in_general && let Some(v) = l.strip_prefix("font=") {
            return v.split(',').next().map(str::to_owned);
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// Design size, pt.
    pub pt: f32,
    pub weight: f32,
    /// Logical px per pt.
    pub zoom: f32,
}

impl Style {
    pub fn px(&self) -> f32 {
        self.pt * self.zoom
    }
}

/// A shaped line: glyphs and their pen positions in logical px.
pub struct Run {
    face: usize,
    style: Style,
    glyphs: Vec<(u16, f32, f32)>,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    pub cap_height: f32,
    pub underline_offset: f32,
    pub stroke: f32,
}

/// A rasterised run: its coverage, positioned in device px.
pub struct Raster {
    pub left: i32,
    pub top: i32,
    pub w: usize,
    pub h: usize,
    pub mask: Vec<u8>,
}

impl Raster {
    pub fn draw(&self, frame: &mut Frame, ink: Ink, strength: f32) {
        frame.ink_mask(self.left, self.top, self.w, self.h, &self.mask, ink, strength);
    }
}

pub struct Fonts {
    family: String,
    tracking: bool,
    features: Vec<Setting<u16>>,
    faces: Vec<FontFile>,
    by_weight: HashMap<i32, usize>,
    shaper: ShapeContext,
    scaler: ScaleContext,
}

impl Fonts {
    pub fn new(family: &str, tracking: &str, features: &[String]) -> Fonts {
        let family = if family.is_empty() || family == "auto" {
            match resolve("SF Pro", 400.0) {
                Some((_, _, found)) if found.starts_with("SF Pro") => "SF Pro".to_owned(),
                _ => plasma_font().unwrap_or_else(|| "sans-serif".into()),
            }
        } else {
            family.to_owned()
        };
        let features = features
            .iter()
            .filter_map(|f| {
                let (name, value) = match f.split_once('=') {
                    Some((n, v)) => (n, v.parse().unwrap_or(1)),
                    None => (f.as_str(), 1),
                };
                (name.len() == 4).then(|| (name, value as u16).into())
            })
            .collect();
        Fonts {
            family,
            tracking: tracking != "none",
            features,
            faces: Vec::new(),
            by_weight: HashMap::new(),
            shaper: ShapeContext::with_max_entries(2),
            scaler: ScaleContext::with_max_entries(2),
        }
    }

    pub fn family(&self) -> &str {
        &self.family
    }

    /// Drops the font maps (and the shaping and scaling caches that point
    /// into them); the next draw maps the file again.
    pub fn release(&mut self) {
        for f in &mut self.faces {
            f.data = None;
        }
        self.shaper = ShapeContext::with_max_entries(2);
        self.scaler = ScaleContext::with_max_entries(2);
    }

    fn face(&mut self, weight: f32) -> Option<usize> {
        let key = weight.round() as i32;
        if let Some(&i) = self.by_weight.get(&key) {
            return Some(i);
        }
        // A variable face found for any weight serves every weight.
        if let Some(i) = self.faces.iter().position(|f| f.wght.is_some()) {
            self.by_weight.insert(key, i);
            return Some(i);
        }
        let (path, index, _) = resolve(&self.family, weight).or_else(|| resolve("sans-serif", weight))?;
        // fontconfig numbers a variable font's named instances (n + 1) << 16
        // over the face index; the instance is set through the axes instead.
        let index = index & 0xffff;
        let i = match self.faces.iter().position(|f| f.path == path && f.index == index) {
            Some(i) => i,
            None => {
                self.faces.push(FontFile::open(&path, index)?);
                self.faces.len() - 1
            }
        };
        self.by_weight.insert(key, i);
        Some(i)
    }

    fn variations(&self, face: usize, style: Style) -> Vec<Setting<f32>> {
        let f = &self.faces[face];
        let mut v = Vec::new();
        if let Some((lo, hi)) = f.wght {
            v.push((tag(b"wght"), style.weight.clamp(lo, hi)).into());
        }
        if let Some((lo, hi)) = f.opsz {
            v.push((tag(b"opsz"), style.pt.clamp(lo, hi)).into());
        }
        v
    }

    /// Apple's tracking for SF at a design size, in pt (HIG table,
    /// interpolated).
    fn tracking_at(&self, pt: f32) -> f32 {
        if !self.tracking {
            return 0.0;
        }
        const T: [(f32, f32); 21] = [
            (6.0, 0.24),
            (7.0, 0.23),
            (8.0, 0.21),
            (9.0, 0.17),
            (10.0, 0.12),
            (11.0, 0.07),
            (12.0, 0.0),
            (13.0, -0.08),
            (14.0, -0.15),
            (15.0, -0.23),
            (16.0, -0.31),
            (17.0, -0.43),
            (18.0, -0.44),
            (19.0, -0.45),
            (20.0, -0.45),
            (21.0, -0.36),
            (22.0, -0.26),
            (23.0, -0.10),
            (24.0, 0.07),
            (26.0, 0.22),
            (28.0, 0.38),
        ];
        if pt <= T[0].0 {
            return T[0].1;
        }
        for w in T.windows(2) {
            if pt <= w[1].0 {
                let t = (pt - w[0].0) / (w[1].0 - w[0].0);
                return w[0].1 + (w[1].1 - w[0].1) * t;
            }
        }
        T[T.len() - 1].1
    }

    pub fn shape(&mut self, text: &str, style: Style) -> Run {
        let px = style.px();
        let empty = |face| Run {
            face,
            style,
            glyphs: Vec::new(),
            width: 0.0,
            ascent: px * 0.95,
            descent: px * 0.25,
            cap_height: px * 0.7,
            underline_offset: -px * 0.12,
            stroke: px * 0.07,
        };
        let Some(face) = self.face(style.weight) else { return empty(0) };
        let vars = self.variations(face, style);
        let Some(data) = self.faces[face].map() else { return empty(face) };
        let Some(font) = FontRef::from_index(&data, self.faces[face].index) else { return empty(face) };
        let tracking = self.tracking_at(style.pt) * style.zoom;
        let mut shaper = self
            .shaper
            .builder(font)
            .size(px)
            .variations(vars.iter().copied())
            .features(self.features.iter().copied())
            .build();
        let m = shaper.metrics();
        shaper.add_str(text);
        let mut pen = 0.0f32;
        let mut glyphs = Vec::new();
        shaper.shape_with(|cluster| {
            for g in cluster.glyphs {
                glyphs.push((g.id, pen + g.x, -g.y));
                pen += g.advance;
            }
            if !cluster.glyphs.is_empty() {
                pen += tracking;
            }
        });
        if !glyphs.is_empty() {
            pen -= tracking;
        }
        Run {
            face,
            style,
            glyphs,
            width: pen,
            ascent: m.ascent,
            descent: m.descent,
            cap_height: m.cap_height,
            underline_offset: m.underline_offset,
            stroke: m.stroke_size.max(0.5),
        }
    }

    /// Rasterises `run` with its pen at (`x`, `baseline`) logical px at
    /// `scale`, offset by `origin` device px. The baseline is put on a
    /// whole device pixel, as macOS does; x stays fractional. `dilate`
    /// thickens stems by that many device px without moving advances
    /// (macOS's font smoothing).
    pub fn raster(&mut self, run: &Run, x: f32, baseline: f32, scale: f32, origin: (i32, i32), dilate: f32) -> Raster {
        let mut glyphs: Vec<(i32, i32, swash::scale::image::Image)> = Vec::new();
        if !run.glyphs.is_empty() {
            let vars = self.variations(run.face, run.style);
            if let Some(data) = self.faces[run.face].map()
                && let Some(font) = FontRef::from_index(&data, self.faces[run.face].index)
            {
                let mut scaler = self.scaler.builder(font).size(run.style.px() * scale).hint(false).variations(vars.iter().copied()).build();
                let by = (baseline * scale).round();
                for &(id, gx, gy) in &run.glyphs {
                    let px = (x + gx) * scale;
                    let py = by + gy * scale;
                    let (ix, iy) = (px.floor(), py.floor());
                    let Some(img) = Render::new(&[Source::Outline])
                        .format(Format::Alpha)
                        .offset(Vector::new(px - ix, py - iy))
                        .embolden(dilate.clamp(0.0, 2.0))
                        .render(&mut scaler, id)
                    else {
                        continue;
                    };
                    if img.content == Content::Mask && img.placement.width > 0 {
                        glyphs.push((origin.0 + ix as i32 + img.placement.left, origin.1 + iy as i32 - img.placement.top, img));
                    }
                }
            }
        }
        let (Some(l), Some(t)) = (glyphs.iter().map(|g| g.0).min(), glyphs.iter().map(|g| g.1).min()) else {
            return Raster { left: 0, top: 0, w: 0, h: 0, mask: Vec::new() };
        };
        let r = glyphs.iter().map(|g| g.0 + g.2.placement.width as i32).max().unwrap();
        let b = glyphs.iter().map(|g| g.1 + g.2.placement.height as i32).max().unwrap();
        let (w, h) = ((r - l) as usize, (b - t) as usize);
        let mut mask = vec![0u8; w * h];
        for (gl, gt, img) in &glyphs {
            let gw = img.placement.width as usize;
            for gy in 0..img.placement.height as usize {
                for gx in 0..gw {
                    let i = ((*gt - t) as usize + gy) * w + (*gl - l) as usize + gx;
                    // Overlapping glyphs (kerned pairs) keep the stronger.
                    mask[i] = mask[i].max(img.data[gy * gw + gx]);
                }
            }
        }
        Raster { left: l, top: t, w, h, mask }
    }

    pub fn draw(&mut self, frame: &mut Frame, run: &Run, x: f32, baseline: f32, scale: f32, origin: (i32, i32), ink: Ink, dilate: f32) {
        self.raster(run, x, baseline, scale, origin, dilate).draw(frame, ink, 1.0);
    }
}
