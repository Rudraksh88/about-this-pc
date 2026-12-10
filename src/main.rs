//! About This PC: a port of macOS's "About This Mac" window for Plasma on
//! Wayland. One small Rust process, CPU-drawn into shared memory: no GPU
//! context, no toolkit.

mod app;
mod bbdx;
mod config;
mod dbus;
mod info;
mod paint;
mod scene;
mod text;

use std::io::{BufRead, Read};
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use config::{Config, Scheme};
use scene::{Anims, Scene};

const USAGE: &str = "usage: about-this-pc [--config FILE] [--info] [--no-single]
       about-this-pc --render OUT.png [--scale S] [--appearance dark|light]
                     [--backdrop IMAGE|#rrggbb] [--hover close|minimize|lights|button|link]
                     [--press close|minimize|button|link] [--inactive]
       about-this-pc --render-lights OUT.png [--scale S]   every light in every state";

pub static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

fn main() {
    START.get_or_init(Instant::now);
    // One malloc arena: the D-Bus threads would each get their own.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 1);
    }
    let mut args = std::env::args().skip(1);
    let mut config_path = config::default_path();
    let mut render: Option<String> = None;
    let mut scale = 1.5f32;
    let mut appearance = String::new();
    let mut backdrop = String::new();
    let mut hover = String::new();
    let mut press = String::new();
    let mut inactive = false;
    let mut render_lights: Option<String> = None;
    let mut show_info = false;
    let mut single = true;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--config" => config_path = args.next().map(Into::into).unwrap_or(config_path),
            "--render" => render = args.next(),
            "--render-lights" => render_lights = args.next(),
            "--scale" => scale = args.next().and_then(|s| s.parse().ok()).unwrap_or(scale),
            "--appearance" => appearance = args.next().unwrap_or_default(),
            "--backdrop" => backdrop = args.next().unwrap_or_default(),
            "--hover" => hover = args.next().unwrap_or_default(),
            "--press" => press = args.next().unwrap_or_default(),
            "--inactive" => inactive = true,
            "--info" => show_info = true,
            "--no-single" => single = false,
            "-h" | "--help" => {
                println!("{USAGE}");
                return;
            }
            "--version" => {
                println!("about-this-pc {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            other => {
                eprintln!("about-this-pc: unknown argument {other}\n{USAGE}");
                std::process::exit(2);
            }
        }
    }

    if let Some(out) = render_lights {
        let (px, w, h) = paint::lights::sheet(scale);
        if let Err(e) = paint::art::write_png(std::path::Path::new(&out), &px, w, h) {
            eprintln!("about-this-pc: {out}: {e}");
            std::process::exit(1);
        }
        return;
    }

    // A second launch hands its activation token to the first and leaves.
    let listener = if single && render.is_none() && !show_info {
        match single_instance() {
            Some(l) => Some(l),
            None => return,
        }
    } else {
        None
    };

    let cfg = match config::load(&config_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("about-this-pc: {e}; using defaults");
            Config::default()
        }
    };
    let mut values = info::gather();
    run_custom_commands(&cfg, &mut values);

    if show_info {
        for (k, v) in &values {
            println!("{k:16} {v}");
        }
        return;
    }

    let scene = Scene::new(cfg, &values);
    if std::env::var_os("ABOUT_THIS_PC_TRACE").is_some() {
        eprintln!("scene ready {:.1} ms", START.get().map_or(0.0, |s| s.elapsed().as_secs_f32() * 1e3));
    }
    drop(values);
    paint::art::trim_heap();

    if let Some(out) = render {
        let state = |s: &str, on: &str| if s == on || (on == "close" && s == "lights") { 1.0 } else { 0.0 };
        let mut a = Anims::default();
        for (on, slot) in [("close", &mut a.close), ("minimize", &mut a.minimize), ("button", &mut a.button), ("link", &mut a.link)] {
            *slot = (state(&hover, on), state(&press, on));
        }
        a.glyphs = if ["close", "minimize", "lights"].contains(&hover.as_str()) { 1.0 } else { 0.0 };
        headless(scene, &out, scale, &appearance, &backdrop, a, !inactive);
        return;
    }

    app::run(scene, listener);
}

/// Values for custom specs with a command: run them all at once, wait up
/// to a second, first line of stdout.
fn run_custom_commands(cfg: &Config, values: &mut info::Values) {
    let jobs: Vec<(String, String)> = cfg
        .specs
        .show
        .iter()
        .filter_map(|k| cfg.specs.custom.get(k).filter(|c| !c.command.is_empty()).map(|c| (k.clone(), c.command.clone())))
        .collect();
    if jobs.is_empty() {
        return;
    }
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut children: Vec<(String, std::process::Child)> = jobs
        .into_iter()
        .filter_map(|(k, cmd)| {
            Command::new("sh").args(["-c", &cmd]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok().map(|c| (k, c))
        })
        .collect();
    while !children.is_empty() {
        children.retain_mut(|(k, c)| match c.try_wait() {
            Ok(Some(_)) => {
                let mut out = String::new();
                if let Some(mut so) = c.stdout.take() {
                    let _ = so.read_to_string(&mut out);
                }
                if let Some(line) = out.lines().map(str::trim).find(|l| !l.is_empty()) {
                    values.insert(format!("custom.{k}"), line.to_owned());
                }
                false
            }
            Ok(None) if Instant::now() < deadline => true,
            _ => {
                let _ = c.kill();
                let _ = c.wait();
                eprintln!("about-this-pc: spec `{k}` command timed out");
                false
            }
        });
        if !children.is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn socket_name() -> Vec<u8> {
    let uid = unsafe { libc::getuid() };
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    format!("\0about-this-pc-{uid}-{display}").into_bytes()
}

/// An abstract socket per user and display: binding it makes this the
/// running instance; when it is taken, pass our activation token over it
/// so the window already open comes to the front, and return None.
fn single_instance() -> Option<UnixListener> {
    use std::os::linux::net::SocketAddrExt;
    let name = socket_name();
    let addr = std::os::unix::net::SocketAddr::from_abstract_name(&name[1..]).ok()?;
    match UnixListener::bind_addr(&addr) {
        Ok(l) => {
            let _ = l.set_nonblocking(true);
            Some(l)
        }
        Err(_) => {
            if let Ok(mut s) = UnixStream::connect_addr(&addr) {
                use std::io::Write;
                let token = std::env::var("XDG_ACTIVATION_TOKEN").unwrap_or_default();
                let _ = writeln!(s, "activate {token}");
                return None;
            }
            // Stale name nobody listens on (cannot happen with abstract
            // sockets, but never refuse to start).
            Some(UnixListener::bind("/dev/null").ok()?)
        }
    }
}

/// Reads one "activate TOKEN" line from a connecting second instance.
pub fn read_activation(stream: UnixStream) -> Option<String> {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let mut line = String::new();
    std::io::BufReader::new(stream).read_line(&mut line).ok()?;
    let token = line.trim().strip_prefix("activate")?.trim().to_owned();
    Some(token)
}

pub fn scheme_for<'a>(cfg: &'a Config, light: bool) -> &'a Scheme {
    if light { &cfg.appearance.light } else { &cfg.appearance.dark }
}

/// Renders the window as it would look composited over `backdrop` (an
/// image, cover-fitted and blurred under the card as Better Blur DX would,
/// or a colour) and writes an opaque PNG.
fn headless(mut scene: Scene, out: &str, scale: f32, appearance: &str, backdrop: &str, anims: Anims, active: bool) {
    let light = appearance == "light";
    let scheme = scheme_for(&scene.cfg, light).clone();
    let (w, h) = scene.device_size(scale);
    let mut px = vec![0u8; w * h * 4];
    let t0 = Instant::now();
    let mut frame = paint::Frame::new(w, h, &mut px, false);
    scene.base(&mut frame, scale, &scheme, active);
    let t1 = Instant::now();
    scene.widgets(&mut frame, scale, &scheme, active, &anims, &[]);
    let t2 = Instant::now();
    eprintln!(
        "font {} | base {:.1} ms, widgets {:.1} ms, {}x{} px",
        scene.font_family(),
        (t1 - t0).as_secs_f32() * 1e3,
        (t2 - t1).as_secs_f32() * 1e3,
        w,
        h
    );
    // Backdrop.
    let mut bg = vec![0u8; w * h * 4];
    if let Some(c) = config::parse_color(backdrop) {
        for p in bg.chunks_exact_mut(4) {
            p.copy_from_slice(&[(c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8, 255]);
        }
    } else if let Some(img) = paint::art::decode_raster(std::path::Path::new(backdrop)) {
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
        bg = paint::resample(&crop, cw, ch, w, h);
    } else {
        // A neutral dark desktop with some structure.
        for y in 0..h {
            for x in 0..w {
                let v = 0.18 + 0.10 * ((x as f32 / 37.0).sin() * (y as f32 / 53.0).cos());
                let p = &mut bg[(y * w + x) * 4..(y * w + x) * 4 + 4];
                p.copy_from_slice(&[(v * 255.0) as u8, (v * 0.9 * 255.0) as u8, (v * 1.2 * 255.0).min(255.0) as u8, 255]);
            }
        }
    }
    // Blur under the card only (σ 24 device px), as the compositor does.
    let mut blurred: Vec<Vec<f32>> = (0..3).map(|c| bg.chunks_exact(4).map(|p| p[c] as f32 / 255.0).collect()).collect();
    for ch in blurred.iter_mut() {
        paint::shadow::blur(ch, w, h, 16.0 * scale);
    }
    let rects = scene.blur_rects();
    let mut mask = vec![false; w * h];
    for (x, y, rw, rh) in rects {
        let (x0, y0) = ((x as f32 * scale).round() as usize, (y as f32 * scale).round() as usize);
        let (x1, y1) = (((x + rw) as f32 * scale).round() as usize, ((y + rh) as f32 * scale).round() as usize);
        for yy in y0..y1.min(h) {
            for xx in x0..x1.min(w) {
                mask[yy * w + xx] = true;
            }
        }
    }
    let mut out_px = vec![0u8; w * h * 4];
    for i in 0..w * h {
        let f = &px[i * 4..i * 4 + 4];
        let a = f[3] as f32 / 255.0;
        for c in 0..3 {
            let b = if mask[i] { blurred[c][i] } else { bg[i * 4 + c] as f32 / 255.0 };
            out_px[i * 4 + c] = ((f[c] as f32 / 255.0 + (1.0 - a) * b) * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        out_px[i * 4 + 3] = 255;
    }
    if let Err(e) = paint::art::write_png(std::path::Path::new(out), &out_px, w, h) {
        eprintln!("about-this-pc: {out}: {e}");
        std::process::exit(1);
    }
    // And the raw surface, for alpha checks.
    let raw = format!("{}.surface.png", out.trim_end_matches(".png"));
    let _ = paint::art::write_png(std::path::Path::new(&raw), &px, w, h);
}
