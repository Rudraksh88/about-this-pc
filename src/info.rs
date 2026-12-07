//! What the window reports about the machine, read straight from sysfs,
//! procfs and os-release: no subprocesses, nothing that needs root.
//!
//! Every value is a plain string keyed by a placeholder name, so the config
//! can use any of them in any text (`{cpu}`, `{memory}`, ...). A value that
//! cannot be found is left out of the map; `expand` turns a template that
//! needs a missing value into `None`, which hides the row that used it.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub type Values = BTreeMap<String, String>;

fn read(path: impl AsRef<Path>) -> Option<String> {
    let s = fs::read_to_string(path).ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

/// Placeholder text firmware vendors leave in DMI fields.
fn is_junk(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    l.is_empty()
        || l.contains("to be filled")
        || l.contains("system product")
        || l.contains("system version")
        || l.contains("default string")
        || l.contains("not applicable")
        || l == "none"
        || l == "0"
        || l == "1.0"
        || l == "o.e.m."
}

fn dmi(field: &str) -> Option<String> {
    read(format!("/sys/class/dmi/id/{field}")).filter(|s| !is_junk(s))
}

pub fn gather() -> Values {
    let mut v = Values::new();
    let mut put = |k: &str, val: Option<String>| {
        if let Some(val) = val {
            v.insert(k.to_owned(), val);
        }
    };

    let vendor = dmi("sys_vendor").map(|s| pretty_vendor(&s));
    let (model, model_code, model_full) = model_name(vendor.as_deref());
    put("vendor", vendor);
    put("model", model);
    put("model_code", model_code);
    put("model_full", model_full);
    put("chassis", Some(chassis().to_owned()));

    let cpu_raw = cpu_model();
    put("cpu", cpu_raw.as_deref().map(clean_cpu));
    let (cores, threads) = cpu_counts();
    put("cores", cores.map(|c| c.to_string()));
    put("threads", threads.map(|c| c.to_string()));
    put("gpu", gpus(cpu_raw.as_deref()));
    put("memory", memory());
    // An unlabelled root is still the OS's disk: name it after the OS, as
    // macOS's is "Macintosh HD".
    let os_for_disk = os_release().get("NAME").cloned();
    put("disk", startup_disk().or(os_for_disk));
    put("serial", dmi("product_serial"));

    let os = os_release();
    let os_name = os.get("NAME").cloned().unwrap_or_else(|| "Linux".into());
    let os_version = os
        .get("VERSION")
        .or_else(|| os.get("VERSION_ID"))
        .cloned()
        .or_else(|| os.get("BUILD_ID").map(|b| capitalise(b)));
    put("os_pretty", os.get("PRETTY_NAME").cloned().or_else(|| Some(os_name.clone())));
    put("os_name", Some(os_name));
    put("os_version", os_version);
    put("os_home_url", os.get("HOME_URL").cloned());
    put("os_doc_url", os.get("DOCUMENTATION_URL").cloned());
    put("os_support_url", os.get("SUPPORT_URL").cloned());

    let kernel = kernel();
    // "7.2.14" of "7.2.14-arch1-1".
    put("kernel_short", kernel.as_deref().map(|k| k.split(['-', '+']).next().unwrap_or(k).to_owned()));
    put("kernel", kernel);
    let plasma = plasma_version();
    put("desktop", Some(desktop(plasma.as_deref())));
    put("plasma", plasma);
    put("hostname", read("/proc/sys/kernel/hostname"));
    put("uptime", uptime());
    put("storage", storage());
    put("battery", battery());

    if let Some(panel) = internal_panel() {
        put("inches", panel.inches.map(|i| fmt_inches(i)));
        put("resolution", panel.resolution.map(|(w, h)| format!("{w} × {h}")));
        let display = match (panel.inches, panel.resolution) {
            (Some(i), Some((w, h))) => Some(format!("{}-inch ({w} × {h})", fmt_inches(i))),
            (Some(i), None) => Some(format!("{}-inch", fmt_inches(i))),
            (None, Some((w, h))) => Some(format!("{w} × {h}")),
            _ => None,
        };
        put("display", display);
    }
    v
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn pretty_vendor(raw: &str) -> String {
    let l = raw.to_ascii_lowercase();
    let known = [
        ("lenovo", "Lenovo"),
        ("asustek", "ASUS"),
        ("asus", "ASUS"),
        ("dell", "Dell"),
        ("hewlett", "HP"),
        ("hp", "HP"),
        ("micro-star", "MSI"),
        ("acer", "Acer"),
        ("framework", "Framework"),
        ("microsoft", "Microsoft"),
        ("samsung", "Samsung"),
        ("lg electronics", "LG"),
        ("huawei", "Huawei"),
        ("xiaomi", "Xiaomi"),
        ("razer", "Razer"),
        ("gigabyte", "Gigabyte"),
        ("system76", "System76"),
        ("tuxedo", "TUXEDO"),
        ("apple", "Apple"),
        ("google", "Google"),
        ("qemu", "QEMU"),
    ];
    for (needle, name) in known {
        if l.starts_with(needle) {
            return name.to_owned();
        }
    }
    raw.trim_end_matches(['.', ','])
        .trim_end_matches(" Inc")
        .trim_end_matches(" Corporation")
        .to_owned()
}

/// A model token like `14ASP9` or `15IRH8`: digits, letters, digits.
fn is_model_code(t: &str) -> bool {
    let b = t.as_bytes();
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    let letters = b[digits..].iter().take_while(|c| c.is_ascii_uppercase()).count();
    let rest = &b[digits + letters..];
    digits >= 2 && letters >= 1 && !rest.is_empty() && rest.iter().all(|c| c.is_ascii_digit())
}

/// The marketing name, as macOS shows "MacBook Pro" rather than "Mac15,6".
/// Lenovo keeps it in product_version and a part number in product_name;
/// most others put it in product_name. A trailing model code (`14ASP9`) is
/// split off: the title gets the family, `{model_code}` the code.
fn model_name(vendor: Option<&str>) -> (Option<String>, Option<String>, Option<String>) {
    let name = dmi("product_name");
    let version = dmi("product_version");
    let family = dmi("product_family");
    let looks_like_part = |s: &str| !s.contains(' ') && s.len() <= 12;
    let full = match vendor {
        Some("Lenovo") => version.clone().or(family.clone()).or(name.clone()),
        _ => match &name {
            Some(n) if looks_like_part(n) => family.clone().or(version.clone()).or(name.clone()),
            _ => name.clone().or(family.clone()),
        },
    };
    let Some(full) = full else { return (None, None, None) };
    let full = match vendor {
        Some(v) => full.strip_prefix(v).map(|s| s.trim_start().to_owned()).unwrap_or(full),
        None => full,
    };
    let mut words: Vec<&str> = full.split_whitespace().collect();
    let mut code = None;
    if words.len() > 1 && words.last().is_some_and(|w| is_model_code(w)) {
        code = words.pop().map(str::to_owned);
    }
    (Some(words.join(" ")), code, Some(full.clone()))
}

fn chassis() -> &'static str {
    match read("/sys/class/dmi/id/chassis_type").and_then(|s| s.parse::<u32>().ok()) {
        Some(8 | 9 | 10 | 14 | 31 | 32) => "laptop",
        Some(30) => "tablet",
        Some(13) => "all-in-one",
        Some(3..=7 | 15 | 16 | 35 | 36) => "desktop",
        _ => {
            if Path::new("/sys/class/power_supply/BAT0").exists() {
                "laptop"
            } else {
                "desktop"
            }
        }
    }
}

fn cpu_model() -> Option<String> {
    let info = fs::read_to_string("/proc/cpuinfo").ok()?;
    info.lines()
        .find_map(|l| l.strip_prefix("model name").map(|r| r.trim_start_matches([' ', '\t', ':']).trim().to_owned()))
}

pub fn clean_cpu(raw: &str) -> String {
    let mut s = raw.to_owned();
    for junk in ["(R)", "(r)", "(TM)", "(tm)", "®", "™"] {
        s = s.replace(junk, "");
    }
    // "w/ Radeon 880M", "with Radeon Graphics", "@ 2.80GHz"
    for cut in [" w/ ", " with ", " @ "] {
        if let Some(i) = s.find(cut) {
            s.truncate(i);
        }
    }
    let mut words: Vec<&str> = s.split_whitespace().collect();
    // "8-Core Processor", "Processor", "CPU"
    while let Some(last) = words.last() {
        let l = last.to_ascii_lowercase();
        if l == "processor" || l == "cpu" || l.ends_with("-core") {
            words.pop();
        } else {
            break;
        }
    }
    // "13th Gen Intel Core i7" -> "Intel Core i7"
    if words.len() > 3 && words[1] == "Gen" && words[0].ends_with("th") {
        words.drain(..2);
    }
    words.join(" ")
}

fn cpu_counts() -> (Option<usize>, Option<usize>) {
    let Ok(info) = fs::read_to_string("/proc/cpuinfo") else { return (None, None) };
    let threads = info.lines().filter(|l| l.starts_with("processor")).count();
    let mut cores = std::collections::BTreeSet::new();
    let mut phys = String::new();
    for l in info.lines() {
        if let Some(r) = l.strip_prefix("physical id") {
            phys = r.trim_start_matches([' ', '\t', ':']).to_owned();
        } else if let Some(r) = l.strip_prefix("core id") {
            cores.insert((phys.clone(), r.trim_start_matches([' ', '\t', ':']).to_owned()));
        }
    }
    ((!cores.is_empty()).then_some(cores.len()), (threads > 0).then_some(threads))
}

/// GPU names from pci.ids, as "AMD Radeon 880M". pci.ids lists siblings
/// sharing a device id as "Strix [Radeon 880M / 890M]"; the CPU name of an
/// APU says which one ("w/ Radeon 880M").
fn gpus(cpu_raw: Option<&str>) -> Option<String> {
    let mut cards: Vec<(bool, u16, u16)> = Vec::new();
    for entry in fs::read_dir("/sys/class/drm").ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let dev = entry.path().join("device");
        let hex = |f: &str| read(dev.join(f)).and_then(|s| u16::from_str_radix(s.trim_start_matches("0x"), 16).ok());
        let (Some(vendor), Some(device)) = (hex("vendor"), hex("device")) else { continue };
        let boot = read(dev.join("boot_vga")).as_deref() == Some("1");
        if !cards.iter().any(|c| c.1 == vendor && c.2 == device) {
            cards.push((boot, vendor, device));
        }
    }
    cards.sort_by_key(|c| !c.0);
    let ids = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/usr/share/pci.ids"]
        .iter()
        .find_map(|p| fs::read_to_string(p).ok());
    let hint = cpu_raw.and_then(|c| {
        let i = c.find("Radeon ")?;
        let rest = &c[i..];
        let end = rest.find([',', '(']).unwrap_or(rest.len());
        Some(rest[..end].trim().to_owned())
    });
    let names: Vec<String> = cards
        .iter()
        .filter_map(|&(_, vendor, device)| {
            let short = match vendor {
                0x1002 => "AMD",
                0x10de => "NVIDIA",
                0x8086 => "Intel",
                0x1af4 => "Virtio",
                0x15ad => "VMware",
                0x5143 => "Qualcomm",
                _ => "",
            };
            let looked_up = ids.as_deref().and_then(|ids| pci_name(ids, vendor, device));
            let mut name = match looked_up {
                Some(full) => {
                    let inner = match (full.find('['), full.rfind(']')) {
                        (Some(a), Some(b)) if b > a => full[a + 1..b].to_owned(),
                        _ => full.clone(),
                    };
                    if inner.contains(" / ") {
                        match &hint {
                            Some(h) if vendor == 0x1002 && inner.contains(h.trim_start_matches("Radeon ")) => h.clone(),
                            _ => inner.split(" / ").next().unwrap_or(&inner).trim().to_owned(),
                        }
                    } else {
                        inner
                    }
                }
                None => format!("{short} GPU {device:04x}").trim().to_owned(),
            };
            if !short.is_empty() && !name.starts_with(short) {
                name = format!("{short} {name}");
            }
            Some(name)
        })
        .collect();
    (!names.is_empty()).then(|| names.join(", "))
}

fn pci_name(ids: &str, vendor: u16, device: u16) -> Option<String> {
    let vtag = format!("{vendor:04x}  ");
    let dtag = format!("\t{device:04x}  ");
    let mut in_vendor = false;
    for line in ids.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if !line.starts_with('\t') {
            if in_vendor {
                return None;
            }
            in_vendor = line.starts_with(&vtag);
            continue;
        }
        if in_vendor && let Some(rest) = line.strip_prefix(&dtag) {
            return Some(rest.trim().to_owned());
        }
    }
    None
}

/// Installed memory, as a machine is sold: MemTotal leaves out what the
/// kernel and firmware keep (an APU's VRAM carve-out alone is often 4 GB),
/// so round up to the next size machines actually ship with.
fn memory() -> Option<String> {
    let info = fs::read_to_string("/proc/meminfo").ok()?;
    let kb: u64 = info.lines().find_map(|l| l.strip_prefix("MemTotal:"))?.trim().trim_end_matches("kB").trim().parse().ok()?;
    let gib = kb as f64 / (1024.0 * 1024.0);
    Some(format!("{} GB", round_memory(gib)))
}

pub fn round_memory(gib: f64) -> u64 {
    const SIZES: [u64; 20] = [1, 2, 3, 4, 6, 8, 12, 16, 18, 24, 32, 36, 48, 64, 96, 128, 192, 256, 384, 512];
    SIZES.iter().copied().find(|&s| s as f64 >= gib * 0.995).unwrap_or_else(|| gib.ceil() as u64)
}

/// The root filesystem's name, as macOS calls its volume "Macintosh HD":
/// its label, else its GPT partition name, else the OS's name.
fn startup_disk() -> Option<String> {
    let mounts = fs::read_to_string("/proc/self/mountinfo").ok()?;
    let source = mounts.lines().find_map(|l| {
        let f: Vec<&str> = l.split(' ').collect();
        if f.get(4) != Some(&"/") {
            return None;
        }
        let sep = f.iter().position(|x| *x == "-")?;
        f.get(sep + 2).map(|s| s.to_string())
    })?;
    let dev = fs::canonicalize(&source).unwrap_or_else(|_| PathBuf::from(&source));
    for dir in ["/dev/disk/by-label", "/dev/disk/by-partlabel"] {
        if let Ok(entries) = fs::read_dir(dir) {
            for e in entries.flatten() {
                if fs::canonicalize(e.path()).ok().as_ref() == Some(&dev) {
                    return Some(unescape_udev(&e.file_name().to_string_lossy()));
                }
            }
        }
    }
    None
}

/// udev escapes spaces in by-label names as `\x20`.
fn unescape_udev(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("\\x") {
        out.push_str(&rest[..i]);
        let hex = rest.get(i + 2..i + 4).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(b) => {
                out.push(b as char);
                rest = &rest[i + 4..];
            }
            None => {
                out.push_str("\\x");
                rest = &rest[i + 2..];
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn os_release() -> BTreeMap<String, String> {
    let text = fs::read_to_string("/etc/os-release")
        .or_else(|_| fs::read_to_string("/usr/lib/os-release"))
        .unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.split_once('=')?;
            Some((k.trim().to_owned(), v.trim().trim_matches('"').trim_matches('\'').to_owned()))
        })
        .collect()
}

fn kernel() -> Option<String> {
    read("/proc/sys/kernel/osrelease")
}

/// Plasma's version without starting anything: the soname of a library
/// every Plasma session has, e.g. libkworkspace6.so.6.8.2.
fn plasma_version() -> Option<String> {
    for dir in ["/usr/lib", "/usr/lib64", "/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu"] {
        let Ok(entries) = fs::read_dir(dir) else { continue };
        let mut best: Option<Vec<u32>> = None;
        for e in entries.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if let Some(ver) = n.strip_prefix("libkworkspace6.so.") {
                let parts: Vec<u32> = ver.split('.').filter_map(|p| p.parse().ok()).collect();
                if parts.len() >= 3 && best.as_ref().is_none_or(|b| parts > *b) {
                    best = Some(parts);
                }
            }
        }
        if let Some(b) = best {
            return Some(b.iter().map(|p| p.to_string()).collect::<Vec<_>>().join("."));
        }
    }
    None
}

fn desktop(plasma: Option<&str>) -> String {
    let current = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if current.split(':').any(|d| d.eq_ignore_ascii_case("KDE")) || plasma.is_some() {
        match plasma {
            Some(v) => format!("KDE Plasma {v}"),
            None => "KDE Plasma".into(),
        }
    } else if current.is_empty() {
        "Unknown".into()
    } else {
        current.split(':').next().unwrap_or("").to_owned()
    }
}

fn uptime() -> Option<String> {
    let secs: f64 = read("/proc/uptime")?.split_whitespace().next()?.parse().ok()?;
    let mins = (secs / 60.0) as u64;
    let (d, h, m) = (mins / 1440, (mins / 60) % 24, mins % 60);
    let plural = |n: u64, w: &str| format!("{n} {w}{}", if n == 1 { "" } else { "s" });
    Some(match (d, h) {
        (0, 0) => plural(m, "minute"),
        (0, _) => format!("{}, {}", plural(h, "hour"), plural(m, "minute")),
        _ => format!("{}, {}", plural(d, "day"), plural(h, "hour")),
    })
}

pub fn fmt_bytes(b: f64) -> String {
    let gb = b / 1e9;
    if gb >= 1000.0 {
        format!("{:.2} TB", gb / 1000.0)
    } else if gb >= 100.0 {
        format!("{gb:.0} GB")
    } else {
        format!("{gb:.1} GB")
    }
}

fn storage() -> Option<String> {
    let path = std::ffi::CString::new("/").ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let total = st.f_blocks as f64 * st.f_frsize as f64;
    let avail = st.f_bavail as f64 * st.f_frsize as f64;
    Some(format!("{} available of {}", fmt_bytes(avail), fmt_bytes(total)))
}

fn battery() -> Option<String> {
    let dir = fs::read_dir("/sys/class/power_supply").ok()?.flatten().map(|e| e.path()).find(|p| {
        read(p.join("type")).as_deref() == Some("Battery") && read(p.join("scope")).as_deref() != Some("Device")
    })?;
    let num = |f: &str| read(dir.join(f)).and_then(|s| s.parse::<f64>().ok());
    let full = num("energy_full").or_else(|| num("charge_full"))?;
    let design = num("energy_full_design").or_else(|| num("charge_full_design"))?;
    let mut s = format!("{:.0}% health", (full / design * 100.0).min(100.0));
    if let Some(c) = num("cycle_count").filter(|c| *c > 0.0) {
        s.push_str(&format!(", {c:.0} cycles"));
    }
    Some(s)
}

struct Panel {
    inches: Option<f64>,
    resolution: Option<(u32, u32)>,
}

/// The built-in panel (eDP/LVDS/DSI): its size from EDID's detailed timing
/// (millimetres; the basic block only has whole centimetres), its native
/// mode from the connector's mode list.
fn internal_panel() -> Option<Panel> {
    let mut conns: Vec<PathBuf> = fs::read_dir("/sys/class/drm")
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            n.contains("-eDP-") || n.contains("-LVDS-") || n.contains("-DSI-")
        })
        .collect();
    conns.sort();
    let conn = conns.into_iter().find(|p| read(p.join("status")).as_deref() != Some("disconnected"))?;
    let edid = fs::read(conn.join("edid")).ok().filter(|e| e.len() >= 128);
    let inches = edid.as_deref().and_then(edid_inches);
    let resolution = read(conn.join("modes")).and_then(|m| {
        let first = m.lines().next()?;
        let (w, h) = first.split_once('x')?;
        Some((w.parse().ok()?, h.trim_end_matches(|c: char| !c.is_ascii_digit()).parse().ok()?))
    });
    Some(Panel { inches, resolution })
}

fn edid_inches(e: &[u8]) -> Option<f64> {
    // First detailed timing descriptor: bytes 54..72, size at 66..69.
    let d = &e[54..72];
    let (w_mm, h_mm) = if d[0] != 0 || d[1] != 0 {
        let w = d[12] as u32 | ((d[14] as u32 >> 4) << 8);
        let h = d[13] as u32 | ((d[14] as u32 & 0xf) << 8);
        (w as f64, h as f64)
    } else {
        (e[21] as f64 * 10.0, e[22] as f64 * 10.0)
    };
    if w_mm < 50.0 || h_mm < 30.0 {
        return None;
    }
    let raw = (w_mm * w_mm + h_mm * h_mm).sqrt() / 25.4;
    // Panels are sold by nominal sizes; a nearby one is what the box said.
    const NOMINAL: [f64; 26] = [
        10.1, 11.6, 12.0, 12.3, 12.4, 12.5, 13.0, 13.3, 13.4, 13.5, 13.6, 14.0, 14.2, 14.5, 15.0, 15.3, 15.6, 16.0,
        16.1, 17.0, 17.3, 18.0, 18.4, 21.5, 23.8, 27.0,
    ];
    let near = NOMINAL.iter().copied().min_by(|a, b| (a - raw).abs().total_cmp(&(b - raw).abs()))?;
    Some(if (near - raw).abs() <= 0.15 { near } else { (raw * 10.0).round() / 10.0 })
}

fn fmt_inches(i: f64) -> String {
    if (i - i.round()).abs() < 0.05 { format!("{}", i.round() as i64) } else { format!("{i:.1}") }
}

/// Fills `{name}` placeholders from `values`. `None` when any placeholder
/// has no value, so a row or line built on a value this machine lacks is
/// hidden instead of shown half-empty. `{{` and `}}` are literal braces.
pub fn expand(template: &str, values: &Values) -> Option<String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            out.push(tail.as_bytes()[0] as char);
            rest = &tail[2..];
            continue;
        }
        if tail.starts_with('}') {
            out.push('}');
            rest = &tail[1..];
            continue;
        }
        let end = tail.find('}')?;
        let key = &tail[1..end];
        out.push_str(values.get(key)?);
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_names_lose_their_marketing() {
        assert_eq!(clean_cpu("AMD Ryzen AI 9 365 w/ Radeon 880M"), "AMD Ryzen AI 9 365");
        assert_eq!(clean_cpu("Intel(R) Core(TM) i7-1165G7 @ 2.80GHz"), "Intel Core i7-1165G7");
        assert_eq!(clean_cpu("13th Gen Intel(R) Core(TM) i7-1360P"), "Intel Core i7-1360P");
        assert_eq!(clean_cpu("AMD Ryzen 7 5800X 8-Core Processor"), "AMD Ryzen 7 5800X");
        assert_eq!(clean_cpu("AMD Ryzen 7 7840U w/ Radeon 780M Graphics"), "AMD Ryzen 7 7840U");
    }

    #[test]
    fn memory_rounds_to_sold_sizes() {
        assert_eq!(round_memory(27.18), 32);
        assert_eq!(round_memory(15.4), 16);
        assert_eq!(round_memory(7.6), 8);
        assert_eq!(round_memory(62.5), 64);
        assert_eq!(round_memory(16.0), 16);
    }

    #[test]
    fn model_codes() {
        assert!(is_model_code("14ASP9"));
        assert!(is_model_code("15IRH8"));
        assert!(!is_model_code("Pro"));
        assert!(!is_model_code("7"));
        assert!(!is_model_code("X1"));
    }

    #[test]
    fn placeholders() {
        let mut v = Values::new();
        v.insert("a".into(), "1".into());
        assert_eq!(expand("x {a} y", &v).as_deref(), Some("x 1 y"));
        assert_eq!(expand("{{a}}", &v).as_deref(), Some("{a}"));
        assert_eq!(expand("{b}", &v), None);
        assert_eq!(expand("plain", &v).as_deref(), Some("plain"));
    }

    #[test]
    fn udev_escapes() {
        assert_eq!(unescape_udev("Macintosh\\x20HD"), "Macintosh HD");
    }
}
