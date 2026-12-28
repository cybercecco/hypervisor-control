//! First-connection certificate confirmation (TOFU with user check), like `ssh`.

use crate::ui::theme::Bold as _;
use egui::{RichText, Window};

#[derive(Default)]
pub struct TrustCertDialog {
    pub is_open: bool,
    /// Connection slot to reconnect after the user trusts the certificate
    pub slot: u64,
    /// "host:port"
    pub key: String,
    /// SHA-256 fingerprint, AA:BB:...
    pub fingerprint: String,
}

pub enum TrustAction {
    None,
    Trust { slot: u64, key: String, fingerprint: String },
    Reject,
}

impl TrustCertDialog {
    pub fn open(&mut self, slot: u64, key: String, fingerprint: String) {
        self.is_open = true;
        self.slot = slot;
        self.key = key;
        self.fingerprint = fingerprint;
    }
}

pub fn render_trust_dialog(ctx: &egui::Context, d: &mut TrustCertDialog) -> TrustAction {
    let mut action = TrustAction::None;
    if !d.is_open {
        return action;
    }
    let host = d.key.rsplit_once(':').map(|(h, _)| h.to_string()).unwrap_or_else(|| d.key.clone());
    Window::new("🔐 Verify server certificate")
        .collapsible(false)
        .resizable(false)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(RichText::new(format!("First connection to {}", d.key)).bold().size(15.0));
            ui.add_space(4.0);
            ui.label("The server uses a certificate this computer has never seen. Before trusting it, compare its fingerprint with the one on the host:");
            ui.add_space(6.0);
            ui.label(RichText::new("SHA-256 fingerprint offered by the server:").small());
            let mut fp = d.fingerprint.clone();
            ui.add(egui::TextEdit::multiline(&mut fp).font(egui::TextStyle::Monospace).desired_rows(2).desired_width(f32::INFINITY));
            ui.add_space(6.0);
            ui.label(RichText::new("On the XCP-ng host (console or SSH) run:").small());
            let mut cmd = "openssl x509 -noout -fingerprint -sha256 -in /etc/xensource/xapi-ssl.pem".to_string();
            ui.add(egui::TextEdit::singleline(&mut cmd).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "Trust it only if the two values are identical. A different value can mean someone is intercepting the connection to {}.",
                    host
                ))
                .color(crate::ui::theme::rgb(190, 110, 0)),
            );
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Fingerprints match — trust and connect").bold()).clicked() {
                    action = TrustAction::Trust { slot: d.slot, key: d.key.clone(), fingerprint: d.fingerprint.clone() };
                    d.is_open = false;
                }
                if ui.button("Cancel").clicked() {
                    action = TrustAction::Reject;
                    d.is_open = false;
                }
            });
        });
    action
}
