use crate::ui::theme::Bold as _;
use egui::{RichText, Window};
use crate::model::SrRecord;

#[derive(Debug, Clone)]
pub struct NewSrDialog {
    pub is_open: bool,
    pub sr_type: String,
    pub name: String,
    pub description: String,
    pub server_path: String,
    pub size_gb: u32,
    pub shared: bool,
}

impl Default for NewSrDialog {
    fn default() -> Self {
        Self {
            is_open: false,
            sr_type: "NFS VHD".into(),
            name: "New Shared Storage Repository".into(),
            description: "High-performance NFS Datastore".into(),
            server_path: "192.168.1.50:/exports/vms".into(),
            size_gb: 1000,
            shared: true,
        }
    }
}

pub enum NewSrAction {
    None,
    Create(SrRecord),
    Cancel,
}

pub fn render_new_sr_dialog(
    ctx: &egui::Context,
    dialog: &mut NewSrDialog,
) -> NewSrAction {
    if !dialog.is_open {
        return NewSrAction::None;
    }

    let mut action = NewSrAction::None;

    Window::new("New Storage Repository (SR) Wizard - inXpire Hypervisor Control")
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(RichText::new("Choose the storage type and configure connection parameters:").size(13.0));
            ui.add_space(8.0);

            egui::Grid::new("new_sr_form_grid")
                .num_columns(2)
                .spacing([16.0, 10.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Type:").bold());
                    egui::ComboBox::from_id_salt("sr_type_combo")
                        .selected_text(&dialog.sr_type)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut dialog.sr_type, "NFS VHD".into(), "NFS VHD (Network File System)");
                            ui.selectable_value(&mut dialog.sr_type, "Software iSCSI".into(), "Software iSCSI (Block Storage)");
                            ui.selectable_value(&mut dialog.sr_type, "Local LVM / EXT4".into(), "Local LVM / EXT4 (Direct Attached)");
                            ui.selectable_value(&mut dialog.sr_type, "SMB / CIFS".into(), "Windows File Sharing (SMB / CIFS)");
                            ui.selectable_value(&mut dialog.sr_type, "ISO Library (NFS)".into(), "ISO Library (NFS Share)");
                        });
                    ui.end_row();

                    ui.label(RichText::new("Name:").bold());
                    ui.add(egui::TextEdit::singleline(&mut dialog.name).desired_width(260.0));
                    ui.end_row();

                    ui.label(RichText::new("Description:").bold());
                    ui.add(egui::TextEdit::singleline(&mut dialog.description).desired_width(260.0));
                    ui.end_row();

                    ui.label(RichText::new("Share / Target:").bold());
                    ui.add(egui::TextEdit::singleline(&mut dialog.server_path).desired_width(260.0));
                    ui.end_row();

                    ui.label(RichText::new("Capacity:").bold());
                    ui.add(egui::Slider::new(&mut dialog.size_gb, 50..=10000).text("GB"));
                    ui.end_row();

                    ui.label(RichText::new("Pool Shared:").bold());
                    crate::ui::theme::checkbox(ui, &mut dialog.shared, "Share across all pool hosts");
                    ui.end_row();
                });

            ui.add_space(14.0);
            ui.separator();

            ui.horizontal(|ui| {
                if ui.button(RichText::new("Create Storage Repository").bold()).clicked() {
                    let new_sr = SrRecord {
                        opaque_ref: format!("OpaqueRef:sr_custom_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(888)),
                        uuid: "s9d3-0001-custom-uuid".into(),
                        name_label: dialog.name.clone(),
                        name_description: dialog.description.clone(),
                        tags: Vec::new(),
                        sr_type: dialog.sr_type.clone(),
                        physical_size_bytes: (dialog.size_gb as u64) * 1024 * 1024 * 1024,
                        physical_utilisation_bytes: 0,
                        shared: dialog.shared,
                        location: dialog.server_path.clone(),
                    };

                    action = NewSrAction::Create(new_sr);
                    dialog.is_open = false;
                }

                if ui.button("Cancel").clicked() {
                    action = NewSrAction::Cancel;
                    dialog.is_open = false;
                }
            });
        });

    action
}
