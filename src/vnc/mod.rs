pub mod typing;

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

mod ws;

/// RFB / VNC Client connection state
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VncStatus {
    Disconnected { error: Option<String> },
    Connecting { message: String },
    Connected { width: u32, height: u32, name: String },
}

/// Shared virtual VGA framebuffer holding raw RGBA pixels from QEMU/Xen Dom0
pub struct VncFramebuffer {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub dirty: bool,
    pub version: u64,
}

impl VncFramebuffer {
    pub fn new(w: u32, h: u32) -> Self {
        let size = (w * h * 4) as usize;
        let mut pixels = vec![0u8; size];
        // Initialize with dark blue-grey Xen boot screen
        for i in (0..size).step_by(4) {
            pixels[i] = 15;     // R
            pixels[i + 1] = 20; // G
            pixels[i + 2] = 28; // B
            pixels[i + 3] = 255;// A
        }
        Self {
            width: w,
            height: h,
            pixels,
            dirty: true,
            version: 1,
        }
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if self.width == w && self.height == h {
            return;
        }
        self.width = w;
        self.height = h;
        let size = (w * h * 4) as usize;
        self.pixels.resize(size, 0);
        self.dirty = true;
        self.version += 1;
    }

    pub fn copy_rect(&mut self, src_x: u16, src_y: u16, dst_x: u16, dst_y: u16, w: u16, h: u16) {
        let bpp = 4;
        let stride = (self.width * 4) as usize;
        // Handle copy order to prevent overwriting overlapping regions
        if dst_y > src_y {
            for row in (0..h).rev() {
                let s_y = (src_y + row) as usize;
                let d_y = (dst_y + row) as usize;
                if s_y >= self.height as usize || d_y >= self.height as usize {
                    continue;
                }
                let s_start = s_y * stride + (src_x as usize) * bpp;
                let d_start = d_y * stride + (dst_x as usize) * bpp;
                let len = (w as usize) * bpp;
                if s_start + len <= self.pixels.len() && d_start + len <= self.pixels.len() {
                    let mut tmp = vec![0u8; len];
                    tmp.copy_from_slice(&self.pixels[s_start..s_start + len]);
                    self.pixels[d_start..d_start + len].copy_from_slice(&tmp);
                }
            }
        } else {
            for row in 0..h {
                let s_y = (src_y + row) as usize;
                let d_y = (dst_y + row) as usize;
                if s_y >= self.height as usize || d_y >= self.height as usize {
                    continue;
                }
                let s_start = s_y * stride + (src_x as usize) * bpp;
                let d_start = d_y * stride + (dst_x as usize) * bpp;
                let len = (w as usize) * bpp;
                if s_start + len <= self.pixels.len() && d_start + len <= self.pixels.len() {
                    let mut tmp = vec![0u8; len];
                    tmp.copy_from_slice(&self.pixels[s_start..s_start + len]);
                    self.pixels[d_start..d_start + len].copy_from_slice(&tmp);
                }
            }
        }
        self.dirty = true;
        self.version += 1;
    }
}

pub enum VncCommand {
    Key { down: bool, keysym: u32 },
    /// Text copied on this PC, for the remote clipboard
    CutText(String),
    /// Physical key as an XT scancode (QEMU Extended Key Event), layout independent
    ScanKey { down: bool, xt: u32 },
    Pointer { button_mask: u8, x: u16, y: u16 },
    /// Text to type, one character at a time
    Type(Vec<typing::Strokes>),
    StopTyping,
    SendCad,
    Disconnect,
}

/// Where the console comes from.
pub enum VncTarget {
    /// XAPI console: HTTP CONNECT to the host's console location, session cookie
    Xapi { host: String, port: u16, console_location: String, session_id: String },
    /// Proxmox VE: `vncproxy` / `vncshell` ticket, RFB inside a websocket,
    /// VNC authentication with the ticket. `path` = `/nodes/<n>/qemu/<id>`,
    /// `/nodes/<n>/lxc/<id>` or `/nodes/<n>` (node shell).
    Pve { api: crate::pve::api::Api, path: String },
    /// A VNC server reached directly ("Remote" tab), optional VNC password
    Direct { host: String, port: u16, password: String },
}

/// Longest clipboard text taken from a server.
const MAX_CUT_TEXT: usize = 16 * 1024 * 1024;

/// RFB ClientCutText: Latin-1 text (other characters become '?'), lines ended by LF.
fn cut_text_msg(t: &str) -> Vec<u8> {
    let text: Vec<u8> = t.replace("\r\n", "\n").chars().map(|c| u8::try_from(c as u32).unwrap_or(b'?')).collect();
    let mut m = vec![6, 0, 0, 0];
    m.extend((text.len() as u32).to_be_bytes());
    m.extend(text);
    m
}

pub struct VncSession {
    pub vm_ref: String,
    pub status: Arc<Mutex<VncStatus>>,
    pub framebuffer: Arc<Mutex<VncFramebuffer>>,
    tx: Sender<VncCommand>,
    /// Text copied on the remote machine, not taken yet
    cut_text: Arc<Mutex<Option<String>>>,
    running: Arc<AtomicBool>,
    /// Server confirmed the QEMU Extended Key Event pseudo-encoding (-258)
    ext_keys: Arc<AtomicBool>,
    /// Characters still to type
    typing: Arc<AtomicUsize>,
}

impl VncSession {
    pub fn new(
        vm_ref: String,
        host: String,
        port: u16,
        console_location: String,
        session_id: String,
    ) -> Self {
        Self::new_target(vm_ref, VncTarget::Xapi { host, port, console_location, session_id })
    }

    pub fn new_target(vm_ref: String, target: VncTarget) -> Self {
        let message = match &target {
            VncTarget::Xapi { host, port, .. } => format!("Connecting to XenServer VGA at {}:{}...", host, port),
            VncTarget::Pve { path, .. } => format!("Opening Proxmox console {}...", path),
            VncTarget::Direct { host, port, .. } => format!("Connecting to {}:{} (VNC)...", host, port),
        };
        let status = Arc::new(Mutex::new(VncStatus::Connecting { message }));
        let framebuffer = Arc::new(Mutex::new(VncFramebuffer::new(1024, 768)));
        let (tx, rx) = channel::<VncCommand>();
        let running = Arc::new(AtomicBool::new(true));
        let ext_keys = Arc::new(AtomicBool::new(false));
        let thread_ext_keys = Arc::clone(&ext_keys);
        let typing = Arc::new(AtomicUsize::new(0));
        let thread_typing = Arc::clone(&typing);
        let cut_text = Arc::new(Mutex::new(None));
        let thread_cut_text = Arc::clone(&cut_text);

        let thread_status = Arc::clone(&status);
        let thread_fb = Arc::clone(&framebuffer);
        let thread_running = Arc::clone(&running);

        thread::spawn(move || {
            run_vnc_client(
                target,
                thread_status,
                thread_fb,
                rx,
                thread_running,
                thread_ext_keys,
                thread_cut_text,
                thread_typing,
            );
        });

        Self {
            vm_ref,
            status,
            framebuffer,
            tx,
            running,
            ext_keys,
            cut_text,
            typing,
        }
    }

    /// True when the server accepts raw scancodes (guest applies its own layout).
    pub fn supports_scancodes(&self) -> bool {
        self.ext_keys.load(Ordering::Relaxed)
    }

    pub fn send_scancode(&self, down: bool, xt: u32) {
        let _ = self.tx.send(VncCommand::ScanKey { down, xt });
    }

    pub fn send_key(&self, down: bool, keysym: u32) {
        let _ = self.tx.send(VncCommand::Key { down, keysym });
    }

    /// Type a text, after the one being typed if any.
    pub fn type_text(&self, text: Vec<typing::Strokes>) {
        self.typing.fetch_add(text.len(), Ordering::Relaxed);
        let _ = self.tx.send(VncCommand::Type(text));
    }

    /// Characters still to type.
    pub fn typing_left(&self) -> usize {
        self.typing.load(Ordering::Relaxed)
    }

    pub fn stop_typing(&self) {
        let _ = self.tx.send(VncCommand::StopTyping);
    }

    pub fn send_cut_text(&self, text: &str) {
        let _ = self.tx.send(VncCommand::CutText(text.to_string()));
    }

    /// Text just copied on the remote machine.
    pub fn take_cut_text(&self) -> Option<String> {
        self.cut_text.lock().ok()?.take()
    }

    pub fn send_cad(&self) {
        let _ = self.tx.send(VncCommand::SendCad);
    }

    pub fn send_pointer(&self, button_mask: u8, x: u16, y: u16) {
        let _ = self.tx.send(VncCommand::Pointer { button_mask, x, y });
    }

    pub fn disconnect(&self) {
        self.running.store(false, Ordering::Relaxed);
        let _ = self.tx.send(VncCommand::Disconnect);
    }
}

impl Drop for VncSession {
    fn drop(&mut self) {
        self.disconnect();
    }
}

/// Generic Read + Write stream covering both plain TCP and TLS streams
pub(crate) trait ReadWriteStream: Read + Write + Send {}
impl<T: Read + Write + Send> ReadWriteStream for T {}

/// XAPI console: TCP (+TLS on 443), then HTTP CONNECT with the session cookie.
/// Plain TCP to a VNC server (RFB has no TLS of its own: use it over a VPN).
fn connect_direct(host: &str, port: u16) -> Result<Box<dyn ReadWriteStream>, String> {
    if !crate::net::is_safe_host(host) {
        return Err(format!("Refusing VNC connection to invalid host {}", host));
    }
    let tcp = crate::net::tcp_connect(host, port, Duration::from_secs(8))?;
    tcp.set_nodelay(true).ok();
    tcp.set_read_timeout(Some(Duration::from_millis(50))).ok();
    tcp.set_write_timeout(Some(Duration::from_secs(5))).ok();
    Ok(Box::new(tcp))
}

fn connect_xapi(host: String, port: u16, console_location: String, session_id: String) -> Result<Box<dyn ReadWriteStream>, String> {
    if !crate::net::is_safe_host(&host) || session_id.contains(['\r', '\n']) {
        return Err(format!("Refusing console connection: invalid host or session id ({})", host));
    }
    // Resolves hostnames too (the old `addr.parse()` only accepted IP literals).
    let tcp = crate::net::tcp_connect(&host, port, Duration::from_secs(6))?;

    tcp.set_nodelay(true).ok();
    tcp.set_read_timeout(Some(Duration::from_millis(50))).ok();
    tcp.set_write_timeout(Some(Duration::from_secs(5))).ok();

    // Parse path and query from console_location (e.g. /console?uuid=...)
    let path_and_query = if console_location.starts_with("http") {
        if let Some(pos) = console_location.find("/console") {
            console_location[pos..].to_string()
        } else {
            console_location.clone()
        }
    } else if console_location.starts_with('/') {
        console_location.clone()
    } else {
        format!("/{}", console_location)
    };
    if path_and_query.contains(['\r', '\n', ' ']) {
        return Err("Refusing console connection: malformed console location".into());
    }

    if port == 443 {
        // HTTPS TLS Stream
        // Same trust policy as XenAPI (CA validation, or TOFU pinning for self-signed
        // hosts) instead of unconditionally accepting any certificate.
        let mut tls = crate::net::tls_wrap(&host, port, tcp)?;

        // HTTP CONNECT Handshake over TLS
        let http_req = format!(
            "CONNECT {} HTTP/1.0\r\nHost: {}\r\nCookie: session_id={}\r\n\r\n",
            path_and_query, host, session_id
        );
        tls.write_all(http_req.as_bytes())
            .map_err(|e| format!("Failed writing HTTP CONNECT request: {}", e))?;
        tls.flush().ok();

        // Read HTTP response headers until \r\n\r\n
        let mut resp_header = Vec::new();
        let mut byte_buf = [0u8; 1];
        while resp_header.len() < 4096 {
            match tls.read(&mut byte_buf) {
                Ok(1) => {
                    resp_header.push(byte_buf[0]);
                    if resp_header.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }
                Ok(_) => break,
                Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(e) => return Err(format!("Error reading HTTP CONNECT response: {}", e)),
            }
        }

        let resp_str = String::from_utf8_lossy(&resp_header);
        if !resp_str.starts_with("HTTP/1.0 200") && !resp_str.starts_with("HTTP/1.1 200") {
            return Err(format!(
                "XenServer refused console tunnel: {}",
                resp_str.lines().next().unwrap_or("empty response")
            ));
        }

        Ok(Box::new(tls) as Box<dyn ReadWriteStream>)
    } else {
        // Plain HTTP
        let mut stream = tcp;
        let http_req = format!(
            "CONNECT {} HTTP/1.0\r\nHost: {}\r\nCookie: session_id={}\r\n\r\n",
            path_and_query, host, session_id
        );
        stream
            .write_all(http_req.as_bytes())
            .map_err(|e| format!("Failed writing HTTP CONNECT request: {}", e))?;
        stream.flush().ok();

        let mut resp_header = Vec::new();
        let mut byte_buf = [0u8; 1];
        while resp_header.len() < 4096 {
            match stream.read(&mut byte_buf) {
                Ok(1) => {
                    resp_header.push(byte_buf[0]);
                    if resp_header.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }
                Ok(_) => break,
                Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(e) => return Err(format!("Error reading HTTP CONNECT response: {}", e)),
            }
        }

        let resp_str = String::from_utf8_lossy(&resp_header);
        if !resp_str.starts_with("HTTP/1.0 200") && !resp_str.starts_with("HTTP/1.1 200") {
            return Err(format!(
                "XenServer refused console tunnel: {}",
                resp_str.lines().next().unwrap_or("empty response")
            ));
        }

        Ok(Box::new(stream) as Box<dyn ReadWriteStream>)
    }
}

fn run_vnc_client(
    target: VncTarget,
    status: Arc<Mutex<VncStatus>>,
    fb: Arc<Mutex<VncFramebuffer>>,
    rx: Receiver<VncCommand>,
    running: Arc<AtomicBool>,
    ext_keys: Arc<AtomicBool>,
    cut_text: Arc<Mutex<Option<String>>>,
    typing_left: Arc<AtomicUsize>,
) {
    let (connect_res, password) = match target {
        VncTarget::Xapi { host, port, console_location, session_id } => (connect_xapi(host, port, console_location, session_id), None),
        VncTarget::Pve { api, path } => match ws::connect_pve(&api, &path) {
            Ok((stream, ticket)) => (Ok(stream), Some(ticket)),
            Err(e) => (Err(e), None),
        },
        VncTarget::Direct { host, port, password } => (connect_direct(&host, port), Some(password).filter(|p| !p.is_empty())),
    };

    let mut stream = match connect_res {
        Ok(s) => s,
        Err(err) => {
            if let Ok(mut st) = status.lock() {
                *st = VncStatus::Disconnected { error: Some(err) };
            }
            return;
        }
    };

    if let Ok(mut st) = status.lock() {
        *st = VncStatus::Connecting {
            message: "Negotiating RFB 3.8 protocol with XenServer VGA...".to_string(),
        };
    }

    // --- RFB PROTOCOL HANDSHAKE ---
    // 1. Version exchange: read 12 bytes e.g. "RFB 003.008\n"
    let mut version_buf = [0u8; 12];
    if let Err(e) = read_exact_with_timeout(&mut stream, &mut version_buf, &running) {
        if let Ok(mut st) = status.lock() {
            *st = VncStatus::Disconnected {
                error: Some(format!("Failed reading RFB server version: {}", e)),
            };
        }
        return;
    }

    // Version negotiation: VM consoles (QEMU) speak 3.8, the dom0 text console
    // (vncterm) speaks 3.3, which has a different security handshake.
    let minor = rfb_minor_version(&version_buf);
    let client_version: &[u8] = match minor {
        Some(m) if m >= 8 => b"RFB 003.008\n",
        Some(7) => b"RFB 003.007\n",
        _ => b"RFB 003.003\n",
    };
    let minor = minor.map(|m| m.min(8)).unwrap_or(3);
    if let Err(e) = stream.write_all(client_version) {
        if let Ok(mut st) = status.lock() {
            *st = VncStatus::Disconnected {
                error: Some(format!("Failed sending RFB client version: {}", e)),
            };
        }
        return;
    }
    stream.flush().ok();

    // 2. Security handshake
    if let Err(e) = rfb_security_handshake(&mut stream, minor, password.as_deref(), &running) {
        if let Ok(mut st) = status.lock() {
            *st = VncStatus::Disconnected { error: Some(e) };
        }
        return;
    }

    // 3. ClientInit: shared-flag = 1
    if let Err(e) = stream.write_all(&[1]) {
        if let Ok(mut st) = status.lock() {
            *st = VncStatus::Disconnected {
                error: Some(format!("Failed sending ClientInit: {}", e)),
            };
        }
        return;
    }
    stream.flush().ok();

    // 4. ServerInit
    let mut s_init = [0u8; 24];
    if let Err(e) = read_exact_with_timeout(&mut stream, &mut s_init, &running) {
        if let Ok(mut st) = status.lock() {
            *st = VncStatus::Disconnected {
                error: Some(format!("Failed reading ServerInit: {}", e)),
            };
        }
        return;
    }

    let fb_width = u16::from_be_bytes([s_init[0], s_init[1]]) as u32;
    let fb_height = u16::from_be_bytes([s_init[2], s_init[3]]) as u32;
    // Bytes 4..20 are the server's pixel format: replaced below by SetPixelFormat.
    let name_len = u32::from_be_bytes([s_init[20], s_init[21], s_init[22], s_init[23]]) as usize;

    let mut name_buf = vec![0u8; name_len];
    read_exact_with_timeout(&mut stream, &mut name_buf, &running).ok();
    let name = String::from_utf8_lossy(&name_buf).to_string();

    // Resize framebuffer
    if let Ok(mut frame) = fb.lock() {
        frame.resize(fb_width, fb_height);
    }

    // Ask for 32-bit little-endian true colour (R<<16 | G<<8 | B), like XenCenter:
    // the dom0 text console (vncterm) may otherwise use a format we cannot decode.
    let pixel_format_msg: [u8; 20] = [
        0, 0, 0, 0, // msg_type = 0 (SetPixelFormat), 3 pad
        32, 24, 0, 1, // bpp, depth, big-endian = 0, true-colour = 1
        0, 255, 0, 255, 0, 255, // red/green/blue max
        16, 8, 0, // red/green/blue shift
        0, 0, 0, // pad
    ];
    stream.write_all(&pixel_format_msg).ok();
    let (bpp, big_endian) = (32u8, false);
    let (red_max, green_max, blue_max) = (255u16, 255u16, 255u16);
    let (red_shift, green_shift, blue_shift) = (16u8, 8u8, 0u8);

    // Set encodings: Raw (0), CopyRect (1), DesktopSize (-223 / 0xFFFFFF21),
    // QEMU Extended Key Event (-258 / 0xFFFFFEFE): lets us send physical scancodes
    // so the guest applies its own keyboard layout instead of QEMU's en-us keymap.
    let encodings_msg: [u8; 20] = [
        2, 0, // msg_type = 2, pad = 0
        0, 4, // count = 4
        0, 0, 0, 0, // Encoding 0: Raw
        0, 0, 0, 1, // Encoding 1: CopyRect
        0xFF, 0xFF, 0xFF, 0x21, // Encoding -223: DesktopSize
        0xFF, 0xFF, 0xFE, 0xFE, // Encoding -258: QEMU Extended Key Event
    ];
    stream.write_all(&encodings_msg).ok();

    // Send initial full screen update request
    send_framebuffer_update_request(&mut stream, 0, 0, 0, fb_width as u16, fb_height as u16).ok();

    if let Ok(mut st) = status.lock() {
        *st = VncStatus::Connected {
            width: fb_width,
            height: fb_height,
            name: name.clone(),
        };
    }

    // --- MAIN RFB EVENT LOOP ---
    let mut current_width = fb_width;
    let mut current_height = fb_height;
    // Why the session ended (shown on the console); None: closed by us
    let mut end_reason: Option<String> = None;
    // Last data from the server / last full refresh asked: a quiet link gets a
    // full update request every few seconds, which also finds a dead socket.
    let mut last_rx = std::time::Instant::now();
    let mut last_refresh = std::time::Instant::now();
    // Text being typed. Slowly: the virtual keyboard holds 16 codes, those in excess are lost.
    let mut to_type: std::collections::VecDeque<typing::Strokes> = Default::default();
    let mut last_typed = std::time::Instant::now();

    'session: while running.load(Ordering::Relaxed) {
        // 1. Process outgoing GUI commands
        while let Ok(cmd) = rx.try_recv() {
            match cmd {
                VncCommand::Key { down, keysym } => {
                    let key_msg: [u8; 8] = [
                        4,
                        if down { 1 } else { 0 },
                        0,
                        0,
                        (keysym >> 24) as u8,
                        (keysym >> 16) as u8,
                        (keysym >> 8) as u8,
                        keysym as u8,
                    ];
                    stream.write_all(&key_msg).ok();
                    stream.flush().ok();
                }
                VncCommand::ScanKey { down, xt } => {
                    if ext_keys.load(Ordering::Relaxed) {
                        stream.write_all(&qemu_ext_key_msg(down, 0, xt)).ok();
                        stream.flush().ok();
                    }
                }
                VncCommand::CutText(t) => {
                    stream.write_all(&cut_text_msg(&t)).ok();
                    stream.flush().ok();
                }
                VncCommand::Type(t) => to_type.extend(t),
                VncCommand::StopTyping => {
                    typing_left.fetch_sub(to_type.len(), Ordering::Relaxed);
                    to_type.clear();
                }
                VncCommand::Pointer { button_mask, x, y } => {
                    let ptr_msg: [u8; 6] = [
                        5,
                        button_mask,
                        (x >> 8) as u8,
                        x as u8,
                        (y >> 8) as u8,
                        y as u8,
                    ];
                    stream.write_all(&ptr_msg).ok();
                    stream.flush().ok();
                }
                VncCommand::SendCad if ext_keys.load(Ordering::Relaxed) => {
                    // Ctrl (0x1D), Alt (0x38), Delete (E0 53 -> 0xD3) as scancodes
                    for (down, xt) in [(true, 0x1D), (true, 0x38), (true, 0xD3), (false, 0xD3), (false, 0x38), (false, 0x1D)] {
                        stream.write_all(&qemu_ext_key_msg(down, 0, xt)).ok();
                    }
                    stream.flush().ok();
                }
                VncCommand::SendCad => {
                    // Send CAD sequence: Ctrl down, Alt down, Del down, Del up, Alt up, Ctrl up
                    let cad_keys: [(bool, u32); 6] = [
                        (true, 0xFFE3),  // Ctrl down
                        (true, 0xFFE9),  // Alt down
                        (true, 0xFFFF),  // Delete down
                        (false, 0xFFFF), // Delete up
                        (false, 0xFFE9), // Alt up
                        (false, 0xFFE3), // Ctrl up
                    ];
                    for (down, k) in cad_keys {
                        let key_msg: [u8; 8] = [
                            4,
                            if down { 1 } else { 0 },
                            0,
                            0,
                            (k >> 24) as u8,
                            (k >> 16) as u8,
                            (k >> 8) as u8,
                            k as u8,
                        ];
                        stream.write_all(&key_msg).ok();
                    }
                    stream.flush().ok();
                }
                VncCommand::Disconnect => {
                    running.store(false, Ordering::Relaxed);
                    break;
                }
            }
        }

        if last_typed.elapsed() >= Duration::from_millis(40) {
            if let Some(ch) = to_type.pop_front() {
                for s in ch {
                    match s {
                        typing::Stroke::Scan(down, xt) => stream.write_all(&qemu_ext_key_msg(down, 0, xt)).ok(),
                        typing::Stroke::Sym(down, k) => {
                            let mut m = vec![4, down as u8, 0, 0];
                            m.extend(k.to_be_bytes());
                            stream.write_all(&m).ok()
                        }
                    };
                }
                stream.flush().ok();
                last_typed = std::time::Instant::now();
                typing_left.fetch_sub(1, Ordering::Relaxed);
            }
        }

        // 2. Read incoming server messages
        let mut msg_type_buf = [0u8; 1];
        match stream.read(&mut msg_type_buf) {
            Ok(1) => {
                last_rx = std::time::Instant::now();
                let msg_type = msg_type_buf[0];
                match msg_type {
                    0 => {
                        // FramebufferUpdate
                        let mut update_hdr = [0u8; 3]; // 1 pad, 2 rect_count
                        if let Err(e) = read_exact_with_timeout(&mut stream, &mut update_hdr, &running) {
                            end_reason = Some(e);
                            break 'session;
                        }
                        let rect_count = u16::from_be_bytes([update_hdr[1], update_hdr[2]]);

                        for _ in 0..rect_count {
                            let mut rect_hdr = [0u8; 12];
                            if let Err(e) = read_exact_with_timeout(&mut stream, &mut rect_hdr, &running) {
                                end_reason = Some(e);
                                break 'session;
                            }
                            let rx = u16::from_be_bytes([rect_hdr[0], rect_hdr[1]]);
                            let ry = u16::from_be_bytes([rect_hdr[2], rect_hdr[3]]);
                            let rw = u16::from_be_bytes([rect_hdr[4], rect_hdr[5]]);
                            let rh = u16::from_be_bytes([rect_hdr[6], rect_hdr[7]]);
                            let encoding = i32::from_be_bytes([
                                rect_hdr[8],
                                rect_hdr[9],
                                rect_hdr[10],
                                rect_hdr[11],
                            ]);

                            if encoding == 0 {
                                // Raw Encoding
                                let bytes_per_pixel = (bpp / 8) as usize;
                                let raw_len = (rw as usize) * (rh as usize) * bytes_per_pixel;
                                let mut raw_data = vec![0u8; raw_len];
                                if let Err(e) = read_exact_with_timeout(&mut stream, &mut raw_data, &running) {
                                    end_reason = Some(e);
                                    break 'session;
                                }

                                if let Ok(mut frame) = fb.lock() {
                                    let fb_w = frame.width as usize;
                                    let fb_h = frame.height as usize;
                                    let stride = fb_w * 4;

                                    for row in 0..(rh as usize) {
                                        let target_y = (ry as usize) + row;
                                        if target_y >= fb_h {
                                            break;
                                        }
                                        for col in 0..(rw as usize) {
                                            let target_x = (rx as usize) + col;
                                            if target_x >= fb_w {
                                                break;
                                            }
                                            let src_idx = (row * (rw as usize) + col) * bytes_per_pixel;
                                            let dst_idx = target_y * stride + target_x * 4;

                                            if src_idx + bytes_per_pixel <= raw_data.len()
                                                && dst_idx + 4 <= frame.pixels.len()
                                            {
                                                let (r, g, b) = if bytes_per_pixel == 4 {
                                                    let pixel_val = if big_endian {
                                                        u32::from_be_bytes([
                                                            raw_data[src_idx],
                                                            raw_data[src_idx + 1],
                                                            raw_data[src_idx + 2],
                                                            raw_data[src_idx + 3],
                                                        ])
                                                    } else {
                                                        u32::from_le_bytes([
                                                            raw_data[src_idx],
                                                            raw_data[src_idx + 1],
                                                            raw_data[src_idx + 2],
                                                            raw_data[src_idx + 3],
                                                        ])
                                                    };
                                                    let r = ((pixel_val >> red_shift) & (red_max as u32)) as u8;
                                                    let g = ((pixel_val >> green_shift) & (green_max as u32)) as u8;
                                                    let b = ((pixel_val >> blue_shift) & (blue_max as u32)) as u8;
                                                    (r, g, b)
                                                } else if bytes_per_pixel == 2 {
                                                    let pixel_val = if big_endian {
                                                        u16::from_be_bytes([raw_data[src_idx], raw_data[src_idx + 1]])
                                                    } else {
                                                        u16::from_le_bytes([raw_data[src_idx], raw_data[src_idx + 1]])
                                                    };
                                                    let r = (((pixel_val >> 11) & 0x1F) * 255 / 31) as u8;
                                                    let g = (((pixel_val >> 5) & 0x3F) * 255 / 63) as u8;
                                                    let b = ((pixel_val & 0x1F) * 255 / 31) as u8;
                                                    (r, g, b)
                                                } else {
                                                    (raw_data[src_idx], raw_data[src_idx], raw_data[src_idx])
                                                };

                                                frame.pixels[dst_idx] = r;
                                                frame.pixels[dst_idx + 1] = g;
                                                frame.pixels[dst_idx + 2] = b;
                                                frame.pixels[dst_idx + 3] = 255;
                                            }
                                        }
                                    }
                                    frame.dirty = true;
                                    frame.version += 1;
                                }
                            } else if encoding == 1 {
                                // CopyRect
                                let mut copy_buf = [0u8; 4];
                                if let Err(e) = read_exact_with_timeout(&mut stream, &mut copy_buf, &running) {
                                    end_reason = Some(e);
                                    break 'session;
                                }
                                let src_x = u16::from_be_bytes([copy_buf[0], copy_buf[1]]);
                                let src_y = u16::from_be_bytes([copy_buf[2], copy_buf[3]]);
                                if let Ok(mut frame) = fb.lock() {
                                    frame.copy_rect(src_x, src_y, rx, ry, rw, rh);
                                }
                            } else if encoding == -258 {
                                // Server supports QEMU Extended Key Event (no payload)
                                ext_keys.store(true, Ordering::Relaxed);
                            } else if encoding == -223 {
                                // DesktopSize Pseudo-Encoding
                                current_width = rw as u32;
                                current_height = rh as u32;
                                if let Ok(mut frame) = fb.lock() {
                                    frame.resize(current_width, current_height);
                                }
                                if let Ok(mut st) = status.lock() {
                                    *st = VncStatus::Connected {
                                        width: current_width,
                                        height: current_height,
                                        name: name.clone(),
                                    };
                                }
                            }
                        }

                        // Request next incremental update
                        send_framebuffer_update_request(
                            &mut stream,
                            1,
                            0,
                            0,
                            current_width as u16,
                            current_height as u16,
                        )
                        .ok();
                    }
                    1 => {
                        // SetColourMapEntries (not used with true colour, but must be consumed)
                        let mut hdr = [0u8; 5]; // 1 pad, 2 first colour, 2 count
                        if let Err(e) = read_exact_with_timeout(&mut stream, &mut hdr, &running) {
                            end_reason = Some(e);
                            break 'session;
                        }
                        let count = u16::from_be_bytes([hdr[3], hdr[4]]) as usize;
                        let mut colours = vec![0u8; count * 6];
                        if let Err(e) = read_exact_with_timeout(&mut stream, &mut colours, &running) {

                            end_reason = Some(e);

                            break 'session;

                        }
                    }
                    2 => {
                        // Bell - ignore
                    }
                    3 => {
                        // ServerCutText
                        let mut cut_hdr = [0u8; 7]; // 3 pad, 4 len
                        if let Err(e) = read_exact_with_timeout(&mut stream, &mut cut_hdr, &running) {

                            end_reason = Some(e);

                            break 'session;

                        }
                        let text_len = u32::from_be_bytes([cut_hdr[3], cut_hdr[4], cut_hdr[5], cut_hdr[6]]) as usize;
                        if text_len > MAX_CUT_TEXT {
                            end_reason = Some(format!("Clipboard text too long ({} bytes)", text_len));
                            break 'session;
                        }
                        let mut text_buf = vec![0u8; text_len];
                        if let Err(e) = read_exact_with_timeout(&mut stream, &mut text_buf, &running) {

                            end_reason = Some(e);

                            break 'session;

                        }
                        // RFB clipboard text is Latin-1
                        if let Ok(mut t) = cut_text.lock() {
                            *t = Some(text_buf.iter().map(|b| *b as char).collect());
                        }
                    }
                    other => {
                        // The length of an unknown message is unknown: the stream is lost.
                        end_reason = Some(format!("Unexpected RFB message type {}", other));
                        break 'session;
                    }
                }
            }
            Ok(_) => {
                // read() returning 0 bytes: the server closed the connection
                // (the VM rebooted or stopped). Looping here froze the console.
                end_reason = Some("The console connection was closed by the server (VM restarting?)".to_string());
                break 'session;
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock => {
                if last_rx.elapsed() > Duration::from_secs(5) && last_refresh.elapsed() > Duration::from_secs(5) {
                    last_refresh = std::time::Instant::now();
                    if let Err(e) = send_framebuffer_update_request(&mut stream, 0, 0, 0, current_width as u16, current_height as u16) {
                        end_reason = Some(format!("Console connection lost: {}", e));
                        break 'session;
                    }
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(e) => {
                end_reason = Some(format!("Console connection lost: {}", e));
                break 'session;
            }
        }
    }

    if let Ok(mut st) = status.lock() {
        *st = VncStatus::Disconnected {
            error: Some(end_reason.unwrap_or_else(|| "VNC session closed".to_string())),
        };
    }
}

/// QEMU Extended Key Event client message (type 255, subtype 0).
/// `xt` is the XT scancode; 0xE0-prefixed keys are encoded as 0x80 | second byte.
fn qemu_ext_key_msg(down: bool, keysym: u32, xt: u32) -> [u8; 12] {
    let mut m = [0u8; 12];
    m[0] = 255;
    m[1] = 0;
    m[2..4].copy_from_slice(&(down as u16).to_be_bytes());
    m[4..8].copy_from_slice(&keysym.to_be_bytes());
    m[8..12].copy_from_slice(&xt.to_be_bytes());
    m
}

fn send_framebuffer_update_request(
    stream: &mut Box<dyn ReadWriteStream>,
    incremental: u8,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
) -> std::io::Result<()> {
    let msg: [u8; 10] = [
        3,
        incremental,
        (x >> 8) as u8,
        x as u8,
        (y >> 8) as u8,
        y as u8,
        (w >> 8) as u8,
        w as u8,
        (h >> 8) as u8,
        h as u8,
    ];
    stream.write_all(&msg)?;
    stream.flush()
}

fn read_exact_with_timeout(
    stream: &mut Box<dyn ReadWriteStream>,
    buf: &mut [u8],
    running: &AtomicBool,
) -> Result<(), String> {
    let mut total_read = 0;
    let mut retries = 0;
    while total_read < buf.len() && running.load(Ordering::Relaxed) {
        match stream.read(&mut buf[total_read..]) {
            Ok(0) => return Err("Connection closed by server".to_string()),
            Ok(n) => {
                total_read += n;
                retries = 0;
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock => {
                // A guest busy rebooting or changing resolution can pause the
                // stream mid-message for a while: allow ~30 s without data.
                retries += 1;
                if retries > 500 {
                    return Err("The console stopped sending data".to_string());
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(format!("Socket read error: {}", e)),
        }
    }
    if total_read == buf.len() {
        Ok(())
    } else {
        Err("Incomplete read".to_string())
    }
}

/// Minor version from the server's "RFB 003.00x\n" greeting.
fn rfb_minor_version(buf: &[u8; 12]) -> Option<u32> {
    if &buf[..4] != b"RFB " {
        return None;
    }
    std::str::from_utf8(&buf[8..11]).ok()?.parse().ok()
}

/// RFB security handshake. Type None (1) is used for XAPI (the HTTP CONNECT is
/// authenticated by the session cookie); type VNC Authentication (2) when a
/// password is given (Proxmox: the vncproxy ticket).
/// 3.3: the server picks the type (u32); 3.7/3.8: the client picks from a list.
/// SecurityResult: always after VNC auth, after None only in 3.8.
fn rfb_security_handshake(stream: &mut Box<dyn ReadWriteStream>, minor: u32, password: Option<&str>, running: &AtomicBool) -> Result<(), String> {
    let read_reason = |stream: &mut Box<dyn ReadWriteStream>| -> String {
        let mut len_buf = [0u8; 4];
        if read_exact_with_timeout(stream, &mut len_buf, running).is_err() {
            return "no reason given".into();
        }
        let len = (u32::from_be_bytes(len_buf) as usize).min(4096);
        let mut reason = vec![0u8; len];
        read_exact_with_timeout(stream, &mut reason, running).ok();
        String::from_utf8_lossy(&reason).into_owned()
    };

    let chosen: u8 = if minor < 7 {
        let mut t = [0u8; 4];
        read_exact_with_timeout(stream, &mut t, running).map_err(|e| format!("Failed reading security type: {}", e))?;
        match u32::from_be_bytes(t) {
            0 => return Err(format!("RFB error: {}", read_reason(stream))),
            1 => 1,
            2 if password.is_some() => 2,
            other => return Err(format!("Unsupported security type: {}", other)),
        }
    } else {
        let mut n = [0u8; 1];
        read_exact_with_timeout(stream, &mut n, running).map_err(|e| format!("Failed reading security types count: {}", e))?;
        if n[0] == 0 {
            return Err(format!("RFB error: {}", read_reason(stream)));
        }
        let mut types = vec![0u8; n[0] as usize];
        read_exact_with_timeout(stream, &mut types, running).map_err(|e| format!("Failed reading security types: {}", e))?;
        let pick = if types.contains(&1) {
            1
        } else if types.contains(&2) && password.is_some() {
            2
        } else {
            return Err(format!("Unsupported security types: {:?}", types));
        };
        stream.write_all(&[pick]).map_err(|e| format!("Failed selecting security type: {}", e))?;
        stream.flush().ok();
        pick
    };

    if chosen == 2 {
        let mut challenge = [0u8; 16];
        read_exact_with_timeout(stream, &mut challenge, running).map_err(|e| format!("Failed reading VNC challenge: {}", e))?;
        let response = vnc_auth_response(password.unwrap_or(""), &challenge);
        stream.write_all(&response).map_err(|e| format!("Failed sending VNC response: {}", e))?;
        stream.flush().ok();
    }
    if chosen == 2 || minor >= 8 {
        let mut r = [0u8; 4];
        read_exact_with_timeout(stream, &mut r, running).map_err(|e| format!("Failed reading security result: {}", e))?;
        let code = u32::from_be_bytes(r);
        if code != 0 {
            let reason = if minor >= 8 { read_reason(stream) } else { "authentication failed".into() };
            return Err(format!("Security handshake failed: error code {} ({})", code, reason));
        }
    }
    Ok(())
}

/// VNC Authentication: DES-encrypt the 16-byte challenge with the password
/// (first 8 bytes, zero padded, each byte bit-reversed, as in RealVNC/noVNC).
fn vnc_auth_response(password: &str, challenge: &[u8; 16]) -> [u8; 16] {
    use des::cipher::{BlockEncrypt, KeyInit};
    let mut key = [0u8; 8];
    for (k, b) in key.iter_mut().zip(password.bytes()) {
        *k = b.reverse_bits();
    }
    let cipher = des::Des::new(&key.into());
    let mut out = *challenge;
    for block in out.chunks_exact_mut(8) {
        cipher.encrypt_block(des::cipher::generic_array::GenericArray::from_mut_slice(block));
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn vnc_auth_des() {
        // RFC 6143 VNC Authentication, checked against the classic vncpasswd algorithm:
        // key "password" bit-reversed, DES-ECB over each 8-byte half of the challenge.
        let ch = [0u8; 16];
        let r = super::vnc_auth_response("password", &ch);
        assert_eq!(&r[..8], &r[8..], "same plaintext blocks give the same ciphertext (ECB)");
        assert_ne!(r, ch);
        // Only the first 8 password bytes count
        assert_eq!(super::vnc_auth_response("password-and-more", &ch), r);
        assert_ne!(super::vnc_auth_response("passwore", &ch), r);
    }

    #[test]
    fn vnc_auth_known_vector() {
        // vncpasswd obfuscation uses the same DES as VNC auth with the fixed key
        // 17 52 6b 06 23 4e 58 07: "password" is stored as dbd83cfd727a1458.
        let key = "\x17\x52\x6b\x06\x23\x4e\x58\x07";
        let mut ch = [0u8; 16];
        ch[..8].copy_from_slice(b"password");
        ch[8..].copy_from_slice(b"password");
        let r = super::vnc_auth_response(key, &ch);
        assert_eq!(&r[..8], &[0xdb, 0xd8, 0x3c, 0xfd, 0x72, 0x7a, 0x14, 0x58]);
    }

    #[test]
    fn rfb_version_parse() {
        assert_eq!(super::rfb_minor_version(b"RFB 003.008\n"), Some(8));
        assert_eq!(super::rfb_minor_version(b"RFB 003.003\n"), Some(3));
        assert_eq!(super::rfb_minor_version(b"RFB 004.001\n"), Some(1));
        assert_eq!(super::rfb_minor_version(b"HTTP/1.1 200"), None);
    }

    use super::*;

    #[test]
    fn test_qemu_ext_key_msg() {
        let m = qemu_ext_key_msg(true, 0, 0xB8);
        assert_eq!(m, [255, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0xB8]);
        let m = qemu_ext_key_msg(false, 0x40, 0x10);
        assert_eq!(m, [255, 0, 0, 0, 0, 0, 0, 0x40, 0, 0, 0, 0x10]);
    }

    #[test]
    fn test_vnc_framebuffer_new() {
        let fb = VncFramebuffer::new(800, 600);
        assert_eq!(fb.width, 800);
        assert_eq!(fb.height, 600);
        assert_eq!(fb.pixels.len(), 800 * 600 * 4);
        assert!(fb.dirty);
        assert_eq!(fb.pixels[0], 15);
        assert_eq!(fb.pixels[1], 20);
        assert_eq!(fb.pixels[2], 28);
        assert_eq!(fb.pixels[3], 255);
    }

    #[test]
    fn test_vnc_framebuffer_resize() {
        let mut fb = VncFramebuffer::new(640, 480);
        fb.resize(1024, 768);
        assert_eq!(fb.width, 1024);
        assert_eq!(fb.height, 768);
        assert_eq!(fb.pixels.len(), 1024 * 768 * 4);
        assert!(fb.dirty);
        assert_eq!(fb.version, 2);
    }

    #[test]
    fn test_vnc_framebuffer_copy_rect() {
        let mut fb = VncFramebuffer::new(100, 100);
        // Paint a small 10x10 white square at (0, 0)
        for y in 0..10 {
            for x in 0..10 {
                let idx = (y * 100 + x) * 4;
                fb.pixels[idx] = 255;
                fb.pixels[idx + 1] = 255;
                fb.pixels[idx + 2] = 255;
                fb.pixels[idx + 3] = 255;
            }
        }
        // Copy rectangle from (0, 0) to (50, 50)
        fb.copy_rect(0, 0, 50, 50, 10, 10);
        // Check destination pixel at (50, 50)
        let dst_idx = (50 * 100 + 50) * 4;
        assert_eq!(fb.pixels[dst_idx], 255);
        assert_eq!(fb.pixels[dst_idx + 1], 255);
        assert_eq!(fb.pixels[dst_idx + 2], 255);
        assert_eq!(fb.pixels[dst_idx + 3], 255);
    }
}


#[cfg(test)]
mod cut_text_tests {
    #[test]
    fn clipboard_text_is_latin1() {
        assert_eq!(super::cut_text_msg("a\r\n\u{e8}\u{20ac}"), [6, 0, 0, 0, 0, 0, 0, 4, b'a', b'\n', 0xe8, b'?']);
    }
}
