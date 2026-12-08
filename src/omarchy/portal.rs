use image::ImageFormat;
use std::fmt;
use std::io::{self, BufRead, BufReader, Cursor, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

/// Abstraction over native file dialogs for headless testability.
pub trait FilePicker: Send + Sync {
    fn open_document(&self) -> Option<PathBuf>;
    fn save_document(&self, default_name: &str) -> Option<PathBuf>;
    fn open_image(&self) -> Option<PathBuf>;
    fn save_export(&self, default_name: &str, ext: &str) -> Option<PathBuf>;
}

/// Pure-Rust XDG Desktop Portal (`org.freedesktop.portal.FileChooser`) client over session D-Bus.
#[derive(Debug, Default, Clone, Copy)]
pub struct PortalFilePicker;

impl FilePicker for PortalFilePicker {
    fn open_document(&self) -> Option<PathBuf> {
        run_file_chooser(
            None,
            FileChooserRequest::Open {
                title: "Open File",
                filters: &[("Omadraw", &["omadraw"]), ("JSON", &["json"])],
            },
        )
    }

    fn save_document(&self, default_name: &str) -> Option<PathBuf> {
        run_file_chooser(
            None,
            FileChooserRequest::Save {
                title: "Save File",
                default_name,
                filters: &[("Omadraw", &["omadraw"])],
            },
        )
    }

    fn open_image(&self) -> Option<PathBuf> {
        run_file_chooser(
            None,
            FileChooserRequest::Open {
                title: "Insert Image",
                filters: &[("Images", &["png", "jpg", "jpeg", "webp"])],
            },
        )
    }

    fn save_export(&self, default_name: &str, ext: &str) -> Option<PathBuf> {
        let label = ext.to_ascii_uppercase();
        let exts = [ext];
        let filters = [(label.as_str(), &exts[..])];
        run_file_chooser(
            None,
            FileChooserRequest::Save {
                title: "Export File",
                default_name,
                filters: &filters,
            },
        )
    }
}

enum FileChooserRequest<'a> {
    Open {
        title: &'a str,
        filters: &'a [(&'a str, &'a [&'a str])],
    },
    Save {
        title: &'a str,
        default_name: &'a str,
        filters: &'a [(&'a str, &'a [&'a str])],
    },
}

static PORTAL_TOKEN_SEQ: AtomicU32 = AtomicU32::new(1);

fn run_file_chooser(
    stream_override: Option<UnixStream>,
    req: FileChooserRequest<'_>,
) -> Option<PathBuf> {
    let mut stream = match stream_override {
        Some(s) => s,
        None => connect_session_bus().ok()?,
    };
    sasl_auth_external(&mut stream).ok()?;

    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut serial = 1_u32;

    // 1. org.freedesktop.DBus.Hello() -> unique connection name (e.g. ":1.42")
    let mut queued = Vec::new();
    let hello_serial = next_serial(&mut serial);
    let hello_msg = build_dbus_message(
        1,
        hello_serial,
        Some("/org/freedesktop/DBus"),
        Some("org.freedesktop.DBus"),
        "Hello",
        Some("org.freedesktop.DBus"),
        None,
        &[],
    );
    stream.write_all(&hello_msg).ok()?;
    let hello_reply = wait_for_reply(&mut reader, hello_serial, &mut queued).ok()?;
    if hello_reply.msg_type != 2 {
        return None;
    }
    let unique_name = DBusReader::new(&hello_reply.body).read_str().ok()?;
    let sanitized_sender = unique_name.trim_start_matches(':').replace('.', "_");
    let seq = PORTAL_TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    let token = format!("omadraw_{}_{seq}", std::process::id());
    let expected_request_path =
        format!("/org/freedesktop/portal/desktop/request/{sanitized_sender}/{token}");

    // 2. Subscribe to org.freedesktop.portal.Request.Response signals on this private bus connection
    let match_serial = next_serial(&mut serial);
    let mut match_body = DBusWriter::default();
    match_body
        .write_str("type='signal',interface='org.freedesktop.portal.Request',member='Response'");
    let match_msg = build_dbus_message(
        1,
        match_serial,
        Some("/org/freedesktop/DBus"),
        Some("org.freedesktop.DBus"),
        "AddMatch",
        Some("org.freedesktop.DBus"),
        Some("s"),
        &match_body.finish(),
    );
    stream.write_all(&match_msg).ok()?;
    let match_reply = wait_for_reply(&mut reader, match_serial, &mut queued).ok()?;
    if match_reply.msg_type != 2 {
        return None;
    }

    // 3. Call org.freedesktop.portal.FileChooser.OpenFile / SaveFile
    let call_serial = next_serial(&mut serial);
    let (member, title, default_name, filters) = match req {
        FileChooserRequest::Open { title, filters } => ("OpenFile", title, None, filters),
        FileChooserRequest::Save {
            title,
            default_name,
            filters,
        } => ("SaveFile", title, Some(default_name), filters),
    };
    let body = encode_file_chooser_args("", title, &token, default_name, filters);
    let call_msg = build_dbus_message(
        1,
        call_serial,
        Some("/org/freedesktop/portal/desktop"),
        Some("org.freedesktop.portal.FileChooser"),
        member,
        Some("org.freedesktop.portal.Desktop"),
        Some("ssa{sv}"),
        &body,
    );
    stream.write_all(&call_msg).ok()?;
    let call_reply = wait_for_reply(&mut reader, call_serial, &mut queued).ok()?;
    if call_reply.msg_type != 2 {
        return None;
    }
    let request_path = DBusReader::new(&call_reply.body)
        .read_str()
        .unwrap_or(expected_request_path);

    let is_response = |msg: &DBusMessage| {
        msg.msg_type == 4
            && msg.interface.as_deref() == Some("org.freedesktop.portal.Request")
            && msg.member.as_deref() == Some("Response")
            && msg.path.as_deref() == Some(request_path.as_str())
    };
    if let Some(msg) = queued.into_iter().find(|m| is_response(m)) {
        return parse_portal_response(&msg.body);
    }

    // 4. Wait for org.freedesktop.portal.Request.Response signal
    loop {
        let msg = read_dbus_message(&mut reader).ok()?;
        if is_response(&msg) {
            return parse_portal_response(&msg.body);
        }
    }
}

fn next_serial(serial: &mut u32) -> u32 {
    let cur = *serial;
    *serial = serial.wrapping_add(1).max(1);
    cur
}

fn encode_file_chooser_args(
    parent_window: &str,
    title: &str,
    token: &str,
    default_name: Option<&str>,
    filters: &[(&str, &[&str])],
) -> Vec<u8> {
    let mut w = DBusWriter::default();
    w.write_str(parent_window);
    w.write_str(title);
    w.write_array(8, |aw| {
        aw.write_dict_entry(|dw| {
            dw.write_str("handle_token");
            dw.write_variant("s", |vw| vw.write_str(token));
        });
        if let Some(name) = default_name {
            aw.write_dict_entry(|dw| {
                dw.write_str("current_name");
                dw.write_variant("s", |vw| vw.write_str(name));
            });
        }
        if !filters.is_empty() {
            aw.write_dict_entry(|dw| {
                dw.write_str("filters");
                dw.write_variant("a(sa(us))", |vw| {
                    vw.write_array(8, |fw| {
                        for (label, exts) in filters {
                            fw.write_struct(|sw| {
                                sw.write_str(label);
                                sw.write_array(8, |pw| {
                                    for ext in *exts {
                                        pw.write_struct(|p| {
                                            p.write_u32(0); // 0 = glob pattern
                                            p.write_str(&format!("*.{ext}"));
                                        });
                                    }
                                });
                            });
                        }
                    });
                });
            });
        }
    });
    w.finish()
}

fn parse_portal_response(body: &[u8]) -> Option<PathBuf> {
    let mut r = DBusReader::new(body);
    let response_code = r.read_u32().ok()?;
    if response_code != 0 {
        return None;
    }
    let arr_len = r.read_u32().ok()? as usize;
    r.align(8).ok()?;
    let arr_end = r.pos.checked_add(arr_len)?;
    if arr_end > body.len() {
        return None;
    }
    while r.pos < arr_end {
        r.align(8).ok()?;
        let key = r.read_str().ok()?;
        let sig = r.read_sig().ok()?;
        if key == "uris" && sig == "as" {
            let uris_len = r.read_u32().ok()? as usize;
            r.align(4).ok()?;
            let uris_end = r.pos.checked_add(uris_len)?;
            while r.pos < uris_end && r.pos <= arr_end {
                let uri = r.read_str().ok()?;
                if let Some(path) = file_uri_to_path(&uri) {
                    return Some(path);
                }
            }
            return None;
        }
        r.skip_value(&sig).ok()?;
    }
    None
}

fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let raw = uri
        .strip_prefix("file://localhost")
        .or_else(|| uri.strip_prefix("file://"))?;
    if !raw.starts_with('/') {
        return None;
    }
    let mut bytes = Vec::with_capacity(raw.len());
    let src = raw.as_bytes();
    let mut i = 0;
    while i < src.len() {
        if src[i] == b'%' && i + 2 < src.len() {
            if let (Some(hi), Some(lo)) = (hex_val(src[i + 1]), hex_val(src[i + 2])) {
                bytes.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        bytes.push(src[i]);
        i += 1;
    }
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn connect_session_bus() -> io::Result<UnixStream> {
    if let Ok(addr) = std::env::var("DBUS_SESSION_BUS_ADDRESS") {
        for part in addr.split(';') {
            if let Some(rest) = part.strip_prefix("unix:") {
                for kv in rest.split(',') {
                    if let Some(raw_path) = kv.strip_prefix("path=") {
                        let path = dbus_unescape(raw_path);
                        if let Ok(s) = UnixStream::connect(&path) {
                            return Ok(s);
                        }
                    } else if let Some(raw_abs) = kv.strip_prefix("abstract=") {
                        let abs = dbus_unescape(raw_abs);
                        #[cfg(target_os = "linux")]
                        {
                            use std::os::linux::net::SocketAddrExt;
                            use std::os::unix::net::SocketAddr;
                            if let Ok(sa) = SocketAddr::from_abstract_name(abs.as_bytes()) {
                                if let Ok(s) = UnixStream::connect_addr(&sa) {
                                    return Ok(s);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
        let candidate = PathBuf::from(runtime_dir).join("bus");
        if let Ok(s) = UnixStream::connect(candidate) {
            return Ok(s);
        }
    }
    if let Some(uid) = current_uid_decimal() {
        return UnixStream::connect(format!("/run/user/{uid}/bus"));
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "D-Bus session bus socket not found",
    ))
}

fn dbus_unescape(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(hi), Some(lo)) = (hex_val(b[i + 1]), hex_val(b[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn current_uid_decimal() -> Option<String> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            if let Some(uid) = rest.split_whitespace().next() {
                return Some(uid.to_string());
            }
        }
    }
    None
}

fn sasl_auth_external(stream: &mut UnixStream) -> io::Result<()> {
    let mut line = String::new();
    let uid = current_uid_decimal().unwrap_or_else(|| "1000".to_string());
    let mut hex_uid = String::with_capacity(uid.len() * 2);
    for b in uid.as_bytes() {
        use std::fmt::Write as _;
        let _ = write!(hex_uid, "{b:02x}");
    }
    stream.write_all(format!("\0AUTH EXTERNAL {hex_uid}\r\n").as_bytes())?;

    let mut br = BufReader::new(stream.try_clone()?);
    br.read_line(&mut line)?;
    if !line.starts_with("OK ") {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("D-Bus SASL EXTERNAL failed: {}", line.trim()),
        ));
    }
    stream.write_all(b"BEGIN\r\n")?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn build_dbus_message_with_reply_serial(
    msg_type: u8,
    serial: u32,
    path: Option<&str>,
    interface: Option<&str>,
    member: Option<&str>,
    destination: Option<&str>,
    reply_serial: Option<u32>,
    signature: Option<&str>,
    body: &[u8],
) -> Vec<u8> {
    let mut w = DBusWriter::default();
    w.buf.push(b'l'); // little-endian
    w.buf.push(msg_type);
    w.buf.push(0); // flags
    w.buf.push(1); // D-Bus protocol major version 1
    w.buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    w.buf.extend_from_slice(&serial.to_le_bytes());

    w.write_array(8, |hw| {
        if let Some(p) = path {
            write_header_field_str(hw, 1, "o", p);
        }
        if let Some(i) = interface {
            write_header_field_str(hw, 2, "s", i);
        }
        if let Some(m) = member {
            write_header_field_str(hw, 3, "s", m);
        }
        if let Some(rs) = reply_serial {
            hw.write_struct(|sw| {
                sw.write_u8(5);
                sw.write_variant("u", |vw| vw.write_u32(rs));
            });
        }
        if let Some(d) = destination {
            write_header_field_str(hw, 6, "s", d);
        }
        if let Some(sig) = signature {
            hw.write_struct(|sw| {
                sw.write_u8(8);
                sw.write_variant("g", |vw| vw.write_sig(sig));
            });
        }
    });
    w.align(8);
    w.buf.extend_from_slice(body);
    w.finish()
}

#[allow(clippy::too_many_arguments)]
fn build_dbus_message(
    msg_type: u8,
    serial: u32,
    path: Option<&str>,
    interface: Option<&str>,
    member: &str,
    destination: Option<&str>,
    signature: Option<&str>,
    body: &[u8],
) -> Vec<u8> {
    build_dbus_message_with_reply_serial(
        msg_type,
        serial,
        path,
        interface,
        Some(member),
        destination,
        None,
        signature,
        body,
    )
}

fn write_header_field_str(w: &mut DBusWriter, code: u8, sig: &str, val: &str) {
    w.write_struct(|sw| {
        sw.write_u8(code);
        sw.write_variant(sig, |vw| vw.write_str(val));
    });
}

struct DBusMessage {
    msg_type: u8,
    #[cfg_attr(not(test), allow(dead_code))]
    serial: u32,
    path: Option<String>,
    interface: Option<String>,
    member: Option<String>,
    reply_serial: Option<u32>,
    body: Vec<u8>,
}

fn wait_for_reply(
    reader: &mut BufReader<UnixStream>,
    serial: u32,
    queued_signals: &mut Vec<DBusMessage>,
) -> io::Result<DBusMessage> {
    loop {
        let msg = read_dbus_message(reader)?;
        if matches!(msg.msg_type, 2 | 3) && msg.reply_serial == Some(serial) {
            return Ok(msg);
        }
        if msg.msg_type == 4 {
            queued_signals.push(msg);
        }
    }
}

fn read_dbus_message(reader: &mut impl Read) -> io::Result<DBusMessage> {
    let mut head = [0_u8; 16];
    reader.read_exact(&mut head)?;
    if head[0] != b'l' || head[3] != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported D-Bus endianness or version",
        ));
    }
    let msg_type = head[1];
    let body_len = u32::from_le_bytes(head[4..8].try_into().unwrap()) as usize;
    let serial = u32::from_le_bytes(head[8..12].try_into().unwrap());
    let hdr_arr_len = u32::from_le_bytes(head[12..16].try_into().unwrap()) as usize;
    if hdr_arr_len > 256 * 1024 || body_len > 16 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "D-Bus message exceeds size limit",
        ));
    }
    let hdr_pad = (8 - ((16 + hdr_arr_len) % 8)) % 8;
    let mut hdr_buf = vec![0_u8; hdr_arr_len + hdr_pad];
    reader.read_exact(&mut hdr_buf)?;
    let mut body = vec![0_u8; body_len];
    reader.read_exact(&mut body)?;

    let mut path = None;
    let mut interface = None;
    let mut member = None;
    let mut reply_serial = None;

    let mut hr = DBusReader::new(&hdr_buf[..hdr_arr_len]);
    while hr.pos < hdr_arr_len {
        hr.align(8)?;
        let code = hr.read_u8()?;
        let sig = hr.read_sig()?;
        match (code, sig.as_str()) {
            (1, "o") => path = Some(hr.read_str()?),
            (2, "s") => interface = Some(hr.read_str()?),
            (3, "s") => member = Some(hr.read_str()?),
            (5, "u") => reply_serial = Some(hr.read_u32()?),
            _ => hr.skip_value(&sig)?,
        }
    }

    Ok(DBusMessage {
        msg_type,
        serial,
        path,
        interface,
        member,
        reply_serial,
        body,
    })
}

#[derive(Default)]
struct DBusWriter {
    buf: Vec<u8>,
}

impl DBusWriter {
    fn align(&mut self, n: usize) {
        while !self.buf.len().is_multiple_of(n) {
            self.buf.push(0);
        }
    }

    fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn write_u32(&mut self, v: u32) {
        self.align(4);
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_str(&mut self, s: &str) {
        self.write_u32(s.len() as u32);
        self.buf.extend_from_slice(s.as_bytes());
        self.buf.push(0);
    }

    fn write_sig(&mut self, s: &str) {
        self.buf.push(s.len() as u8);
        self.buf.extend_from_slice(s.as_bytes());
        self.buf.push(0);
    }

    fn write_array(&mut self, elem_align: usize, f: impl FnOnce(&mut Self)) {
        self.align(4);
        let len_pos = self.buf.len();
        self.buf.extend_from_slice(&[0_u8; 4]);
        self.align(elem_align);
        let data_start = self.buf.len();
        f(self);
        let arr_len = (self.buf.len() - data_start) as u32;
        self.buf[len_pos..len_pos + 4].copy_from_slice(&arr_len.to_le_bytes());
    }

    fn write_struct(&mut self, f: impl FnOnce(&mut Self)) {
        self.align(8);
        f(self);
    }

    fn write_dict_entry(&mut self, f: impl FnOnce(&mut Self)) {
        self.align(8);
        f(self);
    }

    fn write_variant(&mut self, sig: &str, f: impl FnOnce(&mut Self)) {
        self.write_sig(sig);
        f(self);
    }

    fn finish(self) -> Vec<u8> {
        self.buf
    }
}

struct DBusReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> DBusReader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn align(&mut self, n: usize) -> io::Result<()> {
        let pad = (n - (self.pos % n)) % n;
        let next = self.pos + pad;
        if next > self.buf.len() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated D-Bus padding",
            ));
        }
        self.pos = next;
        Ok(())
    }

    fn read_bytes(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "overflow"))?;
        if end > self.buf.len() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated D-Bus payload",
            ));
        }
        let slice = &self.buf[self.pos..end];
        self.pos = end;
        Ok(slice)
    }

    fn read_u8(&mut self) -> io::Result<u8> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_u32(&mut self) -> io::Result<u32> {
        self.align(4)?;
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes(b.try_into().unwrap()))
    }

    fn read_str(&mut self) -> io::Result<String> {
        let len = self.read_u32()? as usize;
        let b = self.read_bytes(len)?;
        let _nul = self.read_u8()?;
        Ok(String::from_utf8_lossy(b).into_owned())
    }

    fn read_sig(&mut self) -> io::Result<String> {
        let len = self.read_u8()? as usize;
        let b = self.read_bytes(len)?;
        let _nul = self.read_u8()?;
        Ok(String::from_utf8_lossy(b).into_owned())
    }

    fn skip_value(&mut self, sig: &str) -> io::Result<()> {
        let b = sig.as_bytes();
        if b.is_empty() {
            return Ok(());
        }
        match b[0] {
            b'y' => {
                let _ = self.read_u8()?;
            }
            b'n' | b'q' => {
                self.align(2)?;
                let _ = self.read_bytes(2)?;
            }
            b'b' | b'i' | b'u' | b'h' => {
                let _ = self.read_u32()?;
            }
            b'x' | b't' | b'd' => {
                self.align(8)?;
                let _ = self.read_bytes(8)?;
            }
            b's' | b'o' => {
                let _ = self.read_str()?;
            }
            b'g' => {
                let _ = self.read_sig()?;
            }
            b'v' => {
                let inner_sig = self.read_sig()?;
                self.skip_value(&inner_sig)?;
            }
            b'a' => {
                let elem_sig = &sig[1..];
                let elem_align = dbus_type_align(elem_sig);
                let arr_len = self.read_u32()? as usize;
                self.align(elem_align)?;
                let _ = self.read_bytes(arr_len)?;
            }
            b'(' | b'{' => {
                self.align(8)?;
                let inner = &sig[1..sig.len().saturating_sub(1)];
                let mut rest = inner;
                while !rest.is_empty() {
                    let (one, next) = split_one_complete_type(rest)?;
                    self.skip_value(one)?;
                    rest = next;
                }
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unsupported D-Bus signature: {sig}"),
                ));
            }
        }
        Ok(())
    }
}

fn dbus_type_align(sig: &str) -> usize {
    match sig.as_bytes().first().copied().unwrap_or(b'y') {
        b'y' | b'g' | b'v' => 1,
        b'n' | b'q' => 2,
        b'b' | b'i' | b'u' | b'h' | b's' | b'o' | b'a' => 4,
        b'x' | b't' | b'd' | b'(' | b'{' => 8,
        _ => 1,
    }
}

fn split_one_complete_type(sig: &str) -> io::Result<(&str, &str)> {
    let b = sig.as_bytes();
    if b.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "empty sig"));
    }
    match b[0] {
        b'(' | b'{' => {
            let close = if b[0] == b'(' { b')' } else { b'}' };
            let mut depth = 0_usize;
            for (idx, &ch) in b.iter().enumerate() {
                if ch == b[0] {
                    depth += 1;
                } else if ch == close {
                    depth -= 1;
                    if depth == 0 {
                        return Ok((&sig[..=idx], &sig[idx + 1..]));
                    }
                }
            }
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unclosed container sig",
            ))
        }
        b'a' => {
            let (elem, rest) = split_one_complete_type(&sig[1..])?;
            let len = 1 + elem.len();
            Ok((&sig[..len], rest))
        }
        _ => Ok((&sig[..1], &sig[1..])),
    }
}

/// Errors produced by Wayland clipboard operations (`wl-copy` / `wl-paste`).
#[derive(Debug)]
pub enum ClipboardError {
    Io(std::io::Error),
    CommandFailed {
        command: &'static str,
        status: Option<i32>,
        stderr: String,
    },
    Empty,
    InvalidUtf8(std::string::FromUtf8Error),
    ImageError(String),
}

impl fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClipboardError::Io(e) => write!(f, "clipboard I/O error: {e}"),
            ClipboardError::CommandFailed {
                command,
                status,
                stderr,
            } => write!(
                f,
                "{command} failed (status {:?}): {}",
                status,
                stderr.trim()
            ),
            ClipboardError::Empty => write!(f, "clipboard has no matching content"),
            ClipboardError::InvalidUtf8(e) => write!(f, "clipboard text is not valid UTF-8: {e}"),
            ClipboardError::ImageError(e) => write!(f, "clipboard image error: {e}"),
        }
    }
}

impl std::error::Error for ClipboardError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ClipboardError::Io(e) => Some(e),
            ClipboardError::InvalidUtf8(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ClipboardError {
    fn from(e: std::io::Error) -> Self {
        ClipboardError::Io(e)
    }
}

impl From<std::string::FromUtf8Error> for ClipboardError {
    fn from(e: std::string::FromUtf8Error) -> Self {
        ClipboardError::InvalidUtf8(e)
    }
}

fn is_empty_clipboard_stderr(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("nothing is copied")
        || lower.contains("no selection")
        || lower.contains("no suitable type")
}

/// Reads plain UTF-8 text from the Wayland clipboard via `wl-paste`.
pub fn read_clipboard_text() -> Result<String, ClipboardError> {
    let output = Command::new("wl-paste").arg("--no-newline").output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if is_empty_clipboard_stderr(&stderr) {
            return Err(ClipboardError::Empty);
        }
        return Err(ClipboardError::CommandFailed {
            command: "wl-paste",
            status: output.status.code(),
            stderr,
        });
    }
    Ok(String::from_utf8(output.stdout)?)
}

/// Writes UTF-8 text to the Wayland clipboard via `wl-copy`.
pub fn write_clipboard_text(text: &str) -> Result<(), ClipboardError> {
    write_via_wl_copy(&["--type", "text/plain;charset=utf-8"], text.as_bytes())
}

/// Reads an image from the Wayland clipboard via `wl-paste`, returning PNG-encoded bytes.
pub fn read_clipboard_image() -> Result<Vec<u8>, ClipboardError> {
    let list = Command::new("wl-paste").arg("--list-types").output()?;
    if !list.status.success() {
        let stderr = String::from_utf8_lossy(&list.stderr).into_owned();
        if is_empty_clipboard_stderr(&stderr) {
            return Err(ClipboardError::Empty);
        }
        return Err(ClipboardError::CommandFailed {
            command: "wl-paste",
            status: list.status.code(),
            stderr,
        });
    }

    let types_raw = String::from_utf8_lossy(&list.stdout);
    let offered: Vec<&str> = types_raw
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    let preferred = ["image/png", "image/webp", "image/jpeg", "image/jpg"];
    let mime = preferred
        .iter()
        .copied()
        .find(|p| offered.contains(p))
        .or_else(|| offered.iter().copied().find(|t| t.starts_with("image/")))
        .ok_or(ClipboardError::Empty)?;

    let output = Command::new("wl-paste").args(["--type", mime]).output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if is_empty_clipboard_stderr(&stderr) {
            return Err(ClipboardError::Empty);
        }
        return Err(ClipboardError::CommandFailed {
            command: "wl-paste",
            status: output.status.code(),
            stderr,
        });
    }

    if output.stdout.is_empty() {
        return Err(ClipboardError::Empty);
    }

    if mime == "image/png" {
        return Ok(output.stdout);
    }

    let img = image::load_from_memory(&output.stdout)
        .map_err(|e| ClipboardError::ImageError(e.to_string()))?;
    let mut png = Cursor::new(Vec::new());
    img.write_to(&mut png, ImageFormat::Png)
        .map_err(|e| ClipboardError::ImageError(e.to_string()))?;
    Ok(png.into_inner())
}

/// Writes PNG image bytes to the Wayland clipboard via `wl-copy`.
pub fn write_clipboard_image(png_bytes: &[u8]) -> Result<(), ClipboardError> {
    if png_bytes.is_empty() {
        return Err(ClipboardError::Empty);
    }
    write_via_wl_copy(&["--type", "image/png"], png_bytes)
}

fn write_via_wl_copy(args: &[&str], payload: &[u8]) -> Result<(), ClipboardError> {
    let mut child = Command::new("wl-copy")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(payload)?;
    }

    let status = child.wait()?;
    if !status.success() {
        return Err(ClipboardError::CommandFailed {
            command: "wl-copy",
            status: status.code(),
            stderr: String::new(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn file_uri_decoding_handles_spaces_localhost_utf8_and_non_file() {
        assert_eq!(
            file_uri_to_path("file:///tmp/my%20diagram.omadraw"),
            Some(PathBuf::from("/tmp/my diagram.omadraw"))
        );
        assert_eq!(
            file_uri_to_path("file://localhost/home/user/caf%C3%A9.png"),
            Some(PathBuf::from("/home/user/café.png"))
        );
        assert_eq!(file_uri_to_path("https://example.com/a.png"), None);
    }

    #[test]
    fn portal_response_decoding_skips_extra_dict_entries_and_handles_cancel() {
        let mut ok_body = DBusWriter::default();
        ok_body.write_u32(0); // success
        ok_body.write_array(8, |aw| {
            aw.write_dict_entry(|dw| {
                dw.write_str("current_filter");
                dw.write_variant("(sa(us))", |vw| {
                    vw.write_struct(|sw| {
                        sw.write_str("Omadraw");
                        sw.write_array(8, |pw| {
                            pw.write_struct(|p| {
                                p.write_u32(0);
                                p.write_str("*.omadraw");
                            });
                        });
                    });
                });
            });
            aw.write_dict_entry(|dw| {
                dw.write_str("uris");
                dw.write_variant("as", |vw| {
                    vw.write_array(4, |uw| uw.write_str("file:///tmp/out%201.omadraw"));
                });
            });
        });
        assert_eq!(
            parse_portal_response(&ok_body.finish()),
            Some(PathBuf::from("/tmp/out 1.omadraw"))
        );

        let mut cancel_body = DBusWriter::default();
        cancel_body.write_u32(1);
        cancel_body.write_array(8, |_| {});
        assert_eq!(parse_portal_response(&cancel_body.finish()), None);
    }

    #[test]
    fn dbus_file_chooser_roundtrip_over_mock_unix_socket() {
        let dir = tempfile::tempdir().unwrap();
        let sock_path = dir.path().join("mock_bus.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();

        let srv = std::thread::spawn(move || {
            let (mut srv_stream, _) = listener.accept().unwrap();
            let mut br = BufReader::new(srv_stream.try_clone().unwrap());

            // Consume leading NUL byte + SASL AUTH EXTERNAL + BEGIN
            let mut nul = [0_u8; 1];
            br.read_exact(&mut nul).unwrap();
            let mut auth_line = String::new();
            br.read_line(&mut auth_line).unwrap();
            assert!(auth_line.starts_with("AUTH EXTERNAL "));
            srv_stream.write_all(b"OK 0123456789abcdef\r\n").unwrap();
            let mut begin_line = String::new();
            br.read_line(&mut begin_line).unwrap();
            assert_eq!(begin_line, "BEGIN\r\n");

            // 1. Hello -> return ":1.99"
            let m_hello = read_dbus_message(&mut br).unwrap();
            assert_eq!(m_hello.member.as_deref(), Some("Hello"));
            let mut hello_body = DBusWriter::default();
            hello_body.write_str(":1.99");
            let r_hello = build_dbus_message_with_reply_serial(
                2,
                1,
                None,
                None,
                None,
                None,
                Some(m_hello.serial),
                Some("s"),
                &hello_body.finish(),
            );
            srv_stream.write_all(&r_hello).unwrap();

            // 2. AddMatch
            let m_match = read_dbus_message(&mut br).unwrap();
            assert_eq!(m_match.member.as_deref(), Some("AddMatch"));
            let r_match = build_dbus_message_with_reply_serial(
                2,
                2,
                None,
                None,
                None,
                None,
                Some(m_match.serial),
                None,
                &[],
            );
            srv_stream.write_all(&r_match).unwrap();

            // 3. SaveFile -> return handle object path and emit Request.Response signal
            let m_save = read_dbus_message(&mut br).unwrap();
            assert_eq!(m_save.member.as_deref(), Some("SaveFile"));
            let mut dr = DBusReader::new(&m_save.body);
            let _parent = dr.read_str().unwrap();
            let title = dr.read_str().unwrap();
            assert_eq!(title, "Save File");

            let handle_path = "/org/freedesktop/portal/desktop/request/1_99/mock_tok";
            let mut save_reply = DBusWriter::default();
            save_reply.write_str(handle_path);
            let r_save = build_dbus_message_with_reply_serial(
                2,
                3,
                None,
                None,
                None,
                None,
                Some(m_save.serial),
                Some("o"),
                &save_reply.finish(),
            );
            srv_stream.write_all(&r_save).unwrap();

            let mut sig_body = DBusWriter::default();
            sig_body.write_u32(0);
            sig_body.write_array(8, |aw| {
                aw.write_dict_entry(|dw| {
                    dw.write_str("uris");
                    dw.write_variant("as", |vw| {
                        vw.write_array(4, |uw| uw.write_str("file:///tmp/my%20diagram.omadraw"));
                    });
                });
            });
            let sig = build_dbus_message_with_reply_serial(
                4,
                4,
                Some(handle_path),
                Some("org.freedesktop.portal.Request"),
                Some("Response"),
                None,
                None,
                Some("ua{sv}"),
                &sig_body.finish(),
            );
            srv_stream.write_all(&sig).unwrap();
        });

        let client = UnixStream::connect(&sock_path).unwrap();
        let chosen = run_file_chooser(
            Some(client),
            FileChooserRequest::Save {
                title: "Save File",
                default_name: "drawing.omadraw",
                filters: &[("Omadraw", &["omadraw"])],
            },
        );
        srv.join().unwrap();
        assert_eq!(chosen, Some(PathBuf::from("/tmp/my diagram.omadraw")));
    }
}
