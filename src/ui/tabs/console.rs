use std::sync::Arc;
use egui::{Color32, FontId, Key, Pos2, Rect, RichText, Rounding, Stroke, Ui, Vec2};
use crate::model::{ClusterState, SelectedItem, VmPowerState, VmRecord};
use crate::vnc::{VncSession, VncStatus};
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

fn frame_keys() -> Vec<(KeyCode, bool)> {
    FRAME_KEYS.lock().map(|f| f.clone()).unwrap_or_default()
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub enum ConsoleAction {
    None,
    SendCad(String),
    OpenWebConsole(String),
    LaunchRdp(String),
    LaunchSsh(String),
    StartVm(String),
    CopyText(String),
    EjectCd(String),
    /// The console host offered a certificate not pinned yet: ask the user.
    TrustCert { key: String, fingerprint: String },
}

pub struct VmConsoleSession {
    #[allow(dead_code)]
    pub vm_ref: String,
    pub scale: bool,
    pub undocked: bool,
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
}

impl VmConsoleSession {
    pub fn new(vm: &VmRecord, _host_name: &str) -> Self {

        Self {
            vm_ref: vm.opaque_ref.clone(),
            scale: true,
            undocked: false,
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
        }
    }

    pub fn trigger_cad(&mut self, _vm: &VmRecord) {
        if let Some(vnc) = &self.vnc_session {
            vnc.send_cad();
        }
    }
}

#[derive(Default)]
pub struct ConsoleManager {
    pub sessions: std::collections::HashMap<String, VmConsoleSession>,
}

impl ConsoleManager {
    pub fn get_or_create(&mut self, vm: &VmRecord, host_name: &str) -> &mut VmConsoleSession {
        self.sessions
            .entry(vm.opaque_ref.clone())
            .or_insert_with(|| VmConsoleSession::new(vm, host_name))
    }
}

pub fn render_console_tab(
    ui: &mut Ui,
    state: &ClusterState,
    selected: &SelectedItem,
    console_manager: &mut ConsoleManager,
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

                let session = console_manager.get_or_create(vm, host_name);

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

                // =========================================================================
                // 1. ORIGINAL XCP-NG CENTER TOP CONSOLE TOOLBAR (matching picture-4.png!)
                // =========================================================================
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;

                    // DVD Drive ISO selector (e.g. "DVD Drive 1: < empty >")
                    if !is_dom0 && vm.console_protocol != "pve" {
                    ui.label(RichText::new("DVD Drive 1:").size(12.0).color(Color32::from_rgb(50, 60, 75)));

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
                        RichText::new("Eject").size(12.0).color(Color32::from_rgb(30, 40, 55)),
                    )
                    .fill(Color32::from_rgb(238, 241, 246))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
                    .rounding(Rounding::same(3.0));

                    if ui.add_enabled(session.selected_iso != "< empty >", btn_eject).clicked() {
                        session.selected_iso = "< empty >".to_string();
                        action = ConsoleAction::EjectCd(vm.opaque_ref.clone());
                    }

                    ui.separator();
                    }

                    // Send Ctrl+Alt+Del (Ctrl+Alt+Insert)
                    let btn_cad = egui::Button::new(
                        RichText::new("Send Ctrl+Alt+Del (Ctrl+Alt+Insert)").size(12.0).color(Color32::from_rgb(20, 30, 45)),
                    )
                    .fill(Color32::from_rgb(238, 241, 246))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
                    .rounding(Rounding::same(3.0));

                    // A container console is a text terminal: no Ctrl+Alt+Del
                    if ui.add_enabled(is_running && !vm.is_container(), btn_cad)
                        .on_hover_text("Send ACPI Secure Attention Sequence (Ctrl+Alt+Del) directly to virtual display")
                        .clicked()
                    {
                        session.trigger_cad(vm);
                        action = ConsoleAction::SendCad(vm.opaque_ref.clone());
                    }

                    // Scale Checkbox
                    ui.checkbox(&mut session.scale, RichText::new("Scale").size(12.0).color(Color32::from_rgb(40, 50, 65)));

                    // Undock (Alt+Shift+U)
                    let btn_undock = egui::Button::new(
                        RichText::new(if session.undocked { "Dock" } else { "Undock (Alt+Shift+U)" }).size(12.0).color(Color32::from_rgb(20, 30, 45)),
                    )
                    .fill(Color32::from_rgb(238, 241, 246))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
                    .rounding(Rounding::same(3.0));

                    if ui.add_enabled(is_running, btn_undock).clicked() {
                        session.undocked = !session.undocked;
                    }

                    // Switch to Remote Desktop / Open SSH Console
                    if is_windows {
                        let btn_rdp = egui::Button::new(
                            RichText::new("Switch to Remote Desktop").size(12.0).color(Color32::from_rgb(20, 30, 45)),
                        )
                        .fill(Color32::from_rgb(238, 241, 246))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
                        .rounding(Rounding::same(3.0));

                        let target_ip = if has_ip { vm.ip_address.clone() } else { "127.0.0.1".into() };
                        if ui.add_enabled(is_running && has_ip, btn_rdp)
                            .on_hover_text("Connect via Windows Remote Desktop Protocol (mstsc)")
                            .clicked()
                        {
                            action = ConsoleAction::LaunchRdp(target_ip);
                        }
                    } else {
                        let btn_ssh = egui::Button::new(
                            RichText::new("Open SSH Console").size(12.0).color(Color32::from_rgb(20, 30, 45)),
                        )
                        .fill(Color32::from_rgb(238, 241, 246))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
                        .rounding(Rounding::same(3.0));

                        let target_ip = if has_ip { vm.ip_address.clone() } else { "127.0.0.1".into() };
                        if ui.add_enabled(is_running && has_ip, btn_ssh)
                            .on_hover_text("Open terminal connection via SSH")
                            .clicked()
                        {
                            action = ConsoleAction::LaunchSsh(target_ip);
                        }
                    }

                    // Fullscreen (Ctrl+Enter)
                    let btn_full = egui::Button::new(
                        RichText::new("Fullscreen (Ctrl+Enter)").size(12.0).color(Color32::from_rgb(20, 30, 45)),
                    )
                    .fill(Color32::from_rgb(238, 241, 246))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
                    .rounding(Rounding::same(3.0));

                    if ui.add_enabled(is_running, btn_full).clicked() {
                        session.fullscreen = !session.fullscreen;
                    }

                });

                // Status indicators on their own row: on a narrow window they used to
                // overlap the toolbar buttons.
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if is_running {
                            if let Some(vnc) = &session.vnc_session {
                                let st = vnc.status.lock().unwrap().clone();
                                match st {
                                    VncStatus::Connected { width, height, .. } => {
                                        let status_text = format!("⏺ VGA Live ({}x{} RFB)", width, height);
                                        ui.label(RichText::new(status_text).size(11.5).color(Color32::from_rgb(30, 150, 60)).strong());
                                        ui.separator();
                                        keyboard_mode_badge(ui, vnc.supports_scancodes(), session.is_focused);
                                    }
                                    VncStatus::Connecting { .. } => {
                                        ui.label(RichText::new("⏺ Connecting RFB...").size(11.5).color(Color32::from_rgb(200, 140, 20)).strong());
                                    }
                                    VncStatus::Disconnected { error } => {
                                        let err_desc = match error.as_deref() {
                                            Some(e) if crate::net::parse_untrusted(e).is_some() => "certificate not trusted yet",
                                            Some(e) => e,
                                            None => "Disconnected",
                                        };
                                        ui.label(RichText::new(format!("🔴 RFB Error: {}", err_desc)).size(11.5).color(Color32::from_rgb(210, 40, 40)));
                                    }
                                }
                            } else {
                                let status_text = if session.is_focused {
                                    "⌨ Focused (Virtual VGA)"
                                } else {
                                    "⏺ VGA Ready (Click to capture)"
                                };
                                let col = if session.is_focused {
                                    Color32::from_rgb(0, 120, 215)
                                } else {
                                    Color32::from_rgb(30, 150, 60)
                                };
                                ui.label(RichText::new(status_text).size(11.5).color(col).strong());
                            }
                        } else {
                            ui.label(RichText::new(format!("🔴 Disconnected ({})", vm.power_state)).size(11.5).color(Color32::from_rgb(210, 40, 40)));
                        }
                    });
                });

                ui.add_space(4.0);

                // =========================================================================
                // 2. VIRTUAL HARDWARE MONITOR CANVAS (Virtual VGA connected to VM)
                // =========================================================================
                let available_size = ui.available_size();
                let width = available_size.x.max(640.0);
                let height = (available_size.y - 12.0).clamp(380.0, 850.0);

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

                let painter = ui.painter().clone();

                if !is_running {
                    // Monitor turned off / standby
                    painter.rect_filled(screen_rect, 4.0, Color32::from_rgb(15, 17, 22));
                    painter.rect_stroke(screen_rect, 4.0, Stroke::new(1.0_f32, Color32::from_rgb(45, 52, 65)));

                    let center = screen_rect.center();
                    painter.text(
                        center,
                        egui::Align2::CENTER_CENTER,
                        format!("Virtual Display Standby (No Video Signal)\n\nVM '{}' is {}\nOperating System: {}\nClick [Start] in toolbar or right-click to power on",
                            vm.name_label, vm.power_state, vm.os_name),
                        FontId::proportional(15.0),
                        Color32::from_rgb(140, 155, 180),
                    );

                    let btn_rect = Rect::from_center_size(Pos2::new(center.x, center.y + 70.0), Vec2::new(150.0, 32.0));
                    if ui.put(btn_rect, egui::Button::new(RichText::new("▶ Power On VM").size(13.0).color(Color32::WHITE)).fill(Color32::from_rgb(0, 120, 215))).clicked() {
                        action = ConsoleAction::StartVm(vm.opaque_ref.clone());
                    }
                    return action;
                }

                // Check if we have live VNC connected
                let mut has_live_vnc = false;
                if let Some(vnc) = &session.vnc_session {
                    let st = vnc.status.lock().unwrap().clone();
                    if let VncStatus::Connected { width: fb_w, height: fb_h, .. } = st {
                        // Keep the guest's aspect ratio (letterbox) so text and images are not distorted.
                        let image_rect = fit_rect(screen_rect, fb_w, fb_h, session.scale);
                        painter.rect_filled(screen_rect, 4.0, Color32::BLACK);
                        has_live_vnc = true;

                        // Check and update texture from framebuffer
                        let mut update_texture = false;
                        if let Ok(mut frame) = vnc.framebuffer.lock() {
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
                            }
                        }

                        // Forward keyboard events to VNC when focused
                        let capture = session.is_focused && ui.input(|i| i.focused);
                        if !capture {
                            // Never leave keys stuck down in the guest
                            for xt in session.pressed_scancodes.drain() {
                                vnc.send_scancode(false, xt);
                            }
                        } else if vnc.supports_scancodes() {
                            // Physical scancodes: the guest OS applies its own layout,
                            // so Italian/German/... keyboards, AltGr and the ISO <> key work.
                            for (code, down) in frame_keys() {
                                if let Some(xt) = keycode_to_xt(code) {
                                    if down {
                                        session.pressed_scancodes.insert(xt);
                                    } else if !session.pressed_scancodes.remove(&xt) {
                                        continue; // pressed before capture started
                                    }
                                    vnc.send_scancode(down, xt);
                                }
                            }
                        } else {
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
                        painter.rect_filled(screen_rect, 4.0, Color32::from_rgb(12, 16, 23));
                        let center = screen_rect.center();
                        painter.text(
                            center,
                            egui::Align2::CENTER_CENTER,
                            format!("Connecting to XenServer VGA Virtual Hardware...\n\n{}\nConsole Endpoint: {}\nOperating System: {}",
                                message, vm.console_url, vm.os_name),
                            FontId::proportional(14.0),
                            Color32::from_rgb(0, 180, 255),
                        );
                        ui.ctx().request_repaint();
                        return action;
                    } else if let VncStatus::Disconnected { error } = st {
                        // Show reconnection option
                        painter.rect_filled(screen_rect, 4.0, Color32::from_rgb(20, 14, 16));
                        let center = screen_rect.center();
                        let untrusted = error.as_deref().and_then(crate::net::parse_untrusted);
                        let reason = match &untrusted {
                            Some((key, _)) => format!("The certificate of {} is not trusted yet.\nVerify its fingerprint to open the console.", key),
                            None => error.as_deref().unwrap_or("Stream ended").to_string(),
                        };
                        painter.text(
                            center,
                            egui::Align2::CENTER_CENTER,
                            format!("VGA Console Disconnected\n\n{}\nHost: {}\nOperating System: {}",
                                reason, host_name, vm.os_name),
                            FontId::proportional(14.0),
                            Color32::from_rgb(240, 100, 100),
                        );
                        if let Some((key, fingerprint)) = untrusted {
                            let trust_btn = Rect::from_center_size(Pos2::new(center.x, center.y + 70.0), Vec2::new(220.0, 32.0));
                            if ui.put(trust_btn, egui::Button::new(RichText::new("🔐 Verify certificate...").size(13.0).color(Color32::WHITE)).fill(Color32::from_rgb(0, 120, 215))).clicked() {
                                action = ConsoleAction::TrustCert { key, fingerprint };
                            }
                            return action;
                        }

                        if let Some(at) = session.reconnect_at {
                            painter.text(
                                Pos2::new(center.x, center.y + 40.0),
                                egui::Align2::CENTER_CENTER,
                                format!("Reconnecting automatically in {:.0} s (attempt {})", (at - now).max(0.0).ceil(), session.reconnect_tries + 1),
                                FontId::proportional(12.5),
                                Color32::from_rgb(170, 180, 195),
                            );
                        }
                        let reconn_btn = Rect::from_center_size(Pos2::new(center.x, center.y + 70.0), Vec2::new(180.0, 32.0));
                        if ui.put(reconn_btn, egui::Button::new(RichText::new("↻ Reconnect Console").size(13.0).color(Color32::WHITE)).fill(Color32::from_rgb(0, 120, 215))).clicked() {
                            session.vnc_session = None;
                            session.reconnect_at = None;
                            session.reconnect_tries = 0;
                        }
                        return action;
                    }
                }

                if !has_live_vnc {
                    // No live console session (not connected, or the session is still opening): say so
                    painter.rect_filled(screen_rect, 4.0, Color32::from_rgb(12, 16, 23));
                    painter.rect_stroke(screen_rect, 4.0, Stroke::new(1.0_f32, Color32::from_rgb(45, 52, 65)));
                    let msg = if state.connected { "Console not available: no session to the host yet" } else { "Disconnected" };
                    painter.text(screen_rect.center(), egui::Align2::CENTER_CENTER, msg, FontId::proportional(15.0), Color32::from_rgb(160, 170, 185));
                    return action;
                }

                // Focus notification banner if unfocused
                if !session.is_focused {
                    let banner_rect = Rect::from_center_size(
                        Pos2::new(screen_rect.center().x, screen_rect.min.y + 24.0),
                        Vec2::new(320.0, 26.0),
                    );
                    painter.rect_filled(banner_rect, 4.0, Color32::from_rgba_premultiplied(0, 0, 0, 180));
                    painter.rect_stroke(banner_rect, 4.0, Stroke::new(1.0_f32, Color32::from_rgb(0, 120, 215)));
                    painter.text(
                        banner_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "🖱 Click inside screen to capture keyboard & mouse",
                        FontId::proportional(11.5),
                        Color32::from_rgb(220, 235, 255),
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
                ui.label(RichText::new("Pool Level Console").size(18.0).color(Color32::from_rgb(30, 40, 55)));
                ui.add_space(8.0);
                ui.label(RichText::new("Select an individual Virtual Machine or Host to view its hardware console.").size(13.0).color(Color32::from_rgb(100, 110, 125)));
            });
        }
        _ => {
            ui.vertical_centered(|ui| {
                ui.add_space(80.0);
                ui.label(RichText::new("No Console Available").size(16.0).color(Color32::from_rgb(120, 130, 145)));
                ui.label(RichText::new("Select a Virtual Machine from the navigation tree to open its virtual monitor.").size(12.5).color(Color32::from_rgb(140, 150, 165)));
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

fn keyboard_mode_badge(ui: &mut Ui, scancodes: bool, captured: bool) {
    let (text, tip) = keyboard_mode_text(scancodes, captured);
    let color = if scancodes {
        Color32::from_rgb(30, 150, 60)
    } else {
        Color32::from_rgb(200, 120, 0)
    };
    let mut rt = RichText::new(text).size(11.5).color(color);
    if captured {
        rt = rt.strong();
    }
    ui.label(rt).on_hover_text(tip);
}

/// X11 keysym for a character: Latin-1 maps 1:1, everything else uses the
/// Unicode keysym range (0x01000000 + code point).
fn char_to_keysym(ch: char) -> u32 {
    let cp = ch as u32;
    if (0x20..=0x7E).contains(&cp) || (0xA0..=0xFF).contains(&cp) {
        cp
    } else {
        0x0100_0000 | cp
    }
}

/// Physical key to XT (set 1) scancode as used by the QEMU Extended Key Event.
/// 0xE0-prefixed keys are encoded as 0x80 | second byte.
fn keycode_to_xt(code: KeyCode) -> Option<u32> {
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

fn map_egui_key_to_x11(key: Key) -> u32 {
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
/// it does not fit). Centered, with black bars on the free sides.
fn fit_rect(outer: Rect, w: u32, h: u32, scale: bool) -> Rect {
    if w == 0 || h == 0 || outer.width() <= 0.0 || outer.height() <= 0.0 {
        return outer;
    }
    let (w, h) = (w as f32, h as f32);
    let mut k = (outer.width() / w).min(outer.height() / h);
    if !scale {
        k = k.min(1.0);
    }
    Rect::from_center_size(outer.center(), Vec2::new(w * k, h * k))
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
        ui.label(RichText::new(format!("No console for host {}", host.name_label)).size(16.0).color(Color32::from_rgb(120, 130, 145)));
        ui.label(
            RichText::new("The pool did not report a console for this host's control domain (not connected yet, or not exposed by XAPI).")
                .size(12.5)
                .color(Color32::from_rgb(140, 150, 165)),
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
        let r = fit_rect(outer, 1024, 768, true);
        assert!((r.width() / r.height() - 1024.0 / 768.0).abs() < 1e-3);
        assert_eq!(r.height(), 600.0);
        assert_eq!(r.center(), outer.center());
        // Native size when it fits and scaling is off
        let r = fit_rect(outer, 640, 384, false);
        assert_eq!((r.width(), r.height()), (640.0, 384.0));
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
}
