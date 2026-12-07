//! Just enough D-Bus for Better Blur DX, on one non-blocking socket in the
//! main loop: SASL EXTERNAL, Hello, method calls with string / double /
//! int arguments, AddMatch, and parsing of replies and signals whose bodies
//! hold strings, doubles and arrays of them. It replaces zbus, which with
//! its async runtime spawned nine threads and was most of the binary.
//! Little-endian messages only (what dbus-daemon and dbus-broker send on
//! every machine this runs on).

use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

pub const METHOD_CALL: u8 = 1;
pub const METHOD_RETURN: u8 = 2;
pub const ERROR: u8 = 3;
pub const SIGNAL: u8 = 4;

#[derive(Debug, Default)]
pub struct Message {
    pub kind: u8,
    #[allow(dead_code)]
    pub serial: u32,
    pub reply_serial: Option<u32>,
    pub path: String,
    pub interface: String,
    pub member: String,
    pub error_name: String,
    pub signature: String,
    pub body: Vec<u8>,
}

/// Body marshalling; alignment is relative to the body start, which the
/// header pads to 8.
#[derive(Default)]
pub struct Writer {
    pub buf: Vec<u8>,
}

impl Writer {
    fn align(&mut self, n: usize) {
        while !self.buf.len().is_multiple_of(n) {
            self.buf.push(0);
        }
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.align(4);
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.u32(v as u32)
    }
    pub fn f64(&mut self, v: f64) -> &mut Self {
        self.align(8);
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn str(&mut self, s: &str) -> &mut Self {
        self.u32(s.len() as u32);
        self.buf.extend_from_slice(s.as_bytes());
        self.buf.push(0);
        self
    }
    fn sig(&mut self, s: &str) {
        self.buf.push(s.len() as u8);
        self.buf.extend_from_slice(s.as_bytes());
        self.buf.push(0);
    }
}

pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, pos: 0 }
    }
    fn align(&mut self, n: usize) {
        self.pos = self.pos.div_ceil(n) * n;
    }
    pub fn u32(&mut self) -> Option<u32> {
        self.align(4);
        let b = self.data.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(u32::from_le_bytes(b.try_into().ok()?))
    }
    pub fn f64(&mut self) -> Option<f64> {
        self.align(8);
        let b = self.data.get(self.pos..self.pos + 8)?;
        self.pos += 8;
        Some(f64::from_le_bytes(b.try_into().ok()?))
    }
    pub fn str(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        let b = self.data.get(self.pos..self.pos + n)?;
        self.pos += n + 1;
        Some(String::from_utf8_lossy(b).into_owned())
    }
    fn sig(&mut self) -> Option<String> {
        let n = *self.data.get(self.pos)? as usize;
        let b = self.data.get(self.pos + 1..self.pos + 1 + n)?;
        self.pos += n + 2;
        Some(String::from_utf8_lossy(b).into_owned())
    }
    /// `as`
    pub fn strings(&mut self) -> Option<Vec<String>> {
        let len = self.u32()? as usize;
        let end = self.pos + len;
        let mut v = Vec::new();
        while self.pos < end {
            v.push(self.str()?);
        }
        Some(v)
    }
    /// Skips one complete value of the signature starting at `sig[*i]`.
    fn skip(&mut self, sig: &[u8], i: &mut usize) -> Option<()> {
        let c = *sig.get(*i)?;
        *i += 1;
        match c {
            b'y' => self.pos += 1,
            b'n' | b'q' => {
                self.align(2);
                self.pos += 2;
            }
            b'b' | b'i' | b'u' | b'h' => {
                self.u32()?;
            }
            b'x' | b't' | b'd' => {
                self.f64()?;
            }
            b's' | b'o' => {
                self.str()?;
            }
            b'g' => {
                self.sig()?;
            }
            b'v' => {
                let inner = self.sig()?;
                let mut j = 0;
                self.skip(inner.as_bytes(), &mut j)?;
            }
            b'a' => {
                let len = self.u32()? as usize;
                let elem = *sig.get(*i)?;
                self.align(match elem {
                    b'x' | b't' | b'd' | b'(' | b'{' => 8,
                    b'n' | b'q' => 2,
                    b'y' | b'g' | b'v' => 1,
                    _ => 4,
                });
                self.pos += len;
                // Step over the element type in the signature.
                *i = type_end(sig, *i)?;
            }
            b'(' | b'{' => {
                self.align(8);
                let close = if c == b'(' { b')' } else { b'}' };
                while *sig.get(*i)? != close {
                    self.skip(sig, i)?;
                }
                *i += 1;
            }
            _ => return None,
        }
        (self.pos <= self.data.len()).then_some(())
    }

    /// `a{sv}`: the string-valued entries (others are skipped).
    pub fn string_dict(&mut self) -> Option<Vec<(String, String)>> {
        let len = self.u32()? as usize;
        self.align(8);
        let end = self.pos + len;
        let mut out = Vec::new();
        while self.pos < end {
            self.align(8);
            let key = self.str()?;
            let vsig = self.sig()?;
            if vsig == "s" {
                out.push((key, self.str()?));
            } else {
                let mut j = 0;
                self.skip(vsig.as_bytes(), &mut j)?;
            }
        }
        Some(out)
    }

    /// `ad`: the elements are 8-aligned even when the array is empty.
    pub fn doubles(&mut self) -> Option<Vec<f64>> {
        let len = self.u32()? as usize;
        self.align(8);
        let end = self.pos + len;
        let mut v = Vec::new();
        while self.pos < end {
            v.push(self.f64()?);
        }
        Some(v)
    }
}

/// Index just past the complete type starting at `sig[i]`.
fn type_end(sig: &[u8], i: usize) -> Option<usize> {
    match *sig.get(i)? {
        b'a' => type_end(sig, i + 1),
        open @ (b'(' | b'{') => {
            let close = if open == b'(' { b')' } else { b'}' };
            let mut j = i + 1;
            while *sig.get(j)? != close {
                j = type_end(sig, j)?;
            }
            Some(j + 1)
        }
        _ => Some(i + 1),
    }
}

pub struct Bus {
    sock: UnixStream,
    serial: u32,
    inbox: Vec<u8>,
}

fn socket_path() -> Option<(String, bool)> {
    if let Ok(addr) = std::env::var("DBUS_SESSION_BUS_ADDRESS") {
        for a in addr.split(';') {
            let Some(rest) = a.strip_prefix("unix:") else { continue };
            for kv in rest.split(',') {
                if let Some(p) = kv.strip_prefix("path=") {
                    return Some((unescape(p), false));
                }
                if let Some(p) = kv.strip_prefix("abstract=") {
                    return Some((unescape(p), true));
                }
            }
        }
    }
    std::env::var("XDG_RUNTIME_DIR").ok().map(|d| (format!("{d}/bus"), false))
}

/// D-Bus addresses %-escape bytes.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Bus {
    /// Connects, authenticates and says Hello, all within `timeout`; the
    /// socket is non-blocking afterwards.
    pub fn session(timeout: Duration) -> io::Result<Bus> {
        let (path, is_abstract) = socket_path().ok_or_else(|| io::Error::other("no session bus address"))?;
        let sock = if is_abstract {
            use std::os::linux::net::SocketAddrExt;
            let addr = std::os::unix::net::SocketAddr::from_abstract_name(path.as_bytes())?;
            UnixStream::connect_addr(&addr)?
        } else {
            UnixStream::connect(&path)?
        };
        sock.set_read_timeout(Some(timeout))?;
        sock.set_write_timeout(Some(timeout))?;
        let mut bus = Bus { sock, serial: 0, inbox: Vec::new() };
        let uid = unsafe { libc::getuid() }.to_string();
        let hex: String = uid.bytes().map(|b| format!("{b:02x}")).collect();
        bus.sock.write_all(format!("\0AUTH EXTERNAL {hex}\r\n").as_bytes())?;
        let line = bus.read_line()?;
        if !line.starts_with("OK ") {
            return Err(io::Error::other(format!("auth refused: {line}")));
        }
        bus.sock.write_all(b"BEGIN\r\n")?;
        let hello = bus.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "Hello", "", &[])?;
        let deadline = Instant::now() + timeout;
        loop {
            let msgs = bus.read_blocking()?;
            if msgs.iter().any(|m| m.reply_serial == Some(hello)) {
                break;
            }
            if Instant::now() > deadline {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "no Hello reply"));
            }
        }
        bus.sock.set_nonblocking(true)?;
        Ok(bus)
    }

    fn read_line(&mut self) -> io::Result<String> {
        let mut line = Vec::new();
        let mut byte = [0u8];
        while !line.ends_with(b"\r\n") {
            if self.sock.read(&mut byte)? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            line.push(byte[0]);
        }
        Ok(String::from_utf8_lossy(&line).trim().to_owned())
    }

    fn read_blocking(&mut self) -> io::Result<Vec<Message>> {
        let mut chunk = [0u8; 4096];
        let n = self.sock.read(&mut chunk)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.inbox.extend_from_slice(&chunk[..n]);
        Ok(self.parse())
    }

    /// Everything readable now, as whole messages. Err on EOF.
    pub fn read(&mut self) -> io::Result<Vec<Message>> {
        let mut chunk = [0u8; 4096];
        loop {
            match self.sock.read(&mut chunk) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.inbox.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(self.parse())
    }

    fn parse(&mut self) -> Vec<Message> {
        let mut out = Vec::new();
        loop {
            let b = &self.inbox;
            if b.len() < 16 {
                break;
            }
            let body_len = u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize;
            let fields_len = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
            let header = (16 + fields_len).div_ceil(8) * 8;
            let total = header + body_len;
            if b.len() < total {
                break;
            }
            if b[0] == b'l' {
                let mut m = Message {
                    kind: b[1],
                    serial: u32::from_le_bytes(b[8..12].try_into().unwrap()),
                    body: b[header..total].to_vec(),
                    ..Default::default()
                };
                // Header fields: a(yv), each struct 8-aligned from the
                // message start (which `Reader` sees as offset 0).
                let mut r = Reader::new(&b[..16 + fields_len]);
                r.pos = 16;
                while r.pos < 16 + fields_len {
                    r.align(8);
                    let Some(&code) = r.data.get(r.pos) else { break };
                    r.pos += 1;
                    let Some(sig) = r.sig() else { break };
                    match sig.as_str() {
                        "s" | "o" => {
                            let Some(v) = r.str() else { break };
                            match code {
                                1 => m.path = v,
                                2 => m.interface = v,
                                3 => m.member = v,
                                4 => m.error_name = v,
                                _ => {}
                            }
                        }
                        "g" => {
                            let Some(v) = r.sig() else { break };
                            if code == 8 {
                                m.signature = v;
                            }
                        }
                        "u" => {
                            let Some(v) = r.u32() else { break };
                            if code == 5 {
                                m.reply_serial = Some(v);
                            }
                        }
                        _ => break,
                    }
                }
                out.push(m);
            }
            self.inbox.drain(..total);
        }
        out
    }

    /// Sends a method call; returns its serial. `sig` describes `body`.
    pub fn call(&mut self, dest: &str, path: &str, iface: &str, member: &str, sig: &str, body: &[u8]) -> io::Result<u32> {
        self.call_flags(dest, path, iface, member, sig, body, 0)
    }

    fn call_flags(&mut self, dest: &str, path: &str, iface: &str, member: &str, sig: &str, body: &[u8], flags: u8) -> io::Result<u32> {
        self.serial += 1;
        let serial = self.serial;
        let mut h = Writer::default();
        h.buf.extend_from_slice(&[b'l', METHOD_CALL, flags, 1]);
        h.buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
        h.buf.extend_from_slice(&serial.to_le_bytes());
        h.buf.extend_from_slice(&[0; 4]); // fields length, filled in below
        let field = |h: &mut Writer, code: u8, s: &str, v: &str| {
            h.align(8);
            h.buf.push(code);
            h.sig(s);
            if s == "g" {
                h.sig(v);
            } else {
                h.str(v);
            }
        };
        field(&mut h, 1, "o", path);
        field(&mut h, 2, "s", iface);
        field(&mut h, 3, "s", member);
        field(&mut h, 6, "s", dest);
        if !sig.is_empty() {
            field(&mut h, 8, "g", sig);
        }
        let fields_len = (h.buf.len() - 16) as u32;
        h.buf[12..16].copy_from_slice(&fields_len.to_le_bytes());
        h.align(8);
        h.buf.extend_from_slice(body);
        // The socket is small-message friendly; a full buffer is not
        // expected here, but finish the write if it happens.
        let mut written = 0;
        while written < h.buf.len() {
            match self.sock.write(&h.buf[written..]) {
                Ok(n) => written += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(1)),
                Err(e) => return Err(e),
            }
        }
        Ok(serial)
    }

    /// A method call answered within `timeout`, other messages dropped:
    /// for a fresh connection used once. NO_AUTO_START: a service that is
    /// not running answers with an error at once instead of being started.
    pub fn call_blocking(&mut self, dest: &str, path: &str, iface: &str, member: &str, sig: &str, body: &[u8], timeout: Duration) -> Option<Message> {
        const NO_AUTO_START: u8 = 0x2;
        let serial = self.call_flags(dest, path, iface, member, sig, body, NO_AUTO_START).ok()?;
        self.sock.set_nonblocking(false).ok()?;
        self.sock.set_read_timeout(Some(timeout)).ok()?;
        let deadline = Instant::now() + timeout;
        let mut reply = None;
        while reply.is_none() && Instant::now() < deadline {
            let Ok(msgs) = self.read_blocking() else { break };
            reply = msgs.into_iter().find(|m| m.reply_serial == Some(serial));
        }
        let _ = self.sock.set_nonblocking(true);
        reply.filter(|m| m.kind == METHOD_RETURN)
    }

    pub fn add_match(&mut self, rule: &str) -> io::Result<u32> {
        let mut w = Writer::default();
        w.str(rule);
        self.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "AddMatch", "s", &w.buf)
    }
}

impl AsFd for Bus {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.sock.as_fd()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_round_trip() {
        let mut w = Writer::default();
        w.str("app").f64(0.5).i32(-3);
        let mut r = Reader::new(&w.buf);
        assert_eq!(r.str().as_deref(), Some("app"));
        assert_eq!(r.f64(), Some(0.5));
        assert_eq!(r.u32(), Some((-3i32) as u32));
    }

    #[test]
    fn string_dicts_skip_other_values() {
        // a{sv}: {"Blur": <false>, "Image": <"file:///w.jpg">, "Color": <(uint32 7,)>}
        let mut entries = Writer::default();
        let entry = |w: &mut Writer, key: &str, sig: &str, val: &dyn Fn(&mut Writer)| {
            w.align(8);
            w.str(key);
            w.sig(sig);
            val(w);
        };
        entry(&mut entries, "Blur", "b", &|w| {
            w.u32(0);
        });
        entry(&mut entries, "Image", "s", &|w| {
            w.str("file:///w.jpg");
        });
        entry(&mut entries, "Color", "(u)", &|w| {
            w.align(8);
            w.u32(7);
        });
        // The dict's entries start 8-aligned after the length; the test
        // body starts at 0, so pad the length to 8 too.
        let mut body = Writer::default();
        body.u32(entries.buf.len() as u32);
        body.align(8);
        let off = body.buf.len();
        body.buf.extend_from_slice(&entries.buf);
        assert_eq!(off, 8);
        let d = Reader::new(&body.buf).string_dict().unwrap();
        assert_eq!(d, vec![("Image".to_owned(), "file:///w.jpg".to_owned())]);
    }

    #[test]
    fn arrays() {
        // as: ["ab", "c"]
        let mut w = Writer::default();
        let mut inner = Writer::default();
        inner.str("ab").str("c");
        w.u32(inner.buf.len() as u32);
        w.buf.extend_from_slice(&inner.buf);
        assert_eq!(Reader::new(&w.buf).strings(), Some(vec!["ab".into(), "c".into()]));
        // ad after a string, elements 8-aligned
        let mut w = Writer::default();
        w.str("x").u32(16).f64(0.25).f64(-1.0);
        let mut r = Reader::new(&w.buf);
        r.str();
        assert_eq!(r.doubles(), Some(vec![0.25, -1.0]));
    }
}
