//! The window: an xdg toplevel drawn client-side, in place, into wl_shm
//! buffers at the exact fractional scale (wp_fractional_scale +
//! wp_viewport); its card blurred by the compositor (ext_background_effect,
//! else org_kde_kwin_blur); its shadow in a transparent margin outside the
//! window geometry, so KWin places, snaps and stacks the card itself.
//!
//! Memory: the window keeps no copy of its pixels. Each buffer is its own
//! memfd, painted directly. KWin holds the attached buffer until the next
//! one replaces it, so a change needs a second buffer; once nothing has
//! moved for a moment the spare is destroyed and the window rests on one.
//! Hover and press fade on frame callbacks and repaint only the widget they
//! touch; nothing runs while the window sits still.

use std::os::fd::{AsFd, FromRawFd};
use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use memmap2::MmapMut;
use smithay_client_toolkit::activation::{ActivationHandler, ActivationState, RequestData};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState, Region};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::generic::Generic;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::pointer::cursor_shape::CursorShapeManager;
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::xdg::window::{Window, WindowConfigure, WindowDecorations, WindowHandler};
use smithay_client_toolkit::shell::xdg::{XdgShell, XdgSurface};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_activation, delegate_compositor, delegate_output, delegate_pointer, delegate_registry, delegate_seat, delegate_shm,
    delegate_xdg_shell, delegate_xdg_window, registry_handlers,
};
use wayland_client::globals::{GlobalList, registry_queue_init};
use wayland_client::protocol::{wl_buffer, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_shm_pool, wl_surface};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::ext::background_effect::v1::client::{ext_background_effect_manager_v1, ext_background_effect_surface_v1};
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1};
use wayland_protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1, wp_fractional_scale_v1};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols_plasma::blur::client::{org_kde_kwin_blur, org_kde_kwin_blur_manager};

use crate::bbdx::{self, Bbdx};
use crate::config::Animation;
use crate::paint::Frame;
use crate::scene::{Anims, Hit, Scene};

pub const APP_ID: &str = "about-this-pc";
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const KEY_ESC: u32 = 1;
const KEY_Q: u32 = 16;
const KEY_W: u32 = 17;
/// Control in every xkb keymap's modifier order (Shift, Lock, Control, ...).
const CTRL_MASK: u32 = 1 << 2;
/// A spare buffer is destroyed once nothing has changed for this long.
const SPARE_TTL: Duration = Duration::from_millis(1500);

/// One wl_buffer on its own memfd, so destroying it frees its memory.
struct Buf {
    id: u32,
    buffer: wl_buffer::WlBuffer,
    map: MmapMut,
    w: usize,
    h: usize,
    /// The compositor may be reading it.
    busy: bool,
    /// Which content version it holds (0: nothing yet).
    version: u64,
}

/// A value fading towards its target, linearly in time.
#[derive(Clone, Copy, Default)]
struct Fader {
    v: f32,
    target: f32,
}

impl Fader {
    fn step(&mut self, dt: f32, in_ms: f32, out_ms: f32) -> bool {
        if self.v == self.target {
            return false;
        }
        let rate = if self.target > self.v { dt / in_ms.max(1.0) } else { -dt / out_ms.max(1.0) };
        self.v = if rate > 0.0 { (self.v + rate).min(self.target) } else { (self.v + rate).max(self.target) };
        true
    }
    fn settled(&self) -> bool {
        self.v == self.target
    }
}

#[derive(Default)]
struct Faders {
    close: (Fader, Fader),
    minimize: (Fader, Fader),
    glyphs: Fader,
    button: (Fader, Fader),
    link: (Fader, Fader),
}

impl Faders {
    /// Advances every fade by `dt` ms; the widgets that changed.
    fn step(&mut self, dt: f32, a: &Animation) -> Vec<Hit> {
        let mut changed = Vec::new();
        let hp = |p: &mut (Fader, Fader)| p.0.step(dt, a.hover_in_ms, a.hover_out_ms) | p.1.step(dt, a.press_in_ms, a.press_out_ms);
        if hp(&mut self.close) | hp(&mut self.minimize) | self.glyphs.step(dt, a.hover_in_ms, a.hover_out_ms) {
            changed.push(Hit::Close);
        }
        if hp(&mut self.button) {
            changed.push(Hit::Button);
        }
        if hp(&mut self.link) {
            changed.push(Hit::Link);
        }
        changed
    }
    fn settled(&self) -> bool {
        [self.close, self.minimize, self.button, self.link].iter().all(|p| p.0.settled() && p.1.settled()) && self.glyphs.settled()
    }
    fn values(&self) -> Anims {
        Anims {
            close: (self.close.0.v, self.close.1.v),
            minimize: (self.minimize.0.v, self.minimize.1.v),
            glyphs: self.glyphs.v,
            button: (self.button.0.v, self.button.1.v),
            link: (self.link.0.v, self.link.1.v),
        }
    }
}

/// A look change crossfading (appearance, focus): the old pixels and the
/// new, over `ms`.
struct Fade {
    from: Vec<u8>,
    to: Vec<u8>,
    start: Instant,
    ms: f32,
}

struct App {
    registry: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    _xdg: XdgShell,
    activation: Option<ActivationState>,
    cursor_shapes: Option<CursorShapeManager>,
    bg_effect: Option<ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1>,
    bg_effect_blur: bool,
    kde_blur: Option<org_kde_kwin_blur_manager::OrgKdeKwinBlurManager>,

    window: Window,
    viewport: Option<wp_viewport::WpViewport>,
    _fractional: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    blur_ext: Option<ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1>,
    blur_kde: Option<org_kde_kwin_blur::OrgKdeKwinBlur>,

    bufs: Vec<Buf>,
    next_id: u32,
    attached: Option<u32>,
    version: u64,
    format: wl_shm::Format,
    spare_timer: Option<RegistrationToken>,

    scene: Scene,
    scale120: u32,
    integer_scale: i32,
    has_fractional: bool,
    configured: bool,
    exit: bool,

    active: bool,
    /// The window has been active at least once.
    focused_once: bool,
    hover: Hit,
    pressed: Hit,
    lights_hover: bool,
    faders: Faders,
    last_tick: Instant,
    light: bool,
    fade: Option<Fade>,
    /// The base under each widget, to restore before redrawing it.
    patches: Vec<(Hit, [usize; 4], Vec<u8>)>,
    base_key: Option<(u32, i32, bool, bool)>,
    dirty: Vec<Hit>,
    frame_pending: bool,

    seat: Option<wl_seat::WlSeat>,
    pointer: Option<wl_pointer::WlPointer>,
    cursor: Option<WpCursorShapeDeviceV1>,
    cursor_shape: Option<Shape>,
    enter_serial: u32,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    mods: u32,
    pending_launch: Option<String>,
    bbdx: Option<Bbdx>,
    qh: QueueHandle<App>,
    handle: LoopHandle<'static, App>,
    traced: bool,
}

pub fn run(scene: Scene, listener: Option<UnixListener>) {
    let conn = match Connection::connect_to_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("about-this-pc: no Wayland display ({e})");
            std::process::exit(1);
        }
    };
    let (globals, queue) = registry_queue_init::<App>(&conn).expect("registry");
    let qh = queue.handle();
    let mut event_loop: EventLoop<'static, App> = EventLoop::try_new().expect("event loop");
    WaylandSource::new(conn.clone(), queue).insert(event_loop.handle()).expect("wayland source");

    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor");
    let xdg = XdgShell::bind(&globals, &qh).expect("xdg_wm_base");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");
    let activation = ActivationState::bind(&globals, &qh).ok();
    let cursor_shapes = CursorShapeManager::bind(&globals, &qh).ok();
    let viewporter: Option<wp_viewporter::WpViewporter> = bind(&globals, &qh, 1);
    let fractional_mgr: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1> = bind(&globals, &qh, 1);
    let bg_effect: Option<ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1> = bind(&globals, &qh, 1);
    let kde_blur: Option<org_kde_kwin_blur_manager::OrgKdeKwinBlurManager> = bind(&globals, &qh, 1);

    let surface = compositor.create_surface(&qh);
    let window = xdg.create_window(surface, WindowDecorations::RequestClient, &qh);
    window.set_title(scene.cfg.window.title.clone());
    window.set_app_id(APP_ID);
    let size = (scene.card_w as u32, scene.card_h as u32);
    window.set_min_size(Some(size));
    window.set_max_size(Some(size));
    let m = scene.margin as i32;
    window.xdg_surface().set_window_geometry(m, m, size.0 as i32, size.1 as i32);

    let viewport = viewporter.as_ref().map(|v| v.get_viewport(window.wl_surface(), &qh, ()));
    let fractional = match (&fractional_mgr, &viewport) {
        (Some(f), Some(_)) => Some(f.get_fractional_scale(window.wl_surface(), &qh, ())),
        _ => None,
    };
    // Input only over the card: clicks in the shadow reach what is behind.
    if let Ok(region) = Region::new(&compositor) {
        region.add(m, m, size.0 as i32, size.1 as i32);
        window.wl_surface().set_input_region(Some(region.wl_region()));
    }
    window.commit();

    let trace = std::env::var_os("ABOUT_THIS_PC_TRACE").is_some();
    let since = || crate::START.get().map_or(0.0, |s| s.elapsed().as_secs_f32() * 1e3);
    if trace {
        eprintln!("window requested {:.1} ms", since());
    }
    // Better Blur DX on the loop's own D-Bus socket.
    let mode = scene.cfg.appearance.mode.clone();
    let bbdx = Bbdx::connect(bbdx::Request {
        app_id: APP_ID.into(),
        shape: scene.cfg.glass.blur_shape.clone(),
        fill_opacity: scene.cfg.appearance.dark.fill_opacity as f64,
        probe: (mode == "auto").then(|| scene.probe_strip()),
    });
    if trace {
        eprintln!("bus connected {:.1} ms", since());
    }
    if let Some(b) = &bbdx
        && let Ok(fd) = b.bus.as_fd().try_clone_to_owned()
    {
        event_loop
            .handle()
            .insert_source(Generic::new(fd, Interest::READ, Mode::Level), |_, _, app: &mut App| {
                let Some(b) = app.bbdx.as_mut() else { return Ok(PostAction::Remove) };
                match b.bus.read() {
                    Ok(msgs) => {
                        for ev in b.handle(msgs) {
                            app.bbdx_event(ev);
                        }
                        Ok(PostAction::Continue)
                    }
                    Err(_) => {
                        app.bbdx = None;
                        Ok(PostAction::Remove)
                    }
                }
            })
            .expect("bus source");
    }

    if let Some(l) = listener {
        event_loop
            .handle()
            .insert_source(Generic::new(l, Interest::READ, Mode::Level), |_, l, app: &mut App| {
                while let Ok((stream, _)) = l.accept() {
                    let token = crate::read_activation(stream).unwrap_or_default();
                    app.raise(token);
                }
                Ok(PostAction::Continue)
            })
            .expect("instance socket");
    }

    let light = match mode.as_str() {
        "light" => true,
        "dark" => false,
        _ => initial_light(&scene),
    };
    let format = if shm.formats().contains(&wl_shm::Format::Abgr8888) { wl_shm::Format::Abgr8888 } else { wl_shm::Format::Argb8888 };

    let mut app = App {
        registry: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor,
        shm,
        _xdg: xdg,
        activation,
        cursor_shapes,
        bg_effect,
        bg_effect_blur: false,
        kde_blur,
        window,
        viewport,
        _fractional: fractional,
        blur_ext: None,
        blur_kde: None,
        bufs: Vec::new(),
        next_id: 1,
        attached: None,
        version: 0,
        format,
        spare_timer: None,
        scene,
        scale120: 120,
        integer_scale: 1,
        has_fractional: false,
        configured: false,
        exit: false,
        active: true,
        focused_once: false,
        hover: Hit::None,
        pressed: Hit::None,
        lights_hover: false,
        faders: Faders::default(),
        last_tick: Instant::now(),
        light,
        fade: None,
        patches: Vec::new(),
        base_key: None,
        dirty: Vec::new(),
        frame_pending: false,
        seat: None,
        pointer: None,
        cursor: None,
        cursor_shape: None,
        enter_serial: 0,
        keyboard: None,
        mods: 0,
        pending_launch: None,
        bbdx,
        qh: qh.clone(),
        handle: event_loop.handle(),
        traced: false,
    };
    // A startup token from the launcher (krunner, the menu) gives focus.
    if let (Some(a), Ok(token)) = (&app.activation, std::env::var("XDG_ACTIVATION_TOKEN")) {
        a.activate::<App>(app.window.wl_surface(), token);
        unsafe { std::env::remove_var("XDG_ACTIVATION_TOKEN") };
    }

    while !app.exit {
        if event_loop.dispatch(None, &mut app).is_err() {
            break;
        }
    }
    if let Some(b) = app.bbdx.as_mut() {
        b.clear_probe();
    }
}

fn bind<I, D>(globals: &GlobalList, qh: &QueueHandle<D>, version: u32) -> Option<I>
where
    I: Proxy + 'static,
    D: Dispatch<I, ()> + 'static,
{
    globals.bind::<I, D, ()>(qh, 1..=version, ()).ok()
}

/// Before the first backdrop reading: guess from the wallpaper's brightness.
fn initial_light(scene: &Scene) -> bool {
    let Some(dir) = crate::text::cache_dir() else { return false };
    // Any cached wallpaper thumbnail will do for a brightness guess.
    let Some(png) = std::fs::read_dir(&dir).ok().and_then(|d| {
        d.flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("screen-")) && p.extension().is_some_and(|e| e == "png"))
    }) else {
        return false;
    };
    let Some(img) = crate::paint::art::decode_raster(&png) else { return false };
    let n = (img.w * img.h).max(1) as f32;
    let luma: f32 = img.px.chunks_exact(4).map(|p| (0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32) / 255.0).sum::<f32>() / n;
    luma >= scene.cfg.appearance.light_from
}

fn memfd(len: usize) -> Option<std::fs::File> {
    let fd = unsafe { libc::memfd_create(c"about-this-pc".as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) };
    if fd < 0 {
        return None;
    }
    let file = unsafe { std::fs::File::from_raw_fd(fd) };
    file.set_len(len as u64).ok()?;
    Some(file)
}

impl App {
    fn scale(&self) -> f32 {
        if self.has_fractional { self.scale120 as f32 / 120.0 } else { self.integer_scale as f32 }
    }

    fn scheme(&self) -> crate::config::Scheme {
        crate::scheme_for(&self.scene.cfg, self.light).clone()
    }

    fn bbdx_event(&mut self, ev: bbdx::Event) {
        match ev {
            bbdx::Event::Backdrop(luma) => self.backdrop(luma as f32),
            bbdx::Event::Retry(after) => {
                let _ = self.handle.insert_source(Timer::from_duration(after), |_, _, app: &mut App| {
                    if let Some(b) = app.bbdx.as_mut() {
                        b.start();
                    }
                    TimeoutAction::Drop
                });
            }
        }
    }

    fn backdrop(&mut self, luma: f32) {
        if std::env::var_os("ABOUT_THIS_PC_TRACE").is_some() {
            eprintln!("backdrop luma {luma:.3}");
        }
        let a = &self.scene.cfg.appearance;
        let want = if self.light { luma >= a.dark_below } else { luma >= a.light_from };
        if want == self.light {
            return;
        }
        let ms = a.fade_ms as f32;
        self.crossfade(ms, |app| app.light = want);
    }

    /// Applies `change` to the look and crossfades to it over `ms` from
    /// what the compositor shows now (mid-fade, that is the mix on
    /// screen); a cut when `ms` is 0 or nothing is shown yet.
    fn crossfade(&mut self, ms: f32, change: impl FnOnce(&mut App)) {
        let from = self.attached.and_then(|id| self.bufs.iter().find(|b| b.id == id)).map(|b| b.map.to_vec());
        change(self);
        self.base_key = None;
        self.fade = None;
        if let Some(from) = from
            && ms > 0.0
        {
            let (w, h) = self.scene.device_size(self.scale());
            if from.len() == w * h * 4 {
                let mut to = vec![0u8; w * h * 4];
                self.paint_full(&mut to, w, h);
                self.fade = Some(Fade { from, to, start: Instant::now(), ms });
            }
        }
        self.render();
    }

    fn raise(&mut self, token: String) {
        let Some(a) = &self.activation else { return };
        if !token.is_empty() {
            a.activate::<App>(self.window.wl_surface(), token);
        } else {
            // No token from the launcher: ask for one (KWin may still
            // decline focus without a recent input serial).
            a.request_token(&self.qh, RequestData { app_id: Some(APP_ID.into()), seat_and_serial: None, surface: Some(self.window.wl_surface().clone()) });
        }
    }

    /// The whole window into `px` (base and widgets) and the patches under
    /// the widgets.
    fn paint_full(&mut self, px: &mut [u8], w: usize, h: usize) {
        let scale = self.scale();
        let scheme = self.scheme();
        let bgr = self.format == wl_shm::Format::Argb8888;
        let mut frame = Frame::new(w, h, px, bgr);
        self.scene.base(&mut frame, scale, &scheme, self.active);
        self.patches = self.scene.widget_rects(scale).into_iter().map(|(hit, r)| (hit, r, frame.read_rect(r))).collect();
        let anims = self.faders.values();
        self.scene.widgets(&mut frame, scale, &scheme, self.active, &anims, &[]);
        self.base_key = Some((self.scale120, self.integer_scale, self.light, self.active));
        self.dirty.clear();
    }

    /// A buffer of the current size the compositor is not using, made if
    /// needed (at most two exist).
    fn free_buffer(&mut self, w: usize, h: usize) -> Option<usize> {
        // Buffers of another size go as soon as they are free.
        let attached = self.attached;
        self.bufs.retain(|b| {
            let keep = (b.w == w && b.h == h) || b.busy || Some(b.id) == attached;
            if !keep {
                b.buffer.destroy();
            }
            keep
        });
        if let Some(i) = self.bufs.iter().position(|b| b.w == w && b.h == h && !b.busy && Some(b.id) != attached) {
            return Some(i);
        }
        if self.bufs.len() >= 2 {
            return None;
        }
        let len = w * h * 4;
        let file = memfd(len)?;
        let map = unsafe { MmapMut::map_mut(&file) }.ok()?;
        let pool = self.shm.wl_shm().create_pool(file.as_fd(), len as i32, &self.qh, ());
        let id = self.next_id;
        self.next_id += 1;
        let buffer = pool.create_buffer(0, w as i32, h as i32, (w * 4) as i32, self.format, &self.qh, id);
        pool.destroy();
        self.bufs.push(Buf { id, buffer, map, w, h, busy: false, version: 0 });
        Some(self.bufs.len() - 1)
    }

    /// Paints what changed into a free buffer and presents it.
    fn render(&mut self) {
        if !self.configured {
            return;
        }
        let scale = self.scale();
        let (w, h) = self.scene.device_size(scale);
        let key = Some((self.scale120, self.integer_scale, self.light, self.active));
        let Some(t) = self.free_buffer(w, h) else {
            // Both buffers held: try again when the compositor is ready.
            self.request_frame();
            self.window.wl_surface().commit();
            return;
        };
        let mut damage: Vec<[usize; 4]> = Vec::new();
        let attached_id = self.attached;
        // Paint into the target buffer's map, reading the attached one.
        let (target, others): (&mut Buf, Vec<&Buf>) = {
            let (left, right) = self.bufs.split_at_mut(t);
            let (mid, rest) = right.split_first_mut().expect("target");
            (mid, left.iter().chain(rest.iter()).map(|b| &*b).collect())
        };
        let shown = others.iter().find(|b| Some(b.id) == attached_id).map(|b| &b.map[..]);
        let stale = target.version != self.version;
        let map = &mut target.map[..];
        if let Some(fade) = &mut self.fade {
            // Widgets that moved meanwhile (a hover) are repainted into the
            // new look, so they keep animating under the fade.
            let which = std::mem::take(&mut self.dirty);
            if !which.is_empty() {
                let bgr = self.format == wl_shm::Format::Argb8888;
                let mut frame = Frame::new(w, h, &mut fade.to, bgr);
                for (hit, r, px) in &self.patches {
                    if which.contains(hit) {
                        frame.write_rect(*r, px);
                    }
                }
                let scheme = crate::scheme_for(&self.scene.cfg, self.light).clone();
                self.scene.widgets(&mut frame, scale, &scheme, self.active, &self.faders.values(), &which);
            }
            let p = (fade.start.elapsed().as_secs_f32() * 1000.0 / fade.ms.max(1.0)).min(1.0);
            if std::env::var_os("ABOUT_THIS_PC_TRACE").is_some() {
                eprintln!("fade {p:.2} (active {}, light {})", self.active, self.light);
            }
            if p < 1.0 {
                crate::paint::mix(&fade.from, &fade.to, p * p * (3.0 - 2.0 * p), map);
            } else {
                map.copy_from_slice(&fade.to);
            }
            if p >= 1.0 {
                self.fade = None;
                self.base_key = key;
            }
            damage.push([0, 0, w, h]);
        } else if self.base_key != key || shown.is_none() {
            // paint_full needs &mut self: work on a detached slice.
            let ptr = map.as_mut_ptr();
            let len = map.len();
            drop(others);
            // SAFETY: the buffer's map outlives this call and nothing else
            // touches it while paint_full runs (it reads only the scene).
            let px = unsafe { std::slice::from_raw_parts_mut(ptr, len) };
            self.paint_full(px, w, h);
            damage.push([0, 0, w, h]);
        } else {
            // Bring the buffer up to what the compositor shows, then repaint
            // the widgets that changed over their patches.
            if stale && let Some(src) = shown {
                map.copy_from_slice(src);
            }
            let which = std::mem::take(&mut self.dirty);
            let bgr = self.format == wl_shm::Format::Argb8888;
            let mut frame = Frame::new(w, h, map, bgr);
            for (hit, r, px) in &self.patches {
                if which.contains(hit) {
                    frame.write_rect(*r, px);
                    damage.push(*r);
                }
            }
            let scheme = crate::scheme_for(&self.scene.cfg, self.light).clone();
            let anims = self.faders.values();
            let active = self.active;
            self.scene.widgets(&mut frame, scale, &scheme, active, &anims, &which);
        }
        self.version += 1;
        let target = &mut self.bufs[t];
        target.version = self.version;
        target.busy = true;
        let surface = self.window.wl_surface().clone();
        surface.attach(Some(&target.buffer), 0, 0);
        self.attached = Some(target.id);
        for r in &damage {
            surface.damage_buffer(r[0] as i32, r[1] as i32, (r[2] - r[0]) as i32, (r[3] - r[1]) as i32);
        }
        let (lw, lh) = self.scene.surface_size();
        match &self.viewport {
            Some(vp) if self.has_fractional => {
                surface.set_buffer_scale(1);
                vp.set_destination(lw.round() as i32, lh.round() as i32);
            }
            _ => surface.set_buffer_scale(self.integer_scale),
        }
        if self.fade.is_some() || !self.faders.settled() {
            self.request_frame();
        }
        surface.commit();
        self.schedule_spare_drop();
        if !self.traced && std::env::var_os("ABOUT_THIS_PC_TRACE").is_some() {
            self.traced = true;
            let ms = crate::START.get().map_or(0.0, |s| s.elapsed().as_secs_f32() * 1e3);
            eprintln!("first frame committed {ms:.1} ms after start ({w}x{h} px, scale {scale})");
        }
    }

    fn request_frame(&mut self) {
        if !self.frame_pending {
            self.frame_pending = true;
            self.window.wl_surface().frame(&self.qh, self.window.wl_surface().clone());
        }
    }

    /// Once nothing has changed for SPARE_TTL, destroy every buffer but the
    /// one on screen.
    fn schedule_spare_drop(&mut self) {
        if let Some(t) = self.spare_timer.take() {
            self.handle.remove(t);
        }
        self.spare_timer = self
            .handle
            .insert_source(Timer::from_duration(SPARE_TTL), |_, _, app: &mut App| {
                app.spare_timer = None;
                if app.fade.is_none() && app.faders.settled() {
                    let attached = app.attached;
                    app.bufs.retain(|b| {
                        let keep = Some(b.id) == attached || b.busy;
                        if !keep {
                            b.buffer.destroy();
                        }
                        keep
                    });
                    crate::paint::art::trim_heap();
                }
                TimeoutAction::Drop
            })
            .ok();
    }

    fn apply_blur(&mut self) {
        let Ok(region) = Region::new(&self.compositor) else { return };
        for (x, y, w, h) in self.scene.blur_rects() {
            region.add(x, y, w, h);
        }
        let surface = self.window.wl_surface().clone();
        if let (Some(m), true) = (&self.bg_effect, self.bg_effect_blur) {
            let b = self.blur_ext.get_or_insert_with(|| m.get_background_effect(&surface, &self.qh, ()));
            b.set_blur_region(Some(region.wl_region()));
        } else if let Some(m) = &self.kde_blur {
            let b = self.blur_kde.get_or_insert_with(|| m.create(&surface, &self.qh, ()));
            b.set_region(Some(region.wl_region()));
            b.commit();
        }
    }

    fn set_cursor(&mut self, shape: Shape) {
        if self.cursor_shape == Some(shape) {
            return;
        }
        if let Some(c) = &self.cursor {
            c.set_shape(self.enter_serial, shape);
            self.cursor_shape = Some(shape);
        }
    }

    fn launch(&mut self, cmd: String, serial: u32) {
        match (&self.activation, &self.seat) {
            (Some(a), Some(seat)) => {
                self.pending_launch = Some(cmd);
                a.request_token(
                    &self.qh,
                    RequestData { app_id: None, seat_and_serial: Some((seat.clone(), serial)), surface: Some(self.window.wl_surface().clone()) },
                );
            }
            _ => spawn(&cmd, None),
        }
        if self.scene.cfg.button.close_after {
            self.exit = true;
        }
    }

    /// Points every fade at where the pointer state says it should end,
    /// and starts the animation if anything has to move.
    fn retarget(&mut self) {
        let on = |b: bool| if b { 1.0 } else { 0.0 };
        let (h, p) = (self.hover, self.pressed);
        let glyphs = self.lights_hover && self.active;
        let f = &mut self.faders;
        f.close.0.target = on(h == Hit::Close);
        f.close.1.target = on(p == Hit::Close && h == Hit::Close);
        f.minimize.0.target = on(h == Hit::Minimize);
        f.minimize.1.target = on(p == Hit::Minimize && h == Hit::Minimize);
        f.glyphs.target = on(glyphs);
        f.button.0.target = on(h == Hit::Button);
        f.button.1.target = on(p == Hit::Button && h == Hit::Button);
        f.link.0.target = on(h == Hit::Link);
        f.link.1.target = on(p == Hit::Link && h == Hit::Link);
        if !self.faders.settled() && !self.frame_pending {
            // Start now: the first step is a frame's worth.
            self.last_tick = Instant::now() - Duration::from_millis(8);
            self.tick();
        }
    }

    /// Advances the fades to now and repaints what moved.
    fn tick(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32() * 1000.0;
        self.last_tick = now;
        let changed = self.faders.step(dt.min(50.0), &self.scene.cfg.animation);
        if !changed.is_empty() && std::env::var_os("ABOUT_THIS_PC_TRACE").is_some() {
            let a = self.faders.values();
            eprintln!("anim +{dt:.1} ms close {:.2}/{:.2} glyphs {:.2} button {:.2}/{:.2} link {:.2}", a.close.0, a.close.1, a.glyphs, a.button.0, a.button.1, a.link.0);
        }
        for c in changed {
            if !self.dirty.contains(&c) {
                self.dirty.push(c);
            }
        }
        if !self.dirty.is_empty() || self.fade.is_some() {
            self.render();
        }
    }

    fn pointer_at(&mut self, x: f64, y: f64) {
        let (x, y) = (x as f32, y as f32);
        self.hover = self.scene.hit(x, y);
        self.lights_hover = self.scene.over_lights(x, y);
        self.retarget();
        self.set_cursor(if self.hover == Hit::Link { Shape::Pointer } else { Shape::Default });
    }
}

fn spawn(cmd: &str, token: Option<&str>) {
    let mut c = Command::new("sh");
    c.args(["-c", cmd]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(t) = token {
        c.env("XDG_ACTIVATION_TOKEN", t);
    }
    match c.spawn() {
        // Reap it, so a long-lived window leaves no zombie behind.
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(e) => eprintln!("about-this-pc: {cmd}: {e}"),
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, factor: i32) {
        if !self.has_fractional && factor != self.integer_scale {
            self.integer_scale = factor.max(1);
            self.render();
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_pending = false;
        self.tick();
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, configure: WindowConfigure, _: u32) {
        if !self.configured {
            self.configured = true;
            self.apply_blur();
            if std::env::var_os("ABOUT_THIS_PC_TRACE").is_some() {
                eprintln!("first configure {:.1} ms", crate::START.get().map_or(0.0, |s| s.elapsed().as_secs_f32() * 1e3));
            }
        }
        let active = configure.is_activated();
        if active != self.active {
            // The shadow and the traffic lights crossfade between focused
            // and unfocused. KWin maps the window inactive and activates it
            // a few ms later: until it has had focus once, cut, or every
            // launch would fade in from the inactive look.
            let ms = if self.focused_once { self.scene.cfg.animation.focus_ms } else { 0.0 };
            self.focused_once |= active;
            self.crossfade(ms, |app| {
                app.active = active;
                if !active {
                    app.hover = Hit::None;
                    app.lights_hover = false;
                    app.faders = Faders::default();
                }
            });
            return;
        }
        // The card is a fixed size; a configure only needs answering.
        if self.base_key == Some((self.scale120, self.integer_scale, self.light, self.active)) {
            self.window.commit();
        } else {
            self.render();
        }
    }
}

impl ActivationHandler for App {
    type RequestData = RequestData;

    fn new_token(&mut self, token: String, data: &RequestData) {
        if data.seat_and_serial.is_none() {
            // Our own raise request.
            if let Some(a) = &self.activation {
                a.activate::<App>(self.window.wl_surface(), token);
            }
            return;
        }
        if let Some(cmd) = self.pending_launch.take() {
            spawn(&cmd, Some(&token));
        }
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.seat.get_or_insert(seat);
    }
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        self.seat.get_or_insert(seat.clone());
        if cap == Capability::Pointer
            && self.pointer.is_none()
            && let Ok(p) = self.seat_state.get_pointer(qh, &seat)
        {
            self.cursor = self.cursor_shapes.as_ref().map(|m| m.get_shape_device(&p, qh));
            self.pointer = Some(p);
        }
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = Some(seat.get_keyboard(qh, ()));
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer
            && let Some(p) = self.pointer.take()
        {
            if let Some(c) = self.cursor.take() {
                c.destroy();
            }
            p.release();
        }
        if cap == Capability::Keyboard
            && let Some(k) = self.keyboard.take()
        {
            k.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for ev in events {
            if &ev.surface != self.window.wl_surface() {
                continue;
            }
            match ev.kind {
                PointerEventKind::Enter { serial } => {
                    self.enter_serial = serial;
                    self.cursor_shape = None;
                    self.set_cursor(Shape::Default);
                    self.pointer_at(ev.position.0, ev.position.1);
                }
                PointerEventKind::Leave { .. } => {
                    self.hover = Hit::None;
                    self.lights_hover = false;
                    self.retarget();
                }
                PointerEventKind::Motion { .. } => self.pointer_at(ev.position.0, ev.position.1),
                PointerEventKind::Press { button, serial, .. } => {
                    let hit = self.scene.hit(ev.position.0 as f32, ev.position.1 as f32);
                    if button == BTN_RIGHT && hit == Hit::Background {
                        if let Some(seat) = &self.seat {
                            let m = self.scene.margin as f64;
                            self.window.show_window_menu(seat, serial, ((ev.position.0 - m) as i32, (ev.position.1 - m) as i32));
                        }
                        continue;
                    }
                    if button != BTN_LEFT {
                        continue;
                    }
                    match hit {
                        Hit::Background | Hit::None => {
                            if self.scene.cfg.window.drag_anywhere
                                && let Some(seat) = &self.seat
                            {
                                self.window.move_(seat, serial);
                            }
                        }
                        Hit::Zoom => {}
                        Hit::Minimize if !self.scene.cfg.traffic_lights.minimize_enabled => {}
                        h => {
                            self.pressed = h;
                            self.retarget();
                        }
                    }
                }
                PointerEventKind::Release { button, serial, .. } => {
                    if button != BTN_LEFT {
                        continue;
                    }
                    let pressed = std::mem::take(&mut self.pressed);
                    let hit = self.scene.hit(ev.position.0 as f32, ev.position.1 as f32);
                    self.retarget();
                    if pressed == Hit::None || pressed != hit {
                        continue;
                    }
                    match hit {
                        Hit::Close => self.exit = true,
                        Hit::Minimize => self.window.set_minimized(),
                        Hit::Button => {
                            if let Some(cmd) = self.scene.button_command.clone() {
                                self.launch(cmd, serial);
                            }
                        }
                        Hit::Link => {
                            if let Some(cmd) = self.scene.link_command.clone() {
                                self.launch(cmd, serial);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for App {
    fn event(app: &mut App, _: &wl_keyboard::WlKeyboard, ev: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<App>) {
        match ev {
            // The keymap fd is dropped (closed) unread: only raw keys matter.
            wl_keyboard::Event::Keymap { .. } => {}
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => app.mods = mods_depressed,
            wl_keyboard::Event::Key { key, state: WEnum::Value(wl_keyboard::KeyState::Pressed), .. } => {
                let ctrl = app.mods & CTRL_MASK != 0;
                if (key == KEY_ESC && app.scene.cfg.window.close_on_escape) || (ctrl && (key == KEY_W || key == KEY_Q)) {
                    app.exit = true;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, u32> for App {
    fn event(app: &mut App, _: &wl_buffer::WlBuffer, ev: wl_buffer::Event, id: &u32, _: &Connection, _: &QueueHandle<App>) {
        if let wl_buffer::Event::Release = ev
            && let Some(b) = app.bufs.iter_mut().find(|b| b.id == *id)
        {
            b.busy = false;
        }
    }
}

impl Dispatch<ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1, ()> for App {
    fn event(
        app: &mut App,
        _: &ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1,
        ev: ext_background_effect_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        if let ext_background_effect_manager_v1::Event::Capabilities { flags } = ev {
            app.bg_effect_blur = match flags {
                WEnum::Value(f) => f.contains(ext_background_effect_manager_v1::Capability::Blur),
                WEnum::Unknown(v) => v & 1 != 0,
            };
        }
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, ()> for App {
    fn event(app: &mut App, _: &wp_fractional_scale_v1::WpFractionalScaleV1, ev: wp_fractional_scale_v1::Event, _: &(), _: &Connection, _: &QueueHandle<App>) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = ev {
            let changed = !app.has_fractional || scale != app.scale120;
            app.has_fractional = true;
            app.scale120 = scale.max(1);
            if changed {
                app.fade = None;
                app.render();
            }
        }
    }
}

macro_rules! ignore_events {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for App {
            fn event(_: &mut App, _: &$t, _: <$t as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<App>) {}
        }
    )*};
}
ignore_events!(
    wl_shm_pool::WlShmPool,
    wp_viewporter::WpViewporter,
    wp_viewport::WpViewport,
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
    org_kde_kwin_blur_manager::OrgKdeKwinBlurManager,
    org_kde_kwin_blur::OrgKdeKwinBlur
);

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_pointer!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);
delegate_activation!(App);
delegate_registry!(App);
