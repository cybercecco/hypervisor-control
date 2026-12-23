//! Remote Desktop (RDP) inside the console tab, built on IronRDP.
//!
//! An [`RdpSession`] mirrors [`crate::vnc::VncSession`]: the same framebuffer
//! and status types, so the console paints either one the same way. The
//! IronRDP client runs on its own thread (a single-threaded Tokio runtime:
//! the client future is not `Send`) and turns every decoded image into the
//! shared RGBA framebuffer.
//!
//! Security: TLS with CredSSP (NLA). A certificate signed by a trusted CA for
//! that name is accepted; a self-signed one (the usual case for Windows VMs)
//! is pinned on first use in `known_hosts.json`, exactly like the XAPI hosts:
//! the first time the console asks the user to verify its fingerprint, and a
//! later change aborts the connection.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use ironrdp::pdu::input::fast_path::{FastPathInputEvent, KeyboardFlags};
use ironrdp::pdu::input::mouse::PointerFlags;
use ironrdp::pdu::input::MousePdu;
use ironrdp_client::config::{ConfigBuilder, Destination};
use ironrdp_client::rdp::{RdpClient, RdpInputEvent, RdpInputSender, RdpOutputEvent};

use crate::vnc::{VncFramebuffer, VncStatus};

pub const RDP_PORT: u16 = 3389;

/// What a console needs to open an RDP session.
#[derive(Clone)]
pub struct RdpTarget {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub domain: String,
    pub width: u16,
    pub height: u16,
}

pub struct RdpSession {
    pub status: Arc<Mutex<VncStatus>>,
    pub framebuffer: Arc<Mutex<VncFramebuffer>>,
    input: RdpInputSender,
    buttons: Mutex<u8>,
    last_pos: Mutex<(u16, u16)>,
    running: Arc<AtomicBool>,
    /// Size last asked of the server, to send a resize only when it changes
    asked_size: Mutex<(u16, u16)>,
    /// host:port, key of `NO_RESIZE`
    endpoint: String,
    /// When the server reported the logon complete
    logged_in: Arc<Mutex<Option<Instant>>>,
}

/// Servers (host:port) that could not change size in-session, until the app closes. There the
/// client library opens a NEW session to resize: a second logon, and a second Duo / MFA request.
static NO_RESIZE: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Time left to the server after the logon (profile, desktop) before a size change. The library
/// waits only 3 s for the answer, then logs on again.
const RESIZE_AFTER_LOGON: Duration = Duration::from_secs(5);

/// A size change is safe: the logon is over (no MFA prompt pending) and the server supports it.
fn resize_allowed(logged_in: Option<Instant>, now: Instant, refused: bool) -> bool {
    !refused && logged_in.is_some_and(|t| now.saturating_duration_since(t) >= RESIZE_AFTER_LOGON)
}

/// Even width, both sides in 200..=8192 (MS-RDPEDISP limits).
pub fn rdp_size(w: f32, h: f32) -> (u16, u16) {
    let w = (w.round() as i64).clamp(200, 8192) as u16 & !1;
    let h = (h.round() as i64).clamp(200, 8192) as u16;
    (w, h)
}

impl RdpSession {
    pub fn new(target: RdpTarget) -> Result<Self, String> {
        let status = Arc::new(Mutex::new(VncStatus::Connecting { message: format!("Connecting to {} (RDP)...", target.host) }));
        let framebuffer = Arc::new(Mutex::new(VncFramebuffer::new(target.width as u32, target.height as u32)));
        let running = Arc::new(AtomicBool::new(true));

        // Certificate check: CA-valid passes inside IronRDP; otherwise this pins it (TOFU).
        let cert_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let (cb_host, cb_port, cb_err) = (target.host.clone(), target.port, cert_error.clone());
        let callback: ironrdp_tls::CertificateValidationCallback = Arc::new(move |der: &[u8], _endpoint: &str, _why: &str| {
            match crate::net::verify_pin(&cb_host, cb_port, der) {
                Ok(()) => true,
                Err(e) => {
                    if let Ok(mut g) = cb_err.lock() {
                        *g = Some(e);
                    }
                    false
                }
            }
        });

        let mut builder = ConfigBuilder::new()
            .with_destination(Destination::from_parts(target.host.clone(), target.port))
            .with_username(target.username.clone())
            .with_password(target.password.clone())
            .with_client_build(0)
            .with_client_dir("C:\\Windows\\System32\\mstscax.dll")
            .with_client_name("inXpire-HC")
            .with_platform(platform())
            .with_desktop_width(target.width)
            .with_desktop_height(target.height)
            .with_server_pointer(false)
            .with_tcp_connect_attempt_timeout(std::time::Duration::from_secs(10))
            .with_certificate_validation(ironrdp_tls::CertificateValidation::Strict)
            .with_certificate_validation_callback(callback);
        if !target.domain.trim().is_empty() {
            builder = builder.with_domain(target.domain.trim().to_string());
        }
        let config = builder.build().map_err(|e| format!("RDP configuration: {}", e))?;

        let (tx, mut rx) = ironrdp_client::output_channel::output_channel(256);
        let client = RdpClient::new(config, tx);
        let input = client.input_sender();
        // Clipboard (copy / paste both ways): Linux and Windows use the backend built
        // into ironrdp-client; macOS needs the pasteboard bridge on the main thread.
        #[cfg(target_os = "macos")]
        let client = match mac_clip::attach(input.clone(), running.clone()) {
            Some(f) => client.with_cliprdr_backend_factory(f),
            None => client,
        };

        let (st, fb, run) = (status.clone(), framebuffer.clone(), running.clone());
        let (host, port) = (target.host.clone(), target.port);
        let endpoint = format!("{}:{}", host, port);
        let logged_in = Arc::new(Mutex::new(None));
        let (login, server) = (logged_in.clone(), endpoint.clone());
        thread::Builder::new()
            .name("rdp-session".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(rt) => rt,
                    Err(e) => {
                        set(&st, VncStatus::Disconnected { error: Some(format!("RDP runtime: {}", e)) });
                        return;
                    }
                };
                let local = tokio::task::LocalSet::new();
                let st_end = st.clone();
                let run_end = run.clone();
                let end: Option<String> = local.block_on(&rt, async move {
                    tokio::task::spawn_local(client.run());
                    // Until the desktop shows, give up after 30 s: an unreachable or
                    // silent address must not leave the console "Connecting" forever.
                    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
                    let mut connected = false;
                    loop {
                        let ev = if connected {
                            rx.recv().await
                        } else {
                            match tokio::time::timeout_at(deadline, rx.recv()).await {
                                Ok(ev) => ev,
                                Err(_) => {
                                    return Some(format!(
                                        "No answer from {}:{} in 30 s: is the VM network reachable from this PC (VPN, routing) and Remote Desktop enabled in the guest?",
                                        host, port
                                    ))
                                }
                            }
                        };
                        let Some(ev) = ev else { break };
                        if matches!(ev, RdpOutputEvent::Connected | RdpOutputEvent::Image { .. }) {
                            connected = true;
                        }
                        match ev {
                            RdpOutputEvent::Connected => {
                                let (w, h) = fb.lock().map(|f| (f.width, f.height)).unwrap_or((0, 0));
                                set(&st, VncStatus::Connected { width: w, height: h, name: "RDP".into() });
                            }
                            RdpOutputEvent::Image { buffer, width, height } => {
                                let (w, h) = (width.get() as u32, height.get() as u32);
                                let resized = paint(&fb, &buffer, w, h);
                                let connected = matches!(st.lock().map(|s| s.clone()), Ok(VncStatus::Connected { .. }));
                                if resized || !connected {
                                    set(&st, VncStatus::Connected { width: w, height: h, name: "RDP".into() });
                                }
                            }
                            RdpOutputEvent::ConnectionFailure(e) => return Some(friendly_error(&e.to_string(), &host, port)),
                            RdpOutputEvent::Terminated(r) => {
                                return match r {
                                    Ok(reason) => Some(format!("Remote Desktop session ended: {:?}", reason)),
                                    Err(e) => Some(friendly_error(&format!("Remote Desktop session ended: {}", e), &host, port)),
                                };
                            }
                            RdpOutputEvent::LoginComplete => {
                                if let Ok(mut l) = login.lock() {
                                    l.get_or_insert_with(Instant::now);
                                }
                            }
                            // The library is about to log on again with the new size: once is enough
                            RdpOutputEvent::DisplayResizeFallback(_) => {
                                if let Ok(mut l) = login.lock() {
                                    *l = None;
                                }
                                if let Ok(mut n) = NO_RESIZE.lock() {
                                    n.insert(server.clone());
                                }
                            }
                            _ => {}
                        }
                        if !run.load(Ordering::Relaxed) {
                            return None;
                        }
                    }
                    Some("Remote Desktop session ended".into())
                });
                run_end.store(false, Ordering::Relaxed);
                let cert = cert_error.lock().ok().and_then(|g| g.clone());
                let error = cert.or(end).unwrap_or_else(|| "Remote Desktop session closed".into());
                set(&st_end, VncStatus::Disconnected { error: Some(error) });
            })
            .map_err(|e| format!("Cannot start the RDP thread: {}", e))?;

        Ok(Self {
            status,
            framebuffer,
            input,
            buttons: Mutex::new(0),
            last_pos: Mutex::new((0, 0)),
            running,
            asked_size: Mutex::new((target.width, target.height)),
            endpoint,
            logged_in,
        })
    }

    fn send(&self, events: Vec<FastPathInputEvent>) {
        if events.is_empty() {
            return;
        }
        let _ = self.input.try_send(RdpInputEvent::FastPath(events.into_iter().collect()));
    }

    /// XT scancode as the console produces it: 0x80 | code for E0-prefixed keys.
    pub fn send_scancode(&self, down: bool, xt: u32) {
        let mut flags = if down { KeyboardFlags::empty() } else { KeyboardFlags::RELEASE };
        let code = if xt == 0xC6 {
            // Pause: sent as the E1 1D sequence half the servers expect
            flags |= KeyboardFlags::EXTENDED1;
            0x1D
        } else if xt & 0x80 != 0 {
            flags |= KeyboardFlags::EXTENDED;
            (xt & 0x7F) as u8
        } else {
            xt as u8
        };
        self.send(vec![FastPathInputEvent::KeyboardEvent(flags, code)]);
    }

    /// VNC-style button mask (1 left, 2 middle, 4 right) at framebuffer coordinates.
    pub fn send_pointer(&self, mask: u8, x: u16, y: u16) {
        let mut events = Vec::new();
        let moved = {
            let mut last = self.last_pos.lock().unwrap_or_else(|p| p.into_inner());
            let m = *last != (x, y);
            *last = (x, y);
            m
        };
        if moved {
            events.push(mouse(PointerFlags::MOVE, x, y, 0));
        }
        let mut prev = self.buttons.lock().unwrap_or_else(|p| p.into_inner());
        for (bit, flag) in [(1u8, PointerFlags::LEFT_BUTTON), (2, PointerFlags::MIDDLE_BUTTON_OR_WHEEL), (4, PointerFlags::RIGHT_BUTTON)] {
            let (was, now) = (*prev & bit != 0, mask & bit != 0);
            if was != now {
                events.push(mouse(if now { flag | PointerFlags::DOWN } else { flag }, x, y, 0));
            }
        }
        *prev = mask;
        drop(prev);
        self.send(events);
    }

    /// Vertical wheel: positive scrolls up (one notch = 120).
    pub fn send_wheel(&self, delta: i16) {
        if delta == 0 {
            return;
        }
        let (x, y) = *self.last_pos.lock().unwrap_or_else(|p| p.into_inner());
        // The encoder sets WHEEL_NEGATIVE and the 9-bit value itself.
        let units = delta.clamp(-256, 255);
        let flags = PointerFlags::VERTICAL_WHEEL;
        self.send(vec![mouse(flags, x, y, units)]);
    }

    /// Ask the server for a new desktop size (window or fullscreen changed). Until it is safe
    /// (see `resize_allowed`) nothing is sent and the picture is scaled: call it again later.
    pub fn resize(&self, width: u16, height: u16) {
        let logged_in = self.logged_in.lock().ok().and_then(|l| *l);
        let refused = NO_RESIZE.lock().map(|n| n.contains(&self.endpoint)).unwrap_or(false);
        if !resize_allowed(logged_in, Instant::now(), refused) {
            return;
        }
        let mut asked = self.asked_size.lock().unwrap_or_else(|p| p.into_inner());
        if *asked == (width, height) {
            return;
        }
        *asked = (width, height);
        let _ = self.input.try_send(RdpInputEvent::Resize { width, height, scale_factor: 100, physical_size: None });
    }

    pub fn disconnect(&self) {
        self.running.store(false, Ordering::Relaxed);
        self.input.request_graceful_close();
    }
}

impl Drop for RdpSession {
    fn drop(&mut self) {
        self.disconnect();
    }
}

/// IronRDP errors are terse ("[CredSSP] CredSSP"): say what to check.
/// Serve the RDP clipboard bridges: call once per frame from the UI (main) thread.
pub fn poll_clipboard() {
    #[cfg(target_os = "macos")]
    mac_clip::poll();
}

#[cfg(target_os = "macos")]
mod mac_clip {
    use ironrdp_client::rdp::RdpInputSender;
    use ironrdp_cliprdr::backend::{ClipboardMessage, ClipboardMessageProxy, CliprdrBackendFactory};
    use ironrdp_cliprdr_native::MacClipboard;
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    /// Pasteboard activity -> CLIPRDR messages of the session.
    #[derive(Debug)]
    struct Proxy(RdpInputSender);

    impl ClipboardMessageProxy for Proxy {
        fn send_clipboard_message(&self, message: ClipboardMessage) {
            let _ = self.0.send_clipboard(message);
        }
    }

    thread_local! {
        /// One bridge per open session (alive flag, bridge); main thread only.
        static CLIPS: RefCell<Vec<(Arc<AtomicBool>, MacClipboard)>> = const { RefCell::new(Vec::new()) };
    }

    pub fn attach(input: RdpInputSender, alive: Arc<AtomicBool>) -> Option<Box<dyn CliprdrBackendFactory + Send>> {
        // The bridge must be built on the main thread (it asserts it): elsewhere, no clipboard.
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| MacClipboard::new(Proxy(input))));
        match made {
            Ok(Ok(clip)) => {
                let factory = clip.backend_factory();
                CLIPS.with(|v| v.borrow_mut().push((alive, clip)));
                Some(factory)
            }
            _ => None,
        }
    }

    pub fn poll() {
        CLIPS.with(|v| {
            let mut v = v.borrow_mut();
            v.retain(|(alive, _)| alive.load(Ordering::Relaxed));
            for (_, clip) in v.iter_mut() {
                clip.poll();
            }
        });
    }
}

fn friendly_error(e: &str, host: &str, port: u16) -> String {
    let l = e.to_ascii_lowercase();
    if l.contains("credssp") || l.contains("logon") || l.contains("authentication") || l.contains("access denied") {
        format!("Login refused by {}: check user name, password and domain ({})", host, e)
    } else if l.contains("tcp connect") || l.contains("connection refused") || l.contains("timed out") {
        format!("Cannot reach {}:{}: Remote Desktop off, firewall, or the guest still starting ({})", host, port, e)
    } else {
        e.to_string()
    }
}

fn mouse(flags: PointerFlags, x: u16, y: u16, wheel: i16) -> FastPathInputEvent {
    FastPathInputEvent::MouseEvent(MousePdu { flags, number_of_wheel_rotation_units: wheel, x_position: x, y_position: y })
}

fn set(status: &Arc<Mutex<VncStatus>>, s: VncStatus) {
    if let Ok(mut g) = status.lock() {
        *g = s;
    }
}

/// Copy a 0x00RRGGBB image into the RGBA framebuffer. True when the size changed.
fn paint(fb: &Arc<Mutex<VncFramebuffer>>, buffer: &[u32], w: u32, h: u32) -> bool {
    let Ok(mut f) = fb.lock() else { return false };
    let resized = f.width != w || f.height != h;
    f.resize(w, h);
    let n = (w as usize * h as usize).min(buffer.len()).min(f.pixels.len() / 4);
    for (i, px) in buffer[..n].iter().enumerate() {
        let o = i * 4;
        f.pixels[o] = (px >> 16) as u8;
        f.pixels[o + 1] = (px >> 8) as u8;
        f.pixels[o + 2] = *px as u8;
        f.pixels[o + 3] = 255;
    }
    f.dirty = true;
    f.version += 1;
    resized
}

fn platform() -> ironrdp::pdu::rdp::capability_sets::MajorPlatformType {
    use ironrdp::pdu::rdp::capability_sets::MajorPlatformType as P;
    if cfg!(windows) {
        P::WINDOWS
    } else if cfg!(target_os = "macos") {
        P::MACINTOSH
    } else {
        P::UNIX
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_resize_while_logging_on() {
        let t = Instant::now();
        let later = t + RESIZE_AFTER_LOGON;
        assert!(!resize_allowed(None, later, false), "logon (or Duo prompt) still pending");
        assert!(!resize_allowed(Some(t), t + Duration::from_secs(1), false));
        assert!(resize_allowed(Some(t), later, false));
        assert!(!resize_allowed(Some(t), later, true), "a server that cannot resize");
    }

    #[test]
    fn sizes_follow_rdpedisp_limits() {
        assert_eq!(rdp_size(1281.0, 721.0), (1280, 721));
        assert_eq!(rdp_size(50.0, 50.0), (200, 200));
        assert_eq!(rdp_size(10000.0, 9000.0), (8192, 8192));
        assert_eq!(rdp_size(1919.6, 1080.0) .0 % 2, 0);
    }

    fn wait_for(s: &RdpSession, secs: u64, f: impl Fn(&VncStatus) -> bool) -> VncStatus {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
        loop {
            let st = s.status.lock().unwrap().clone();
            if f(&st) || std::time::Instant::now() > end {
                return st;
            }
            thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    /// End-to-end against a real RDP server: IHC_RDP_TEST="host:port:user:password".
    /// cargo test --release live_rdp_server -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_rdp_server() {
        let spec = std::env::var("IHC_RDP_TEST").expect("IHC_RDP_TEST");
        let mut it = spec.splitn(4, ':');
        let (host, port, user, pass) = (it.next().unwrap().to_string(), it.next().unwrap().parse::<u16>().unwrap(), it.next().unwrap().to_string(), it.next().unwrap().to_string());
        let kh = std::env::temp_dir().join(format!("ihc_rdp_kh_{}.json", std::process::id()));
        let _ = std::fs::remove_file(&kh);
        crate::net::set_test_known_hosts(Some(kh.clone()));
        let target = |p: &str| RdpTarget { host: host.clone(), port, username: user.clone(), password: p.to_string(), domain: String::new(), width: 1280, height: 720 };
        let disconnected = |s: &VncStatus| matches!(s, VncStatus::Disconnected { .. });

        // 1. Unknown self-signed certificate: stops and asks
        let s = RdpSession::new(target(&pass)).unwrap();
        let st = wait_for(&s, 20, disconnected);
        let VncStatus::Disconnected { error: Some(e) } = &st else { panic!("expected a stop on the certificate, got {:?}", st) };
        let (key, fp) = crate::net::parse_untrusted(e).unwrap_or_else(|| panic!("not a certificate stop: {}", e));
        println!("1. certificate asked: {} {}", key, fp);
        drop(s);
        crate::net::trust_fingerprint(&key, &fp).unwrap();

        // 2. Pinned: connects, shows the desktop, takes input, follows a resize
        let s = RdpSession::new(target(&pass)).unwrap();
        let st = wait_for(&s, 20, |s| !matches!(s, VncStatus::Connecting { .. }));
        assert!(matches!(st, VncStatus::Connected { .. }), "not connected: {:?}", st);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.framebuffer.lock().unwrap().version < 3 && std::time::Instant::now() < end {
            thread::sleep(std::time::Duration::from_millis(100));
        }
        let (w, h, v) = { let f = s.framebuffer.lock().unwrap(); (f.width, f.height, f.version) };
        println!("2. connected: {:?}, framebuffer {}x{} version {}", st, w, h, v);
        assert!(v >= 3, "no picture received");
        s.send_pointer(0, 100, 100);
        s.send_pointer(1, 100, 100);
        s.send_pointer(0, 100, 100);
        s.send_wheel(120);
        for xt in [0x1E, 0xC8] {
            s.send_scancode(true, xt);
            s.send_scancode(false, xt);
        }
        s.resize(1024, 700);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while s.framebuffer.lock().unwrap().width != 1024 && std::time::Instant::now() < end {
            thread::sleep(std::time::Duration::from_millis(100));
        }
        let (w2, h2) = { let f = s.framebuffer.lock().unwrap(); (f.width, f.height) };
        println!("3. after resize request: {}x{}", w2, h2);
        s.disconnect();
        let st = wait_for(&s, 10, disconnected);
        println!("4. after disconnect: {:?}", st);
        assert!(disconnected(&st));
        drop(s);

        // 3. Wrong password: a clear error, no certificate question
        let s = RdpSession::new(target("wrong-password")).unwrap();
        let st = wait_for(&s, 20, disconnected);
        println!("5. wrong password: {:?}", st);
        let VncStatus::Disconnected { error: Some(e) } = &st else { panic!("expected a failure, got {:?}", st) };
        assert!(crate::net::parse_untrusted(e).is_none());

        crate::net::set_test_known_hosts(None);
        let _ = std::fs::remove_file(&kh);
    }

    /// A black-holed address must end with an error, not "Connecting" forever.
    #[test]
    #[ignore]
    fn unreachable_host_gives_up() {
        let s = RdpSession::new(RdpTarget { host: "10.255.255.1".into(), port: 3389, username: "u".into(), password: "p".into(), domain: String::new(), width: 800, height: 600 }).unwrap();
        let st = wait_for(&s, 40, |s| matches!(s, VncStatus::Disconnected { .. }));
        println!("{:?}", st);
        assert!(matches!(st, VncStatus::Disconnected { error: Some(_) }));
    }

    #[test]
    fn errors_say_what_to_check() {
        assert!(friendly_error("[CredSSP] CredSSP", "10.0.0.5", 3389).starts_with("Login refused by 10.0.0.5"));
        assert!(friendly_error("[TCP connect] custom error", "10.0.0.5", 3389).starts_with("Cannot reach 10.0.0.5:3389"));
        assert_eq!(friendly_error("other", "h", 1), "other");
    }

    #[test]
    fn image_is_converted_to_rgba() {
        let fb = Arc::new(Mutex::new(VncFramebuffer::new(2, 1)));
        assert!(!paint(&fb, &[0x00112233, 0x00AABBCC], 2, 1));
        let f = fb.lock().unwrap();
        assert_eq!(&f.pixels[..8], &[0x11, 0x22, 0x33, 255, 0xAA, 0xBB, 0xCC, 255]);
        drop(f);
        assert!(paint(&fb, &[0; 6], 3, 2));
    }
}
