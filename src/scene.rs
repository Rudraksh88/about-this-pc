//! Layout (from the config and the machine's values) and painting: the
//! static base (shadow, glass, image, text) painted straight into the
//! frame, and the interactive widgets (traffic lights, button, link) over
//! their own rectangles, at whatever point of their hover and press fades
//! [`Anims`] says.
//!
//! The config speaks macOS points; `window.zoom` turns them into logical
//! px. Fonts take the point size as their design size (optical size and
//! Apple's tracking) and the zoomed size as their pixel size.

use crate::config::{Config, Ink, LightKind, Scheme};
use crate::info::{Values, expand};
use crate::paint::art::{self, Image};
use crate::paint::glass::{self, Edge, Squircle};
use crate::paint::lights::{self, Glyph, Hue, Light};
use crate::paint::shadow::{self, Layer};
use crate::paint::{Frame, ink_color};
use crate::text::{Fonts, Raster, Run, Style};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Hit {
    #[default]
    None,
    Background,
    Close,
    Minimize,
    Zoom,
    Button,
    Link,
}

/// Fade positions, 0..1: (hover, press) per widget, and the lights' glyphs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Anims {
    pub close: (f32, f32),
    pub minimize: (f32, f32),
    pub glyphs: f32,
    pub button: (f32, f32),
    pub link: (f32, f32),
}

struct Row {
    label: Run,
    value: Run,
}

#[derive(Clone, Copy)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

pub struct Scene {
    pub cfg: Config,
    fonts: Fonts,
    /// Logical px per pt.
    pub zoom: f32,
    pub card_w: f32,
    pub card_h: f32,
    /// Transparent room round the card for the shadow, logical px.
    pub margin: f32,
    title: Option<(Run, f32)>,
    subtitle: Option<(Run, f32)>,
    rows: Vec<Row>,
    first_row: f32,
    pitch: f32,
    label_x: f32,
    value_x: f32,
    button: Option<(Run, Rect)>,
    button_cap: f32,
    link: Option<(Run, f32, f32)>,
    pub link_command: Option<String>,
    pub button_command: Option<String>,
    lines: Vec<(Run, f32, f32)>,
    image_box: Rect,
    image: Option<(f32, Image)>,
    shadow: Option<(f32, Vec<u8>)>,
    /// The button label and link, rasterised once per scale so hover
    /// frames never touch the font.
    button_raster: Option<((f32, f32, f32), Raster)>,
    link_raster: Option<((f32, f32, f32), Raster)>,
}

/// Shrinks `text` with a trailing ellipsis until it fits `max` logical px.
fn fit(fonts: &mut Fonts, text: &str, style: Style, max: f32) -> Run {
    let run = fonts.shape(text, style);
    if run.width <= max || max <= 0.0 {
        return run;
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0usize, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let t: String = chars[..mid].iter().collect::<String>().trim_end().to_owned() + "…";
        if fonts.shape(&t, style).width <= max {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let t: String = chars[..lo].iter().collect::<String>().trim_end().to_owned() + "…";
    fonts.shape(&t, style)
}

fn builtin(key: &str) -> Option<(&'static str, &'static str)> {
    Some(match key {
        "processor" => ("Processor", "{cpu}"),
        "graphics" => ("Graphics", "{gpu}"),
        "memory" => ("Memory", "{memory}"),
        "startup_disk" => ("Startup disk", "{disk}"),
        "serial" => ("Serial number", "{serial}"),
        "os" => ("{os_name}", "{os_version}"),
        "kernel" => ("Kernel", "{kernel}"),
        "desktop" => ("Desktop", "{desktop}"),
        "display" => ("Display", "{display}"),
        "hostname" => ("Name", "{hostname}"),
        "uptime" => ("Uptime", "{uptime}"),
        "storage" => ("Storage", "{storage}"),
        "battery" => ("Battery", "{battery}"),
        "cores" => ("Cores", "{cores} cores, {threads} threads"),
        "model" => ("Model", "{model_full}"),
        "vendor" => ("Manufacturer", "{vendor}"),
        _ => return None,
    })
}

impl Scene {
    pub fn new(cfg: Config, values: &Values) -> Scene {
        let z = cfg.window.zoom.clamp(0.5, 4.0);
        let ty = &cfg.typography;
        let mut fonts = Fonts::new(&ty.font, &ty.tracking, &ty.features);
        let grid = cfg.window.pixel_grid.max(1.0);
        let card_w = (cfg.window.width * z / grid).ceil() * grid;
        let w = card_w;
        let center = w / 2.0;
        let margin_x = ty.margin * z;
        let style = |pt: f32, weight: f32| Style { pt, weight, zoom: z };

        let title = expand(&cfg.device.title, values)
            .filter(|s| !s.is_empty())
            .map(|t| (fit(&mut fonts, &t, style(ty.title_size, ty.title_weight), w - 2.0 * margin_x), ty.title_baseline * z));
        let subtitle_base = (ty.title_baseline + ty.subtitle_gap) * z;
        let subtitle = expand(&cfg.device.subtitle, values)
            .filter(|s| !s.trim().is_empty())
            .map(|t| (fit(&mut fonts, &t, style(ty.subtitle_size, ty.subtitle_weight), w - 2.0 * margin_x), subtitle_base));
        let first_row = subtitle_base + ty.specs_gap * z;
        let pitch = ty.spec_pitch * z;

        // Rows: label from the built-in names or `labels`, value from the
        // machine, `values`, or a custom spec.
        let mut texts: Vec<(String, String)> = Vec::new();
        for key in &cfg.specs.show {
            let custom = cfg.specs.custom.get(key);
            let (label_t, value_t) = match (custom, builtin(key)) {
                (Some(c), _) => (c.label.clone(), c.value.clone()),
                (None, Some((l, v))) => (l.to_owned(), v.to_owned()),
                (None, None) => {
                    eprintln!("about-this-pc: unknown spec `{key}` in specs.show");
                    continue;
                }
            };
            let label_t = cfg.specs.labels.get(key).cloned().unwrap_or(label_t);
            let value_t = cfg.specs.values.get(key).cloned().unwrap_or(value_t);
            let label = expand(&label_t, values).unwrap_or(label_t);
            let value = match custom.filter(|c| !c.command.is_empty()) {
                Some(_) => values.get(&format!("custom.{key}")).cloned(),
                None => expand(&value_t, values),
            }
            .filter(|v| !v.trim().is_empty());
            match value {
                Some(v) => texts.push((label, v)),
                None if !cfg.specs.hide_unknown => texts.push((label, cfg.specs.unknown.clone())),
                None => {}
            }
        }
        let label_style = style(ty.spec_size, ty.label_weight);
        let value_style = style(ty.spec_size, ty.value_weight);
        let label_w = texts.iter().map(|(l, _)| fonts.shape(l, label_style).width).fold(0.0, f32::max);
        let value_w = texts.iter().map(|(_, v)| fonts.shape(v, value_style).width).fold(0.0, f32::max);
        // The macOS split, nudged so the table stays inside the margins.
        let mut label_x = center + ty.label_right * z;
        let mut value_x = center + ty.value_left * z;
        let left_over = label_w - (label_x - margin_x);
        if left_over > 0.0 {
            label_x += left_over;
            value_x += left_over;
        }
        let right_over = value_x + value_w - (w - margin_x);
        if right_over > 0.0 {
            let shift = right_over.min((label_x - label_w - margin_x).max(0.0));
            label_x -= shift;
            value_x -= shift;
        }
        let value_max = w - margin_x - value_x;
        let rows: Vec<Row> = texts
            .iter()
            .map(|(l, v)| Row { label: fonts.shape(l, label_style), value: fit(&mut fonts, v, value_style, value_max) })
            .collect();
        let last_row = if rows.is_empty() { first_row - pitch } else { first_row + pitch * (rows.len() - 1) as f32 };

        let b = &cfg.button;
        let mut cursor = last_row;
        let button_command = (!b.command.is_empty()).then(|| expand(&b.command, values).unwrap_or_else(|| b.command.clone()));
        let button_style = style(ty.button_size, ty.button_weight);
        let button_cap = fonts.shape("", button_style).cap_height;
        let button = if b.show && !b.label.is_empty() {
            let run = fonts.shape(&expand(&b.label, values).unwrap_or_else(|| b.label.clone()), button_style);
            let bw = (run.width + 2.0 * b.padding_x * z).max(b.min_width * z).round();
            let rect = Rect { x: ((w - bw) / 2.0).round(), y: (last_row + ty.button_gap * z).round(), w: bw, h: (b.height * z).round() };
            cursor = rect.y + rect.h;
            Some((run, rect))
        } else {
            None
        };
        let footer_style = style(ty.footer_size, ty.footer_weight);
        let footer_pitch = ty.footer_pitch * z;
        let mut baseline = if button.is_some() { cursor + ty.footer_gap * z } else { cursor + (ty.button_gap + ty.footer_gap) * z - pitch };
        let link_text = expand(&cfg.footer.link, values).filter(|s| !s.is_empty());
        let link_command = expand(&cfg.footer.link_command, values).filter(|s| !s.is_empty());
        let link = link_text.map(|t| {
            let run = fit(&mut fonts, &t, footer_style, w - 2.0 * margin_x);
            let x = (w - run.width) / 2.0;
            let l = (run, x, baseline);
            baseline += footer_pitch;
            l
        });
        let mut lines = Vec::new();
        for t in &cfg.footer.lines {
            if let Some(text) = expand(t, values).filter(|s| !s.is_empty()) {
                let run = fit(&mut fonts, &text, footer_style, w - 2.0 * margin_x);
                let x = (w - run.width) / 2.0;
                lines.push((run, x, baseline));
                baseline += footer_pitch;
            }
        }
        fonts.release();
        let last_base = baseline - footer_pitch;
        let content_h = last_base + ty.bottom_padding * z;
        let card_h = if cfg.window.height > 0.0 { (cfg.window.height * z / grid).ceil() * grid } else { (content_h / grid).ceil() * grid };
        let sh = &cfg.shadow;
        let reach = (sh.radius * 1.5 + sh.offset_y.abs()).max(sh.contact_radius * 1.5 + sh.contact_offset_y.abs()) * z;
        let margin = ((reach + 2.0) / grid).ceil() * grid;
        let d = &cfg.device;
        let image_box = Rect { x: ((w - d.image_width * z) / 2.0).round(), y: (d.image_top * z).round(), w: d.image_width * z, h: d.image_height * z };

        Scene {
            fonts,
            zoom: z,
            card_w,
            card_h,
            margin,
            title,
            subtitle,
            rows,
            first_row,
            pitch,
            label_x,
            value_x,
            button,
            button_cap,
            link,
            link_command,
            button_command,
            lines,
            image_box,
            image: None,
            shadow: None,
            button_raster: None,
            link_raster: None,
            cfg,
        }
    }

    pub fn font_family(&self) -> &str {
        self.fonts.family()
    }

    pub fn surface_size(&self) -> (f32, f32) {
        (self.card_w + 2.0 * self.margin, self.card_h + 2.0 * self.margin)
    }

    /// Device size of the surface at `scale` (rounded as wp_viewport wants).
    pub fn device_size(&self, scale: f32) -> (usize, usize) {
        let (w, h) = self.surface_size();
        ((w * scale).round() as usize, (h * scale).round() as usize)
    }

    fn squircle(&self) -> Squircle {
        Squircle::new(self.card_w, self.card_h, self.cfg.window.radius * self.zoom, self.cfg.window.squircle_k)
    }

    /// The card as rectangles in surface-local logical px, rounded inwards
    /// at the corners (a 1-bit region's staircase must sit under the paint).
    pub fn blur_rects(&self) -> Vec<(i32, i32, i32, i32)> {
        let s = self.squircle();
        let m = self.margin as i32;
        let (w, h) = (self.card_w as i32, self.card_h as i32);
        let r = s.r.ceil() as i32;
        let mut rows: Vec<(i32, i32)> = Vec::new();
        for y in 0..r.min(h / 2) {
            rows.push((y, s.row_inset(y as f32).ceil() as i32));
        }
        rows.push((r.min(h / 2), 0));
        for y in (h - r).max(h / 2)..h {
            rows.push((y, s.row_inset(y as f32).ceil() as i32));
        }
        let mut rects = Vec::new();
        let mut run: Option<(i32, i32, i32)> = None;
        for (i, &(y, inset)) in rows.iter().enumerate() {
            let y1 = rows.get(i + 1).map_or(h, |n| n.0);
            match &mut run {
                Some(cur) if cur.0 == inset => cur.2 = y1,
                _ => {
                    if let Some((inset, y0, y1)) = run.take() {
                        rects.push((m + inset, m + y0, w - 2 * inset, y1 - y0));
                    }
                    run = Some((inset, y, y1));
                }
            }
        }
        if let Some((inset, y0, y1)) = run {
            rects.push((m + inset, m + y0, w - 2 * inset, y1 - y0));
        }
        rects
    }

    /// The strip the backdrop probe reads: under the text, surface-local.
    pub fn probe_strip(&self) -> (f64, f64, f64, f64) {
        let top = self.title.as_ref().map_or(self.first_row - 20.0, |t| t.1 - 28.0);
        let bottom = self.lines.last().map_or(self.card_h - 30.0, |l| l.2 + 4.0);
        ((self.margin + 28.0) as f64, (self.margin + top) as f64, (self.card_w - 56.0) as f64, (bottom - top).max(16.0) as f64)
    }

    fn light_center(&self, i: usize) -> (f32, f32) {
        let t = &self.cfg.traffic_lights;
        let z = self.zoom;
        (self.margin + (t.first_center_x + t.pitch * i as f32) * z, self.margin + t.center_y * z)
    }

    /// What is under a surface-local logical point.
    pub fn hit(&self, x: f32, y: f32) -> Hit {
        let (cx, cy) = (x - self.margin, y - self.margin);
        if cx < 0.0 || cy < 0.0 || cx >= self.card_w || cy >= self.card_h {
            return Hit::None;
        }
        let r = (self.cfg.traffic_lights.diameter / 2.0 + 2.0) * self.zoom;
        for (i, kind) in self.cfg.traffic_lights.order.into_iter().enumerate() {
            let (lx, ly) = self.light_center(i);
            if (x - lx).powi(2) + (y - ly).powi(2) <= r * r {
                return match kind {
                    LightKind::Close => Hit::Close,
                    LightKind::Minimize => Hit::Minimize,
                    LightKind::Zoom => Hit::Zoom,
                };
            }
        }
        if let Some((_, rect)) = &self.button
            && rect.contains(cx, cy)
        {
            return Hit::Button;
        }
        if let Some((run, lx, base)) = &self.link {
            let rect = Rect { x: lx - 2.0, y: base - run.ascent, w: run.width + 4.0, h: run.ascent + run.descent };
            if self.link_command.is_some() && rect.contains(cx, cy) {
                return Hit::Link;
            }
        }
        Hit::Background
    }

    /// Whether the pointer is over the traffic-light group (glyphs show on
    /// every enabled light while it is).
    pub fn over_lights(&self, x: f32, y: f32) -> bool {
        let t = &self.cfg.traffic_lights;
        let (x0, y0) = self.light_center(0);
        let r = (t.diameter / 2.0 + 2.0) * self.zoom;
        x >= x0 - r && x <= x0 + 2.0 * t.pitch * self.zoom + r && (y - y0).abs() <= r
    }

    /// Stem dilation for text in `ink`: faint inks more, as macOS's font
    /// smoothing does.
    fn dilation(&self, ink: Ink) -> f32 {
        let ty = &self.cfg.typography;
        let strength = if ink.dark > 0.0 { ink.dark } else { ink.light };
        let t = ((strength - 0.3) / 0.4).clamp(0.0, 1.0);
        ty.smoothing_faint + (ty.smoothing - ty.smoothing_faint) * t
    }

    /// The card's edge at `scale`: outline and rim on whole device pixels.
    fn edge(&self, scheme: &Scheme, scale: f32) -> Edge {
        let g = &self.cfg.glass;
        let z = self.zoom;
        // Widths count device pixels: a 1 px hairline stays one pixel at
        // any scale instead of smearing over two at 1.5.
        let line = |w: f32| if g.device_px_lines { w.round().max(1.0) / scale } else { w * z };
        let oc = crate::config::parse_color(&scheme.outline).unwrap_or([0.08; 3]);
        let oa = scheme.outline_opacity;
        let outline_width = line(g.outline_width);
        Edge {
            inner_edge: outline_width,
            rim_depth: line(g.rim_depth),
            rim_light: g.rim_light * scheme.rim_intensity * scheme.rim_share,
            glow_depth: g.glow_depth * z,
            glow_light: g.glow_light * scheme.rim_intensity,
            glow_falloff: g.glow_falloff,
            bell_ends: g.bell_ends,
            bell_peak: g.bell_peak,
            outline: [oc[0] * oa, oc[1] * oa, oc[2] * oa, oa],
            outline_width,
            outline_center: scheme.outline_center,
            outline_corner_reach: g.outline_corner_reach,
            side_rim: g.side_rim,
            side_fade: g.side_fade,
            rim_blend: glass::Blend::parse(&scheme.rim_blend),
            glow_blend: glass::Blend::parse(&scheme.glow_blend),
        }
    }

    /// Paints everything that does not react to the pointer into `frame`
    /// (cleared first), then lets go of the font.
    pub fn base(&mut self, frame: &mut Frame, scale: f32, scheme: &Scheme, active: bool) {
        let (w, h) = (frame.w, frame.h);
        frame.clear();
        let s = self.squircle();
        let o = self.margin * scale;
        let z = self.zoom;
        let trace = std::env::var_os("ABOUT_THIS_PC_TRACE").is_some();
        let mut t = std::time::Instant::now();
        let mut lap = |what: &str| {
            if trace {
                eprintln!("  {what}: {:.1} ms", t.elapsed().as_secs_f32() * 1e3);
                t = std::time::Instant::now();
            }
        };

        // Shadow, cached per scale.
        if self.shadow.as_ref().is_none_or(|c| c.0 != scale) {
            let sil = glass::coverage_mask(w, h, o, o, s, scale);
            let sh = &self.cfg.shadow;
            let layers = [
                Layer { sigma: sh.radius * 0.5 * z * scale, dy: sh.offset_y * z * scale, opacity: sh.opacity },
                Layer { sigma: sh.contact_radius * 0.5 * z * scale, dy: sh.contact_offset_y * z * scale, opacity: sh.contact_opacity },
            ];
            self.shadow = Some((scale, shadow::quantise(&shadow::shadow(&sil, w, h, &layers))));
        }
        let strength = scheme.shadow_opacity * if active { 1.0 } else { self.cfg.shadow.inactive };
        shadow::paint(frame, &self.shadow.as_ref().unwrap().1, strength);
        lap("shadow");

        let fc = crate::config::parse_color(&scheme.fill).unwrap_or([0.12; 3]);
        let fa = scheme.fill_opacity;
        let edge = self.edge(scheme, scale);
        glass::paint(frame, o, o, s, scale, [fc[0] * fa, fc[1] * fa, fc[2] * fa, fa], Some(&edge), 0.0);
        lap("glass");

        // Device image, cached per scale.
        let ib = self.image_box;
        if self.image.as_ref().is_none_or(|c| c.0 != scale) {
            let (iw, ih) = ((ib.w * scale).round() as usize, (ib.h * scale).round() as usize);
            let d = &self.cfg.device;
            let hole = match d.screen_rect[..] {
                [x, y, w, h] => Some([x, y, w, h, d.screen_radius]),
                _ => None,
            };
            let screen = art::Screen { spec: &d.screen, glare: d.screen_glare, reflection: d.screen_reflection };
            self.image = art::device_image(&d.image, &d.illustration, &screen, hole, iw, ih).map(|i| (scale, i));
        }
        if let Some((_, img)) = &self.image {
            frame.blit(((self.margin + ib.x) * scale).round() as i32, ((self.margin + ib.y) * scale).round() as i32, img.w, img.h, &img.px);
        }
        lap("image");

        let origin = (o.round() as i32, o.round() as i32);
        let cw = self.card_w;
        let d = |ink: Ink| self.dilation(ink);
        let (dt, ds, dl, dv, df) = (d(scheme.title), d(scheme.subtitle), d(scheme.label), d(scheme.value), d(scheme.footer));
        if let Some((run, base)) = &self.title {
            self.fonts.draw(frame, run, (cw - run.width) / 2.0, *base, scale, origin, scheme.title, dt);
        }
        if let Some((run, base)) = &self.subtitle {
            self.fonts.draw(frame, run, (cw - run.width) / 2.0, *base, scale, origin, scheme.subtitle, ds);
        }
        for (i, row) in self.rows.iter().enumerate() {
            let base = self.first_row + self.pitch * i as f32;
            self.fonts.draw(frame, &row.label, self.label_x - row.label.width, base, scale, origin, scheme.label, dl);
            self.fonts.draw(frame, &row.value, self.value_x, base, scale, origin, scheme.value, dv);
        }
        for (run, x, base) in &self.lines {
            self.fonts.draw(frame, run, *x, *base, scale, origin, scheme.footer, df);
        }
        // The widget labels are cached per scale and appearance.
        let key = (scale, scheme.button.light + scheme.button.dark * 2.0, scheme.link.light + scheme.link.dark * 2.0);
        if self.button_raster.as_ref().is_none_or(|r| r.0 != key)
            && let Some((run, rect)) = &self.button
        {
            let base = rect.y + rect.h / 2.0 + self.button_cap / 2.0;
            let r = self.fonts.raster(run, rect.x + (rect.w - run.width) / 2.0, base, scale, origin, self.dilation(scheme.button));
            self.button_raster = Some((key, r));
        }
        if self.link_raster.as_ref().is_none_or(|r| r.0 != key)
            && let Some((run, x, base)) = &self.link
        {
            let r = self.fonts.raster(run, *x, *base, scale, origin, self.dilation(scheme.link));
            self.link_raster = Some((key, r));
        }
        self.fonts.release();
        lap("text");
        art::trim_heap();
    }

    /// Device rectangles (x0, y0, x1, y1) of the interactive widgets.
    pub fn widget_rects(&self, scale: f32) -> Vec<(Hit, [usize; 4])> {
        let mut v = Vec::new();
        let dev = |x0: f32, y0: f32, x1: f32, y1: f32| {
            [
                (x0 * scale).floor().max(0.0) as usize,
                (y0 * scale).floor().max(0.0) as usize,
                (x1 * scale).ceil() as usize,
                (y1 * scale).ceil() as usize,
            ]
        };
        let t = &self.cfg.traffic_lights;
        // The lights' glow on light glass reaches past the disc.
        let r = t.diameter / 2.0 * self.zoom * lights::REACH + 1.0;
        let (x0, y0) = self.light_center(0);
        v.push((Hit::Close, dev(x0 - r, y0 - r, x0 + 2.0 * t.pitch * self.zoom + r, y0 + r)));
        if let Some((_, rect)) = &self.button {
            let (x, y) = (self.margin + rect.x, self.margin + rect.y);
            v.push((Hit::Button, dev(x - 1.0, y - 1.0, x + rect.w + 1.0, y + rect.h + 1.0)));
        }
        if let Some((run, x, base)) = &self.link {
            let (x, base) = (self.margin + x, self.margin + base);
            v.push((Hit::Link, dev(x - 2.0, base - run.ascent - 1.0, x + run.width + 2.0, base + run.descent + 2.0)));
        }
        v
    }

    /// Draws the widgets in `which` (all when empty) at the fade positions
    /// in `a`.
    pub fn widgets(&mut self, frame: &mut Frame, scale: f32, scheme: &Scheme, active: bool, a: &Anims, which: &[Hit]) {
        let all = which.is_empty();
        let z = self.zoom;
        let on_light = scheme.label.dark > 0.0;
        if all || which.contains(&Hit::Close) {
            let t = &self.cfg.traffic_lights;
            // Whole device pixels: a radius of whole pixels round a centre
            // on a pixel corner keeps the rims crisp.
            let r = (t.diameter / 2.0 * z * scale).round() / scale;
            let flat = t.style == "flat";
            // Red, yellow, green by position, as traffic lights are; the
            // action (glyph, state) follows the configured order.
            let hues = [Hue::Red, Hue::Yellow, Hue::Green];
            for (i, (kind, hue)) in t.order.into_iter().zip(hues).enumerate() {
                let (enabled, (hover, press), glyph) = match kind {
                    LightKind::Close => (true, a.close, Glyph::Close),
                    LightKind::Minimize => (t.minimize_enabled, a.minimize, Glyph::Minimize),
                    LightKind::Zoom => (false, (0.0, 0.0), Glyph::Zoom),
                };
                let (cx, cy) = self.light_center(i);
                let (hover, press) = if enabled { (ease(hover), ease(press)) } else { (0.0, 0.0) };
                let light = Light {
                    hue,
                    muted: !enabled || !active,
                    light: hover * (1.0 - press) - press,
                    glyph,
                    glyph_opacity: if enabled { ease(a.glyphs) } else { 0.0 },
                    flat,
                    on_light,
                };
                lights::paint(frame, (cx * scale).round(), (cy * scale).round(), r, scale, &light);
            }
        }
        if (all || which.contains(&Hit::Button))
            && let Some((_, rect)) = &self.button
        {
            let b = &self.cfg.button;
            let (hover, press) = (ease(a.button.0), ease(a.button.1));
            let bc = crate::config::parse_color(&scheme.button_fill).unwrap_or([1.0; 3]);
            let lit = scheme.button_hover_light > 0.0 || scheme.button_press_light > 0.0;
            let mut ba = scheme.button_fill_opacity;
            let mut lift = scheme.button_hover_light * hover * (1.0 - press) + scheme.button_press_light * press;
            if !lit {
                // Light glass has no light to add: hover and press deepen
                // the fill instead.
                ba += 0.03 * hover * (1.0 - press) + 0.07 * press;
                lift = 0.0;
            }
            let fill = [bc[0] * ba, bc[1] * ba, bc[2] * ba, ba];
            // On whole device pixels, so its rim and outline are as crisp as
            // the card's (a pill at y 452.7 smeared both over two rows).
            let (bx, by) = (((self.margin + rect.x) * scale).round(), ((self.margin + rect.y) * scale).round());
            let (bw, bh) = ((rect.w * scale).round() / scale, (rect.h * scale).round() / scale);
            // Its own squircle and glass ([button.glass]); by default the
            // Grid's header pill: a crisp rim, a short steep glow, a soft
            // ring strongest at the sides.
            let g = &b.glass;
            let radius = (b.radius * z).min(bh / 2.0);
            let sq = Squircle::new(bw, bh, radius, g.squircle_k);
            let line = |w: f32| if g.device_px_lines { w.round().max(1.0) / scale } else { w * z };
            let oa = scheme.button_outline_opacity;
            let oc = crate::config::parse_color(&g.outline_color).unwrap_or([0.02; 3]);
            let boost = 1.0 + g.hover_boost * hover;
            let outline_width = line(g.outline_width);
            let edge = Edge {
                inner_edge: outline_width,
                rim_depth: line(g.rim_depth),
                rim_light: scheme.button_rim_light * boost,
                glow_depth: g.glow_depth * z,
                glow_light: scheme.button_glow_light * boost,
                glow_falloff: g.glow_falloff,
                bell_ends: g.bell_ends,
                bell_peak: g.bell_peak,
                outline: [oc[0] * oa, oc[1] * oa, oc[2] * oa, oa],
                outline_width,
                outline_center: g.outline_center,
                outline_corner_reach: g.outline_corner_reach,
                side_rim: g.side_rim,
                side_fade: g.side_fade,
                rim_blend: glass::Blend::parse(&scheme.rim_blend),
                glow_blend: glass::Blend::parse(&scheme.glow_blend),
            };
            glass::paint(frame, bx, by, sq, scale, fill, Some(&edge), lift);
            if let Some((_, r)) = &self.button_raster {
                r.draw(frame, scheme.button, 1.0);
            }
        }
        if (all || which.contains(&Hit::Link))
            && let Some((run, x, base)) = &self.link
        {
            let (hover, press) = (ease(a.link.0), ease(a.link.1));
            let ink = blend_ink(scheme.link, scheme.label, 0.45 * hover + 0.35 * press);
            if let Some((_, r)) = &self.link_raster {
                r.draw(frame, ink, 1.0);
            }
            // Underline: whole device pixels.
            let uy = ((self.margin + base - run.underline_offset) * scale).round();
            let th = (run.stroke * scale).round().max(1.0);
            frame.fill_rect((self.margin + x) * scale, uy, (self.margin + x + run.width) * scale, uy + th, ink_color(ink, 1.0));
        }
    }
}

/// Fades run linearly in time; this shapes them (smoothstep).
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn blend_ink(a: Ink, b: Ink, t: f32) -> Ink {
    let t = t.clamp(0.0, 1.0);
    Ink { light: a.light + (b.light - a.light) * t, veil: a.veil + (b.veil - a.veil) * t, dark: a.dark + (b.dark - a.dark) * t }
}
