use crate::ui::theme::Bold as _;
use egui::{RichText, Window};
use crate::config::{AppConfig, ServerConnectionConfig};

#[derive(Debug, Clone)]
pub struct AddServerDialog {
    pub is_open: bool,
    pub profile_id: Option<String>,
    pub friendly_name: String,
    pub server_host: String,
    pub server_port: u16,
    pub username: String,
    pub password: String,
    pub verify_tls: bool,
    pub accept_self_signed: bool,
    pub remember_credentials: bool,
    pub auto_connect: bool,
    pub error_message: Option<String>,
    pub status_message: Option<String>,
    /// Proxmox VE instead of XCP-ng / XenServer
    pub proxmox: bool,
    /// 2FA code for this connection only (Proxmox TOTP), never saved
    pub otp: String,
}

impl Default for AddServerDialog {
    fn default() -> Self {
        Self {
            is_open: false,
            profile_id: None,
            friendly_name: "New XCP-ng Pool".into(),
            server_host: String::new(),
            server_port: 443,
            username: "root".into(),
            password: "".into(),
            verify_tls: true,
            accept_self_signed: true,
            remember_credentials: true,
            auto_connect: true,
            error_message: None,
            status_message: None,
            proxmox: false,
            otp: String::new(),
        }
    }
}

impl AddServerDialog {
    /// Populate dialog fields from a server connection profile.
    pub fn populate_from(&mut self, srv: &ServerConnectionConfig) {
        self.profile_id = Some(srv.id.clone());
        self.friendly_name = srv.name.clone();
        self.server_host = srv.host.clone();
        self.server_port = srv.port;
        self.username = srv.username.clone();
        self.password = srv.password.clone();
        self.verify_tls = srv.verify_tls;
        self.accept_self_signed = srv.accept_self_signed;
        self.auto_connect = srv.auto_connect;
        self.remember_credentials = true;
        self.error_message = None;
        self.status_message = None;
        self.proxmox = srv.is_proxmox();
        self.otp.clear();
    }

    /// Reset fields for adding a fresh server profile.
    pub fn reset_new(&mut self) {
        self.profile_id = None;
        self.friendly_name = "New XCP-ng Pool".into();
        self.server_host = "".into();
        self.server_port = 443;
        self.username = "root".into();
        self.password = "".into();
        self.verify_tls = true;
        self.accept_self_signed = true;
        self.remember_credentials = true;
        self.auto_connect = false;
        self.error_message = None;
        self.status_message = None;
        self.proxmox = false;
        self.otp.clear();
    }
}

pub enum AddServerAction {
    None,
    Connect {
        profile_id: Option<String>,
        friendly_name: String,
        host: String,
        port: u16,
        user: String,
        pass: String,
        allow_untrusted: bool,
        verify_tls: bool,
        remember: bool,
        auto_connect: bool,
        proxmox: bool,
        otp: String,
    },
    SaveProfile {
        profile_id: Option<String>,
        friendly_name: String,
        host: String,
        port: u16,
        user: String,
        pass: String,
        allow_untrusted: bool,
        verify_tls: bool,
        auto_connect: bool,
        proxmox: bool,
    },
    DeleteProfile {
        id: String,
    },
    Cancel,
}

pub fn render_add_server_dialog(
    ctx: &egui::Context,
    dialog: &mut AddServerDialog,
    config: &AppConfig,
) -> AddServerAction {
    if !dialog.is_open {
        return AddServerAction::None;
    }

    let mut action = AddServerAction::None;

    Window::new("🌐 Connect to a Pool / Server - inXpire Hypervisor Control")
        .collapsible(false)
        .resizable(false)
        .default_width(480.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(RichText::new("Configure connection details for an XCP-ng / XenServer pool or a Proxmox VE cluster:").size(13.0));
            ui.add_space(8.0);

            // Saved Profile Selector Bar
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Saved Pools:").bold());
                    
                    let current_selected_label = if let Some(pid) = &dialog.profile_id {
                        if let Some(srv) = config.servers.iter().find(|s| &s.id == pid) {
                            format!("{} ({})", srv.name, srv.host)
                        } else {
                            "(Custom / Unsaved)".into()
                        }
                    } else {
                        "(New Connection)".into()
                    };

                    egui::ComboBox::from_id_salt("saved_pools_combo")
                        .width(260.0)
                        .selected_text(current_selected_label)
                        .show_ui(ui, |ui| {
                            for srv in &config.servers {
                                let label = format!("{} ({}:{})", srv.name, srv.host, srv.port);
                                let is_selected = dialog.profile_id.as_deref() == Some(&srv.id);
                                if ui.selectable_label(is_selected, label).clicked() {
                                    dialog.populate_from(srv);
                                }
                            }
                            ui.separator();
                            if ui.selectable_label(dialog.profile_id.is_none(), "➕ Add New Connection...").clicked() {
                                dialog.reset_new();
                            }
                        });

                    if let Some(pid) = &dialog.profile_id {
                        if ui.button("🗑 Delete").on_hover_text("Delete this saved profile from disk").clicked() {
                            action = AddServerAction::DeleteProfile { id: pid.clone() };
                            dialog.reset_new();
                        }
                    }
                });
            });

            ui.add_space(8.0);

            // Server Connection Parameters Grid
            egui::Grid::new("add_server_form_grid")
                .num_columns(2)
                .spacing([14.0, 10.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Server type:").bold());
                    ui.horizontal(|ui| {
                        let was = dialog.proxmox;
                        ui.radio_value(&mut dialog.proxmox, false, "XCP-ng / XenServer");
                        ui.radio_value(&mut dialog.proxmox, true, "Proxmox VE");
                        if was != dialog.proxmox {
                            // Swap the defaults that differ between the two
                            if dialog.proxmox {
                                if dialog.server_port == 443 {
                                    dialog.server_port = crate::pve::DEFAULT_PORT;
                                }
                                if dialog.username == "root" {
                                    dialog.username = "root@pam".into();
                                }
                            } else {
                                if dialog.server_port == crate::pve::DEFAULT_PORT {
                                    dialog.server_port = 443;
                                }
                                if dialog.username == "root@pam" {
                                    dialog.username = "root".into();
                                }
                            }
                        }
                    });
                    ui.end_row();

                    ui.label(RichText::new("Profile Name:").bold());
                    ui.add(egui::TextEdit::singleline(&mut dialog.friendly_name).desired_width(280.0));
                    ui.end_row();

                    ui.label(RichText::new("Server / IP:").bold());
                    ui.add(egui::TextEdit::singleline(&mut dialog.server_host).hint_text("e.g. 192.168.1.10 or xcp-master.example.local").desired_width(280.0));
                    ui.end_row();

                    ui.label(RichText::new("Port:").bold());
                    let mut port_str = dialog.server_port.to_string();
                    if ui.add(egui::TextEdit::singleline(&mut port_str).desired_width(90.0)).changed() {
                        if let Ok(p) = port_str.parse::<u16>() {
                            dialog.server_port = p;
                        }
                    }
                    ui.end_row();

                    ui.label(RichText::new(if dialog.proxmox { "User or token ID:" } else { "Username:" }).bold());
                    let hint = if dialog.proxmox { "root@pam, or user@pve!tokenid for an API token" } else { "root" };
                    ui.add(egui::TextEdit::singleline(&mut dialog.username).hint_text(hint).desired_width(280.0));
                    ui.end_row();

                    let token = dialog.proxmox && dialog.username.contains('!');
                    ui.label(RichText::new(if token { "Token secret:" } else { "Password:" }).bold());
                    ui.add(egui::TextEdit::singleline(&mut dialog.password).password(true).desired_width(280.0));
                    ui.end_row();

                    if dialog.proxmox && !token {
                        ui.label(RichText::new("2FA code:").bold());
                        ui.add(egui::TextEdit::singleline(&mut dialog.otp).hint_text("only if the account has TOTP (not saved)").desired_width(280.0));
                        ui.end_row();
                    }
                });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);

            // Persistence & Security Options
            ui.label(RichText::new("Credentials & Security Configuration:").bold());
            
            crate::ui::theme::checkbox(ui, 
                &mut dialog.remember_credentials,
                RichText::new("💾 Save connection permanently (IP, user & encrypted password)").color(crate::ui::theme::rgb(0, 110, 200)),
            ).on_hover_text("Saves IP, username and settings in connections.json. The password is encrypted (AES-256-GCM) with a key kept in the OS keychain.");
            if dialog.remember_credentials && crate::config::vault::key_in_file() {
                ui.label(
                    RichText::new(if cfg!(target_os = "macos") {
                        "ℹ The encryption key is in master.key (readable only by your user) next to the configuration. \
                         Anyone who can read your user files can decrypt saved passwords."
                    } else {
                        "⚠ No OS keychain available: the encryption key is in master.key next to the configuration. \
                         Anyone who can read your user files can decrypt saved passwords. \
                         Install/unlock a keyring (GNOME Keyring, KWallet) to protect it."
                    })
                    .small()
                    .color(crate::ui::theme::rgb(190, 110, 0)),
                );
            }

            crate::ui::theme::checkbox(ui, 
                &mut dialog.auto_connect,
                "⚡ Connect automatically to this pool on application startup",
            );

            crate::ui::theme::checkbox(ui, &mut dialog.accept_self_signed, "Allow self-signed TLS certificates (standard XenServer/XCP-ng)");
            crate::ui::theme::checkbox(ui, &mut dialog.verify_tls, "Verify TLS Certificate with System PKI store");

            if let Some(err) = &dialog.error_message {
                ui.add_space(6.0);
                ui.label(RichText::new(format!("⚠ {}", err)).color(crate::ui::theme::rgb(220, 60, 60)));
            }

            if let Some(msg) = &dialog.status_message {
                ui.add_space(6.0);
                ui.label(RichText::new(format!("✔ {}", msg)).color(crate::ui::theme::rgb(30, 160, 50)));
            }

            ui.add_space(12.0);
            ui.separator();

            ui.horizontal(|ui| {
                if ui.button(RichText::new("🔌 Connect").bold().color(crate::ui::theme::rgb(0, 90, 180))).clicked() {
                    if dialog.server_host.trim().is_empty() {
                        dialog.error_message = Some("Please specify a valid server IP address or hostname.".into());
                    } else {
                        action = AddServerAction::Connect {
                            profile_id: dialog.profile_id.clone(),
                            friendly_name: if dialog.friendly_name.trim().is_empty() {
                                format!("Pool ({})", dialog.server_host.trim())
                            } else {
                                dialog.friendly_name.clone()
                            },
                            host: dialog.server_host.trim().to_string(),
                            port: dialog.server_port,
                            user: dialog.username.trim().to_string(),
                            pass: dialog.password.clone(),
                            allow_untrusted: dialog.accept_self_signed,
                            verify_tls: dialog.verify_tls,
                            remember: dialog.remember_credentials,
                            auto_connect: dialog.auto_connect,
                            proxmox: dialog.proxmox,
                            otp: std::mem::take(&mut dialog.otp),
                        };
                        dialog.is_open = false;
                    }
                }

                if ui.button("💾 Save Profile").on_hover_text("Save credentials to disk without connecting").clicked() {
                    if dialog.server_host.trim().is_empty() {
                        dialog.error_message = Some("Please specify a valid server IP address or hostname.".into());
                    } else {
                        action = AddServerAction::SaveProfile {
                            profile_id: dialog.profile_id.clone(),
                            friendly_name: if dialog.friendly_name.trim().is_empty() {
                                format!("Pool ({})", dialog.server_host.trim())
                            } else {
                                dialog.friendly_name.clone()
                            },
                            host: dialog.server_host.trim().to_string(),
                            port: dialog.server_port,
                            user: dialog.username.trim().to_string(),
                            pass: dialog.password.clone(),
                            allow_untrusted: dialog.accept_self_signed,
                            verify_tls: dialog.verify_tls,
                            auto_connect: dialog.auto_connect,
                            proxmox: dialog.proxmox,
                        };
                        dialog.status_message = Some("Configuration saved permanently to disk.".into());
                    }
                }

                if ui.button("Cancel").clicked() {
                    action = AddServerAction::Cancel;
                    dialog.is_open = false;
                }
            });
        });

    action
}
