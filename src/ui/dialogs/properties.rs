use crate::ui::theme::Bold as _;
use egui::{Color32, RichText, ScrollArea, Stroke, Ui};
use crate::model::{ClusterState, SelectedItem, VmPowerState};
use crate::xenapi::admin::Call;
use crate::xenapi::vm_settings::{self, VmContext, VmSettings};
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct PropertiesDialog {
    pub is_open: bool,
    pub target: SelectedItem,
    pub selected_category: String,

    // General Fields
    pub name_label: String,
    pub name_description: String,

    // Proxmox guest: vCPUs
    pub vcpus: u32,

    /// XCP-ng VM: settings as read from the server when the window opened
    loaded: Option<VmSettings>,
    /// The same, with the user's changes
    edit: VmSettings,
    /// The VM record has been asked for
    asked: bool,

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
            vcpus: 2,
            loaded: None,
            edit: VmSettings::default(),
            asked: false,
            pool_default_sr_ref: String::new(),
        }
    }
}

impl PropertiesDialog {
    /// The XCP-ng VM whose record must be read now (once per opening).
    pub fn vm_to_read(&mut self, state: &ClusterState) -> Option<String> {
        match &self.target {
            SelectedItem::Vm(vm) if self.is_open && !self.asked && !state.is_proxmox() => {
                self.asked = true;
                Some(vm.clone())
            }
            _ => None,
        }
    }

    pub fn open_for(&mut self, state: &ClusterState, target: SelectedItem) {
        self.open_for_category(state, target, "General");
    }

    pub fn open_for_category(&mut self, state: &ClusterState, target: SelectedItem, category: &str) {
        self.is_open = true;
        self.target = target.clone();
        self.selected_category = category.into();
        self.loaded = None;
        self.edit = VmSettings::default();
        self.asked = false;

        match &target {
            SelectedItem::Vm(vm_ref) => {
                if let Some(vm) = state.vms.iter().find(|v| &v.opaque_ref == vm_ref) {
                    self.name_label = vm.name_label.clone();
                    self.name_description = vm.name_description.clone();
                    self.vcpus = vm.vcpus.max(1);
                }
            }
            SelectedItem::Host(host_ref) => {
                if let Some(host) = state.hosts.iter().find(|h| &h.opaque_ref == host_ref) {
                    self.name_label = host.name_label.clone();
                    self.name_description = host.name_description.clone();
                }
            }
            SelectedItem::Pool(_) | SelectedItem::None => {
                self.name_label = state.pool.name_label.clone();
                self.name_description = state.pool.name_description.clone();
                self.pool_default_sr_ref = state.pool.default_sr_ref.clone();
            }
            SelectedItem::Sr(sr_ref) => {
                if let Some(sr) = state.srs.iter().find(|s| &s.opaque_ref == sr_ref) {
                    self.name_label = sr.name_label.clone();
                    self.name_description = sr.name_description.clone();
                }
            }
            SelectedItem::Network(net_ref) => {
                if let Some(net) = state.networks.iter().find(|n| &n.opaque_ref == net_ref) {
                    self.name_label = net.name_label.clone();
                    self.name_description = net.name_description.clone();
                }
            }
        }
    }
}

pub enum PropertiesAction {
    None,
    Cancel,
    /// XCP-ng: the changed settings
    Save(Call),
    /// Proxmox guest
    SaveVm {
        vm_ref: String,
        name: String,
        description: String,
        vcpus: u32,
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
    record: Option<&Result<Value, String>>,
) -> PropertiesAction {
    if !dialog.is_open {
        return PropertiesAction::None;
    }

    // the pool was closed, or another one became active
    let xcp_vm = match &dialog.target {
        SelectedItem::Vm(r) => {
            let Some(vm) = state.vms.iter().find(|v| &v.opaque_ref == r) else { return PropertiesAction::Cancel };
            (!state.is_proxmox()).then_some(vm)
        }
        _ => None,
    };
    if let (Some(_), None, Some(Ok(rec))) = (xcp_vm, &dialog.loaded, record) {
        dialog.edit = VmSettings::parse(rec);
        dialog.loaded = Some(dialog.edit.clone());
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

    egui::Window::new(RichText::new(&title).size(15.0).bold())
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
                        .rounding(crate::ui::theme::radius(3.0))
                        .inner_margin(egui::Margin::symmetric(4.0, 4.0))
                        .show(ui, |ui| {
                            ui.set_height(380.0);
                            ScrollArea::vertical().show(ui, |ui| {
                                let categories: Vec<(&str, &str)> = match &dialog.target {
                                    SelectedItem::Vm(_) if xcp_vm.is_none() => vec![("General", "📋 General"), ("CPU", "⚡ CPU (vCPUs)")],
                                    SelectedItem::Vm(_) => vec![
                                        ("General", "📋 General"),
                                        ("CPU", "⚡ CPU & Topology"),
                                        ("BootOptions", "💾 Boot Options"),
                                        ("StartOptions", "🚀 Start & HA"),
                                        ("Protection", "🔒 Protection"),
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
                                            .bold()
                                            .color(if is_sel { crate::ui::theme::rgb(0, 102, 204) } else { crate::ui::theme::rgb(45, 55, 70) }),
                                    )
                                    .fill(if is_sel { crate::ui::theme::rgb(222, 238, 253) } else { Color32::TRANSPARENT })
                                    .stroke(if is_sel { Stroke::new(1.0_f32, crate::ui::theme::rgb(130, 185, 245)) } else { Stroke::NONE })
                                    .rounding(crate::ui::theme::radius(2.0));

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
                        if let Some(vm) = xcp_vm {
                            if dialog.loaded.is_some() {
                                render_vm_page(ui, &dialog.selected_category, &mut dialog.edit, state, vm.power_state.clone());
                            } else if let Some(Err(e)) = record {
                                ui.label(RichText::new(format!("The settings of this VM could not be read: {}", e)).color(crate::ui::theme::rgb(190, 40, 40)));
                            } else {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label("Reading the settings from the server...");
                                });
                            }
                            return;
                        }
                        match dialog.selected_category.as_str() {
                            "General" => render_page_general(ui, dialog),
                            "CustomFields" => render_page_custom_fields(ui, dialog),
                            "CPU" => render_page_cpu(ui, dialog),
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
                        RichText::new("OK").bold().color(crate::ui::theme::on_primary()),
                    )
                    .fill(crate::ui::theme::primary(0, 120, 215))
                    .rounding(crate::ui::theme::radius(3.0));

                    let problem = if xcp_vm.is_none() { None } else if dialog.loaded.is_none() { Some("The settings are not loaded yet.") } else { dialog.edit.problem() };
                    let ok = ui.add_enabled(problem.is_none(), ok_btn).clicked();
                    if let (Some(p), true) = (problem, dialog.loaded.is_some()) {
                        ui.label(RichText::new(p).color(crate::ui::theme::rgb(190, 40, 40)));
                    }
                    if ok {
                        match &dialog.target {
                            SelectedItem::Vm(vm_ref) if xcp_vm.is_some() => {
                                let host = xcp_vm.and_then(|v| state.hosts.iter().find(|h| h.opaque_ref == v.host_ref)).or(state.hosts.first());
                                let ctx = VmContext {
                                    vm: vm_ref,
                                    pool: &state.pool.opaque_ref,
                                    running: xcp_vm.is_some_and(|v| v.power_state == VmPowerState::Running),
                                    host_version: host.map(|h| h.version.as_str()).unwrap_or(""),
                                };
                                let call = dialog.loaded.as_ref().and_then(|old| vm_settings::save(&ctx, old, &dialog.edit));
                                action = call.map_or(PropertiesAction::Cancel, PropertiesAction::Save);
                            }
                            SelectedItem::Vm(vm_ref) => {
                                action = PropertiesAction::SaveVm {
                                    vm_ref: vm_ref.clone(),
                                    name: dialog.name_label.trim().to_string(),
                                    description: dialog.name_description.trim().to_string(),
                                    // 0 = not changed: the CPUs of the guest are left alone
                                    vcpus: if state.vms.iter().any(|v| &v.opaque_ref == vm_ref && v.vcpus.max(1) == dialog.vcpus) { 0 } else { dialog.vcpus },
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
                            SelectedItem::Sr(r) => action = rename("SR", r, dialog),
                            SelectedItem::Network(r) => action = rename("network", r, dialog),
                            SelectedItem::None => action = PropertiesAction::Cancel,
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
    ui.label(RichText::new("General").bold().size(14.0).color(crate::ui::theme::rgb(20, 30, 45)));
    ui.add_space(4.0);
    ui.label(
        RichText::new("Name and description of this object. Tags are edited in its General tab.")
            .size(11.5)
            .color(crate::ui::theme::rgb(90, 100, 115)),
    );
    ui.add_space(10.0);

    egui::Grid::new("prop_page_general_grid")
        .num_columns(2)
        .spacing([18.0, 12.0])
        .show(ui, |ui| {
            ui.label(RichText::new("Name:").bold());
            ui.add(egui::TextEdit::singleline(&mut dialog.name_label).desired_width(320.0));
            ui.end_row();

            ui.label(RichText::new("Description:").bold());
            ui.add(egui::TextEdit::multiline(&mut dialog.name_description).desired_width(320.0).desired_rows(3));
            ui.end_row();
        });
}

// ---------------------------------------------------------------------------
// Page 2: Custom Fields
// ---------------------------------------------------------------------------
fn render_page_custom_fields(ui: &mut Ui, _dialog: &mut PropertiesDialog) {
    ui.label(RichText::new("Custom Fields").bold().size(14.0));
    ui.add_space(8.0);
    ui.label(RichText::new("Custom fields are not read from the server in this version.").color(crate::ui::theme::map(Color32::GRAY)));
}

// ---------------------------------------------------------------------------
// Proxmox guest: vCPUs (the rest is in Guest Options)
// ---------------------------------------------------------------------------
fn render_page_cpu(ui: &mut Ui, dialog: &mut PropertiesDialog) {
    title(ui, "CPU Configuration (vCPUs)", "Total vCPUs of the guest. CPU type and sockets are in Guest Options.");
    row(ui, "Number of vCPUs", |ui| {
        ui.add(egui::DragValue::new(&mut dialog.vcpus).range(1..=512));
    });
}

fn title(ui: &mut Ui, text: &str, about: &str) {
    ui.label(RichText::new(text).bold().size(14.0));
    ui.add_space(4.0);
    ui.label(RichText::new(about).size(11.5).color(crate::ui::theme::rgb(90, 100, 115)));
    ui.add_space(10.0);
}

fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(170.0, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(170.0);
            ui.label(RichText::new(label).bold());
        });
        add(ui);
    });
    ui.add_space(6.0);
}

fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(11.0).color(crate::ui::theme::rgb(90, 100, 115)));
}

/// Combo box over (value, label) pairs.
fn choice<T: PartialEq + Clone>(ui: &mut Ui, id: &str, value: &mut T, options: &[(T, String)]) {
    let current = options.iter().find(|(v, _)| v == value).map(|(_, l)| l.clone()).unwrap_or_else(|| "(other)".into());
    egui::ComboBox::from_id_salt(id).width(230.0).selected_text(current).show_ui(ui, |ui| {
        for (v, l) in options {
            ui.selectable_value(value, v.clone(), l);
        }
    });
}

/// New name and description of a storage repository or network.
fn rename(class: &str, obj: &str, dialog: &PropertiesDialog) -> PropertiesAction {
    let name = dialog.name_label.trim();
    if name.is_empty() || obj.starts_with("pve:") {
        return PropertiesAction::Cancel;
    }
    PropertiesAction::Save(
        Call::new(format!("Settings of {}", name))
            .step(&format!("{}.set_name_label", class), vec![obj.into(), name.into()])
            .step(&format!("{}.set_name_description", class), vec![obj.into(), dialog.name_description.trim().into()]),
    )
}

// ---------------------------------------------------------------------------
// XCP-ng VM pages: every field is read from the VM record and saved to it
// ---------------------------------------------------------------------------
fn render_vm_page(ui: &mut Ui, page: &str, e: &mut VmSettings, state: &ClusterState, power: VmPowerState) {
    let halted = power == VmPowerState::Halted;
    let hvm = e.domain_type == "hvm";
    let halted_only = |ui: &mut Ui| {
        if !halted {
            ui.label(RichText::new("ℹ The greyed settings can only be changed while the VM is shut down.").size(11.5).color(crate::ui::theme::rgb(0, 120, 215)));
            ui.add_space(6.0);
        }
    };
    match page {
        "CPU" => {
            title(ui, "CPU & Topology", "Sockets and cores the guest sees, and its share of the physical CPUs.");
            halted_only(ui);
            let (mut sockets, mut cores) = (e.sockets(), e.cores_per_socket);
            ui.add_enabled_ui(halted, |ui| {
                row(ui, "Sockets", |ui| {
                    ui.add(egui::DragValue::new(&mut sockets).range(1..=64).clamp_existing_to_range(false));
                });
                row(ui, "Cores per socket", |ui| {
                    ui.add(egui::DragValue::new(&mut cores).range(1..=128).clamp_existing_to_range(false));
                });
            });
            if (sockets, cores) != (e.sockets(), e.cores_per_socket) {
                e.set_topology(sockets, cores);
            }
            row(ui, "Maximum vCPUs", |ui| {
                ui.label(format!("{}  ({} × {})", e.vcpus_max, e.sockets(), e.cores_per_socket));
            });
            if e.vcpus_max % e.cores_per_socket != 0 {
                hint(ui, "The maximum is not a multiple of the cores per socket: choose the topology again.");
            }
            ui.add_enabled_ui(halted || power == VmPowerState::Running, |ui| {
                row(ui, "Active vCPUs", |ui| {
                    ui.add(egui::DragValue::new(&mut e.vcpus).range(1..=e.vcpus_max).clamp_existing_to_range(false));
                    hint(ui, "on a running VM: at once, if server and guest allow it");
                });
            });
            ui.separator();
            ui.add_space(6.0);
            row(ui, "CPU weight", |ui| {
                ui.add(egui::DragValue::new(&mut e.weight).range(1..=65535).clamp_existing_to_range(false));
                for (l, w) in [("Low", 128), ("Normal", 256), ("High", 512)] {
                    ui.selectable_value(&mut e.weight, w, l);
                }
            });
            row(ui, "CPU cap", |ui| {
                ui.add(egui::DragValue::new(&mut e.cap).range(0..=12800).clamp_existing_to_range(false).suffix(" %"));
                hint(ui, "0 = no limit, 100 = one physical CPU");
            });
            row(ui, "CPU mask", |ui| {
                ui.add(egui::TextEdit::singleline(&mut e.mask).desired_width(150.0).hint_text("any CPU"));
                hint(ui, "physical CPUs, for example 0,1,4-7");
            });
            hint(ui, "Weight, cap and mask apply from the next start of the VM.");
        }
        "BootOptions" => {
            title(ui, "Boot Options", "Firmware and boot devices.");
            halted_only(ui);
            if hvm {
                ui.add_enabled_ui(halted, |ui| {
                    row(ui, "Boot firmware", |ui| choice(ui, "prop_fw", &mut e.uefi, &[(false, "BIOS".into()), (true, "UEFI".into())]));
                    if e.uefi {
                        let options = [("", "Not set"), ("false", "Off"), ("true", "On"), ("auto", "Automatic (on if the pool has the certificates)")];
                        row(ui, "Secure Boot", |ui| choice(ui, "prop_sb", &mut e.secureboot, &options.map(|(v, l)| (v.to_string(), l.to_string()))));
                    }
                });
                hint(ui, "An installed system usually does not start after a change of firmware.");
                ui.add_space(6.0);
                row(ui, "Boot order", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut e.boot_order).desired_width(60.0));
                    hint(ui, "c = disk, d = DVD, n = network");
                });
            } else {
                row(ui, "Kernel arguments", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut e.pv_args).desired_width(280.0));
                });
            }
        }
        "StartOptions" => {
            title(ui, "Start & High Availability", "When and where the VM starts.");
            crate::ui::theme::checkbox(ui, &mut e.auto_poweron, "Auto power-on: start the VM with its server");
            ui.add_space(8.0);
            row(ui, "Start delay", |ui| {
                ui.add(egui::DragValue::new(&mut e.start_delay).range(0..=3600).clamp_existing_to_range(false).suffix(" s"));
            });
            let options = [("", "Do not restart"), ("restart", "Restart"), ("best-effort", "Restart if possible (best effort)")];
            row(ui, "HA", |ui| choice(ui, "prop_ha", &mut e.ha_priority, &options.map(|(v, l)| (v.to_string(), l.to_string()))));
            let mut hosts = vec![(String::new(), "None (automatic placement)".to_string())];
            hosts.extend(state.hosts.iter().map(|h| (h.opaque_ref.clone(), h.name_label.clone())));
            row(ui, "Home server (affinity)", |ui| choice(ui, "prop_home", &mut e.affinity, &hosts));
        }
        "Protection" => {
            title(ui, "Protection", "The server refuses these operations, from any client, until the protection is removed.");
            crate::ui::theme::checkbox(ui, &mut e.block_delete, "Protect from accidental deletion");
            ui.add_space(6.0);
            crate::ui::theme::checkbox(ui, &mut e.block_shutdown, "Protect from accidental shutdown");
            hint(ui, "Also blocks reboot, pause and suspend.");
            ui.add_space(6.0);
            crate::ui::theme::checkbox(ui, &mut e.block_migrate, "Prevent migration");
            hint(ui, "A host with this VM running cannot be evacuated.");
        }
        "Advanced" => {
            title(ui, "Advanced Options", "Virtual hardware. Changes apply from the next start of the VM.");
            halted_only(ui);
            row(ui, "Virtualization mode", |ui| {
                ui.label(e.domain_type.to_uppercase());
            });
            if hvm {
                row(ui, "NIC type", |ui| choice(ui, "prop_nic", &mut e.nic_type, &[(String::new(), "Realtek RTL8139".into()), ("e1000".into(), "Intel e1000".into())]));
                row(ui, "VGA", |ui| choice(ui, "prop_vga", &mut e.vga_std, &[(true, "Standard VGA".into()), (false, "Cirrus".into())]));
                if e.vga_std {
                    let mut sizes = vec![(0, "Default".to_string())];
                    sizes.extend([1, 2, 4, 8, 16].map(|m| (m, format!("{} MiB", m))));
                    row(ui, "Video RAM", |ui| choice(ui, "prop_vram", &mut e.videoram, &sizes));
                }
                ui.add_enabled_ui(halted, |ui| {
                    row(ui, "Shadow memory", |ui| {
                        ui.add(egui::DragValue::new(&mut e.shadow).range(1.0..=16.0).clamp_existing_to_range(false).speed(0.1).fixed_decimals(1).suffix(" ×"));
                    });
                    crate::ui::theme::checkbox(ui, &mut e.nested, "Nested virtualization");
                    ui.add_space(6.0);
                    crate::ui::theme::checkbox(ui, &mut e.vendor_device, "Manage Citrix PV drivers via Windows Update");
                });
                ui.add_space(6.0);
                crate::ui::theme::checkbox(ui, &mut e.viridian, "Viridian enlightenments (recommended for Windows)");
                ui.add_space(8.0);
            }
            let mut srs = vec![(String::new(), "Pool default".to_string())];
            srs.extend(state.srs.iter().filter(|s| !s.sr_type.eq_ignore_ascii_case("iso")).map(|s| (s.opaque_ref.clone(), s.name_label.clone())));
            row(ui, "Suspend SR", |ui| choice(ui, "prop_susp", &mut e.suspend_sr, &srs));
        }
        _ => {
            title(ui, "General", "Name and description. Tags are edited in the General tab of the VM.");
            row(ui, "Name", |ui| {
                ui.add(egui::TextEdit::singleline(&mut e.name).desired_width(300.0));
            });
            row(ui, "Description", |ui| {
                ui.add(egui::TextEdit::multiline(&mut e.description).desired_width(300.0).desired_rows(3));
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Host Pages
// ---------------------------------------------------------------------------
fn render_page_power(ui: &mut Ui, _dialog: &mut PropertiesDialog) {
    ui.label(RichText::new("Power Management").bold().size(14.0));
    ui.add_space(8.0);
    ui.label(RichText::new("Host power management (IPMI / iLO / DRAC, Wake-on-LAN) is not read from the server in this version.").color(crate::ui::theme::map(Color32::GRAY)));
}

fn render_page_alerts(ui: &mut Ui, _dialog: &mut PropertiesDialog) {
    ui.label(RichText::new("Alerts").bold().size(14.0));
    ui.add_space(8.0);
    ui.label(RichText::new("Performance alert thresholds are not read from the server in this version.").color(crate::ui::theme::map(Color32::GRAY)));
}

// ---------------------------------------------------------------------------
// Pool Pages
// ---------------------------------------------------------------------------
fn render_page_storage_defaults(ui: &mut Ui, dialog: &mut PropertiesDialog, state: &ClusterState) {
    ui.label(RichText::new("Default Storage Repositories").bold().size(14.0));
    ui.add_space(4.0);
    ui.label("Set the default storage repository for newly created virtual disks.");
    ui.add_space(10.0);

    let cur_name = state.srs.iter().find(|s| s.opaque_ref == dialog.pool_default_sr_ref).map(|s| s.name_label.as_str()).unwrap_or("Select Default SR");
    ui.horizontal(|ui| {
        ui.label(RichText::new("Default Virtual Disk SR:").bold());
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
    ui.label(RichText::new("High Availability (HA)").bold().size(14.0));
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
    fn ok_saves_only_what_the_user_changed() {
        let state = ClusterState::mock_cluster();
        let mut d = PropertiesDialog::default();
        let vm_ref = state.vms[0].opaque_ref.clone();
        d.open_for(&state, SelectedItem::Vm(vm_ref.clone()));
        assert_eq!(d.vm_to_read(&state), Some(vm_ref));
        assert_eq!(d.vm_to_read(&state), None, "asked once per opening");
        let record = Ok(vm_settings::sample_record());
        let ctx = egui::Context::default();
        // every page is drawn, and drawing changes nothing
        for page in ["General", "CPU", "BootOptions", "StartOptions", "Protection", "Advanced"] {
            d.selected_category = page.into();
            for _ in 0..2 {
                let _ = ctx.run(Default::default(), |ctx| {
                    assert!(matches!(render_properties_dialog(ctx, &mut d, &state, Some(&record)), PropertiesAction::None));
                });
            }
            assert!(d.loaded.is_some());
            assert_eq!(Some(&d.edit), d.loaded.as_ref(), "{page}");
        }
        // values outside the ranges of the fields are shown, not corrected
        let mut odd = vm_settings::sample_record();
        odd["VCPUs_max"] = "96".into();
        odd["VCPUs_at_startup"] = "96".into();
        odd["platform"] = serde_json::json!({});
        odd["start_delay"] = "7200".into();
        odd["HVM_shadow_multiplier"] = 32.0.into();
        odd["VCPUs_params"] = serde_json::json!({"weight": "0", "cap": "20000"});
        let odd = Ok(odd);
        d.open_for(&state, d.target.clone());
        for page in ["CPU", "StartOptions", "Advanced"] {
            d.selected_category = page.into();
            for _ in 0..2 {
                let _ = ctx.run(Default::default(), |ctx| {
                    render_properties_dialog(ctx, &mut d, &state, Some(&odd));
                });
            }
            assert_eq!(Some(&d.edit), d.loaded.as_ref(), "{page}");
        }
        assert_eq!(d.edit.vcpus_max, 96);
        // the VM is gone (other pool): the window closes
        let other = ClusterState::empty("192.0.2.1");
        let _ = ctx.run(Default::default(), |ctx| {
            assert!(matches!(render_properties_dialog(ctx, &mut d, &other, None), PropertiesAction::Cancel));
        });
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
