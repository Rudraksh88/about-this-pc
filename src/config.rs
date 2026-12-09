//! `~/.config/about-this-pc/config.toml`. Every field is optional; the
//! defaults reproduce the macOS window (measured from macOS 27 at 2x, in pt,
//! which are logical px here). `config.example.toml` documents each one.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub window: Window,
    pub device: Device,
    pub specs: Specs,
    pub button: Button,
    pub footer: Footer,
    pub appearance: Appearance,
    pub typography: Typography,
    pub glass: Glass,
    pub shadow: Shadow,
    pub traffic_lights: TrafficLights,
    pub animation: Animation,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            window: Window::default(),
            device: Device::default(),
            specs: Specs::default(),
            button: Button::default(),
            footer: Footer::default(),
            appearance: Appearance::default(),
            typography: Typography::default(),
            glass: Glass::default(),
            shadow: Shadow::default(),
            traffic_lights: TrafficLights::default(),
            animation: Animation::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Window {
    pub title: String,
    /// Logical px per pt. Every size here and in [typography], [device],
    /// [button], [traffic_lights] and [shadow] is in macOS points; 1.155
    /// gives the 323 x 581 px window of the reference.
    pub zoom: f32,
    pub width: f32,
    /// 0 = fit the content.
    pub height: f32,
    pub radius: f32,
    /// Cubic corner handle as a fraction of the radius: 0.5523 is a circle,
    /// 0.757 matches Better Blur DX's SquircleExponent 2.8465.
    pub squircle_k: f32,
    /// Logical px every outer size snaps up to, so the card lands on whole
    /// device pixels at 1.25, 1.5 and 1.75.
    pub pixel_grid: f32,
    /// Drag the window from anywhere on its background, as macOS does.
    pub drag_anywhere: bool,
    /// Close on Escape as well as Ctrl+W / Ctrl+Q.
    pub close_on_escape: bool,
}

impl Default for Window {
    fn default() -> Self {
        Window {
            title: "About This PC".into(),
            zoom: 1.155,
            width: 280.0,
            height: 0.0,
            radius: 18.0,
            squircle_k: 0.757,
            pixel_grid: 4.0,
            drag_anywhere: true,
            close_on_escape: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Device {
    /// Big bold name; placeholders as anywhere (`{model}`, `{vendor}`, ...).
    pub title: String,
    pub subtitle: String,
    /// PNG, JPEG or SVG. Empty = the built-in illustration; "none" hides it.
    pub image: String,
    /// The box the image is fitted into, centred, logical px.
    pub image_width: f32,
    pub image_height: f32,
    /// Top of that box, from the window's top.
    pub image_top: f32,
    /// Built-in illustration: "auto" (from the DMI chassis), "laptop" or "desktop".
    pub illustration: String,
    /// The illustration's screen: "wallpaper" (Plasma's, cached small),
    /// "gradient", or a colour like "#3a7bd5".
    pub screen: String,
    /// For your own image: its display's rectangle [x, y, w, h] in the
    /// image's pixels. That part of the image should be transparent
    /// (tools/device-cutout.py makes it so); `screen` shows through it.
    /// Empty: the image as it is.
    pub screen_rect: Vec<f32>,
    /// Corner radius of that rectangle, image pixels.
    pub screen_radius: f32,
    /// A faint glare across the screen, top left towards the middle.
    pub screen_glare: f32,
    /// For your own image: how strongly the reflection on its bezel is
    /// carried across the display (read off the bezel above and below it,
    /// added in linear light). 0 for none; the glare then applies instead.
    pub screen_reflection: f32,
}

impl Default for Device {
    fn default() -> Self {
        Device {
            title: "{model}".into(),
            subtitle: "{inches}-inch, {vendor}".into(),
            image: String::new(),
            image_width: 154.0,
            image_height: 90.0,
            image_top: 93.0,
            illustration: "auto".into(),
            screen: "wallpaper".into(),
            screen_rect: Vec::new(),
            screen_radius: 0.0,
            screen_glare: 0.16,
            screen_reflection: 1.0,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Specs {
    /// Rows in order. Built-ins: processor graphics memory startup_disk
    /// serial os; extras: kernel desktop display hostname uptime storage
    /// battery cores; plus any key of `custom`.
    pub show: Vec<String>,
    pub labels: BTreeMap<String, String>,
    pub values: BTreeMap<String, String>,
    pub custom: BTreeMap<String, CustomSpec>,
    /// Hide a row whose value is unknown (serial number without root).
    pub hide_unknown: bool,
    /// Shown for an unknown value when `hide_unknown` is false.
    pub unknown: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct CustomSpec {
    pub label: String,
    pub value: String,
    /// `sh -c` command; its first output line is the value. Runs in
    /// parallel with the others before the window shows, 1 s at most.
    pub command: String,
}

impl Default for Specs {
    fn default() -> Self {
        Specs {
            show: ["processor", "graphics", "memory", "startup_disk", "serial", "os"].map(String::from).to_vec(),
            labels: BTreeMap::new(),
            values: BTreeMap::new(),
            custom: BTreeMap::new(),
            hide_unknown: true,
            unknown: "—".into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Button {
    pub show: bool,
    pub label: String,
    /// `sh -c` command, started with an activation token so it gets focus.
    pub command: String,
    /// Close the window after starting the command.
    pub close_after: bool,
    pub height: f32,
    pub padding_x: f32,
    pub min_width: f32,
    /// 0 = the window's corner concentric with the button's; use a large
    /// value for a capsule.
    pub radius: f32,
    /// The pill's own squircle and glass edge, apart from the window's
    /// (macOS shapes and lights each kind of control differently).
    /// Strengths per appearance stay in [appearance.*] as button_*.
    pub glass: ButtonGlass,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ButtonGlass {
    /// Cubic corner handle as a fraction of the radius (0.5523 a circle);
    /// with a radius past half the height, the shape of the capsule's caps.
    pub squircle_k: f32,
    /// Outline and rim widths in whole device pixels; false: in pt.
    pub device_px_lines: bool,
    pub outline_width: f32,
    /// Outline colour; its opacity is the scheme's button_outline_opacity.
    pub outline_color: String,
    /// Outline across the top and bottom as a share of the sides'.
    pub outline_center: f32,
    /// How far in from each side (radius x this + 1 px) the outline stays full.
    pub outline_corner_reach: f32,
    pub rim_depth: f32,
    /// Glow depth (pt) and how fast it falls off (exponential rate over
    /// that depth; the window's is 2.5).
    pub glow_depth: f32,
    pub glow_falloff: f32,
    /// Top and bottom light across the straight span: its level where the
    /// caps begin and at mid-edge.
    pub bell_ends: f32,
    pub bell_peak: f32,
    /// The rim's level at the caps' sides and how soon it fades there
    /// (see [glass]).
    pub side_rim: f32,
    pub side_fade: f32,
    /// Rim and glow brighten by this share while hovered.
    pub hover_boost: f32,
}

impl Default for ButtonGlass {
    fn default() -> Self {
        ButtonGlass {
            squircle_k: 0.757,
            device_px_lines: true,
            outline_width: 1.0,
            outline_color: "#050505".into(),
            outline_center: 0.34,
            outline_corner_reach: 0.3,
            rim_depth: 1.0,
            glow_depth: 8.0,
            glow_falloff: 3.5,
            bell_ends: 0.45,
            bell_peak: 1.15,
            side_rim: 0.245,
            side_fade: 0.5,
            hover_boost: 0.4,
        }
    }
}

impl Default for Button {
    fn default() -> Self {
        Button {
            show: true,
            label: "More Info…".into(),
            command: "kinfocenter".into(),
            close_after: false,
            height: 23.0,
            padding_x: 13.0,
            min_width: 92.0,
            radius: 80.0,
            glass: ButtonGlass::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Footer {
    /// The underlined link line; empty hides it.
    pub link: String,
    pub link_command: String,
    /// Plain lines under it; a line whose placeholder is unknown is dropped.
    pub lines: Vec<String>,
}

impl Default for Footer {
    fn default() -> Self {
        Footer {
            link: "{os_name}".into(),
            link_command: "xdg-open '{os_doc_url}'".into(),
            lines: vec!["{desktop} on Linux {kernel_short}".into(), "{hostname}".into()],
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    /// "auto" follows the backdrop (Better Blur DX's probe): dark glass
    /// over dark wallpapers, light glass over light ones. "dark" / "light" pin it.
    pub mode: String,
    /// Backdrop luma (0..1, what the text sits on) at which auto turns
    /// light, and below which it turns dark again.
    pub light_from: f32,
    pub dark_below: f32,
    /// Crossfade between the two, ms.
    pub fade_ms: u32,
    pub dark: Scheme,
    pub light: Scheme,
}

impl Default for Appearance {
    fn default() -> Self {
        Appearance {
            mode: "auto".into(),
            light_from: 0.62,
            dark_below: 0.50,
            fade_ms: 200,
            dark: Scheme::dark(),
            light: Scheme::light(),
        }
    }
}

/// A text colour as the compositor sees it: `light` is added to what lies
/// beneath and `veil` is the alpha the glyph covers it with, so text keeps
/// a hint of the glass under it (MacWhiteLabel's vibrancy). Plain white at
/// alpha a is light = veil = a; light with veil 0 is pure plus-lighter.
/// `dark` > 0 instead darkens (plus-darker, for light glass).
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Ink {
    pub light: f32,
    pub veil: f32,
    pub dark: f32,
}

impl Default for Ink {
    fn default() -> Self {
        Ink { light: 0.8, veil: 0.4, dark: 0.0 }
    }
}

impl Ink {
    pub const fn light(light: f32, veil: f32) -> Ink {
        Ink { light, veil, dark: 0.0 }
    }
    pub const fn dark(dark: f32) -> Ink {
        Ink { light: 0.0, veil: 0.0, dark }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Scheme {
    pub fill: String,
    pub fill_opacity: f32,
    pub outline: String,
    pub outline_opacity: f32,
    /// Outline strength across the top and bottom as a share of the sides'
    /// (the glass ring eases off there; macOS's light hairline is even).
    pub outline_center: f32,
    /// Strength of the edge light (rim and glow together).
    pub rim_intensity: f32,
    /// How the edge light (the window's and the pill's) meets the glass,
    /// for the sharp rim and the soft glow under it: "plus-lighter" adds
    /// light, "plus-darker" darkens by the same strength (black at that
    /// alpha, so the glass still shows through), "white" lays white at
    /// that alpha (a light line even over a darkened glow).
    pub rim_blend: String,
    pub glow_blend: String,
    /// The window's sharp rim at this share of its strength. White over
    /// light glass brightens it only by alpha x (1 - what is beneath), so
    /// a white rim wants a few times the plus-lighter strength.
    pub rim_share: f32,
    pub title: Ink,
    pub subtitle: Ink,
    pub label: Ink,
    pub value: Ink,
    pub button: Ink,
    pub footer: Ink,
    pub link: Ink,
    pub button_fill: String,
    pub button_fill_opacity: f32,
    /// The pill's crisp rim and the glow under it.
    pub button_rim_light: f32,
    pub button_glow_light: f32,
    /// Its outline (black) at the sides; the top and bottom take a third.
    pub button_outline_opacity: f32,
    pub button_hover_light: f32,
    pub button_press_light: f32,
    pub shadow_opacity: f32,
}

impl Scheme {
    pub fn dark() -> Scheme {
        Scheme {
            fill: "#1f1f21".into(),
            fill_opacity: 0.42,
            outline: "#141414".into(),
            outline_opacity: 0.3,
            outline_center: 0.45,
            rim_intensity: 0.65,
            rim_blend: "plus-lighter".into(),
            glow_blend: "plus-lighter".into(),
            rim_share: 1.0,
            title: Ink::light(0.8, 0.5),
            subtitle: Ink::light(0.40, 0.10),
            label: Ink::light(0.80, 0.42),
            value: Ink::light(0.48, 0.12),
            button: Ink::light(0.8, 0.45),
            footer: Ink::light(0.32, 0.06),
            link: Ink::light(0.34, 0.08),
            button_fill: "#ffffff".into(),
            button_fill_opacity: 0.10,
            button_rim_light: 0.1225,
            button_glow_light: 0.022,
            button_outline_opacity: 0.20,
            button_hover_light: 0.05,
            button_press_light: 0.11,
            shadow_opacity: 1.0,
        }
    }

    pub fn light() -> Scheme {
        Scheme {
            fill: "#f6f6f8".into(),
            fill_opacity: 0.55,
            outline: "#1a1a1a".into(),
            outline_opacity: 0.20,
            outline_center: 0.9,
            rim_intensity: 0.5,
            rim_blend: "white".into(),
            glow_blend: "plus-darker".into(),
            rim_share: 3.0,
            title: Ink::dark(0.70),
            subtitle: Ink::dark(0.30),
            label: Ink::dark(0.70),
            value: Ink::dark(0.40),
            button: Ink::dark(0.95),
            footer: Ink::dark(0.30),
            link: Ink::dark(0.25),
            button_fill: "#000000".into(),
            button_fill_opacity: 0.0,
            button_rim_light: 0.107,
            button_glow_light: 0.018,
            button_outline_opacity: 0.30,
            button_hover_light: 0.0,
            button_press_light: 0.0,
            shadow_opacity: 0.7,
        }
    }
}

impl Default for Scheme {
    fn default() -> Self {
        Scheme::dark()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Typography {
    /// fontconfig family; SF Pro when installed, else the Plasma UI font.
    pub font: String,
    /// Apple's per-size tracking for SF (HIG); "none" for none.
    pub tracking: String,
    /// OpenType features for every run, e.g. ["ss04", "cv03"].
    pub features: Vec<String>,
    /// Stem dilation in device px, as macOS's font smoothing renders
    /// strokes heavier than a plain rasteriser: `smoothing` for strong
    /// inks (0.7 and up), `smoothing_faint` for faint ones (0.3 and down),
    /// in between by ink strength. Measured against macOS: faint grey text
    /// is dilated about twice as much. 0 and 0 for none.
    pub smoothing: f32,
    pub smoothing_faint: f32,
    pub title_size: f32,
    pub title_weight: f32,
    pub title_baseline: f32,
    pub subtitle_size: f32,
    pub subtitle_weight: f32,
    pub subtitle_gap: f32,
    pub spec_size: f32,
    pub label_weight: f32,
    pub value_weight: f32,
    pub spec_pitch: f32,
    /// First spec baseline below the subtitle's.
    pub specs_gap: f32,
    /// Label column's right edge and value column's left edge, from the
    /// window's centre (macOS puts the split left of centre).
    pub label_right: f32,
    pub value_left: f32,
    pub button_size: f32,
    pub button_weight: f32,
    /// Button top below the last spec baseline.
    pub button_gap: f32,
    pub footer_size: f32,
    pub footer_weight: f32,
    pub footer_pitch: f32,
    /// First footer baseline below the button's bottom.
    pub footer_gap: f32,
    /// Below the last footer baseline to the window's bottom.
    pub bottom_padding: f32,
    /// Side margin text never crosses.
    pub margin: f32,
}

impl Default for Typography {
    fn default() -> Self {
        Typography {
            font: "auto".into(),
            tracking: "auto".into(),
            features: Vec::new(),
            smoothing: 0.12,
            smoothing_faint: 0.28,
            title_size: 22.0,
            title_weight: 780.0,
            title_baseline: 253.0,
            subtitle_size: 10.0,
            subtitle_weight: 400.0,
            subtitle_gap: 19.0,
            spec_size: 11.0,
            label_weight: 420.0,
            value_weight: 450.0,
            spec_pitch: 16.0,
            specs_gap: 33.5,
            label_right: -21.5,
            value_left: -11.0,
            button_size: 13.0,
            button_weight: 400.0,
            button_gap: 24.75,
            footer_size: 11.0,
            footer_weight: 400.0,
            footer_pitch: 14.5,
            footer_gap: 24.5,
            bottom_padding: 33.5,
            margin: 16.0,
        }
    }
}

/// The window's glass edge: the glass-light recipe (bell rim, glow, dark
/// outline) solved on the card's own cubic corner.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Glass {
    pub rim_depth: f32,
    pub rim_light: f32,
    pub glow_depth: f32,
    pub glow_light: f32,
    /// Exponential rate of the glow's fall-off over its depth.
    pub glow_falloff: f32,
    /// Where a side begins, the rim's level as a share of rim_light; it
    /// fades out down the side by side_fade of the height. The corner
    /// blends from bell_ends to it.
    pub side_rim: f32,
    pub side_fade: f32,
    pub bell_ends: f32,
    pub bell_peak: f32,
    pub outline_width: f32,
    /// Outline and rim widths in device pixels (whole ones), so the edge
    /// stays a crisp hairline at fractional scales; false: logical px.
    pub device_px_lines: bool,
    pub outline_corner_reach: f32,
    /// Better Blur DX shape: "auto" (alpha-keyed, else alpha-threshold),
    /// "alpha-keyed", "alpha-threshold", "none".
    pub blur_shape: String,
}

impl Default for Glass {
    fn default() -> Self {
        Glass {
            rim_depth: 1.0,
            rim_light: 0.263,
            glow_depth: 30.7,
            glow_light: 0.04,
            glow_falloff: 2.5,
            side_rim: 0.245,
            side_fade: 0.5,
            bell_ends: 0.65,
            bell_peak: 1.1,
            outline_width: 1.0,
            device_px_lines: true,
            outline_corner_reach: 0.3,
            blur_shape: "auto".into(),
        }
    }
}

/// Two black layers, macOS style: a wide ambient one and a tight contact one.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Shadow {
    pub radius: f32,
    pub offset_y: f32,
    pub opacity: f32,
    pub contact_radius: f32,
    pub contact_offset_y: f32,
    pub contact_opacity: f32,
    /// Share of both while the window is inactive.
    pub inactive: f32,
}

impl Default for Shadow {
    fn default() -> Self {
        Shadow {
            radius: 22.0,
            offset_y: 12.0,
            opacity: 0.42,
            contact_radius: 1.0,
            contact_offset_y: 0.5,
            contact_opacity: 0.20,
            inactive: 0.6,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TrafficLights {
    /// "glass" (the SBE decoration's glass faces) or "flat".
    pub style: String,
    pub diameter: f32,
    pub first_center_x: f32,
    pub center_y: f32,
    pub pitch: f32,
    /// The lights' actions left to right. The colours stay red, yellow,
    /// green by position; the glyph and state go with the action. macOS puts
    /// minimise second, so with zoom disabled the two live lights sit
    /// together; a decoration that puts maximise second would leave a dead
    /// light between them.
    pub order: [LightKind; 3],
    /// Whether minimise is live. macOS's About This Mac disables it; this
    /// window can be minimised. Zoom stays disabled: the card has one size.
    pub minimize_enabled: bool,
}

/// A traffic light by its action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LightKind {
    Close,
    #[serde(alias = "minimise")]
    Minimize,
    #[serde(alias = "maximize", alias = "maximise")]
    Zoom,
}

impl Default for TrafficLights {
    fn default() -> Self {
        TrafficLights {
            style: "glass".into(),
            diameter: 14.0,
            first_center_x: 18.0,
            center_y: 17.0,
            pitch: 22.0,
            order: [LightKind::Close, LightKind::Minimize, LightKind::Zoom],
            minimize_enabled: true,
        }
    }
}

/// Fades, ms. Pointer feedback: in when the pointer arrives or the button
/// goes down, out when it leaves or comes up.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Animation {
    pub hover_in_ms: f32,
    pub hover_out_ms: f32,
    pub press_in_ms: f32,
    pub press_out_ms: f32,
    /// The crossfade of the shadow and traffic lights when the window gains
    /// or loses focus; 0 cuts.
    pub focus_ms: f32,
}

impl Default for Animation {
    fn default() -> Self {
        Animation { hover_in_ms: 120.0, hover_out_ms: 240.0, press_in_ms: 50.0, press_out_ms: 200.0, focus_ms: 200.0 }
    }
}

pub fn default_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("about-this-pc/config.toml")
}

pub fn load(path: &Path) -> Result<Config, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Recursively lays `patch`'s keys over `base`.
fn overlay(base: &mut toml::Table, patch: &toml::Table) {
    for (k, v) in patch {
        match (base.get_mut(k), v) {
            (Some(toml::Value::Table(b)), toml::Value::Table(p)) => overlay(b, p),
            _ => {
                base.insert(k.clone(), v.clone());
            }
        }
    }
}

/// Parses a config. Each appearance scheme is laid over its own defaults:
/// serde's field defaults would fill a partial `[appearance.light]` from
/// one shared default and turn it dark.
pub fn parse(text: &str) -> Result<Config, String> {
    let mut table: toml::Table = text.parse().map_err(|e: toml::de::Error| e.to_string())?;
    let mut patches: [Option<toml::Table>; 2] = [None, None];
    if let Some(toml::Value::Table(app)) = table.get_mut("appearance") {
        for (i, key) in ["dark", "light"].into_iter().enumerate() {
            if let Some(toml::Value::Table(t)) = app.remove(key) {
                patches[i] = Some(t);
            }
        }
    }
    let mut cfg: Config = toml::Value::Table(table).try_into().map_err(|e: toml::de::Error| e.to_string())?;
    let order = cfg.traffic_lights.order;
    if order[0] == order[1] || order[1] == order[2] || order[0] == order[2] {
        return Err("traffic_lights.order: name close, minimize and zoom once each".into());
    }
    for (i, base) in [Scheme::dark(), Scheme::light()].into_iter().enumerate() {
        let Some(patch) = &patches[i] else { continue };
        let toml::Value::Table(mut t) = toml::Value::try_from(&base).map_err(|e| e.to_string())? else { continue };
        overlay(&mut t, patch);
        let scheme: Scheme = toml::Value::Table(t).try_into().map_err(|e: toml::de::Error| format!("appearance: {e}"))?;
        if i == 0 {
            cfg.appearance.dark = scheme;
        } else {
            cfg.appearance.light = scheme;
        }
    }
    Ok(cfg)
}

/// "#rrggbb" or "#rgb" to linear-free 0..1 sRGB components.
pub fn parse_color(s: &str) -> Option<[f32; 3]> {
    let h = s.trim().trim_start_matches('#');
    let v = |i: usize, n: usize| u8::from_str_radix(&h[i..i + n], 16).ok();
    let (r, g, b) = match h.len() {
        6 | 8 => (v(0, 2)?, v(2, 2)?, v(4, 2)?),
        3 => (v(0, 1)? * 17, v(1, 1)? * 17, v(2, 1)? * 17),
        _ => return None,
    };
    Some([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses() {
        let text = include_str!("../config.example.toml");
        let cfg = parse(text).expect("config.example.toml");
        assert_eq!(cfg.window.width, 280.0);
        // An empty [appearance.light] keeps the light defaults.
        assert!(cfg.appearance.light.label.dark > 0.0);
        let cfg = parse("[appearance.light]\ntitle = { dark = 0.9 }\n[appearance.dark]\nfill_opacity = 0.5\n").unwrap();
        assert_eq!(cfg.appearance.light.title.dark, 0.9);
        assert_eq!(cfg.appearance.light.label.dark, Scheme::light().label.dark);
        assert_eq!(cfg.appearance.dark.fill_opacity, 0.5);
    }

    #[test]
    fn light_order() {
        let cfg = parse("[traffic_lights]\norder = [\"close\", \"maximize\", \"minimise\"]\n").unwrap();
        assert_eq!(cfg.traffic_lights.order, [LightKind::Close, LightKind::Zoom, LightKind::Minimize]);
        assert!(parse("[traffic_lights]\norder = [\"close\", \"close\", \"zoom\"]\n").is_err());
        assert!(parse("[traffic_lights]\norder = [\"close\", \"zoom\"]\n").is_err());
    }

    #[test]
    fn colours() {
        assert_eq!(parse_color("#ff0000"), Some([1.0, 0.0, 0.0]));
        assert_eq!(parse_color("fff"), Some([1.0, 1.0, 1.0]));
        assert_eq!(parse_color("nope"), None);
    }
}
