use crate::ui::theme::Bold as _;
use std::sync::Arc;
use egui::{Color32, FontId, Key, Pos2, Rect, RichText, Stroke, Ui, Vec2};
use crate::model::{ClusterState, SelectedItem, VmPowerState, VmRecord};
use crate::config::RdpLogin;
use crate::rdp::{RdpSession, RdpTarget, RDP_PORT};
use crate::vnc::typing::{self, GuestLayout};
use crate::vnc::{VncFramebuffer, VncSession, VncStatus};
use std::sync::Mutex;
use egui_winit::winit::keyboard::KeyCode;

/// Physical key events captured this frame (see vendor/egui-winit raw_keys patch).
static FRAME_KEYS: std::sync::Mutex<Vec<(KeyCode, bool)>> = std::sync::Mutex::new(Vec::new());

/// Call once at the start of every frame: grabs the raw physical key events so
/// stale presses typed elsewhere never leak into a console opened later.
pub fn begin_frame() {
    let keys = egui_winit::raw_keys::take();
    if let Ok(mut f) = FRAME_KEYS.lock() {
        *f = keys;
    }
}

pub(crate) fn frame_keys() -> Vec<(KeyCode, bool)> {
    FRAME_KEYS.lock().map(|f| f.clone()).unwrap_or_default()
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub enum ConsoleAction {
    None,
    SendCad(String),
    OpenWebConsole(String),
    LaunchRdp(String),
    /// ssh in the terminal of this PC
    SystemSsh(Box<VmRecord>),
    /// Open the machine in the Remote tab, with the login saved there (asks for it the first time)
    OpenRemote { vm: Box<VmRecord>, protocol: crate::config::RemoteProtocol },
    StartVm(String),
    CopyText(String),
    EjectCd(String),
    /// The console host offered a certificate not pinned yet: ask the user.
    TrustCert { key: String, fingerprint: String },
    /// Remember (encrypted) / forget the Remote Desktop login of a VM.
    SaveRdpLogin(RdpLogin),
    ForgetRdpLogin(String),
    /// Keyboard layout of the guests, used to paste
    SetGuestKeyboard(GuestLayout),
}

/// What the console screen shows: the VM's own console (VNC) or Remote Desktop.
#[derive(Clone)]
pub(crate) enum Live {
    Vnc(Arc<VncSession>),
    Rdp(Arc<RdpSession>),
}

impl Live {
    pub(crate) fn status(&self) -> VncStatus {
        let s = match self {
            Live::Vnc(v) => &v.status,
            Live::Rdp(r) => &r.status,
        };
        s.lock().map(|g| g.clone()).unwrap_or(VncStatus::Disconnected { error: None })
    }
    pub(crate) fn framebuffer(&self) -> &Arc<Mutex<VncFramebuffer>> {
        match self {
            Live::Vnc(v) => &v.framebuffer,
            Live::Rdp(r) => &r.framebuffer,
        }
    }
    pub(crate) fn is_rdp(&self) -> bool {
        matches!(self, Live::Rdp(_))
    }
    pub(crate) fn supports_scancodes(&self) -> bool {
        match self {
            Live::Vnc(v) => v.supports_scancodes(),
            Live::Rdp(_) => true,
        }
    }
    pub(crate) fn send_scancode(&self, down: bool, xt: u32) {
        match self {
            Live::Vnc(v) => v.send_scancode(down, xt),
            Live::Rdp(r) => r.send_scancode(down, xt),
        }
    }
    pub(crate) fn send_key(&self, down: bool, keysym: u32) {
        if let Live::Vnc(v) = self {
            v.send_key(down, keysym);
        }
    }
    pub(crate) fn send_pointer(&self, mask: u8, x: u16, y: u16) {
        match self {
            Live::Vnc(v) => v.send_pointer(mask, x, y),
            Live::Rdp(r) => r.send_pointer(mask, x, y),
        }
    }
    /// Mouse wheel, in notches (positive = up).
    pub(crate) fn send_wheel(&self, notches: i32, mask: u8, x: u16, y: u16) {
        match self {
            Live::Vnc(v) => {
                // RFB: buttons 4 (up) and 5 (down), pressed and released per notch
                let bit = if notches > 0 { 8 } else { 16 };
                for _ in 0..notches.unsigned_abs().min(10) {
                    v.send_pointer(mask | bit, x, y);
                    v.send_pointer(mask, x, y);
                }
            }
            Live::Rdp(r) => r.send_wheel((notches * 120).clamp(-256, 255) as i16),
        }
    }
}

/// The Remote Desktop login form shown over the console screen.
#[derive(Clone, Default)]
pub struct RdpPrompt {
    pub username: String,
    pub password: String,
    pub domain: String,
    pub remember: bool,
    pub error: Option<String>,
}

impl RdpPrompt {
    fn from_login(login: Option<&RdpLogin>, remembered: bool, error: Option<String>) -> Self {
        Self {
            username: login.map(|l| l.username.clone()).filter(|u| !u.is_empty()).unwrap_or_else(|| "Administrator".into()),
            password: String::new(),
            domain: login.map(|l| l.domain.clone()).unwrap_or_default(),
            remember: remembered,
            error,
        }
    }
}

/// Guest addresses that could take Remote Desktop, NIC order.
fn rdp_candidates(vm: &VmRecord) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let first = vm.ip_address.split([',', ' ', ';']).map(str::trim).map(String::from).collect::<Vec<_>>();
    for ip in vm.ip_addresses.iter().cloned().chain(first) {
        if !ip.is_empty() && ip != "---" && crate::net::is_safe_host(&ip) && !out.contains(&ip) {
            out.push(ip);
        }
    }
    out
}

/// Background check of TCP 3389 on the guest addresses, from this PC: Remote
/// Desktop is offered only on an address that answers (the NIC that exposes it).
pub struct RdpProbe {
    /// Addresses checked (to check again when they change)
    pub ips: Vec<String>,
    pub started: f64,
    /// None while running; Some(first address answering, in NIC order)
    pub result: Arc<Mutex<Option<Option<String>>>>,
    /// Outcome of the previous check, shown while a new one runs
    pub last: Option<Option<String>>,
}

impl RdpProbe {
    fn start(ips: Vec<String>, now: f64, last: Option<Option<String>>) -> Self {
        let result = Arc::new(Mutex::new(None));
        let (out, list) = (result.clone(), ips.clone());
        std::thread::spawn(move || {
            let handles: Vec<_> = list
                .iter()
                .cloned()
                .map(|ip| {
                    std::thread::spawn(move || crate::net::tcp_connect(&ip, RDP_PORT, std::time::Duration::from_secs(3)).is_ok())
                })
                .collect();
            let open: Vec<bool> = handles.into_iter().map(|h| h.join().unwrap_or(false)).collect();
            let found = list.iter().zip(open).find(|(_, ok)| *ok).map(|(ip, _)| ip.clone());
            if let Ok(mut g) = out.lock() {
                *g = Some(found);
            }
        });
        Self { ips, started: now, result, last }
    }

    /// Current answer: Some(Some(ip)) reachable, Some(None) none, None not known yet.
    fn outcome(&mut self) -> Option<Option<String>> {
        if let Some(r) = self.result.lock().ok().and_then(|g| g.clone()) {
            self.last = Some(r);
        }
        self.last.clone()
    }

    fn running(&self) -> bool {
        self.result.lock().map(|g| g.is_none()).unwrap_or(false)
    }
}

/// "DOMAIN\user" typed in the user field: split it.
fn split_domain(user: &str, domain: &str) -> (String, String) {
    let user = user.trim();
    match user.split_once('\\') {
        Some((d, u)) if domain.trim().is_empty() && !d.is_empty() && !u.is_empty() => (u.to_string(), d.to_string()),
        _ => (user.to_string(), domain.trim().to_string()),
    }
}

fn live_of(session: &VmConsoleSession) -> Option<Live> {
    if session.rdp_mode {
        session.rdp_session.clone().map(Live::Rdp)
    } else {
        session.vnc_session.clone().map(Live::Vnc)
    }
}

pub struct VmConsoleSession {
    #[allow(dead_code)]
    pub vm_ref: String,
    pub scale: bool,
    /// Shown in a window of its own
    pub undocked: bool,
    /// Pool of the VM (its window stays when another pool becomes the active one)
    pool_uuid: String,
    /// Bring its window to the front
    raise: bool,
    pub fullscreen: bool,
    pub is_focused: bool,
    pub selected_iso: String,
    /// Scancodes currently held down in the guest (released on focus loss)
    pub pressed_scancodes: std::collections::HashSet<u32>,

    // Real live VNC / RFB session
    pub vnc_session: Option<Arc<VncSession>>,
    pub texture: Option<egui::TextureHandle>,
    pub last_texture_version: u64,

    pub cursor_visible: bool,
    pub last_blink_time: f64,

    /// Console URL the live session was opened with: XAPI gives a new one
    /// when the VM reboots, so a change means "reconnect now".
    pub opened_url: String,
    /// Automatic reconnection after the console dropped while the VM runs
    /// (guest reboots, Windows updates): when to retry, and how many tries.
    pub reconnect_at: Option<f64>,
    pub reconnect_tries: u32,

    /// Remote Desktop shown in place of the VM console ("Switch to Remote Desktop").
    /// The VM console session stays open behind it, so switching back is instant.
    pub rdp_mode: bool,
    pub rdp_session: Option<Arc<RdpSession>>,
    /// Login used for this VM in this run (kept in memory for reconnections)
    pub rdp_login: Option<RdpLogin>,
    pub rdp_prompt: Option<RdpPrompt>,
    /// The RDP session reached the desktop: a later drop falls back to the VM console
    pub rdp_was_connected: bool,
    /// Size wanted for the remote desktop and since when (window resized)
    pub rdp_pending: Option<((u16, u16), f64)>,
    /// Message shown for a few seconds over the screen, and when it appeared
    pub notice: Option<(String, f64)>,
    pub wheel_acc: f32,
    /// Fullscreen toolbar visible until this time (shown on entering, and at the top edge)
    pub fs_bar_until: f64,
    /// Which guest address answers on the Remote Desktop port
    pub rdp_probe: Option<RdpProbe>,
    /// Address the current Remote Desktop session was opened to
    pub rdp_host: Option<String>,
    /// The paste shortcut is still held down: its repeats do not paste again
    paste_held: bool,
}

impl VmConsoleSession {
    pub fn new(vm: &VmRecord, _host_name: &str) -> Self {

        Self {
            vm_ref: vm.opaque_ref.clone(),
            scale: true,
            undocked: false,
            pool_uuid: String::new(),
            raise: false,
            fullscreen: false,
            is_focused: false,
            selected_iso: "< empty >".to_string(),
            pressed_scancodes: std::collections::HashSet::new(),
            vnc_session: None,
            texture: None,
            last_texture_version: 0,
            cursor_visible: true,
            last_blink_time: 0.0,
            opened_url: String::new(),
            reconnect_at: None,
            reconnect_tries: 0,
            rdp_mode: false,
            rdp_session: None,
            rdp_login: None,
            rdp_prompt: None,
            rdp_was_connected: false,
            rdp_pending: None,
            notice: None,
            wheel_acc: 0.0,
            fs_bar_until: 0.0,
            rdp_probe: None,
            rdp_host: None,
            paste_held: false,
        }
    }

    pub fn trigger_cad(&mut self, _vm: &VmRecord) {
        if self.rdp_mode {
            // Ctrl+Alt+Del cannot cross RDP: Ctrl+Alt+End is its equivalent.
            if let Some(r) = &self.rdp_session {
                for (down, xt) in [(true, 0x1D), (true, 0x38), (true, 0xCF), (false, 0xCF), (false, 0x38), (false, 0x1D)] {
                    r.send_scancode(down, xt);
                }
            }
        } else if let Some(vnc) = &self.vnc_session {
            vnc.send_cad();
        }
    }

    /// Type the text of the clipboard on the VM console, which has no clipboard of its own.
    fn paste(&mut self, layout: GuestLayout, windows: bool, now: f64) {
        let Some(vnc) = self.vnc_session.clone().filter(|_| !self.rdp_mode) else { return };
        if vnc.typing_left() > 0 || !matches!(&*vnc.status.lock().unwrap_or_else(|p| p.into_inner()), VncStatus::Connected { .. }) {
            return;
        }
        let text = arboard::Clipboard::new().and_then(|mut c| c.get_text()).unwrap_or_default();
        match typing::strokes(&text, layout, windows, vnc.supports_scancodes()) {
            Ok(strokes) => {
                // Ctrl and Shift of the shortcut would change what is typed
                for xt in self.pressed_scancodes.drain() {
                    vnc.send_scancode(false, xt);
                }
                self.notice = None;
                vnc.type_text(strokes);
            }
            Err(e) => self.notice = Some((e, now)),
        }
        // ready for Enter
        self.is_focused = true;
    }

    fn typing_left(&self) -> usize {
        self.vnc_session.as_ref().filter(|_| !self.rdp_mode).map_or(0, |v| v.typing_left())
    }

    /// Move the console to a window of its own, or back to the Console tab.
    pub fn undock(&mut self, on: bool, pool_uuid: &str) {
        self.undocked = on;
        self.raise = on;
        self.fullscreen = false;
        self.pool_uuid = pool_uuid.to_string();
    }

    /// Show the VM console or Remote Desktop; the screen texture is refreshed.
    fn set_rdp_mode(&mut self, on: bool) {
        self.rdp_mode = on;
        self.last_texture_version = 0;
        self.rdp_pending = None;
        if !on {
            self.rdp_prompt = None;
        }
    }
}

#[derive(Default)]
pub struct ConsoleManager {
    pub sessions: std::collections::HashMap<String, VmConsoleSession>,
    /// Remote Desktop logins remembered on this PC, by VM uuid (from the config)
    pub rdp_logins: std::collections::HashMap<String, RdpLogin>,
    /// VMs with a Remote connection, and its protocol
    pub linked: std::collections::HashSet<(String, crate::config::RemoteProtocol)>,
    /// Keyboard layout of the guests (from the config)
    pub guest_layout: GuestLayout,
}

impl ConsoleManager {
    /// A console is shown fullscreen (the window shows only its screen).
    pub fn fullscreen_active(&self) -> bool {
        self.sessions.values().any(|s| s.fullscreen && !s.undocked)
    }

    pub fn clear_fullscreen(&mut self) {
        for s in self.sessions.values_mut().filter(|s| !s.undocked) {
            s.fullscreen = false;
        }
    }

    /// Consoles in a window of their own: session key and pool.
    pub fn undocked(&self) -> Vec<(String, String)> {
        let mut v: Vec<_> = self.sessions.iter().filter(|(_, s)| s.undocked).map(|(k, s)| (k.clone(), s.pool_uuid.clone())).collect();
        v.sort();
        v
    }

    pub fn get_or_create(&mut self, vm: &VmRecord, host_name: &str) -> &mut VmConsoleSession {
        self.sessions
            .entry(vm.opaque_ref.clone())
            .or_insert_with(|| VmConsoleSession::new(vm, host_name))
    }
}

/// Window of an undocked console; `state`: the pool of its VM. Closing it docks the console.
pub fn console_window(ctx: &egui::Context, state: &ClusterState, key: &str, console_manager: &mut ConsoleManager) -> ConsoleAction {
    let host = state.hosts.iter().find(|h| h.dom0_ref == key);
    let vm = state.vms.iter().find(|v| v.opaque_ref == key);
    let (item, name) = match (vm, host) {
        (Some(v), _) => (SelectedItem::Vm(v.opaque_ref.clone()), v.name_label.clone()),
        (_, Some(h)) => (SelectedItem::Host(h.opaque_ref.clone()), h.name_label.clone()),
        _ => {
            // The VM was deleted
            if let Some(s) = console_manager.sessions.get_mut(key) {
                s.undock(false, "");
            }
            return ConsoleAction::None;
        }
    };
    let title = format!("{} - Console", name);
    let mut action = ConsoleAction::None;
    ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(("console_window", key)), crate::branding::session_window(&title), |ctx, class| {
        let full = |m: &ConsoleManager| m.sessions.get(key).is_some_and(|s| s.fullscreen);
        let was = full(console_manager);
        if class == egui::ViewportClass::Embedded {
            // No separate windows on this system
            egui::Window::new(&title).id(egui::Id::new(("console_window", key))).default_size([760.0, 560.0]).show(ctx, |ui| action = render_console(ui, state, &item, console_manager, true));
            return;
        }
        let frame = egui::Frame::default().fill(if was { Color32::BLACK } else { crate::ui::theme::page_solid() }).inner_margin(egui::Margin::same(if was { 0.0 } else { 6.0 }));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| action = render_console(ui, state, &item, console_manager, true));
        let now = full(console_manager);
        if now != was {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(now));
        }
        if let Some(s) = console_manager.sessions.get_mut(key) {
            if std::mem::take(&mut s.raise) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            if ctx.input(|i| i.viewport().close_requested()) {
                s.undock(false, "");
            }
        }
    });
    action
}

pub fn render_console_tab(ui: &mut Ui, state: &ClusterState, selected: &SelectedItem, console_manager: &mut ConsoleManager) -> ConsoleAction {
    render_console(ui, state, selected, console_manager, false)
}

/// `windowed`: drawn in the console's own window.
fn render_console(
    ui: &mut Ui,
    state: &ClusterState,
    selected: &SelectedItem,
    console_manager: &mut ConsoleManager,
    windowed: bool,
) -> ConsoleAction {
    let mut action = ConsoleAction::None;

    // A host's console is the console of its control domain (dom0), like XenCenter.
    let dom0_holder: Option<VmRecord> = match selected {
        SelectedItem::Host(h) => state.hosts.iter().find(|x| &x.opaque_ref == h).and_then(dom0_console_vm),
        _ => None,
    };
    let console_vm: Option<&VmRecord> = match selected {
        SelectedItem::Vm(vm_ref) => state.vms.iter().find(|v| &v.opaque_ref == vm_ref),
        SelectedItem::Host(_) => dom0_holder.as_ref(),
        _ => None,
    };
    let is_dom0 = matches!(selected, SelectedItem::Host(_));
    if console_vm.is_none() {
        console_manager.clear_fullscreen();
    }

    match selected {
        SelectedItem::Vm(_) | SelectedItem::Host(_) if console_vm.is_some() => {
            if let Some(vm) = console_vm {
                let is_running = vm.power_state == VmPowerState::Running;
                let has_ip = !vm.ip_address.is_empty() && vm.ip_address != "---";
                let is_windows = vm.os_name.to_lowercase().contains("windows")
                    || vm.name_label.to_lowercase().contains("win");

                let host_name = state.hosts.iter()
                    .find(|h| h.opaque_ref == vm.host_ref)
                    .map(|h| h.name_label.as_str())
                    .unwrap_or("Pool Host");

                let saved_login = console_manager.rdp_logins.get(&state.vm_key(vm)).cloned();
                let has_link = |p| console_manager.linked.contains(&(state.vm_key(vm), p));
                let (ssh_linked, vnc_linked) = (has_link(crate::config::RemoteProtocol::Ssh), has_link(crate::config::RemoteProtocol::Vnc));
                let layout = console_manager.guest_layout;
                let windows_os = crate::ui::dialogs::guest_agent::is_windows(vm);
                let session = console_manager.get_or_create(vm, host_name);

                // Undocked: the tab only says where the console is
                let same_pool = session.pool_uuid == state.pool.uuid;
                if session.undocked && !windowed && same_pool {
                    ui.vertical_centered(|ui| {
                        ui.add_space(80.0);
                        ui.label(RichText::new(format!("The console of '{}' is in its own window", vm.name_label)).size(16.0).color(crate::ui::theme::rgb(80, 92, 110)));
                        ui.add_space(10.0);
                        if ui.button("Show the window").clicked() {
                            session.raise = true;
                        }
                        ui.add_space(4.0);
                        if ui.button("Dock it here").clicked() {
                            session.undock(false, "");
                        }
                    });
                    return action;
                }

                // Alt+Shift+U: undock / dock
                if (is_running || session.undocked) && ui.input_mut(|i| i.consume_key(egui::Modifiers::ALT | egui::Modifiers::SHIFT, Key::U)) {
                    let on = !session.undocked;
                    session.undock(on, &state.pool.uuid);
                    ui.ctx().request_repaint();
                }

                // Update cursor blinking
                let now = ui.input(|i| i.time);
                if now - session.last_blink_time > 0.53 {
                    session.cursor_visible = !session.cursor_visible;
                    session.last_blink_time = now;
                }

                // Automatic reconnection: a console that dropped while the VM is still
                // running (guest reboot, Windows updates) is opened again, with a growing
                // pause between tries; a new console URL from XAPI reconnects at once.
                if let Some(vnc) = session.vnc_session.clone() {
                    let st = vnc.status.lock().map(|s| s.clone()).ok();
                    match st {
                        Some(VncStatus::Connected { .. }) => {
                            session.reconnect_tries = 0;
                            session.reconnect_at = None;
                            if vm.console_protocol != "pve" && !vm.console_url.is_empty() && !session.opened_url.is_empty() && vm.console_url != session.opened_url {
                                vnc.disconnect();
                                session.vnc_session = None;
                            }
                        }
                        Some(VncStatus::Disconnected { error }) if is_running && state.connected => {
                            let cert = error.as_deref().and_then(crate::net::parse_untrusted).is_some();
                            if !cert {
                                let at = *session.reconnect_at.get_or_insert_with(|| {
                                    now + [2.0, 3.0, 5.0, 8.0, 10.0][(session.reconnect_tries as usize).min(4)]
                                });
                                if now >= at {
                                    session.reconnect_tries += 1;
                                    session.reconnect_at = None;
                                    session.vnc_session = None;
                                } else {
                                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                                }
                            }
                        }
                        _ => {}
                    }
                }

                // Remote Desktop: a session that reached the desktop and then dropped (guest
                // reboot, logoff) falls back to the VM console, like XenCenter does.
                if let Some(r) = session.rdp_session.clone() {
                    let st = r.status.lock().map(|s| s.clone()).ok();
                    match st {
                        Some(VncStatus::Connected { .. }) => session.rdp_was_connected = true,
                        Some(VncStatus::Disconnected { error }) if session.rdp_was_connected => {
                            session.rdp_was_connected = false;
                            session.rdp_session = None;
                            if session.rdp_mode {
                                session.set_rdp_mode(false);
                                let why = error.unwrap_or_else(|| "closed".into());
                                session.notice = Some((format!("Remote Desktop closed ({}): back to the VM console", why), now));
                            }
                        }
                        _ => {}
                    }
                }
                if !is_running && (session.rdp_mode || session.rdp_session.is_some()) {
                    session.rdp_session = None;
                    session.set_rdp_mode(false);
                }
                if !is_running {
                    // Nothing to show fullscreen (and no way out of it without the toolbar)
                    session.fullscreen = false;
                }
                // Remote Desktop only on the address that answers on port 3389, checked
                // from this PC (again every minute, and when the addresses change).
                let candidates = if is_windows && is_running { rdp_candidates(vm) } else { Vec::new() };
                let restart = match &session.rdp_probe {
                    _ if candidates.is_empty() => false,
                    None => true,
                    Some(p) => p.ips != candidates || (!p.running() && now - p.started > 60.0),
                };
                if candidates.is_empty() {
                    session.rdp_probe = None;
                } else if restart {
                    let last = session.rdp_probe.as_mut().filter(|p| p.ips == candidates).and_then(|p| p.outcome());
                    session.rdp_probe = Some(RdpProbe::start(candidates.clone(), now, last));
                }
                let probe_outcome = session.rdp_probe.as_mut().and_then(|p| p.outcome());
                let probing = session.rdp_probe.as_ref().is_some_and(|p| p.running());
                if probing {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                }
                // A live session keeps its address even if a later check misses it
                let rdp_target: Option<String> = match &probe_outcome {
                    Some(Some(ip)) => Some(ip.clone()),
                    _ if session.rdp_mode && session.rdp_session.is_some() => session.rdp_host.clone(),
                    _ => None,
                };

                // If running and connected to live XenServer, establish real VNC session if not already active
                if is_running && state.connected && session.vnc_session.is_none() && vm.console_protocol == "pve" {
                    // Proxmox: ticket from the live API session, RFB over websocket
                    if let (Some(api), Some(path)) =
                        (crate::pve::session_for(&state.connection_address), crate::pve::console_path(&vm.opaque_ref, &vm.host_ref))
                    {
                        session.vnc_session = Some(Arc::new(VncSession::new_target(vm.opaque_ref.clone(), crate::vnc::VncTarget::Pve { api, path })));
                    }
                } else if is_running && state.connected && !state.session_id.is_empty() && session.vnc_session.is_none() {
                    // Resolve host IP
                    let host_ip = state.hosts.iter()
                        .find(|h| h.opaque_ref == vm.host_ref)
                        .map(|h| h.address.clone())
                        .unwrap_or_else(|| {
                            // Extract IP from connection_address
                            let raw = state.connection_address.split(':').next().unwrap_or("127.0.0.1");
                            raw.trim_start_matches("https://").trim_start_matches("http://").to_string()
                        });

                    let vnc = VncSession::new(
                        vm.opaque_ref.clone(),
                        host_ip,
                        443,
                        vm.console_url.clone(),
                        state.session_id.clone(),
                    );
                    session.vnc_session = Some(Arc::new(vnc));
                    session.opened_url = vm.console_url.clone();
                }

                if !session.fullscreen {
                // =========================================================================
                // 1. ORIGINAL XCP-NG CENTER TOP CONSOLE TOOLBAR (matching picture-4.png!)
                // =========================================================================
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;

                    // DVD Drive ISO selector (e.g. "DVD Drive 1: < empty >")
                    if !is_dom0 && vm.console_protocol != "pve" {
                    ui.label(RichText::new("DVD Drive 1:").size(12.0).color(crate::ui::theme::rgb(50, 60, 75)));

                    egui::ComboBox::from_id_salt("console_dvd_iso_select")
                        .selected_text(RichText::new(&session.selected_iso).size(12.0))
                        .width(130.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut session.selected_iso, "< empty >".to_string(), "< empty >");
                            ui.selectable_value(&mut session.selected_iso, "xs-tools.iso".to_string(), "xs-tools.iso (XCP-ng Guest Tools)");
                            ui.selectable_value(&mut session.selected_iso, "debian-12-netinst.iso".to_string(), "debian-12-netinst.iso");
                            ui.selectable_value(&mut session.selected_iso, "Windows_Server_2022.iso".to_string(), "Windows_Server_2022.iso");
                        });

                    let btn_eject = egui::Button::new(
                        RichText::new("Eject").size(12.0).color(crate::ui::theme::rgb(30, 40, 55)),
                    )
                    .fill(crate::ui::theme::rgb(238, 241, 246))
                    .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                    .rounding(crate::ui::theme::radius(3.0));

                    if ui.add_enabled(session.selected_iso != "< empty >", btn_eject).clicked() {
                        session.selected_iso = "< empty >".to_string();
                        action = ConsoleAction::EjectCd(vm.opaque_ref.clone());
                    }

                    ui.separator();
                    }

                    // Send Ctrl+Alt+Del (Ctrl+Alt+Insert)
                    let btn_cad = egui::Button::new(
                        RichText::new("Send Ctrl+Alt+Del (Ctrl+Alt+Insert)").size(12.0).color(crate::ui::theme::rgb(20, 30, 45)),
                    )
                    .fill(crate::ui::theme::rgb(238, 241, 246))
                    .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                    .rounding(crate::ui::theme::radius(3.0));

                    // A container console is a text terminal: no Ctrl+Alt+Del
                    if ui.add_enabled(is_running && !vm.is_container(), btn_cad)
                        .on_hover_text("Send ACPI Secure Attention Sequence (Ctrl+Alt+Del) directly to virtual display")
                        .clicked()
                    {
                        session.trigger_cad(vm);
                        action = ConsoleAction::SendCad(vm.opaque_ref.clone());
                    }

                    // Paste: Remote Desktop has a clipboard of its own
                    if !session.rdp_mode {
                        let live = session.vnc_session.as_ref().filter(|v| matches!(&*v.status.lock().unwrap_or_else(|p| p.into_inner()), VncStatus::Connected { .. })).cloned();
                        let left = session.typing_left();
                        let text = if left > 0 { format!("Stop typing ({})", left) } else { "Paste (Ctrl+Shift+V)".to_string() };
                        let btn_paste = egui::Button::new(RichText::new(text).size(12.0).color(crate::ui::theme::rgb(20, 30, 45)))
                            .fill(crate::ui::theme::rgb(238, 241, 246))
                            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                            .rounding(crate::ui::theme::radius(3.0));
                        if ui.add_enabled(is_running && live.is_some(), btn_paste)
                            .on_hover_text("Types the text of the clipboard in the VM, key by key: it works at the login too.\nCaps Lock must be off in the VM. The line end after the text is left out: press Enter yourself.")
                            .clicked()
                        {
                            match &live {
                                Some(v) if left > 0 => v.stop_typing(),
                                _ => session.paste(layout, windows_os, now),
                            }
                        }
                        // A text console takes characters: no layout to choose
                        if !vm.is_container() && live.as_ref().is_none_or(|v| v.supports_scancodes()) {
                            // a combo box does not wrap by itself
                            if ui.available_size_before_wrap().x < 170.0 {
                                ui.end_row();
                            }
                            egui::ComboBox::from_id_salt("console_guest_layout")
                                .selected_text(RichText::new(format!("VM keyboard: {}", layout.label())).size(12.0))
                                .width(140.0)
                                .show_ui(ui, |ui| {
                                    for l in GuestLayout::ALL {
                                        if ui.selectable_label(l == layout, l.label()).clicked() {
                                            action = ConsoleAction::SetGuestKeyboard(l);
                                        }
                                    }
                                })
                                .response
                                .on_hover_text("Keyboard layout set inside the VM, used by Paste: with the wrong one the symbols come out different");
                        }
                        if left > 0 {
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                        }
                    }

                    // Scale Checkbox
                    crate::ui::theme::checkbox(ui, &mut session.scale, RichText::new("Scale").size(12.0).color(crate::ui::theme::rgb(40, 50, 65)));

                    // Undock (Alt+Shift+U)
                    let btn_undock = egui::Button::new(
                        RichText::new(if session.undocked { "Dock (Alt+Shift+U)" } else { "Undock (Alt+Shift+U)" }).size(12.0).color(crate::ui::theme::rgb(20, 30, 45)),
                    )
                    .fill(crate::ui::theme::rgb(238, 241, 246))
                    .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                    .rounding(crate::ui::theme::radius(3.0));

                    if ui.add_enabled(is_running || session.undocked, btn_undock)
                        .on_hover_text(if session.undocked { "Back to the Console tab (closing this window does the same)" } else { "Show this console in a window of its own" })
                        .clicked()
                    {
                        let on = !session.undocked;
                        session.undock(on, &state.pool.uuid);
                        ui.ctx().request_repaint();
                    }

                    // Switch to Remote Desktop / Open SSH Console
                    if is_windows {
                        let btn_rdp = egui::Button::new(
                            RichText::new(if session.rdp_mode { "Switch to Default Console" } else { "Switch to Remote Desktop" }).size(12.0).color(crate::ui::theme::rgb(20, 30, 45)),
                        )
                        .fill(crate::ui::theme::rgb(238, 241, 246))
                        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                        .rounding(crate::ui::theme::radius(3.0));

                        let can_rdp = is_running && rdp_target.is_some();
                        let resp = ui.add_enabled(session.rdp_mode || can_rdp, btn_rdp)
                            .on_hover_text(if session.rdp_mode {
                                "Back to the VM console (the Remote Desktop session stays open)".to_string()
                            } else {
                                format!("Remote Desktop to {} in this window (right click: external client)", rdp_target.as_deref().unwrap_or("-"))
                            })
                            .on_disabled_hover_text(if !is_running || candidates.is_empty() {
                                "Needs the VM running with an IP address from the guest tools".to_string()
                            } else if probing && probe_outcome.is_none() {
                                format!("Checking Remote Desktop (port {}) on {}...", RDP_PORT, candidates.join(", "))
                            } else {
                                format!("Remote Desktop (port {}) does not answer from this PC on {}: VPN/routing to the VM network, firewall, or RDP disabled in the guest", RDP_PORT, candidates.join(", "))
                            });
                        if resp.clicked() {
                            if session.rdp_mode {
                                session.set_rdp_mode(false);
                            } else {
                                // A failed session is opened again; a live one is shown at once
                                let dead = session.rdp_session.as_ref().is_some_and(|r| matches!(&*r.status.lock().unwrap_or_else(|p| p.into_inner()), VncStatus::Disconnected { .. }));
                                if dead {
                                    session.rdp_session = None;
                                }
                                session.set_rdp_mode(true);
                            }
                        }
                        if let Some(ip) = rdp_target.clone().filter(|_| can_rdp) {
                            resp.context_menu(|ui| {
                                if ui.button("Open in the external Remote Desktop client").clicked() {
                                    action = ConsoleAction::LaunchRdp(ip.clone());
                                    ui.close_menu();
                                }
                            });
                        }
                    }
                    if !is_windows || ssh_linked {
                        let btn_ssh = egui::Button::new(
                            RichText::new("Open SSH Console").size(12.0).color(crate::ui::theme::rgb(20, 30, 45)),
                        )
                        .fill(crate::ui::theme::rgb(238, 241, 246))
                        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                        .rounding(crate::ui::theme::radius(3.0));

                        let resp = ui.add_enabled(is_running && (has_ip || ssh_linked), btn_ssh)
                            .on_hover_text("SSH session in the Remote tab, with the login saved there");
                        if resp.clicked() {
                            action = ConsoleAction::OpenRemote { vm: Box::new(vm.clone()), protocol: crate::config::RemoteProtocol::Ssh };
                        }
                        if ui.add_enabled(is_running && (has_ip || ssh_linked), egui::Button::new(RichText::new("System terminal").size(12.0)))
                            .on_hover_text("ssh in the terminal of this PC (it asks for the password: the one saved in Remote is not passed on)")
                            .clicked()
                        {
                            action = ConsoleAction::SystemSsh(Box::new(vm.clone()));
                        }
                    }
                    if vnc_linked
                        && ui.add_enabled(is_running, egui::Button::new(RichText::new("Open VNC").size(12.0)))
                            .on_hover_text("VNC server of the guest, in the Remote tab, with the password saved there")
                            .clicked()
                    {
                        action = ConsoleAction::OpenRemote { vm: Box::new(vm.clone()), protocol: crate::config::RemoteProtocol::Vnc };
                    }

                    // Fullscreen (Ctrl+Enter)
                    let btn_full = egui::Button::new(
                        RichText::new("Fullscreen (Ctrl+Enter)").size(12.0).color(crate::ui::theme::rgb(20, 30, 45)),
                    )
                    .fill(crate::ui::theme::rgb(238, 241, 246))
                    .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                    .rounding(crate::ui::theme::radius(3.0));

                    if ui.add_enabled(is_running, btn_full).clicked() {
                        session.fullscreen = !session.fullscreen;
                        session.fs_bar_until = now + 4.0;
                    }

                });

                // Status indicators on their own row: on a narrow window they used to
                // overlap the toolbar buttons.
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if is_running && session.rdp_mode {
                            let st = session.rdp_session.as_ref().map(|r| r.status.lock().map(|s| s.clone()).unwrap_or(VncStatus::Disconnected { error: None }));
                            match st {
                                Some(VncStatus::Connected { width, height, .. }) => {
                                    ui.label(RichText::new(format!("⏺ Remote Desktop ({}x{})", width, height)).size(11.5).color(crate::ui::theme::rgb(30, 150, 60)).bold());
                                    ui.separator();
                                    keyboard_mode_badge(ui, true, session.is_focused);
                                }
                                Some(VncStatus::Disconnected { .. }) => {
                                    ui.label(RichText::new("🔴 Remote Desktop not connected").size(11.5).color(crate::ui::theme::rgb(210, 40, 40)));
                                }
                                _ => {
                                    ui.label(RichText::new("⏺ Connecting Remote Desktop...").size(11.5).color(crate::ui::theme::rgb(200, 140, 20)).bold());
                                }
                            }
                        } else if is_running {
                            if let Some(vnc) = &session.vnc_session {
                                let st = vnc.status.lock().unwrap().clone();
                                match st {
                                    VncStatus::Connected { width, height, .. } => {
                                        let status_text = format!("⏺ VGA Live ({}x{} RFB)", width, height);
                                        ui.label(RichText::new(status_text).size(11.5).color(crate::ui::theme::rgb(30, 150, 60)).bold());
                                        ui.separator();
                                        keyboard_mode_badge(ui, vnc.supports_scancodes(), session.is_focused);
                                    }
                                    VncStatus::Connecting { .. } => {
                                        ui.label(RichText::new("⏺ Connecting RFB...").size(11.5).color(crate::ui::theme::rgb(200, 140, 20)).bold());
                                    }
                                    VncStatus::Disconnected { error } => {
                                        let err_desc = match error.as_deref() {
                                            Some(e) if crate::net::parse_untrusted(e).is_some() => "certificate not trusted yet",
                                            Some(e) => e,
                                            None => "Disconnected",
                                        };
                                        ui.label(RichText::new(format!("🔴 RFB Error: {}", err_desc)).size(11.5).color(crate::ui::theme::rgb(210, 40, 40)));
                                    }
                                }
                            } else {
                                let status_text = if session.is_focused {
                                    "⌨ Focused (Virtual VGA)"
                                } else {
                                    "⏺ VGA Ready (Click to capture)"
                                };
                                let col = if session.is_focused {
                                    crate::ui::theme::rgb(0, 120, 215)
                                } else {
                                    crate::ui::theme::rgb(30, 150, 60)
                                };
                                ui.label(RichText::new(status_text).size(11.5).color(col).bold());
                            }
                        } else if let Some(op) = state.power_pending(&vm.opaque_ref) {
                            ui.label(RichText::new(format!("{}...", op.verb())).size(11.5).color(crate::ui::theme::rgb(190, 130, 0)).bold());
                        } else {
                            ui.label(RichText::new(format!("🔴 Disconnected ({})", vm.power_state)).size(11.5).color(crate::ui::theme::rgb(210, 40, 40)));
                        }
                    });
                });

                ui.add_space(4.0);
                }

                // =========================================================================
                // 2. VIRTUAL HARDWARE MONITOR CANVAS (Virtual VGA connected to VM)
                // =========================================================================
                // The screen is dark in both themes: colours as written from here on
                let _keep_colors = crate::ui::theme::keep();
                let available_size = ui.available_size();
                let (width, height) = if session.fullscreen {
                    (available_size.x.max(320.0), available_size.y.max(240.0))
                } else {
                    // All the height there is: a fixed cap left the lower part of tall,
                    // high-resolution windows empty (and Remote Desktop sized to it)
                    (available_size.x.max(640.0), (available_size.y - 12.0).max(380.0))
                };

                let (screen_rect, response) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::click_and_drag());

                // Click inside monitor captures input focus
                if response.clicked() || response.drag_started() {
                    session.is_focused = true;
                } else if session.is_focused
                    && !response.hovered()
                    && ui.input(|i| i.pointer.any_pressed())
                {
                    // Click outside the screen releases keyboard capture
                    session.is_focused = false;
                }
                crate::ui::hold_keyboard(ui, response.id, response.clicked() || response.drag_started(), &mut session.is_focused);

                let painter = ui.painter().clone();

                if !is_running {
                    // Monitor turned off / standby
                    painter.rect_filled(screen_rect, 4.0, crate::ui::theme::rgb(15, 17, 22));
                    painter.rect_stroke(screen_rect, 4.0, Stroke::new(1.0_f32, crate::ui::theme::rgb(45, 52, 65)));

                    let center = screen_rect.center();
                    let power = state.power_ops.get(&vm.opaque_ref);
                    if let Some(op) = power.filter(|o| o.is_pending()) {
                        // The command is on its way: say so instead of offering the button again
                        let spin = Rect::from_center_size(Pos2::new(center.x, center.y - 50.0), Vec2::splat(36.0));
                        ui.put(spin, egui::Spinner::new().size(36.0).color(Color32::from_rgb(255, 205, 0)));
                        painter.text(center, egui::Align2::CENTER_CENTER, format!("{} '{}'", op.verb(), vm.name_label), FontId::proportional(18.0), crate::ui::theme::rgb(230, 235, 242));
                        painter.text(Pos2::new(center.x, center.y + 28.0), egui::Align2::CENTER_CENTER, op.describe(), FontId::proportional(13.0), crate::ui::theme::rgb(140, 155, 180));
                        return action;
                    }
                    if let Some(op) = power {
                        let g = painter.layout(op.describe(), FontId::proportional(13.0), crate::ui::theme::rgb(236, 128, 120), (screen_rect.width() - 60.0).min(700.0));
                        painter.galley(Pos2::new(center.x - g.size().x / 2.0, center.y + 104.0), g, Color32::WHITE);
                    }
                    painter.text(
                        center,
                        egui::Align2::CENTER_CENTER,
                        format!("Virtual Display Standby (No Video Signal)\n\nVM '{}' is {}\nOperating System: {}\nClick [Start] in toolbar or right-click to power on",
                            vm.name_label, vm.power_state, vm.os_name),
                        FontId::proportional(15.0),
                        crate::ui::theme::rgb(140, 155, 180),
                    );

                    let btn_rect = Rect::from_center_size(Pos2::new(center.x, center.y + 70.0), Vec2::new(150.0, 32.0));
                    if ui.put(btn_rect, egui::Button::new(RichText::new("▶ Power On VM").size(13.0).color(crate::ui::theme::on_primary())).fill(crate::ui::theme::primary(0, 120, 215))).clicked() {
                        action = ConsoleAction::StartVm(vm.opaque_ref.clone());
                    }
                    return action;
                }

                // Ctrl+Enter: fullscreen on/off (the key is not passed to the guest)
                let fs_key = ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, Key::Enter));
                if fs_key {
                    session.fullscreen = !session.fullscreen;
                    session.fs_bar_until = now + 4.0;
                }

                // Fullscreen: a small bar at the top edge to leave or switch
                if session.fullscreen {
                    let at_top = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| p.y <= screen_rect.min.y + 6.0);
                    if at_top {
                        session.fs_bar_until = session.fs_bar_until.max(now + 2.5);
                    }
                    if now < session.fs_bar_until {
                        egui::Area::new(egui::Id::new(("console_fs_bar", vm.uuid.as_str())))
                            .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 4.0))
                            .order(egui::Order::Foreground)
                            .show(ui.ctx(), |ui| {
                                let fr = egui::Frame::popup(ui.style()).inner_margin(egui::Margin::symmetric(10.0, 6.0)).show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(&vm.name_label).bold());
                                        ui.separator();
                                        if ui.button("Exit fullscreen (Ctrl+Enter)").clicked() {
                                            session.fullscreen = false;
                                        }
                                        if is_windows && (session.rdp_mode || rdp_target.is_some()) {
                                            let label = if session.rdp_mode { "Default Console" } else { "Remote Desktop" };
                                            if ui.button(label).clicked() {
                                                let on = !session.rdp_mode;
                                                session.set_rdp_mode(on);
                                            }
                                        }
                                        if !session.rdp_mode && ui.button("Paste (Ctrl+Shift+V)").clicked() {
                                            session.paste(layout, windows_os, now);
                                        }
                                        if !vm.is_container() && ui.button(if session.rdp_mode { "Ctrl+Alt+End" } else { "Ctrl+Alt+Del" }).clicked() {
                                            session.trigger_cad(vm);
                                            if !session.rdp_mode {
                                                action = ConsoleAction::SendCad(vm.opaque_ref.clone());
                                            }
                                        }
                                    });
                                });
                                if fr.response.hovered() {
                                    session.fs_bar_until = session.fs_bar_until.max(now + 1.0);
                                }
                            });
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
                    }
                }

                // Remote Desktop: open the session with the login of this run, the
                // remembered one, or ask for it.
                if session.rdp_mode && session.rdp_session.is_none() && session.rdp_prompt.is_none() {
                    let remembered = saved_login.is_some();
                    match (session.rdp_login.clone().or_else(|| saved_login.clone()), rdp_target.clone()) {
                        (Some(login), Some(host)) => {
                            let (w, h) = rdp_area(ui.ctx(), screen_rect);
                            session.rdp_host = Some(host.clone());
                            let target = RdpTarget {
                                host,
                                port: RDP_PORT,
                                username: login.username.clone(),
                                password: login.password.clone(),
                                domain: login.domain.clone(),
                                width: w,
                                height: h,
                            };
                            match RdpSession::new(target) {
                                Ok(s) => {
                                    session.rdp_session = Some(Arc::new(s));
                                    session.rdp_login = Some(login);
                                    session.rdp_was_connected = false;
                                    session.last_texture_version = 0;
                                }
                                Err(e) => session.rdp_prompt = Some(RdpPrompt::from_login(Some(&login), remembered, Some(e))),
                            }
                        }
                        (login, Some(_)) => session.rdp_prompt = Some(RdpPrompt::from_login(login.as_ref(), remembered, None)),
                        (_, None) => session.set_rdp_mode(false),
                    }
                }
                if session.rdp_mode && session.rdp_prompt.is_some() {
                    painter.rect_filled(screen_rect, 4.0, crate::ui::theme::rgb(12, 16, 23));
                    let host = rdp_target.clone().unwrap_or_default();
                    let mut submit = false;
                    let mut cancel = false;
                    if let Some(p) = session.rdp_prompt.as_mut() {
                        egui::Area::new(egui::Id::new(("rdp_login", vm.uuid.as_str())))
                            .fixed_pos(screen_rect.center() - Vec2::new(185.0, 130.0))
                            .order(egui::Order::Foreground)
                            .show(ui.ctx(), |ui| {
                                egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(14.0)).show(ui, |ui| {
                                    ui.set_width(370.0);
                                    ui.label(RichText::new(format!("🖥 Remote Desktop to {}", host)).bold().size(14.0));
                                    ui.label(RichText::new(&vm.name_label).size(12.0).color(crate::ui::theme::rgb(100, 110, 125)));
                                    if let Some(e) = &p.error {
                                        ui.add_space(4.0);
                                        ui.colored_label(crate::ui::theme::rgb(200, 40, 40), e);
                                    }
                                    ui.add_space(6.0);
                                    egui::Grid::new(("rdp_login_grid", vm.uuid.as_str())).num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                                        ui.label("User name:");
                                        ui.add(egui::TextEdit::singleline(&mut p.username).desired_width(240.0));
                                        ui.end_row();
                                        ui.label("Password:");
                                        let pw = ui.add(egui::TextEdit::singleline(&mut p.password).password(true).desired_width(240.0));
                                        if pw.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                            submit = true;
                                        }
                                        ui.end_row();
                                        ui.label("Domain:");
                                        ui.add(egui::TextEdit::singleline(&mut p.domain).hint_text("optional").desired_width(240.0));
                                        ui.end_row();
                                    });
                                    crate::ui::theme::checkbox(ui, &mut p.remember, "Remember on this PC (encrypted)");
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        if ui.add_enabled(!p.username.trim().is_empty(), egui::Button::new("Connect")).clicked() {
                                            submit = true;
                                        }
                                        if ui.button("Cancel").clicked() {
                                            cancel = true;
                                        }
                                    });
                                });
                            });
                    }
                    if submit && session.rdp_prompt.as_ref().is_some_and(|p| !p.username.trim().is_empty()) {
                        if let Some(p) = session.rdp_prompt.take() {
                            let (username, domain) = split_domain(&p.username, &p.domain);
                            let login = RdpLogin { vm_uuid: state.vm_key(vm), username, domain, password: p.password };
                            if p.remember {
                                action = ConsoleAction::SaveRdpLogin(login.clone());
                            } else if saved_login.is_some() {
                                action = ConsoleAction::ForgetRdpLogin(state.vm_key(vm));
                            }
                            session.rdp_login = Some(login);
                            session.rdp_session = None;
                        }
                    } else if cancel {
                        session.set_rdp_mode(false);
                    }
                    ui.ctx().request_repaint();
                    return action;
                }

                // Check if we have a live screen (VM console or Remote Desktop)
                let mut has_live_vnc = false;
                if let Some(vnc) = live_of(session) {
                    let st = vnc.status();
                    if let VncStatus::Connected { width: fb_w, height: fb_h, .. } = st {
                        // Keep the guest's aspect ratio (letterbox) so text and images are not distorted.
                        let image_rect = fit_rect(screen_rect, fb_w, fb_h, session.scale, ui.ctx().zoom_factor());
                        painter.rect_filled(screen_rect, 4.0, Color32::BLACK);
                        has_live_vnc = true;

                        // Check and update texture from framebuffer
                        let mut update_texture = false;
                        // Remote Desktop follows the size of the screen area (window, fullscreen)
                        if let Live::Rdp(r) = &vnc {
                            let want = rdp_area(ui.ctx(), screen_rect);
                            if (fb_w, fb_h) != (want.0 as u32, want.1 as u32) {
                                match session.rdp_pending {
                                    Some((w, since)) if w == want => {
                                        if now - since > 0.7 {
                                            r.resize(want.0, want.1);
                                        }
                                    }
                                    _ => session.rdp_pending = Some((want, now)),
                                }
                                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
                            } else {
                                session.rdp_pending = None;
                            }
                        }

                        if let Ok(mut frame) = vnc.framebuffer().lock() {
                            if frame.dirty || session.texture.is_none() || frame.version != session.last_texture_version {
                                let color_img = egui::ColorImage::from_rgba_unmultiplied(
                                    [frame.width as usize, frame.height as usize],
                                    &frame.pixels,
                                );
                                if let Some(tex) = &mut session.texture {
                                    tex.set(color_img, egui::TextureOptions::LINEAR);
                                } else {
                                    let tex = ui.ctx().load_texture(
                                        format!("vnc_{}", vm.uuid),
                                        color_img,
                                        egui::TextureOptions::LINEAR,
                                    );
                                    session.texture = Some(tex);
                                }
                                session.last_texture_version = frame.version;
                                frame.dirty = false;
                                update_texture = true;
                            }
                        }

                        if update_texture {
                            ui.ctx().request_repaint();
                        }

                        // Forward mouse events to VNC
                        if response.hovered() || response.dragged() {
                            if let Some(pos) = response.interact_pointer_pos() {
                                let rel_x = ((pos.x - image_rect.min.x) / image_rect.width() * (fb_w as f32)).clamp(0.0, fb_w as f32 - 1.0) as u16;
                                let rel_y = ((pos.y - image_rect.min.y) / image_rect.height() * (fb_h as f32)).clamp(0.0, fb_h as f32 - 1.0) as u16;

                                let mut button_mask = 0u8;
                                ui.input(|i| {
                                    if i.pointer.primary_down() {
                                        button_mask |= 1;
                                    }
                                    if i.pointer.middle_down() {
                                        button_mask |= 2;
                                    }
                                    if i.pointer.secondary_down() {
                                        button_mask |= 4;
                                    }
                                });

                                vnc.send_pointer(button_mask, rel_x, rel_y);

                                // Mouse wheel, in notches
                                let dy = ui.input(|i| i.raw_scroll_delta.y);
                                if dy != 0.0 {
                                    session.wheel_acc += dy;
                                    // egui gives 50 points per wheel notch
                                    let notches = (session.wheel_acc / 50.0).trunc() as i32;
                                    if notches != 0 {
                                        session.wheel_acc -= notches as f32 * 50.0;
                                        vnc.send_wheel(notches, button_mask, rel_x, rel_y);
                                    }
                                }
                            }
                        }

                        // Forward keyboard events to VNC when focused
                        let capture = session.is_focused && ui.input(|i| i.focused);
                        if capture {
                            // Ctrl + - 0 are for the guest
                            ui.ctx().options_mut(|o| o.zoom_with_keyboard = false);
                        }
                        let keys = if capture { frame_keys() } else { Vec::new() };
                        // Ctrl+Shift+V pastes on the VM console; Ctrl+V stays a key of the guest
                        if !capture || keys.contains(&(KeyCode::KeyV, false)) {
                            session.paste_held = false;
                        }
                        let paste = !vnc.is_rdp() && !session.paste_held && keys.contains(&(KeyCode::KeyV, true)) && ui.input(|i| i.modifiers.ctrl && i.modifiers.shift && !i.modifiers.alt);
                        session.paste_held |= paste;
                        // Keys pressed while a text is typed would end up in the middle of it
                        let typing = paste || session.typing_left() > 0;
                        if !capture {
                            // Never leave keys stuck down in the guest
                            for xt in session.pressed_scancodes.drain() {
                                vnc.send_scancode(false, xt);
                            }
                        } else if vnc.supports_scancodes() {
                            // Physical scancodes: the guest OS applies its own layout,
                            // so Italian/German/... keyboards, AltGr and the ISO <> key work.
                            for (code, down) in keys {
                                if down && (typing || (session.paste_held && code == KeyCode::KeyV)) {
                                    continue;
                                }
                                if fs_key && matches!(code, KeyCode::Enter | KeyCode::NumpadEnter) {
                                    continue; // Ctrl+Enter toggled fullscreen
                                }
                                if let Some(xt) = keycode_to_xt(code) {
                                    if down {
                                        session.pressed_scancodes.insert(xt);
                                    } else if !session.pressed_scancodes.remove(&xt) {
                                        continue; // pressed before capture started
                                    }
                                    vnc.send_scancode(down, xt);
                                }
                            }
                        } else if !typing && !session.paste_held {
                            // Fallback (server without QEMU extended keys): X11 keysyms
                            ui.input(|i| {
                                for event in &i.events {
                                    match event {
                                        egui::Event::Key { key, pressed, .. } => {
                                            let keysym = map_egui_key_to_x11(*key);
                                            if keysym != 0 {
                                                vnc.send_key(*pressed, keysym);
                                            }
                                        }
                                        egui::Event::Text(txt) => {
                                            for ch in txt.chars() {
                                                let sym = char_to_keysym(ch);
                                                vnc.send_key(true, sym);
                                                vnc.send_key(false, sym);
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            });
                        }

                        if paste {
                            session.paste(layout, windows_os, now);
                        }

                        // Paint live texture
                        if let Some(tex) = &session.texture {
                            painter.image(
                                tex.id(),
                                image_rect,
                                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                    } else if let VncStatus::Connecting { message } = st {
                        // Show connecting banner
                        painter.rect_filled(screen_rect, 4.0, crate::ui::theme::rgb(12, 16, 23));
                        let center = screen_rect.center();
                        painter.text(
                            center,
                            egui::Align2::CENTER_CENTER,
                            if vnc.is_rdp() {
                                format!("Opening Remote Desktop...\n\n{}\nOperating System: {}", message, vm.os_name)
                            } else {
                                format!("Connecting to XenServer VGA Virtual Hardware...\n\n{}\nConsole Endpoint: {}\nOperating System: {}",
                                    message, vm.console_url, vm.os_name)
                            },
                            FontId::proportional(14.0),
                            crate::ui::theme::rgb(0, 180, 255),
                        );
                        ui.ctx().request_repaint();
                        return action;
                    } else if let VncStatus::Disconnected { error } = st {
                        // Show reconnection option
                        painter.rect_filled(screen_rect, 4.0, crate::ui::theme::rgb(20, 14, 16));
                        let center = screen_rect.center();
                        let untrusted = error.as_deref().and_then(crate::net::parse_untrusted);
                        let reason = match &untrusted {
                            Some((key, _)) => format!("The certificate of {} is not trusted yet.\nVerify its fingerprint to open the console.", key),
                            None => error.as_deref().unwrap_or("Stream ended").to_string(),
                        };
                        painter.text(
                            center,
                            egui::Align2::CENTER_CENTER,
                            if vnc.is_rdp() {
                                format!("Remote Desktop not connected\n\n{}\nAddress: {}\nOperating System: {}",
                                    reason, rdp_target.as_deref().unwrap_or("-"), vm.os_name)
                            } else {
                                format!("VGA Console Disconnected\n\n{}\nHost: {}\nOperating System: {}",
                                    reason, host_name, vm.os_name)
                            },
                            FontId::proportional(14.0),
                            crate::ui::theme::rgb(240, 100, 100),
                        );
                        if let Some((key, fingerprint)) = untrusted {
                            let trust_btn = Rect::from_center_size(Pos2::new(center.x, center.y + 70.0), Vec2::new(220.0, 32.0));
                            if ui.put(trust_btn, egui::Button::new(RichText::new("🔐 Verify certificate...").size(13.0).color(crate::ui::theme::on_primary())).fill(crate::ui::theme::primary(0, 120, 215))).clicked() {
                                action = ConsoleAction::TrustCert { key, fingerprint };
                            }
                            return action;
                        }

                        if vnc.is_rdp() {
                            let y = center.y + 80.0;
                            let btn = |label: &str| egui::Button::new(RichText::new(label).size(13.0).color(crate::ui::theme::on_primary())).fill(crate::ui::theme::primary(0, 120, 215));
                            if ui.put(Rect::from_center_size(Pos2::new(center.x - 190.0, y), Vec2::new(170.0, 32.0)), btn("↻ Reconnect")).clicked() {
                                session.rdp_session = None;
                            }
                            if ui.put(Rect::from_center_size(Pos2::new(center.x, y), Vec2::new(170.0, 32.0)), btn("🔑 Change login...")).clicked() {
                                session.rdp_session = None;
                                session.rdp_prompt = Some(RdpPrompt::from_login(session.rdp_login.as_ref().or(saved_login.as_ref()), saved_login.is_some(), None));
                            }
                            if ui.put(Rect::from_center_size(Pos2::new(center.x + 190.0, y), Vec2::new(170.0, 32.0)), btn("⬅ VM console")).clicked() {
                                session.rdp_session = None;
                                session.set_rdp_mode(false);
                            }
                            return action;
                        }
                        if let Some(at) = session.reconnect_at {
                            painter.text(
                                Pos2::new(center.x, center.y + 40.0),
                                egui::Align2::CENTER_CENTER,
                                format!("Reconnecting automatically in {:.0} s (attempt {})", (at - now).max(0.0).ceil(), session.reconnect_tries + 1),
                                FontId::proportional(12.5),
                                crate::ui::theme::rgb(170, 180, 195),
                            );
                        }
                        let reconn_btn = Rect::from_center_size(Pos2::new(center.x, center.y + 70.0), Vec2::new(180.0, 32.0));
                        if ui.put(reconn_btn, egui::Button::new(RichText::new("↻ Reconnect Console").size(13.0).color(crate::ui::theme::on_primary())).fill(crate::ui::theme::primary(0, 120, 215))).clicked() {
                            session.vnc_session = None;
                            session.reconnect_at = None;
                            session.reconnect_tries = 0;
                        }
                        return action;
                    }
                }

                if !has_live_vnc {
                    // No live console session (not connected, or the session is still opening): say so
                    painter.rect_filled(screen_rect, 4.0, crate::ui::theme::rgb(12, 16, 23));
                    painter.rect_stroke(screen_rect, 4.0, Stroke::new(1.0_f32, crate::ui::theme::rgb(45, 52, 65)));
                    let msg = if state.connected { "Console not available: no session to the host yet" } else { "Disconnected" };
                    painter.text(screen_rect.center(), egui::Align2::CENTER_CENTER, msg, FontId::proportional(15.0), crate::ui::theme::rgb(160, 170, 185));
                    return action;
                }

                // Short notice (e.g. Remote Desktop closed) at the bottom of the screen
                if let Some((msg, since)) = session.notice.clone() {
                    if now - since < 10.0 {
                        let r = Rect::from_center_size(Pos2::new(screen_rect.center().x, screen_rect.max.y - 28.0), Vec2::new((msg.len() as f32 * 7.0 + 40.0).min(screen_rect.width() - 20.0), 28.0));
                        painter.rect_filled(r, 4.0, Color32::from_rgba_premultiplied(30, 20, 0, 220));
                        painter.text(r.center(), egui::Align2::CENTER_CENTER, &msg, FontId::proportional(12.0), crate::ui::theme::rgb(255, 220, 150));
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
                    } else {
                        session.notice = None;
                    }
                }

                // Focus notification banner if unfocused
                if !session.is_focused {
                    let banner_rect = Rect::from_center_size(
                        Pos2::new(screen_rect.center().x, screen_rect.min.y + 24.0),
                        Vec2::new(320.0, 26.0),
                    );
                    painter.rect_filled(banner_rect, 4.0, Color32::from_rgba_premultiplied(0, 0, 0, 180));
                    painter.rect_stroke(banner_rect, 4.0, Stroke::new(1.0_f32, crate::ui::theme::rgb(0, 120, 215)));
                    painter.text(
                        banner_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "🖱 Click inside screen to capture keyboard & mouse",
                        FontId::proportional(11.5),
                        crate::ui::theme::rgb(220, 235, 255),
                    );
                }
            }
        }
        SelectedItem::Host(host_ref) => {
            if let Some(host) = state.hosts.iter().find(|h| &h.opaque_ref == host_ref) {
                render_host_console(ui, host);
            }
        }
        SelectedItem::Pool(_) => {
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);
                ui.label(RichText::new("Pool Level Console").size(18.0).color(crate::ui::theme::rgb(30, 40, 55)));
                ui.add_space(8.0);
                ui.label(RichText::new("Select an individual Virtual Machine or Host to view its hardware console.").size(13.0).color(crate::ui::theme::rgb(100, 110, 125)));
            });
        }
        _ => {
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);
                ui.label(RichText::new("No Console Available").size(16.0).color(crate::ui::theme::rgb(120, 130, 145)));
                ui.label(RichText::new("Select a Virtual Machine from the navigation tree to open its virtual monitor.").size(12.5).color(crate::ui::theme::rgb(140, 150, 165)));
            });
        }
    }

    action
}

/// Text and tooltip for the keyboard mode indicator.
fn keyboard_mode_text(scancodes: bool, captured: bool) -> (String, &'static str) {
    let mode = if scancodes {
        "Keyboard: physical keys (guest layout)"
    } else {
        "Keyboard: keysym (US layout fallback)"
    };
    let state = if captured { "captured" } else { "not captured" };
    let tip = if scancodes {
        "The console sends physical scancodes (QEMU Extended Key Event).\n\
         The VM applies its own keyboard layout: set the guest OS to the\n\
         layout of this PC's keyboard (e.g. Italian) and every key, AltGr\n\
         and the <> key behave as on a local machine."
    } else {
        "The server did not accept the QEMU Extended Key Event extension.\n\
         Keys are sent as X11 keysyms and the hypervisor maps them with a\n\
         US keymap: on non-US guest layouts some symbols may differ and\n\
         AltGr combinations may not work."
    };
    (format!("{} - {}", mode, state), tip)
}

pub(crate) fn keyboard_mode_badge(ui: &mut Ui, scancodes: bool, captured: bool) {
    let (text, tip) = keyboard_mode_text(scancodes, captured);
    let color = if scancodes {
        crate::ui::theme::rgb(30, 150, 60)
    } else {
        crate::ui::theme::rgb(200, 120, 0)
    };
    let mut rt = RichText::new(text).size(11.5).color(color);
    if captured {
        rt = rt.bold();
    }
    ui.label(rt).on_hover_text(tip);
}

/// X11 keysym for a character: Latin-1 maps 1:1, everything else uses the
/// Unicode keysym range (0x01000000 + code point).
pub(crate) fn char_to_keysym(ch: char) -> u32 {
    let cp = ch as u32;
    if (0x20..=0x7E).contains(&cp) || (0xA0..=0xFF).contains(&cp) {
        cp
    } else {
        0x0100_0000 | cp
    }
}

/// Physical key to XT (set 1) scancode as used by the QEMU Extended Key Event.
/// 0xE0-prefixed keys are encoded as 0x80 | second byte.
pub(crate) fn keycode_to_xt(code: KeyCode) -> Option<u32> {
    use KeyCode::*;
    Some(match code {
        Escape => 0x01,
        Digit1 => 0x02, Digit2 => 0x03, Digit3 => 0x04, Digit4 => 0x05, Digit5 => 0x06,
        Digit6 => 0x07, Digit7 => 0x08, Digit8 => 0x09, Digit9 => 0x0A, Digit0 => 0x0B,
        Minus => 0x0C, Equal => 0x0D, Backspace => 0x0E, Tab => 0x0F,
        KeyQ => 0x10, KeyW => 0x11, KeyE => 0x12, KeyR => 0x13, KeyT => 0x14,
        KeyY => 0x15, KeyU => 0x16, KeyI => 0x17, KeyO => 0x18, KeyP => 0x19,
        BracketLeft => 0x1A, BracketRight => 0x1B, Enter => 0x1C, ControlLeft => 0x1D,
        KeyA => 0x1E, KeyS => 0x1F, KeyD => 0x20, KeyF => 0x21, KeyG => 0x22,
        KeyH => 0x23, KeyJ => 0x24, KeyK => 0x25, KeyL => 0x26,
        Semicolon => 0x27, Quote => 0x28, Backquote => 0x29, ShiftLeft => 0x2A, Backslash => 0x2B,
        KeyZ => 0x2C, KeyX => 0x2D, KeyC => 0x2E, KeyV => 0x2F, KeyB => 0x30,
        KeyN => 0x31, KeyM => 0x32, Comma => 0x33, Period => 0x34, Slash => 0x35,
        ShiftRight => 0x36, NumpadMultiply => 0x37, AltLeft => 0x38, Space => 0x39, CapsLock => 0x3A,
        F1 => 0x3B, F2 => 0x3C, F3 => 0x3D, F4 => 0x3E, F5 => 0x3F,
        F6 => 0x40, F7 => 0x41, F8 => 0x42, F9 => 0x43, F10 => 0x44,
        NumLock => 0x45, ScrollLock => 0x46,
        Numpad7 => 0x47, Numpad8 => 0x48, Numpad9 => 0x49, NumpadSubtract => 0x4A,
        Numpad4 => 0x4B, Numpad5 => 0x4C, Numpad6 => 0x4D, NumpadAdd => 0x4E,
        Numpad1 => 0x4F, Numpad2 => 0x50, Numpad3 => 0x51, Numpad0 => 0x52, NumpadDecimal => 0x53,
        IntlBackslash => 0x56, F11 => 0x57, F12 => 0x58,
        IntlRo => 0x73, IntlYen => 0x7D, Convert => 0x79, NonConvert => 0x7B, KanaMode => 0x70,
        NumpadEnter => 0x9C, ControlRight => 0x9D, NumpadDivide => 0xB5,
        PrintScreen => 0xB7, AltRight => 0xB8,
        Home => 0xC7, ArrowUp => 0xC8, PageUp => 0xC9, ArrowLeft => 0xCB, ArrowRight => 0xCD,
        End => 0xCF, ArrowDown => 0xD0, PageDown => 0xD1, Insert => 0xD2, Delete => 0xD3,
        SuperLeft => 0xDB, SuperRight => 0xDC, ContextMenu => 0xDD,
        Pause => 0xC6,
        _ => return None,
    })
}

pub(crate) fn map_egui_key_to_x11(key: Key) -> u32 {
    match key {
        Key::Backspace => 0xFF08,
        Key::Tab => 0xFF09,
        Key::Enter => 0xFF0D,
        Key::Escape => 0xFF1B,
        Key::Delete => 0xFFFF,
        Key::Home => 0xFF50,
        Key::ArrowLeft => 0xFF51,
        Key::ArrowUp => 0xFF52,
        Key::ArrowRight => 0xFF53,
        Key::ArrowDown => 0xFF54,
        Key::PageUp => 0xFF55,
        Key::PageDown => 0xFF56,
        Key::End => 0xFF57,
        Key::Insert => 0xFF63,
        Key::F1 => 0xFFBE,
        Key::F2 => 0xFFBF,
        Key::F3 => 0xFFC0,
        Key::F4 => 0xFFC1,
        Key::F5 => 0xFFC2,
        Key::F6 => 0xFFC3,
        Key::F7 => 0xFFC4,
        Key::F8 => 0xFFC5,
        Key::F9 => 0xFFC6,
        Key::F10 => 0xFFC7,
        Key::F11 => 0xFFC8,
        Key::F12 => 0xFFC9,
        _ => 0,
    }
}

/// Area where a `w`x`h` guest screen is drawn inside `outer`, keeping its aspect
/// ratio. `scale`: fit the available space; otherwise native size (shrunk only if
/// it does not fit), whatever the text size (`zoom`). Centered, with black bars on
/// the free sides.
pub(crate) fn fit_rect(outer: Rect, w: u32, h: u32, scale: bool, zoom: f32) -> Rect {
    if w == 0 || h == 0 || outer.width() <= 0.0 || outer.height() <= 0.0 {
        return outer;
    }
    let (w, h) = (w as f32, h as f32);
    let mut k = (outer.width() / w).min(outer.height() / h);
    if !scale {
        k = k.min(1.0 / zoom);
    }
    Rect::from_center_size(outer.center(), Vec2::new(w * k, h * k))
}

/// Size of the Remote Desktop shown in `rect`: a larger text does not take away resolution.
pub(crate) fn rdp_area(ctx: &egui::Context, rect: Rect) -> (u16, u16) {
    let zoom = ctx.zoom_factor();
    crate::rdp::rdp_size(rect.width() * zoom, rect.height() * zoom)
}

/// Synthetic VM record for a host's control domain, so the VM console code can show it.
fn dom0_console_vm(host: &crate::model::HostRecord) -> Option<VmRecord> {
    if host.dom0_console_url.is_empty() {
        return None;
    }
    Some(VmRecord {
        opaque_ref: host.dom0_ref.clone(),
        uuid: String::new(),
        name_label: if host.dom0_console_url == "pve:shell" { format!("Shell of {}", host.name_label) } else { format!("Control domain on {}", host.name_label) },
        name_description: String::new(),
        tags: Vec::new(),
        power_state: VmPowerState::Running,
        vcpus: 0,
        memory_actual_bytes: 0,
        memory_dynamic_min: 0,
        memory_dynamic_max: 0,
        memory_static_max: 0,
        os_name: if host.dom0_console_url == "pve:shell" { format!("{} node shell", host.version) } else { format!("XCP-ng control domain ({})", host.version) },
        // SSH button goes to the host itself
        ip_address: host.address.clone(),
        host_ref: host.opaque_ref.clone(),
        disk_size_bytes: 0,
        cpu_usage_pct: 0.0,
        uptime_seconds: 0,
        is_template: false,
        is_default_template: false,
        ip_addresses: Vec::new(),
        agent: Default::default(),
        agent_distro: String::new(),
        vendor_device: false,
        console_url: host.dom0_console_url.clone(),
        console_protocol: if host.dom0_console_url == "pve:shell" { "pve".into() } else { "rfb".into() },
        ha_restart_priority: String::new(),
        ha_order: 0,
        ha_start_delay: 0,
    })
}

fn render_host_console(ui: &mut Ui, host: &crate::model::HostRecord) {
    ui.vertical_centered(|ui| {
        ui.add_space(80.0);
        ui.label(RichText::new(format!("No console for host {}", host.name_label)).size(16.0).color(crate::ui::theme::rgb(120, 130, 145)));
        ui.label(
            RichText::new("The pool did not report a console for this host's control domain (not connected yet, or not exposed by XAPI).")
                .size(12.5)
                .color(crate::ui::theme::rgb(140, 150, 165)),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::fit_rect;
    use egui::{Pos2, Rect};

    #[test]
    fn fit_rect_keeps_aspect_ratio() {
        let outer = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1600.0, 600.0));
        let r = fit_rect(outer, 1024, 768, true, 1.0);
        assert!((r.width() / r.height() - 1024.0 / 768.0).abs() < 1e-3);
        assert_eq!(r.height(), 600.0);
        assert_eq!(r.center(), outer.center());
        // Native size when it fits and scaling is off
        let r = fit_rect(outer, 640, 384, false, 1.0);
        assert_eq!((r.width(), r.height()), (640.0, 384.0));
        // a larger text does not enlarge it
        let r = fit_rect(outer, 640, 384, false, 2.0);
        assert_eq!((r.width(), r.height()), (320.0, 192.0));
    }

    use super::*;

    #[test]
    fn test_keycode_to_xt() {
        assert_eq!(keycode_to_xt(KeyCode::KeyA), Some(0x1E));
        assert_eq!(keycode_to_xt(KeyCode::Semicolon), Some(0x27)); // IT: ò
        assert_eq!(keycode_to_xt(KeyCode::IntlBackslash), Some(0x56)); // IT: < >
        assert_eq!(keycode_to_xt(KeyCode::AltRight), Some(0xB8)); // AltGr
        assert_eq!(keycode_to_xt(KeyCode::Delete), Some(0xD3));
        assert_eq!(keycode_to_xt(KeyCode::Fn), None);
    }

    #[test]
    fn test_keyboard_mode_text() {
        let (t, _) = keyboard_mode_text(true, true);
        assert_eq!(t, "Keyboard: physical keys (guest layout) - captured");
        let (t, tip) = keyboard_mode_text(false, false);
        assert_eq!(t, "Keyboard: keysym (US layout fallback) - not captured");
        assert!(tip.contains("US keymap"));
    }

    #[test]
    fn test_char_to_keysym() {
        assert_eq!(char_to_keysym('a'), 0x61);
        assert_eq!(char_to_keysym('à'), 0xE0);
        assert_eq!(char_to_keysym('€'), 0x0100_20AC);
    }

    #[test]
    fn a_console_moves_to_its_window_and_back() {
        use super::*;
        let mut state = ClusterState::mock_cluster();
        state.connected = false; // no real console session
        let vm = state.vms.iter().find(|v| v.power_state == VmPowerState::Running).cloned().unwrap();
        let sel = SelectedItem::Vm(vm.opaque_ref.clone());
        let mut m = ConsoleManager::default();
        let ctx = egui::Context::default();
        let texts = |m: &mut ConsoleManager, key: Option<Key>| {
            let modifiers = egui::Modifiers::ALT | egui::Modifiers::SHIFT;
            let events = key.map(|key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }).into_iter().collect();
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 800.0))), events, ..Default::default() };
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| render_console_tab(ui, &state, &sel, m));
            });
            out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains("in its own window")))
        };
        assert!(!texts(&mut m, None));
        texts(&mut m, Some(Key::U));
        assert_eq!(m.undocked(), [(vm.opaque_ref.clone(), state.pool.uuid.clone())]);
        assert!(texts(&mut m, None), "the tab says where the console is");
        // fullscreen of the window is not fullscreen of the main one
        m.sessions.get_mut(&vm.opaque_ref).unwrap().fullscreen = true;
        assert!(!m.fullscreen_active());
        m.clear_fullscreen();
        assert!(m.sessions[&vm.opaque_ref].fullscreen);
        let _ = ctx.run(Default::default(), |ctx| {
            console_window(ctx, &state, &vm.opaque_ref, &mut m);
        });
        assert_eq!(m.undocked().len(), 1);
        // VM deleted: the window goes
        let _ = ctx.run(Default::default(), |ctx| {
            console_window(ctx, &ClusterState::empty("x"), &vm.opaque_ref, &mut m);
        });
        assert!(m.undocked().is_empty());
    }
}
