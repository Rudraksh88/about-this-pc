//! Better Blur DX (the user's KWin blur fork) over the session bus:
//!
//! - **Blur shape.** The window paints a black soft shadow round a
//!   translucent squircle. Published `alpha-keyed`, the effect blurs only
//!   what is not black shadow and takes its antialiased edge from the
//!   window's own alpha, so the blur follows the squircle exactly and never
//!   frosts the shadow. Without that capability, `alpha-threshold` at the
//!   fill's opacity; without the effect, KWin's plain region blur.
//! - **Backdrop probe.** The effect reads the blurred backdrop under a
//!   strip of the window whenever it re-blurs it and signals the luma on
//!   change; the window turns to its light appearance over light backdrops
//!   (docs/surfboard-integration.md, "Backdrop probes").
//!
//! Both live in the effect's memory: republished on `surfaceShapesReset`
//! (effect reload) and when org.kde.KWin changes owner. Everything runs on
//! the main loop's one D-Bus socket ([`crate::dbus`]): no threads.

use std::time::Duration;

use crate::dbus::{Bus, ERROR, METHOD_RETURN, Message, Reader, SIGNAL, Writer};

const SERVICE: &str = "org.kde.KWin";
const PATH: &str = "/org/kde/KWin/Effects/BetterBlurDX";
const INTERFACE: &str = "org.kde.KWin.Effects.BetterBlurDX";

#[derive(Clone)]
pub struct Request {
    pub app_id: String,
    /// "auto", "alpha-keyed", "alpha-threshold" or "none".
    pub shape: String,
    pub fill_opacity: f64,
    /// Surface-local logical strip (x, y, w, h); None: no probe.
    pub probe: Option<(f64, f64, f64, f64)>,
}

pub enum Event {
    /// Mean backdrop luma under the probe strip, 0..1.
    Backdrop(f64),
    /// Call [`Bbdx::start`] again after this long.
    Retry(Duration),
}

pub struct Bbdx {
    pub bus: Bus,
    req: Request,
    caps_call: Option<u32>,
    backoff: Duration,
    tries: u32,
}

impl Bbdx {
    pub fn connect(req: Request) -> Option<Bbdx> {
        let mut bus = Bus::session(Duration::from_millis(500)).map_err(|e| eprintln!("about-this-pc: session bus: {e}")).ok()?;
        let signals = format!("type='signal',interface='{INTERFACE}',path='{PATH}'");
        bus.add_match(&format!("{signals},member='surfaceShapesReset'")).ok()?;
        if req.probe.is_some() {
            bus.add_match(&format!("{signals},member='surfaceProbe',arg0='{}'", req.app_id)).ok()?;
        }
        bus.add_match(&format!(
            "type='signal',sender='org.freedesktop.DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{SERVICE}'"
        ))
        .ok()?;
        let mut b = Bbdx { bus, req, caps_call: None, backoff: Duration::from_millis(250), tries: 0 };
        b.start();
        Some(b)
    }

    /// Asks for the effect's capabilities; publishing follows the reply.
    pub fn start(&mut self) {
        self.caps_call = self.bus.call(SERVICE, PATH, INTERFACE, "capabilities", "", &[]).ok();
    }

    fn publish(&mut self, caps: &[String]) {
        let has = |t: &str| caps.iter().any(|c| c == t);
        let r = &self.req;
        let kind = match r.shape.as_str() {
            "alpha-keyed" | "auto" if has("alpha-keyed") => Some("alpha-keyed"),
            "alpha-threshold" | "auto" if has("alpha-threshold") => Some("alpha-threshold"),
            _ => None,
        };
        if let Some(kind) = kind {
            // alpha-threshold carries T in `radius`; alpha-keyed inherits.
            let radius = if kind == "alpha-threshold" { r.fill_opacity.clamp(0.01, 1.0) } else { -1.0 };
            let mut w = Writer::default();
            w.str(&r.app_id).str(kind).f64(radius).f64(0.0).f64(-1.0).f64(0.0);
            let _ = self.bus.call(SERVICE, PATH, INTERFACE, "setSurfaceShape", "ssdddd", &w.buf);
            if !has("alpha-mask-enabled") {
                eprintln!("about-this-pc: Better Blur DX's alpha mask is off; corners use the region blur");
            }
        }
        if let Some((x, y, wd, ht)) = r.probe
            && has("surface-probe")
        {
            let mut w = Writer::default();
            w.str(&r.app_id).f64(x).f64(y).f64(wd).f64(ht).i32(24);
            let _ = self.bus.call(SERVICE, PATH, INTERFACE, "setSurfaceProbe", "sddddi", &w.buf);
        }
    }

    pub fn handle(&mut self, msgs: Vec<Message>) -> Vec<Event> {
        let mut out = Vec::new();
        for m in msgs {
            match m.kind {
                METHOD_RETURN if m.reply_serial.is_some() && m.reply_serial == self.caps_call => {
                    self.caps_call = None;
                    self.backoff = Duration::from_millis(250);
                    self.tries = 0;
                    let caps = Reader::new(&m.body).strings().unwrap_or_default();
                    self.publish(&caps);
                }
                ERROR if m.reply_serial.is_some() && m.reply_serial == self.caps_call => {
                    // The effect is not there (yet): KWin starting, effect
                    // disabled. Retry with backoff for about ten seconds.
                    self.caps_call = None;
                    self.tries += 1;
                    if self.tries <= 8 {
                        out.push(Event::Retry(self.backoff));
                        self.backoff = (self.backoff * 2).min(Duration::from_secs(3));
                    }
                }
                SIGNAL if m.member == "surfaceProbe" => {
                    let mut r = Reader::new(&m.body);
                    if r.str().as_deref() == Some(self.req.app_id.as_str())
                        && let Some(luma) = r.doubles()
                    {
                        let on: Vec<f64> = luma.into_iter().filter(|v| v.is_finite() && *v >= 0.0).collect();
                        if !on.is_empty() {
                            out.push(Event::Backdrop(on.iter().sum::<f64>() / on.len() as f64));
                        }
                    }
                }
                SIGNAL if m.member == "surfaceShapesReset" => self.start(),
                SIGNAL if m.member == "NameOwnerChanged" => {
                    let mut r = Reader::new(&m.body);
                    let (_, _, new) = (r.str(), r.str(), r.str());
                    if new.is_some_and(|n| !n.is_empty()) {
                        // A new compositor registers the effect shortly after the name.
                        self.tries = 0;
                        out.push(Event::Retry(Duration::from_millis(500)));
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Stops the probe, so the effect stops reading for a class with no
    /// window. Sent, not waited for.
    pub fn clear_probe(&mut self) {
        if self.req.probe.is_some() {
            let mut w = Writer::default();
            w.str(&self.req.app_id);
            let _ = self.bus.call(SERVICE, PATH, INTERFACE, "clearSurfaceProbe", "s", &w.buf);
        }
    }
}
