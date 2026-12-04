use egui::{RichText, Window};
use crate::model::{ClusterState, VmPowerState, VmRecord};

#[derive(Debug, Clone)]
pub struct NewVmDialog {
    pub is_open: bool,
    pub template: String,
    pub name: String,
    pub description: String,
    pub vcpus: u32,
    pub memory_gb: u32,
    pub disk_gb: u32,
    pub target_host_ref: String,
}

impl Default for NewVmDialog {
    fn default() -> Self {
        Self {
            is_open: false,
            template: "Ubuntu 22.04 LTS (x86_64)".into(),
            name: "new-virtual-machine".into(),
            description: "Created via inXpire Hypervisor Control Wizard".into(),
            vcpus: 4,
            memory_gb: 8,
            disk_gb: 50,
            target_host_ref: "OpaqueRef:host_1".into(),
        }
    }
}

pub enum NewVmAction {
    None,
    Create(VmRecord),
    Cancel,
}

pub fn render_new_vm_dialog(
    ctx: &egui::Context,
    dialog: &mut NewVmDialog,
    state: &ClusterState,
) -> NewVmAction {
    if !dialog.is_open {
        return NewVmAction::None;
    }

    let mut action = NewVmAction::None;

    Window::new("New VM Wizard - inXpire Hypervisor Control")
        .collapsible(false)
        .resizable(false)
        .default_width(480.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(RichText::new("Configure the template, compute, and storage for the new VM:").size(13.0));
            ui.add_space(8.0);

            egui::Grid::new("new_vm_form_grid")
                .num_columns(2)
                .spacing([16.0, 10.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Template:").strong());
                    egui::ComboBox::from_id_salt("template_combo")
                        .selected_text(&dialog.template)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut dialog.template, "Ubuntu 22.04 LTS (x86_64)".into(), "Ubuntu 22.04 LTS (x86_64)");
                            ui.selectable_value(&mut dialog.template, "Debian 12 (bookworm)".into(), "Debian 12 (bookworm)");
                            ui.selectable_value(&mut dialog.template, "Microsoft Windows Server 2022".into(), "Microsoft Windows Server 2022");
                            ui.selectable_value(&mut dialog.template, "AlmaLinux 9 / Rocky Linux 9".into(), "AlmaLinux 9 / Rocky Linux 9");
                            ui.selectable_value(&mut dialog.template, "Alpine Linux 3.20".into(), "Alpine Linux 3.20");
                        });
                    ui.end_row();

                    ui.label(RichText::new("VM Name:").strong());
                    ui.add(egui::TextEdit::singleline(&mut dialog.name).desired_width(260.0));
                    ui.end_row();

                    ui.label(RichText::new("Description:").strong());
                    ui.add(egui::TextEdit::singleline(&mut dialog.description).desired_width(260.0));
                    ui.end_row();

                    ui.label(RichText::new("Home Server:").strong());
                    egui::ComboBox::from_id_salt("host_combo")
                        .selected_text(
                            state.hosts.iter().find(|h| h.opaque_ref == dialog.target_host_ref).map(|h| h.name_label.as_str()).unwrap_or("Select host")
                        )
                        .show_ui(ui, |ui| {
                            for host in &state.hosts {
                                ui.selectable_value(&mut dialog.target_host_ref, host.opaque_ref.clone(), &host.name_label);
                            }
                        });
                    ui.end_row();

                    ui.label(RichText::new("vCPUs:").strong());
                    ui.add(egui::Slider::new(&mut dialog.vcpus, 1..=32).text("vCPUs"));
                    ui.end_row();

                    ui.label(RichText::new("Memory:").strong());
                    ui.add(egui::Slider::new(&mut dialog.memory_gb, 1..=128).text("GB RAM"));
                    ui.end_row();

                    ui.label(RichText::new("Virtual Disk:").strong());
                    ui.add(egui::Slider::new(&mut dialog.disk_gb, 10..=1000).text("GB VHD"));
                    ui.end_row();
                });

            ui.add_space(14.0);
            ui.separator();

            ui.horizontal(|ui| {
                if ui.button(RichText::new("Create VM").strong()).clicked() {
                    let new_ref = format!("OpaqueRef:vm_custom_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(999));
                    let mem_bytes = (dialog.memory_gb as u64) * 1024 * 1024 * 1024;
                    let disk_bytes = (dialog.disk_gb as u64) * 1024 * 1024 * 1024;

                    let new_vm = VmRecord {
                        opaque_ref: new_ref,
                        uuid: "c8e2-0001-custom-uuid".into(),
                        name_label: dialog.name.clone(),
                        name_description: dialog.description.clone(),
                        tags: Vec::new(),
                        power_state: VmPowerState::Halted,
                        vcpus: dialog.vcpus,
                        memory_actual_bytes: mem_bytes,
                        memory_dynamic_min: mem_bytes / 2,
                        memory_dynamic_max: mem_bytes,
                        memory_static_max: mem_bytes,
                        os_name: dialog.template.clone(),
                        ip_address: "---".into(),
                        host_ref: dialog.target_host_ref.clone(),
                        disk_size_bytes: disk_bytes,
                        cpu_usage_pct: 0.0,
                        uptime_seconds: 0,
                        is_template: false,
                        console_url: String::new(),
                        console_protocol: "rfb".into(),
                        ha_restart_priority: String::new(),
                        ha_order: 0,
                        ha_start_delay: 0,
                    };

                    action = NewVmAction::Create(new_vm);
                    dialog.is_open = false;
                }

                if ui.button("Cancel").clicked() {
                    action = NewVmAction::Cancel;
                    dialog.is_open = false;
                }
            });
        });

    action
}
