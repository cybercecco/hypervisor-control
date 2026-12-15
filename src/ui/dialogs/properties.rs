use egui::{Color32, RichText, Rounding, ScrollArea, Stroke, Ui};
use crate::model::{ClusterState, SelectedItem, VmPowerState};

#[derive(Debug, Clone)]
pub struct PropertiesDialog {
    pub is_open: bool,
    pub target: SelectedItem,
    pub selected_category: String,

    // General Fields
    pub name_label: String,
    pub name_description: String,
    pub tags: String,
    pub folder: String,

    // VM Specific: CPU & Topology
    pub vcpus: u32,
    pub max_vcpus: u32,
    pub cpu_weight: u32,

    // VM Specific: Boot & Startup
    pub boot_dvd_first: bool,
    pub boot_params: String,
    pub auto_power_on: bool,
    pub start_delay_secs: u32,

    // VM Specific: Home Server / Placement
    pub home_server_ref: Option<String>,

    // VM Specific: Advanced Options
    pub viridian_enabled: bool,
    pub shadow_multiplier: f32,

    // Pool Specific: Default SR
    pub pool_default_sr_ref: String,
}

impl Default for PropertiesDialog {
    fn default() -> Self {
        Self {
            is_open: false,
            target: SelectedItem::None,
            selected_category: "General".into(),
            name_label: String::new(),
            name_description: String::new(),
            tags: String::new(),
            folder: String::new(),
            vcpus: 2,
            max_vcpus: 4,
            cpu_weight: 256,
            boot_dvd_first: true,
            boot_params: String::new(),
            auto_power_on: false,
            start_delay_secs: 0,
            home_server_ref: None,
            viridian_enabled: true,
            shadow_multiplier: 1.0,
            pool_default_sr_ref: String::new(),
        }
    }
}

impl PropertiesDialog {
    pub fn open_for(&mut self, state: &ClusterState, target: SelectedItem) {
        self.open_for_category(state, target, "General");
    }

    pub fn open_for_category(&mut self, state: &ClusterState, target: SelectedItem, category: &str) {
        self.is_open = true;
        self.target = target.clone();
        self.selected_category = category.into();

        match &target {
            SelectedItem::Vm(vm_ref) => {
                if let Some(vm) = state.vms.iter().find(|v| &v.opaque_ref == vm_ref) {
                    self.name_label = vm.name_label.clone();
                    self.name_description = vm.name_description.clone();
                    self.vcpus = vm.vcpus.max(1);
                    self.max_vcpus = (vm.vcpus * 2).max(self.vcpus);
                    self.home_server_ref = if vm.host_ref.is_empty() { None } else { Some(vm.host_ref.clone()) };
                    self.tags = "production, critical, daily-backup".into();
                    self.folder = "Infrastructure / Core Services".into();
                    self.viridian_enabled = vm.os_name.to_lowercase().contains("windows");
                    self.boot_dvd_first = true;
                }
            }
            SelectedItem::Host(host_ref) => {
                if let Some(host) = state.hosts.iter().find(|h| &h.opaque_ref == host_ref) {
                    self.name_label = host.name_label.clone();
                    self.name_description = host.name_description.clone();
                    self.tags = "hypervisor, node, xeon".into();
                    self.folder = "Hosts / Production Cluster".into();
                }
            }
            SelectedItem::Pool(_) | SelectedItem::None => {
                self.name_label = state.pool.name_label.clone();
                self.name_description = state.pool.name_description.clone();
                self.pool_default_sr_ref = state.pool.default_sr_ref.clone();
                self.tags = "pool, enterprise, xcp-ng".into();
                self.folder = "Root Infrastructure".into();
            }
            SelectedItem::Sr(sr_ref) => {
                if let Some(sr) = state.srs.iter().find(|s| &s.opaque_ref == sr_ref) {
                    self.name_label = sr.name_label.clone();
                    self.name_description = sr.name_description.clone();
                    self.tags = format!("storage, {}, {}", sr.sr_type, if sr.shared { "shared" } else { "local" });
                    self.folder = "Storage Repositories".into();
                }
            }
            SelectedItem::Network(net_ref) => {
                if let Some(net) = state.networks.iter().find(|n| &n.opaque_ref == net_ref) {
                    self.name_label = net.name_label.clone();
                    self.name_description = net.name_description.clone();
                    self.tags = "network, vlan".into();
                    self.folder = "Virtual Networks".into();
                }
            }
        }
    }
}

pub enum PropertiesAction {
    None,
    Cancel,
    SaveVm {
        vm_ref: String,
        name: String,
        description: String,
        vcpus: u32,
        host_affinity: Option<String>,
        auto_power_on: bool,
    },
    SaveHost {
        host_ref: String,
        name: String,
        description: String,
    },
    SavePool {
        pool_ref: String,
        name: String,
        description: String,
        default_sr_ref: Option<String>,
    },
}

pub fn render_properties_dialog(
    ctx: &egui::Context,
    dialog: &mut PropertiesDialog,
    state: &ClusterState,
) -> PropertiesAction {
    if !dialog.is_open {
        return PropertiesAction::None;
    }

    let mut action = PropertiesAction::None;
    let mut is_open = dialog.is_open;

    let title = match &dialog.target {
        SelectedItem::Vm(vm_ref) => {
            let name = state.vms.iter().find(|v| &v.opaque_ref == vm_ref).map(|v| v.name_label.as_str()).unwrap_or("Virtual Machine");
            format!("'{}' Properties", name)
        }
        SelectedItem::Host(host_ref) => {
            let name = state.hosts.iter().find(|h| &h.opaque_ref == host_ref).map(|h| h.name_label.as_str()).unwrap_or("Host");
            format!("'{}' Properties", name)
        }
        SelectedItem::Pool(_) => format!("'{}' Properties", state.pool.name_label),
        SelectedItem::Sr(sr_ref) => {
            let name = state.srs.iter().find(|s| &s.opaque_ref == sr_ref).map(|s| s.name_label.as_str()).unwrap_or("Storage");
            format!("'{}' Properties", name)
        }
        SelectedItem::Network(net_ref) => {
            let name = state.networks.iter().find(|n| &n.opaque_ref == net_ref).map(|n| n.name_label.as_str()).unwrap_or("Network");
            format!("'{}' Properties", name)
        }
        SelectedItem::None => "Properties".into(),
    };

    egui::Window::new(RichText::new(&title).size(15.0).strong())
        .open(&mut is_open)
        .resizable(true)
        .default_size([720.0, 520.0])
        .min_size([580.0, 420.0])
        .collapsible(false)
        .show(ctx, |ui| {
            // Top description bar
            ui.horizontal(|ui| {
                ui.label(RichText::new("⚙").size(20.0));
                ui.vertical(|ui| {
                    ui.label(RichText::new(format!("Modify settings and hardware properties for {}", title)).size(12.0).color(crate::ui::theme::rgb(90, 100, 115)));
                });
            });
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);

            // Two-column layout: Left navigation sidebar, Right property sheet
            ui.horizontal(|ui| {
                // LEFT SIDEBAR: Categories
                ui.vertical(|ui| {
                    ui.set_width(170.0);
                    egui::Frame::none()
                        .fill(crate::ui::theme::rgb(245, 247, 250))
                        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230)))
                        .rounding(Rounding::same(3.0))
                        .inner_margin(egui::Margin::symmetric(4.0, 4.0))
                        .show(ui, |ui| {
                            ui.set_height(380.0);
                            ScrollArea::vertical().show(ui, |ui| {
                                let categories: Vec<(&str, &str)> = match &dialog.target {
                                    SelectedItem::Vm(_) => vec![
                                        ("General", "📋 General"),
                                        ("CustomFields", "🏷 Custom Fields"),
                                        ("CPU", "⚡ CPU (vCPUs)"),
                                        ("BootOptions", "💾 Boot Options"),
                                        ("HomeServer", "🏠 Home Server"),
                                        ("StartOptions", "🚀 Start Options"),
                                        ("Advanced", "⚙ Advanced Options"),
                                    ],
                                    SelectedItem::Host(_) => vec![
                                        ("General", "📋 General"),
                                        ("CustomFields", "🏷 Custom Fields"),
                                        ("Power", "🔌 Power Management"),
                                        ("Alerts", "🔔 Alerts"),
                                    ],
                                    SelectedItem::Pool(_) => vec![
                                        ("General", "📋 General"),
                                        ("StorageDefaults", "🗄 Storage Defaults"),
                                        ("HA", "🛡 High Availability"),
                                    ],
                                    _ => vec![
                                        ("General", "📋 General"),
                                        ("CustomFields", "🏷 Custom Fields"),
                                    ],
                                };

                                for (cat_id, cat_label) in categories {
                                    let is_sel = dialog.selected_category == cat_id;
                                    let btn = egui::Button::new(
                                        RichText::new(cat_label)
                                            .strong()
                                            .color(if is_sel { crate::ui::theme::rgb(0, 102, 204) } else { crate::ui::theme::rgb(45, 55, 70) }),
                                    )
                                    .fill(if is_sel { crate::ui::theme::rgb(222, 238, 253) } else { Color32::TRANSPARENT })
                                    .stroke(if is_sel { Stroke::new(1.0_f32, crate::ui::theme::rgb(130, 185, 245)) } else { Stroke::NONE })
                                    .rounding(Rounding::same(2.0));

                                    if ui.add_sized([160.0, 26.0], btn).clicked() {
                                        dialog.selected_category = cat_id.into();
                                    }
                                }
                            });
                        });
                });

                ui.add_space(8.0);

                // RIGHT CONTENT: Property Pages
                ui.vertical(|ui| {
                    ScrollArea::vertical().show(ui, |ui| {
                        match dialog.selected_category.as_str() {
                            "General" => render_page_general(ui, dialog),
                            "CustomFields" => render_page_custom_fields(ui, dialog),
                            "CPU" => render_page_cpu(ui, dialog, state),
                            "BootOptions" => render_page_boot_options(ui, dialog),
                            "HomeServer" => render_page_home_server(ui, dialog, state),
                            "StartOptions" => render_page_start_options(ui, dialog),
                            "Advanced" => render_page_advanced(ui, dialog),
                            "Power" => render_page_power(ui, dialog),
                            "Alerts" => render_page_alerts(ui, dialog),
                            "StorageDefaults" => render_page_storage_defaults(ui, dialog, state),
                            "HA" => render_page_ha(ui, dialog),
                            _ => render_page_general(ui, dialog),
                        }
                    });
                });
            });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);

            // Bottom Action Bar: OK and Cancel
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        action = PropertiesAction::Cancel;
                    }

                    let ok_btn = egui::Button::new(
                        RichText::new("OK").strong().color(crate::ui::theme::map(Color32::WHITE)),
                    )
                    .fill(crate::ui::theme::rgb(0, 120, 215))
                    .rounding(Rounding::same(3.0));

                    if ui.add(ok_btn).clicked() {
                        match &dialog.target {
                            SelectedItem::Vm(vm_ref) => {
                                action = PropertiesAction::SaveVm {
                                    vm_ref: vm_ref.clone(),
                                    name: dialog.name_label.trim().to_string(),
                                    description: dialog.name_description.trim().to_string(),
                                    vcpus: dialog.vcpus,
                                    host_affinity: dialog.home_server_ref.clone(),
                                    auto_power_on: dialog.auto_power_on,
                                };
                            }
                            SelectedItem::Host(host_ref) => {
                                action = PropertiesAction::SaveHost {
                                    host_ref: host_ref.clone(),
                                    name: dialog.name_label.trim().to_string(),
                                    description: dialog.name_description.trim().to_string(),
                                };
                            }
                            SelectedItem::Pool(pool_ref) => {
                                action = PropertiesAction::SavePool {
                                    pool_ref: pool_ref.clone(),
                                    name: dialog.name_label.trim().to_string(),
                                    description: dialog.name_description.trim().to_string(),
                                    default_sr_ref: if dialog.pool_default_sr_ref.is_empty() { None } else { Some(dialog.pool_default_sr_ref.clone()) },
                                };
                            }
                            _ => {
                                action = PropertiesAction::Cancel;
                            }
                        }
                    }
                });
            });
        });

    if !is_open {
        dialog.is_open = false;
        return PropertiesAction::Cancel;
    }

    action
}

// ---------------------------------------------------------------------------
// Page 1: General (Matching picture-5.png)
// ---------------------------------------------------------------------------
fn render_page_general(ui: &mut Ui, dialog: &mut PropertiesDialog) {
    ui.label(RichText::new("General").strong().size(14.0).color(crate::ui::theme::rgb(20, 30, 45)));
    ui.add_space(4.0);
    ui.label(
        RichText::new("inXpire Hypervisor Control provides several methods for labelling and organizing your resources. By using features such as folders and tags you can quickly group and manage resources across your connected servers.")
            .size(11.5)
            .color(crate::ui::theme::rgb(90, 100, 115)),
    );
    ui.add_space(10.0);

    egui::Grid::new("prop_page_general_grid")
        .num_columns(2)
        .spacing([18.0, 12.0])
        .show(ui, |ui| {
            ui.label(RichText::new("Name:").strong());
            ui.add(egui::TextEdit::singleline(&mut dialog.name_label).desired_width(320.0));
            ui.end_row();

            ui.label(RichText::new("Description:").strong());
            ui.add(egui::TextEdit::multiline(&mut dialog.name_description).desired_width(320.0).desired_rows(3));
            ui.end_row();

            ui.label(RichText::new("Folder:").strong());
            ui.add(egui::TextEdit::singleline(&mut dialog.folder).desired_width(320.0));
            ui.end_row();

            ui.label(RichText::new("Tags:").strong());
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut dialog.tags).desired_width(240.0));
                if ui.button("Edit tags...").clicked() {}
            });
            ui.end_row();
        });
}

// ---------------------------------------------------------------------------
// Page 2: Custom Fields
// ---------------------------------------------------------------------------
fn render_page_custom_fields(ui: &mut Ui, _dialog: &mut PropertiesDialog) {
    ui.label(RichText::new("Custom Fields").strong().size(14.0));
    ui.add_space(8.0);
    ui.label(RichText::new("Custom fields are not read from the server in this version.").color(crate::ui::theme::map(Color32::GRAY)));
}

// ---------------------------------------------------------------------------
// Page 3: CPU (vCPUs) - Matching picture-5.png
// ---------------------------------------------------------------------------
fn render_page_cpu(ui: &mut Ui, dialog: &mut PropertiesDialog, state: &ClusterState) {
    ui.label(RichText::new("CPU Configuration (vCPUs)").strong().size(14.0));
    ui.add_space(4.0);
    ui.label(
        RichText::new("Specify the number of virtual CPUs (vCPUs) assigned to this virtual machine and its execution priority on host physical cores.")
            .size(11.5)
            .color(crate::ui::theme::rgb(90, 100, 115)),
    );
    ui.add_space(10.0);

    let is_running = if let SelectedItem::Vm(vm_ref) = &dialog.target {
        state.vms.iter().find(|v| &v.opaque_ref == vm_ref).map(|v| v.power_state == VmPowerState::Running).unwrap_or(false)
    } else {
        false
    };

    if is_running {
        ui.label(RichText::new("ℹ Virtual Machine is currently running. Changing vCPUs will apply live via XenTools dynamic hotplugging.").color(crate::ui::theme::rgb(0, 120, 215)).size(11.0));
        ui.add_space(6.0);
    }

    egui::Grid::new("prop_cpu_grid")
        .num_columns(2)
        .spacing([20.0, 12.0])
        .show(ui, |ui| {
            ui.label(RichText::new("Number of vCPUs:").strong());
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("prop_vcpus_combo")
                    .selected_text(format!("{} vCPU(s)", dialog.vcpus))
                    .show_ui(ui, |ui| {
                        for v in [1, 2, 4, 6, 8, 12, 16, 24, 32, 64] {
                            ui.selectable_value(&mut dialog.vcpus, v, format!("{} vCPU(s)", v));
                        }
                    });
                ui.label(format!("(Startup allocation: {} vCPUs)", dialog.vcpus));
            });
            ui.end_row();

            ui.label(RichText::new("Maximum vCPUs limit:").strong());
            ui.horizontal(|ui| {
                if dialog.max_vcpus < dialog.vcpus {
                    dialog.max_vcpus = dialog.vcpus;
                }
                egui::ComboBox::from_id_salt("prop_max_vcpus_combo")
                    .selected_text(format!("{} vCPU(s)", dialog.max_vcpus))
                    .show_ui(ui, |ui| {
                        for v in [1, 2, 4, 6, 8, 12, 16, 24, 32, 64] {
                            if v >= dialog.vcpus {
                                ui.selectable_value(&mut dialog.max_vcpus, v, format!("{} vCPU(s)", v));
                            }
                        }
                    });
                ui.label(RichText::new("Ceiling limit for hot-add").color(crate::ui::theme::map(Color32::GRAY)).size(11.0));
            });
            ui.end_row();

            ui.label(RichText::new("CPU Scheduling Priority:").strong());
            ui.horizontal(|ui| {
                let prio = if dialog.cpu_weight >= 512 { "High" } else if dialog.cpu_weight <= 128 { "Low" } else { "Normal" };
                egui::ComboBox::from_id_salt("prop_cpu_prio_combo")
                    .selected_text(prio)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(prio == "Normal", "Normal (Weight: 256)").clicked() {
                            dialog.cpu_weight = 256;
                        }
                        if ui.selectable_label(prio == "High", "High (Weight: 512)").clicked() {
                            dialog.cpu_weight = 512;
                        }
                        if ui.selectable_label(prio == "Low", "Low (Weight: 128)").clicked() {
                            dialog.cpu_weight = 128;
                        }
                    });
            });
            ui.end_row();
        });
}

// ---------------------------------------------------------------------------
// Page 4: Boot Options
// ---------------------------------------------------------------------------
fn render_page_boot_options(ui: &mut Ui, dialog: &mut PropertiesDialog) {
    ui.label(RichText::new("Boot Options").strong().size(14.0));
    ui.add_space(4.0);
    ui.label("Configure device boot order and operating system kernel parameters.");
    ui.add_space(10.0);

    ui.group(|ui| {
        ui.label(RichText::new("Boot Device Order:").strong());
        ui.add_space(4.0);
        ui.radio_value(&mut dialog.boot_dvd_first, true, "1. DVD-Drive, 2. Hard Disk, 3. Network (PXE)");
        ui.radio_value(&mut dialog.boot_dvd_first, false, "1. Hard Disk, 2. DVD-Drive, 3. Network (PXE)");
    });

    ui.add_space(10.0);
    ui.label(RichText::new("OS Boot Parameters (Kernel commandline):").strong());
    ui.add(egui::TextEdit::singleline(&mut dialog.boot_params).desired_width(360.0).hint_text("e.g. console=hvc0 quiet splash"));
}

// ---------------------------------------------------------------------------
// Page 5: Home Server
// ---------------------------------------------------------------------------
fn render_page_home_server(ui: &mut Ui, dialog: &mut PropertiesDialog, state: &ClusterState) {
    ui.label(RichText::new("Home Server & Node Affinity").strong().size(14.0));
    ui.add_space(4.0);
    ui.label("Choose a preferred physical host on which this virtual machine should start.");
    ui.add_space(10.0);

    let mut no_home = dialog.home_server_ref.is_none();
    if ui.radio_value(&mut no_home, true, "Don't assign a home server (Automatic pool placement)").clicked() {
        dialog.home_server_ref = None;
    }

    let mut assign_home = dialog.home_server_ref.is_some();
    if ui.radio_value(&mut assign_home, true, "Assign a home server:").clicked()
        && dialog.home_server_ref.is_none() && !state.hosts.is_empty() {
            dialog.home_server_ref = Some(state.hosts[0].opaque_ref.clone());
        }

    if dialog.home_server_ref.is_some() {
        ui.indent("home_server_indent", |ui| {
            let current_name = dialog.home_server_ref.as_ref().and_then(|r| {
                state.hosts.iter().find(|h| &h.opaque_ref == r).map(|h| h.name_label.as_str())
            }).unwrap_or("Select host");

            egui::ComboBox::from_id_salt("prop_home_server_combo")
                .selected_text(current_name)
                .show_ui(ui, |ui| {
                    for h in &state.hosts {
                        let is_sel = dialog.home_server_ref.as_deref() == Some(&h.opaque_ref);
                        if ui.selectable_label(is_sel, &h.name_label).clicked() {
                            dialog.home_server_ref = Some(h.opaque_ref.clone());
                        }
                    }
                });
        });
    }
}

// ---------------------------------------------------------------------------
// Page 6: Start Options
// ---------------------------------------------------------------------------
fn render_page_start_options(ui: &mut Ui, dialog: &mut PropertiesDialog) {
    ui.label(RichText::new("Start Options & High Availability").strong().size(14.0));
    ui.add_space(4.0);
    ui.label("Configure startup behavior when the server boots.");
    ui.add_space(10.0);

    ui.checkbox(&mut dialog.auto_power_on, "Auto-power on this VM when the host server starts");
    ui.add_space(8.0);

    ui.horizontal(|ui| {
        ui.label("Startup order delay:");
        ui.add(egui::DragValue::new(&mut dialog.start_delay_secs).speed(1.0).range(0..=600));
        ui.label("seconds");
    });
}

// ---------------------------------------------------------------------------
// Page 7: Advanced Options
// ---------------------------------------------------------------------------
fn render_page_advanced(ui: &mut Ui, dialog: &mut PropertiesDialog) {
    ui.label(RichText::new("Advanced Virtualization Options").strong().size(14.0));
    ui.add_space(4.0);
    ui.label("Low-level hypervisor enlightenments and tuning.");
    ui.add_space(10.0);

    ui.checkbox(&mut dialog.viridian_enabled, "Enable Viridian enlightenments (recommended for Windows guests)");
    ui.add_space(8.0);

    ui.horizontal(|ui| {
        ui.label("Shadow memory multiplier:");
        egui::ComboBox::from_id_salt("prop_shadow_combo")
            .selected_text(format!("{:.1}x", dialog.shadow_multiplier))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut dialog.shadow_multiplier, 1.0, "1.0x (Standard)");
                ui.selectable_value(&mut dialog.shadow_multiplier, 2.0, "2.0x (Enhanced 3D)");
                ui.selectable_value(&mut dialog.shadow_multiplier, 4.0, "4.0x (VDI Workstations)");
            });
    });
}

// ---------------------------------------------------------------------------
// Host Pages
// ---------------------------------------------------------------------------
fn render_page_power(ui: &mut Ui, _dialog: &mut PropertiesDialog) {
    ui.label(RichText::new("Power Management").strong().size(14.0));
    ui.add_space(8.0);
    ui.label(RichText::new("Host power management (IPMI / iLO / DRAC, Wake-on-LAN) is not read from the server in this version.").color(crate::ui::theme::map(Color32::GRAY)));
}

fn render_page_alerts(ui: &mut Ui, _dialog: &mut PropertiesDialog) {
    ui.label(RichText::new("Alerts").strong().size(14.0));
    ui.add_space(8.0);
    ui.label(RichText::new("Performance alert thresholds are not read from the server in this version.").color(crate::ui::theme::map(Color32::GRAY)));
}

// ---------------------------------------------------------------------------
// Pool Pages
// ---------------------------------------------------------------------------
fn render_page_storage_defaults(ui: &mut Ui, dialog: &mut PropertiesDialog, state: &ClusterState) {
    ui.label(RichText::new("Default Storage Repositories").strong().size(14.0));
    ui.add_space(4.0);
    ui.label("Set the default storage repository for newly created virtual disks.");
    ui.add_space(10.0);

    let cur_name = state.srs.iter().find(|s| s.opaque_ref == dialog.pool_default_sr_ref).map(|s| s.name_label.as_str()).unwrap_or("Select Default SR");
    ui.horizontal(|ui| {
        ui.label(RichText::new("Default Virtual Disk SR:").strong());
        egui::ComboBox::from_id_salt("prop_pool_sr_combo")
            .selected_text(cur_name)
            .show_ui(ui, |ui| {
                for sr in &state.srs {
                    if ui.selectable_label(dialog.pool_default_sr_ref == sr.opaque_ref, &sr.name_label).clicked() {
                        dialog.pool_default_sr_ref = sr.opaque_ref.clone();
                    }
                }
            });
    });
}

fn render_page_ha(ui: &mut Ui, _dialog: &mut PropertiesDialog) {
    ui.label(RichText::new("High Availability (HA)").strong().size(14.0));
    ui.add_space(8.0);
    ui.label(RichText::new("See the pool General tab for the current HA state, and Pool > High Availability... to configure it.").color(crate::ui::theme::map(Color32::GRAY)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ClusterState;

    #[test]
    fn test_properties_dialog_defaults() {
        let dialog = PropertiesDialog::default();
        assert!(!dialog.is_open);
        assert_eq!(dialog.selected_category, "General");
        assert_eq!(dialog.vcpus, 2);
    }

    #[test]
    fn test_properties_dialog_open_vm() {
        let state = ClusterState::mock_cluster();
        let mut dialog = PropertiesDialog::default();
        let vm_ref = state.vms[0].opaque_ref.clone();
        let expected_name = state.vms[0].name_label.clone();
        let expected_vcpus = state.vms[0].vcpus;

        dialog.open_for(&state, SelectedItem::Vm(vm_ref.clone()));
        assert!(dialog.is_open);
        assert_eq!(dialog.selected_category, "General");
        assert_eq!(dialog.name_label, expected_name);
        assert_eq!(dialog.vcpus, expected_vcpus);
    }

    #[test]
    fn test_properties_dialog_open_category() {
        let state = ClusterState::mock_cluster();
        let mut dialog = PropertiesDialog::default();
        let vm_ref = state.vms[0].opaque_ref.clone();

        dialog.open_for_category(&state, SelectedItem::Vm(vm_ref), "CPU");
        assert!(dialog.is_open);
        assert_eq!(dialog.selected_category, "CPU");
    }

    #[test]
    fn test_properties_dialog_open_host() {
        let state = ClusterState::mock_cluster();
        let mut dialog = PropertiesDialog::default();
        let host_ref = state.hosts[0].opaque_ref.clone();
        let expected_host_name = state.hosts[0].name_label.clone();

        dialog.open_for(&state, SelectedItem::Host(host_ref));
        assert!(dialog.is_open);
        assert_eq!(dialog.name_label, expected_host_name);
    }
}
