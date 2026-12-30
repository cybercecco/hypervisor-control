use crate::ui::theme::Bold as _;
use egui::{Color32, RichText, ScrollArea, Stroke, Ui};
use crate::model::{ClusterState, SelectedItem, VifRecord, PifRecord};

#[derive(Debug, Clone, PartialEq)]
pub enum NetworkingAction {
    None,
    AddVif {
        vm_ref: String,
        network_ref: String,
        mac: String,
        mtu: u32,
        /// Proxmox VLAN tag (0 = none)
        vlan: u16,
    },
    EditVif {
        vif_ref: String,
        network_ref: String,
        mac: String,
        mtu: u32,
        qos_rate: String,
        vlan: u16,
    },
    PlugVif {
        vif_ref: String,
    },
    UnplugVif {
        vif_ref: String,
    },
    RemoveVif {
        vif_ref: String,
    },
    ConfigurePifIp {
        pif_ref: String,
        mode: String,
        ip: String,
        netmask: String,
        gateway: String,
        dns: String,
    },
    EditPif {
        pif_ref: String,
        network_ref: String,
        mtu: u32,
        mode: String,
        ip: String,
        netmask: String,
        gateway: String,
        dns: String,
    },
    RescanPifs {
        host_ref: String,
    },
    AddVlan {
        host_ref: String,
        pif_ref: String,
        vlan: u32,
        network_name: String,
    },
    /// Open the XCP-ng administration window on its Networks page
    /// (create/delete networks, VLANs, bonds).
    OpenNetworkAdmin,
}

#[derive(Debug, Clone)]
pub struct NetworkingTabState {
    pub selected_vif_ref: Option<String>,
    pub selected_pif_ref: Option<String>,
    // Add VIF dialog state
    pub show_add_vif_dialog: bool,
    pub new_vif_network_ref: String,
    pub new_vif_mac_auto: bool,
    pub new_vif_mac: String,
    pub new_vif_mtu: u32,
    /// Proxmox VLAN tag as typed ("" = untagged)
    pub new_vif_vlan: String,
    // Edit VIF dialog state
    pub show_edit_vif_dialog: bool,
    pub edit_vif_ref: String,
    pub edit_vif_device: String,
    pub edit_vif_network_ref: String,
    pub edit_vif_mac: String,
    pub edit_vif_mtu: u32,
    pub edit_vif_qos_rate: String,
    pub edit_vif_vlan: String,
    // Configure PIF IP dialog state
    pub show_config_pif_dialog: bool,
    pub config_pif_mode: String, // "DHCP" or "Static"
    pub config_pif_ip: String,
    pub config_pif_netmask: String,
    pub config_pif_gateway: String,
    pub config_pif_dns: String,
    // Edit PIF dialog state
    pub show_edit_pif_dialog: bool,
    pub edit_pif_ref: String,
    pub edit_pif_device: String,
    pub edit_pif_network_ref: String,
    pub edit_pif_mtu: u32,
    pub edit_pif_mode: String,
    pub edit_pif_ip: String,
    pub edit_pif_netmask: String,
    pub edit_pif_gateway: String,
    pub edit_pif_dns: String,
    // Add VLAN dialog state
    pub show_add_vlan_dialog: bool,
    pub new_vlan_pif_ref: String,
    pub new_vlan_tag: u32,
    pub new_vlan_name: String,
    // Status message
    pub status_message: Option<(String, bool)>, // (message, is_error)
    /// Set while a command on an interface runs: its event sources and how many of their
    /// events there were when it was sent. A newer one carries the real outcome.
    pub pending_vif: Option<(OutcomeSources, usize)>,
    /// Interface to remove, waiting for a confirmation
    pub confirm_remove_vif: Option<String>,
}

impl Default for NetworkingTabState {
    fn default() -> Self {
        Self {
            selected_vif_ref: None,
            selected_pif_ref: None,
            show_add_vif_dialog: false,
            new_vif_network_ref: String::new(),
            new_vif_mac_auto: true,
            new_vif_mac: String::new(),
            new_vif_mtu: 1500,
            new_vif_vlan: String::new(),
            show_edit_vif_dialog: false,
            edit_vif_ref: String::new(),
            edit_vif_device: String::new(),
            edit_vif_network_ref: String::new(),
            edit_vif_mac: String::new(),
            edit_vif_mtu: 1500,
            edit_vif_qos_rate: "Unlimited".into(),
            edit_vif_vlan: String::new(),
            show_config_pif_dialog: false,
            config_pif_mode: "DHCP".into(),
            config_pif_ip: "192.0.2.120".into(),
            config_pif_netmask: "255.255.255.0".into(),
            config_pif_gateway: "192.0.2.1".into(),
            config_pif_dns: "192.0.2.1".into(),
            show_edit_pif_dialog: false,
            edit_pif_ref: String::new(),
            edit_pif_device: String::new(),
            edit_pif_network_ref: String::new(),
            edit_pif_mtu: 1500,
            edit_pif_mode: "DHCP".into(),
            edit_pif_ip: String::new(),
            edit_pif_netmask: "255.255.255.0".into(),
            edit_pif_gateway: String::new(),
            edit_pif_dns: String::new(),
            show_add_vlan_dialog: false,
            new_vlan_pif_ref: String::new(),
            new_vlan_tag: 100,
            new_vlan_name: "DMZ VLAN 100".into(),
            status_message: None,
            pending_vif: None,
            confirm_remove_vif: None,
        }
    }
}

/// Event sources (their beginning) of the outcome of a command on an interface or a disk: XCP-ng, Proxmox.
pub type OutcomeSources = [&'static str; 2];
pub const VIF_CREATE: OutcomeSources = ["VIF.create", "New NIC for"];
pub const VIF_PLUG: OutcomeSources = ["VIF.plug", "Connect NIC"];
pub const VIF_UNPLUG: OutcomeSources = ["VIF.unplug", "Disconnect NIC"];
pub const VIF_REMOVE: OutcomeSources = ["VIF.destroy", "Remove NIC"];

impl NetworkingTabState {
    /// A command was sent: `doing` is shown until its outcome arrives.
    pub fn wait_outcome(&mut self, state: &ClusterState, sources: OutcomeSources, doing: &str) {
        self.pending_vif = Some((sources, event_count(state, sources)));
        self.status_message = Some((doing.to_string(), false));
    }
}

pub fn is_from(e: &crate::model::SystemEvent, sources: OutcomeSources) -> bool {
    sources.iter().any(|s| e.source.starts_with(s))
}

/// How many events of these sources the log holds.
pub fn event_count(state: &ClusterState, sources: OutcomeSources) -> usize {
    state.events.iter().filter(|e| is_from(e, sources)).count()
}

/// Asks before an interface is removed.
fn confirm_remove(ctx: &egui::Context, state: &ClusterState, tab_state: &mut NetworkingTabState, action: &mut NetworkingAction) {
    let Some(vif) = tab_state.confirm_remove_vif.as_ref().and_then(|r| state.vifs.iter().find(|v| &v.opaque_ref == r)) else {
        tab_state.confirm_remove_vif = None;
        return;
    };
    let vm = state.vms.iter().find(|v| v.opaque_ref == vif.vm_ref).map(|v| v.name_label.as_str()).unwrap_or("the VM");
    let net = state.networks.iter().find(|n| n.opaque_ref == vif.network_ref).map(|n| n.name_label.as_str()).unwrap_or("unknown network");
    let mut close = false;
    egui::Window::new("🗑 Remove Interface").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_max_width(440.0);
        ui.label(RichText::new(format!("Remove interface {} of '{}'?", vif.device, vm)).bold());
        ui.label(format!("{}  ·  {}", vif.mac, net));
        if vif.currently_attached {
            ui.label(RichText::new("It is connected: the VM loses this network at once.").color(crate::ui::theme::rgb(190, 40, 40)));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Remove").color(crate::ui::theme::rgb(180, 40, 40))).clicked() {
                *action = NetworkingAction::RemoveVif { vif_ref: vif.opaque_ref.clone() };
                close = true;
            }
            close |= ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
    });
    if close {
        tab_state.confirm_remove_vif = None;
    }
}

pub fn render_networking_tab(
    ui: &mut Ui,
    state: &ClusterState,
    selected: &SelectedItem,
    tab_state: &mut NetworkingTabState,
) -> NetworkingAction {
    let mut action = NetworkingAction::None;

    if let Some((sources, base)) = tab_state.pending_vif {
        let n = event_count(state, sources);
        if n > base {
            if let Some(ev) = state.events.iter().find(|e| is_from(e, sources)) {
                tab_state.status_message = Some((ev.description.clone(), ev.level == "ERROR"));
            }
            tab_state.pending_vif = None;
        } else if n < base {
            tab_state.pending_vif = None;
        }
    }

    ScrollArea::both().show(ui, |ui| {
        // Render optional status notification banner
        if let Some((msg, is_error)) = &tab_state.status_message {
            let bg_color = if *is_error {
                crate::ui::theme::rgb(255, 235, 235)
            } else {
                crate::ui::theme::rgb(235, 250, 235)
            };
            let border_color = if *is_error {
                crate::ui::theme::rgb(220, 80, 80)
            } else {
                crate::ui::theme::rgb(60, 160, 80)
            };

            egui::Frame::none()
                .fill(bg_color)
                .stroke(Stroke::new(1.0_f32, border_color))
                .rounding(crate::ui::theme::radius(4.0))
                .inner_margin(egui::Margin::symmetric(12.0, 6.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let icon = if *is_error { "⚠" } else { "✔" };
                        ui.label(RichText::new(icon).bold());
                        ui.label(RichText::new(msg).size(12.0).color(crate::ui::theme::rgb(30, 40, 50)));
                    });
                });
            ui.add_space(8.0);
        }

        match selected {
            SelectedItem::Vm(vm_ref) => {
                action = render_vm_networking(ui, state, vm_ref, tab_state);
            }
            SelectedItem::Host(host_ref) => {
                action = render_host_networking(ui, state, host_ref, tab_state);
            }
            SelectedItem::Network(net_ref) => {
                action = render_network_view(ui, state, net_ref, tab_state);
            }
            SelectedItem::Pool(_) => {
                action = render_pool_networking(ui, state, tab_state);
            }
            _ => {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("Select a Virtual Machine, Host Node, or Network in the tree to manage network interfaces.").color(crate::ui::theme::rgb(110, 120, 135)));
                });
            }
        }
    });

    confirm_remove(ui.ctx(), state, tab_state, &mut action);
    action
}

// ---------------------------------------------------------------------------
// VM NETWORKING (VIFs - Virtual Network Interfaces)
// ---------------------------------------------------------------------------
fn render_vm_networking(
    ui: &mut Ui,
    state: &ClusterState,
    vm_ref: &str,
    tab_state: &mut NetworkingTabState,
) -> NetworkingAction {
    let mut action = NetworkingAction::None;

    let vm = match state.vms.iter().find(|v| v.opaque_ref == vm_ref) {
        Some(v) => v,
        None => {
            ui.label("Selected Virtual Machine not found.");
            return action;
        }
    };

    // Filter VIFs belonging to this VM
    let vm_vifs: Vec<&VifRecord> = state.vifs.iter().filter(|vif| vif.vm_ref == vm_ref).collect();

    // VM Network Header & Action Bar
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.heading(RichText::new(format!("Virtual Network Interfaces: {}", vm.name_label)).size(15.0).color(crate::ui::theme::rgb(25, 35, 50)));
            ui.label(RichText::new(format!("Total Virtual NICs: {} | Guest IP: {}", vm_vifs.len(), vm.ip_address)).size(11.5).color(crate::ui::theme::rgb(95, 105, 120)));
        });

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Action button: Add Interface
            let btn_add = egui::Button::new(
                RichText::new("➕ Add Virtual Interface...").size(11.5).color(crate::ui::theme::rgb(20, 30, 45)),
            )
            .fill(crate::ui::theme::rgb(238, 241, 246))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
            .rounding(crate::ui::theme::radius(3.0));

            if ui.add(btn_add).clicked() {
                tab_state.show_add_vif_dialog = true;
                tab_state.show_edit_vif_dialog = false;
                if tab_state.new_vif_network_ref.is_empty() && !state.networks.is_empty() {
                    tab_state.new_vif_network_ref = state.networks[0].opaque_ref.clone();
                }
                tab_state.new_vif_mac = generate_random_xen_mac();
            }

            // Action button: Edit Interface Properties
            let selected_vif = vm_vifs.iter().find(|v| Some(&v.opaque_ref) == tab_state.selected_vif_ref.as_ref());
            let can_edit = selected_vif.is_some();
            let btn_edit = egui::Button::new(
                RichText::new("✏ Edit Interface...").size(11.5).color(if can_edit { crate::ui::theme::rgb(0, 90, 180) } else { crate::ui::theme::map(Color32::GRAY) }),
            )
            .fill(crate::ui::theme::rgb(238, 241, 246))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
            .rounding(crate::ui::theme::radius(3.0));

            if ui.add_enabled(can_edit, btn_edit).clicked() {
                if let Some(v) = selected_vif {
                    tab_state.edit_vif_ref = v.opaque_ref.clone();
                    tab_state.edit_vif_device = v.device.clone();
                    tab_state.edit_vif_network_ref = v.network_ref.clone();
                    tab_state.edit_vif_mac = v.mac.clone();
                    tab_state.edit_vif_mtu = v.mtu;
                    tab_state.edit_vif_qos_rate = if v.qos_rate.is_empty() { "Unlimited".into() } else { v.qos_rate.clone() };
                    tab_state.edit_vif_vlan = if v.vlan == 0 { String::new() } else { v.vlan.to_string() };
                    tab_state.show_edit_vif_dialog = true;
                    tab_state.show_add_vif_dialog = false;
                }
            }

            // Action button: Activate / Plug
            let selected_vif = vm_vifs.iter().find(|v| Some(&v.opaque_ref) == tab_state.selected_vif_ref.as_ref());
            let can_plug = selected_vif.map(|v| !v.currently_attached).unwrap_or(false);
            let btn_plug = egui::Button::new(
                RichText::new("🔌 Activate (Plug)").size(11.5),
            );
            if ui.add_enabled(can_plug, btn_plug).clicked() {
                if let Some(v) = selected_vif {
                    action = NetworkingAction::PlugVif { vif_ref: v.opaque_ref.clone() };
                }
            }

            // Action button: Deactivate / Unplug
            let can_unplug = selected_vif.map(|v| v.currently_attached).unwrap_or(false);
            let btn_unplug = egui::Button::new(
                RichText::new("⏏ Deactivate (Unplug)").size(11.5),
            );
            if ui.add_enabled(can_unplug, btn_unplug).clicked() {
                if let Some(v) = selected_vif {
                    action = NetworkingAction::UnplugVif { vif_ref: v.opaque_ref.clone() };
                }
            }

            // Action button: Remove Interface
            let can_remove = selected_vif.is_some();
            let btn_remove = egui::Button::new(
                RichText::new("🗑 Remove Interface").size(11.5).color(if can_remove { crate::ui::theme::rgb(180, 40, 40) } else { crate::ui::theme::map(Color32::GRAY) }),
            );
            if ui.add_enabled(can_remove, btn_remove).clicked() {
                if let Some(v) = selected_vif {
                    tab_state.confirm_remove_vif = Some(v.opaque_ref.clone());
                }
            }
        });
    });

    ui.add_space(4.0);
    ui.separator();
    ui.add_space(8.0);

    // Modal Dialog: Add Virtual Interface
    if tab_state.show_add_vif_dialog {
        egui::Frame::none()
            .fill(crate::ui::theme::rgb(245, 248, 252))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 205, 235)))
            .rounding(crate::ui::theme::radius(5.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.heading(RichText::new("Add Virtual Network Interface (VIF)").size(14.0).color(crate::ui::theme::rgb(20, 35, 60)));
                ui.label(RichText::new(format!("Attach a new virtual network adapter to VM '{}'", vm.name_label)).size(11.5).color(crate::ui::theme::rgb(85, 95, 110)));
                ui.add_space(10.0);

                egui::Grid::new("add_vif_form_grid")
                    .num_columns(2)
                    .spacing([20.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Target Network:").bold());
                        egui::ComboBox::from_id_salt("vif_network_select")
                            .selected_text(
                                state.networks.iter()
                                    .find(|n| n.opaque_ref == tab_state.new_vif_network_ref)
                                    .map(|n| format!("{} ({})", n.name_label, n.bridge))
                                    .unwrap_or_else(|| "Select Network...".into())
                            )
                            .show_ui(ui, |ui| {
                                for net in &state.networks {
                                    let label = format!("{} (Bridge: {}, MTU: {})", net.name_label, net.bridge, net.mtu);
                                    ui.selectable_value(&mut tab_state.new_vif_network_ref, net.opaque_ref.clone(), label);
                                }
                            });
                        ui.end_row();

                        ui.label(RichText::new("MAC Address:").bold());
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut tab_state.new_vif_mac_auto, true, "Automatic (Dynamic)");
                            ui.radio_value(&mut tab_state.new_vif_mac_auto, false, "Manual Custom");
                        });
                        ui.end_row();

                        if !tab_state.new_vif_mac_auto {
                            ui.label(RichText::new("Custom MAC:").bold());
                            ui.add(egui::TextEdit::singleline(&mut tab_state.new_vif_mac).hint_text("7a:xx:xx:xx:xx:xx"));
                            ui.end_row();
                        }

                        ui.label(RichText::new("MTU:").bold());
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut tab_state.new_vif_mtu, 1500, "1500 (Standard Ethernet)");
                            ui.radio_value(&mut tab_state.new_vif_mtu, 9000, "9000 (Jumbo Frames)");
                        });
                        ui.end_row();

                        vlan_row(ui, state, &mut tab_state.new_vif_vlan);
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let btn_submit = egui::Button::new(RichText::new("Create & Attach Interface").bold().color(crate::ui::theme::on_primary()))
                        .fill(crate::ui::theme::primary(0, 110, 210))
                        .rounding(crate::ui::theme::radius(3.0));

                    let vlan = parse_vlan(&tab_state.new_vif_vlan);
                    if ui.add_enabled(vlan.is_ok(), btn_submit).clicked() {
                        // Empty: XAPI generates the MAC address.
                        let final_mac = if tab_state.new_vif_mac_auto || tab_state.new_vif_mac.trim().is_empty() {
                            String::new()
                        } else {
                            tab_state.new_vif_mac.trim().to_string()
                        };

                        action = NetworkingAction::AddVif {
                            vm_ref: vm_ref.to_string(),
                            network_ref: tab_state.new_vif_network_ref.clone(),
                            mac: final_mac,
                            mtu: tab_state.new_vif_mtu,
                            vlan: vlan.clone().unwrap_or(0),
                        };
                        tab_state.show_add_vif_dialog = false;
                    }

                    if ui.button("Cancel").clicked() {
                        tab_state.show_add_vif_dialog = false;
                    }
                });
            });
        ui.add_space(10.0);
    }

    // Modal Dialog: Edit Existing Virtual Interface
    if tab_state.show_edit_vif_dialog {
        egui::Frame::none()
            .fill(crate::ui::theme::rgb(245, 248, 252))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 205, 235)))
            .rounding(crate::ui::theme::radius(5.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.heading(RichText::new(format!("Edit Virtual Network Interface (VIF) - Interface {}", tab_state.edit_vif_device)).size(14.0).color(crate::ui::theme::rgb(20, 35, 60)));
                ui.label(RichText::new(format!("Modify network attachment, MAC address, MTU and QoS bandwidth limits for VM '{}'", vm.name_label)).size(11.5).color(crate::ui::theme::rgb(85, 95, 110)));
                ui.add_space(10.0);

                egui::Grid::new("edit_vif_form_grid")
                    .num_columns(2)
                    .spacing([20.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Target Network:").bold());
                        egui::ComboBox::from_id_salt("edit_vif_network_select")
                            .selected_text(
                                state.networks.iter()
                                    .find(|n| n.opaque_ref == tab_state.edit_vif_network_ref)
                                    .map(|n| format!("{} ({})", n.name_label, n.bridge))
                                    .unwrap_or_else(|| "Select Network...".into())
                            )
                            .show_ui(ui, |ui| {
                                for net in &state.networks {
                                    let label = format!("{} (Bridge: {}, MTU: {})", net.name_label, net.bridge, net.mtu);
                                    ui.selectable_value(&mut tab_state.edit_vif_network_ref, net.opaque_ref.clone(), label);
                                }
                            });
                        ui.end_row();

                        ui.label(RichText::new("MAC Address:").bold());
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut tab_state.edit_vif_mac).desired_width(180.0));
                            if ui.small_button("🎲 Regenerate MAC").clicked() {
                                tab_state.edit_vif_mac = generate_random_xen_mac();
                            }
                        });
                        ui.end_row();

                        ui.label(RichText::new("MTU:").bold());
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut tab_state.edit_vif_mtu, 1500, "1500 (Standard Ethernet)");
                            ui.radio_value(&mut tab_state.edit_vif_mtu, 9000, "9000 (Jumbo Frames)");
                        });
                        ui.end_row();

                        ui.label(RichText::new("QoS Bandwidth Limit:").bold());
                        egui::ComboBox::from_id_salt("edit_vif_qos_select")
                            .selected_text(&tab_state.edit_vif_qos_rate)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut tab_state.edit_vif_qos_rate, "Unlimited".into(), "Unlimited (Default)");
                                ui.selectable_value(&mut tab_state.edit_vif_qos_rate, "100 Mbit/s".into(), "100 Mbit/s (Capped)");
                                ui.selectable_value(&mut tab_state.edit_vif_qos_rate, "500 Mbit/s".into(), "500 Mbit/s");
                                ui.selectable_value(&mut tab_state.edit_vif_qos_rate, "1 Gbit/s".into(), "1 Gbit/s (Gigabit)");
                                ui.selectable_value(&mut tab_state.edit_vif_qos_rate, "10 Gbit/s".into(), "10 Gbit/s (10G Fiber)");
                            });
                        ui.end_row();

                        vlan_row(ui, state, &mut tab_state.edit_vif_vlan);
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let btn_save = egui::Button::new(RichText::new("Save Changes").bold().color(crate::ui::theme::on_primary()))
                        .fill(crate::ui::theme::primary(0, 110, 210))
                        .rounding(crate::ui::theme::radius(3.0));

                    let vlan = parse_vlan(&tab_state.edit_vif_vlan);
                    if ui.add_enabled(vlan.is_ok(), btn_save).clicked() {
                        action = NetworkingAction::EditVif {
                            vif_ref: tab_state.edit_vif_ref.clone(),
                            network_ref: tab_state.edit_vif_network_ref.clone(),
                            mac: tab_state.edit_vif_mac.trim().to_string(),
                            mtu: tab_state.edit_vif_mtu,
                            qos_rate: tab_state.edit_vif_qos_rate.clone(),
                            vlan: vlan.clone().unwrap_or(0),
                        };
                        tab_state.show_edit_vif_dialog = false;
                    }

                    if ui.button("Cancel").clicked() {
                        tab_state.show_edit_vif_dialog = false;
                    }
                });
            });
        ui.add_space(10.0);
    }

    // Interactive Table of Virtual Interfaces (VIFs)
    egui::Frame::none()
        .fill(crate::ui::theme::map(Color32::WHITE))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::same(8.0))
        .show(ui, |ui| {
            egui::Grid::new("vm_vifs_table")
                .num_columns(7)
                .spacing([18.0, 10.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.label(RichText::new("Device").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("MAC Address").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("Attached Network").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("IP Address").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("MTU").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("Status").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("Actions").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.end_row();

                    if vm_vifs.is_empty() {
                        ui.label(RichText::new("No virtual interfaces attached to this VM.").italics().color(crate::ui::theme::map(Color32::GRAY)));
                        ui.label(""); ui.label(""); ui.label(""); ui.label(""); ui.label(""); ui.label("");
                        ui.end_row();
                    }

                    for vif in &vm_vifs {
                        let is_selected = tab_state.selected_vif_ref.as_ref() == Some(&vif.opaque_ref);
                        let net_name = state.networks.iter()
                            .find(|n| n.opaque_ref == vif.network_ref)
                            .map(|n| n.name_label.as_str())
                            .unwrap_or("Unknown Network");

                        // Device name
                        let dev_text = format!("Interface {}", vif.device);
                        if ui.selectable_label(is_selected, RichText::new(dev_text).bold()).clicked() {
                            tab_state.selected_vif_ref = Some(vif.opaque_ref.clone());
                        }

                        // MAC address
                        ui.label(RichText::new(&vif.mac).monospace());

                        // Attached Network (and the VLAN tag on Proxmox)
                        if vif.vlan > 0 {
                            ui.label(format!("{}  ·  VLAN {}", net_name, vif.vlan));
                        } else {
                            ui.label(net_name);
                        }

                        // IP Address
                        let ip_display = if !vif.ip_address.is_empty() {
                            vif.ip_address.as_str()
                        } else if vm_vifs.len() == 1 && !vm.ip_address.is_empty() {
                            vm.ip_address.as_str()
                        } else {
                            "DHCP / Unknown"
                        };
                        ui.label(RichText::new(ip_display).color(crate::ui::theme::rgb(30, 40, 55)));

                        // MTU
                        ui.label(format!("{}", vif.mtu));

                        // Active State
                        if vif.currently_attached {
                            ui.label(RichText::new("⏺ Connected").color(crate::ui::theme::rgb(20, 160, 60)).bold());
                        } else {
                            ui.label(RichText::new("○ Unplugged").color(crate::ui::theme::rgb(140, 145, 155)));
                        }

                        // Inline Row Actions
                        ui.horizontal(|ui| {
                            if ui.small_button("✏ Edit").clicked() {
                                tab_state.selected_vif_ref = Some(vif.opaque_ref.clone());
                                tab_state.edit_vif_ref = vif.opaque_ref.clone();
                                tab_state.edit_vif_device = vif.device.clone();
                                tab_state.edit_vif_network_ref = vif.network_ref.clone();
                                tab_state.edit_vif_mac = vif.mac.clone();
                                tab_state.edit_vif_mtu = vif.mtu;
                                tab_state.edit_vif_qos_rate = if vif.qos_rate.is_empty() { "Unlimited".into() } else { vif.qos_rate.clone() };
                                tab_state.edit_vif_vlan = if vif.vlan == 0 { String::new() } else { vif.vlan.to_string() };
                                tab_state.show_edit_vif_dialog = true;
                                tab_state.show_add_vif_dialog = false;
                            }

                            if vif.currently_attached {
                                if ui.small_button("Unplug").clicked() {
                                    action = NetworkingAction::UnplugVif { vif_ref: vif.opaque_ref.clone() };
                                }
                            } else if ui.small_button("Plug").clicked() {
                                action = NetworkingAction::PlugVif { vif_ref: vif.opaque_ref.clone() };
                            }

                            if ui.small_button("🗑").clicked() {
                                tab_state.confirm_remove_vif = Some(vif.opaque_ref.clone());
                            }
                        });

                        ui.end_row();
                    }
                });
        });

    ui.add_space(16.0);
    ui.label(RichText::new("Tips: Virtual interfaces can be dynamically plugged or unplugged while the VM is running if XenServer PV drivers / guest tools are present.").size(11.0).italics().color(crate::ui::theme::rgb(110, 120, 135)));

    action
}

/// VLAN tag as typed: "" = untagged, else 1..4094.
pub fn parse_vlan(s: &str) -> Result<u16, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(0);
    }
    match s.parse::<u16>() {
        Ok(v) if (1..=4094).contains(&v) => Ok(v),
        _ => Err("VLAN tag: a number from 1 to 4094, or empty".into()),
    }
}

/// "VLAN Tag" form row: editable on Proxmox; on XCP-ng a VLAN is a network.
fn vlan_row(ui: &mut Ui, state: &ClusterState, text: &mut String) {
    ui.label(RichText::new("VLAN Tag:").bold());
    if state.is_proxmox() {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(text).hint_text("none").desired_width(70.0));
            match parse_vlan(text) {
                Ok(0) => ui.label(RichText::new("untagged").color(crate::ui::theme::map(Color32::GRAY))),
                Ok(v) => ui.label(RichText::new(format!("tag {} (the bridge must be VLAN aware)", v)).color(crate::ui::theme::map(Color32::GRAY))),
                Err(e) => ui.label(RichText::new(e).color(crate::ui::theme::rgb(200, 40, 40))),
            };
        });
    } else {
        ui.label(RichText::new("On XCP-ng a VLAN is a network: choose the VLAN network above").color(crate::ui::theme::map(Color32::GRAY)));
    }
    ui.end_row();
}

// ---------------------------------------------------------------------------
// HOST / NODE NETWORKING (PIFs - Physical Network Interfaces & Bridges)
// ---------------------------------------------------------------------------
fn render_host_networking(
    ui: &mut Ui,
    state: &ClusterState,
    host_ref: &str,
    tab_state: &mut NetworkingTabState,
) -> NetworkingAction {
    let mut action = NetworkingAction::None;

    let host = match state.hosts.iter().find(|h| h.opaque_ref == host_ref) {
        Some(h) => h,
        None => {
            ui.label("Selected Host Node not found.");
            return action;
        }
    };

    // Filter physical interfaces belonging to this host
    let host_pifs: Vec<&PifRecord> = state.pifs.iter().filter(|p| p.host_ref == host_ref).collect();

    // Host Network Header & Action Bar
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.heading(RichText::new(format!("Physical Network Interfaces: {}", host.name_label)).size(15.0).color(crate::ui::theme::rgb(25, 35, 50)));
            ui.label(RichText::new(format!("Physical NICs: {} | Host Primary IP: {}", host_pifs.len(), host.address)).size(11.5).color(crate::ui::theme::rgb(95, 105, 120)));
        });

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Action button: Rescan Physical NICs
            let btn_rescan = egui::Button::new(
                RichText::new("↻ Rescan Physical NICs").size(11.5).color(crate::ui::theme::rgb(20, 30, 45)),
            )
            .fill(crate::ui::theme::rgb(238, 241, 246))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
            .rounding(crate::ui::theme::radius(3.0));

            if ui.add(btn_rescan).clicked() {
                action = NetworkingAction::RescanPifs { host_ref: host_ref.to_string() };
            }

            // Action button: Add VLAN
            let btn_vlan = egui::Button::new(
                RichText::new("🏷 Add VLAN...").size(11.5).color(crate::ui::theme::rgb(20, 30, 45)),
            )
            .fill(crate::ui::theme::rgb(238, 241, 246))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
            .rounding(crate::ui::theme::radius(3.0));

            if ui.add(btn_vlan).clicked() {
                tab_state.show_add_vlan_dialog = true;
                if let Some(first_pif) = host_pifs.first() {
                    tab_state.new_vlan_pif_ref = first_pif.opaque_ref.clone();
                }
            }

            // Action button: Configure Selected NIC IP
            let selected_pif = host_pifs.iter().find(|p| Some(&p.opaque_ref) == tab_state.selected_pif_ref.as_ref());
            let can_config = selected_pif.is_some();
            let btn_config = egui::Button::new(
                RichText::new("⚙ Configure IP...").size(11.5),
            );
            if ui.add_enabled(can_config, btn_config).clicked() {
                if let Some(pif) = selected_pif {
                    tab_state.config_pif_ip = if !pif.ip.is_empty() { pif.ip.clone() } else { host.address.clone() };
                    tab_state.config_pif_netmask = if !pif.netmask.is_empty() { pif.netmask.clone() } else { "255.255.255.0".into() };
                    tab_state.config_pif_gateway = if !pif.gateway.is_empty() { pif.gateway.clone() } else { "192.0.2.1".into() };
                    tab_state.config_pif_dns = if !pif.dns.is_empty() { pif.dns.clone() } else { "192.0.2.1".into() };
                    tab_state.config_pif_mode = if pif.ip.is_empty() { "DHCP".into() } else { "Static".into() };
                    tab_state.show_config_pif_dialog = true;
                    tab_state.show_edit_pif_dialog = false;
                }
            }

            // Action button: Edit Physical NIC Properties
            let can_edit_pif = selected_pif.is_some();
            let btn_edit_pif = egui::Button::new(
                RichText::new("✏ Edit NIC Properties...").size(11.5).color(if can_edit_pif { crate::ui::theme::rgb(0, 90, 180) } else { crate::ui::theme::map(Color32::GRAY) }),
            )
            .fill(crate::ui::theme::rgb(238, 241, 246))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
            .rounding(crate::ui::theme::radius(3.0));

            if ui.add_enabled(can_edit_pif, btn_edit_pif).clicked() {
                if let Some(pif) = selected_pif {
                    tab_state.edit_pif_ref = pif.opaque_ref.clone();
                    tab_state.edit_pif_device = pif.device.clone();
                    tab_state.edit_pif_network_ref = pif.network_ref.clone();
                    tab_state.edit_pif_mtu = pif.mtu;
                    tab_state.edit_pif_ip = if !pif.ip.is_empty() { pif.ip.clone() } else { host.address.clone() };
                    tab_state.edit_pif_netmask = if !pif.netmask.is_empty() { pif.netmask.clone() } else { "255.255.255.0".into() };
                    tab_state.edit_pif_gateway = if !pif.gateway.is_empty() { pif.gateway.clone() } else { "192.0.2.1".into() };
                    tab_state.edit_pif_dns = if !pif.dns.is_empty() { pif.dns.clone() } else { "192.0.2.1".into() };
                    tab_state.edit_pif_mode = if pif.ip.is_empty() { "DHCP".into() } else { "Static".into() };
                    tab_state.show_edit_pif_dialog = true;
                    tab_state.show_config_pif_dialog = false;
                }
            }
        });
    });

    ui.add_space(4.0);
    ui.separator();
    ui.add_space(8.0);

    // Modal Dialog: Configure Physical NIC IP Address
    if tab_state.show_config_pif_dialog {
        if let Some(pif) = host_pifs.iter().find(|p| Some(&p.opaque_ref) == tab_state.selected_pif_ref.as_ref()) {
            egui::Frame::none()
                .fill(crate::ui::theme::rgb(245, 248, 252))
                .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 205, 235)))
                .rounding(crate::ui::theme::radius(5.0))
                .inner_margin(egui::Margin::same(14.0))
                .show(ui, |ui| {
                    ui.heading(RichText::new(format!("Configure IP Address: {} ({})", pif.device, pif.mac)).size(14.0).color(crate::ui::theme::rgb(20, 35, 60)));
                    ui.label(RichText::new(format!("Manage IPv4 addressing and gateway for host interface on '{}'", host.name_label)).size(11.5).color(crate::ui::theme::rgb(85, 95, 110)));
                    ui.add_space(10.0);

                    egui::Grid::new("config_pif_ip_grid")
                        .num_columns(2)
                        .spacing([20.0, 10.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("Configuration Mode:").bold());
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut tab_state.config_pif_mode, "DHCP".into(), "DHCP (Automatic)");
                                ui.radio_value(&mut tab_state.config_pif_mode, "Static".into(), "Static IP (Manual)");
                            });
                            ui.end_row();

                            if tab_state.config_pif_mode == "Static" {
                                ui.label(RichText::new("IP Address:").bold());
                                ui.add(egui::TextEdit::singleline(&mut tab_state.config_pif_ip).hint_text("192.0.2.x"));
                                ui.end_row();

                                ui.label(RichText::new("Subnet Netmask:").bold());
                                ui.add(egui::TextEdit::singleline(&mut tab_state.config_pif_netmask).hint_text("255.255.255.0"));
                                ui.end_row();

                                ui.label(RichText::new("Default Gateway:").bold());
                                ui.add(egui::TextEdit::singleline(&mut tab_state.config_pif_gateway).hint_text("192.0.2.1"));
                                ui.end_row();

                                ui.label(RichText::new("DNS Server:").bold());
                                ui.add(egui::TextEdit::singleline(&mut tab_state.config_pif_dns).hint_text("192.0.2.1"));
                                ui.end_row();
                            }
                        });

                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        let btn_save = egui::Button::new(RichText::new("Apply IP Settings").bold().color(crate::ui::theme::on_primary()))
                            .fill(crate::ui::theme::primary(0, 110, 210))
                            .rounding(crate::ui::theme::radius(3.0));

                        if ui.add(btn_save).clicked() {
                            action = NetworkingAction::ConfigurePifIp {
                                pif_ref: pif.opaque_ref.clone(),
                                mode: tab_state.config_pif_mode.clone(),
                                ip: tab_state.config_pif_ip.trim().to_string(),
                                netmask: tab_state.config_pif_netmask.trim().to_string(),
                                gateway: tab_state.config_pif_gateway.trim().to_string(),
                                dns: tab_state.config_pif_dns.trim().to_string(),
                            };
                            tab_state.show_config_pif_dialog = false;
                        }

                        if ui.button("Cancel").clicked() {
                            tab_state.show_config_pif_dialog = false;
                        }
                    });
                });
            ui.add_space(10.0);
        }
    }

    // Modal Dialog: Add VLAN
    if tab_state.show_add_vlan_dialog {
        egui::Frame::none()
            .fill(crate::ui::theme::rgb(245, 248, 252))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 205, 235)))
            .rounding(crate::ui::theme::radius(5.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.heading(RichText::new("Add Tagged VLAN Network").size(14.0).color(crate::ui::theme::rgb(20, 35, 60)));
                ui.label(RichText::new(format!("Create a new IEEE 802.1Q tagged VLAN interface on host '{}'", host.name_label)).size(11.5).color(crate::ui::theme::rgb(85, 95, 110)));
                ui.add_space(10.0);

                egui::Grid::new("add_vlan_grid")
                    .num_columns(2)
                    .spacing([20.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Parent Physical NIC:").bold());
                        egui::ComboBox::from_id_salt("vlan_parent_pif")
                            .selected_text(
                                host_pifs.iter()
                                    .find(|p| p.opaque_ref == tab_state.new_vlan_pif_ref)
                                    .map(|p| format!("{} ({})", p.device, p.mac))
                                    .unwrap_or_else(|| "Select NIC...".into())
                            )
                            .show_ui(ui, |ui| {
                                for pif in &host_pifs {
                                    let label = format!("{} ({}, {})", pif.device, pif.mac, crate::model::PifRecord::speed_text(pif.speed_mbps));
                                    ui.selectable_value(&mut tab_state.new_vlan_pif_ref, pif.opaque_ref.clone(), label);
                                }
                            });
                        ui.end_row();

                        ui.label(RichText::new("VLAN Tag (1 - 4094):").bold());
                        ui.add(egui::DragValue::new(&mut tab_state.new_vlan_tag).range(1..=4094));
                        ui.end_row();

                        ui.label(RichText::new("Network Name:").bold());
                        ui.add(egui::TextEdit::singleline(&mut tab_state.new_vlan_name).hint_text("e.g. Production VLAN 100"));
                        ui.end_row();
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let btn_create = egui::Button::new(RichText::new("Create VLAN").bold().color(crate::ui::theme::on_primary()))
                        .fill(crate::ui::theme::primary(0, 110, 210))
                        .rounding(crate::ui::theme::radius(3.0));

                    if ui.add(btn_create).clicked() {
                        action = NetworkingAction::AddVlan {
                            host_ref: host_ref.to_string(),
                            pif_ref: tab_state.new_vlan_pif_ref.clone(),
                            vlan: tab_state.new_vlan_tag,
                            network_name: tab_state.new_vlan_name.trim().to_string(),
                        };
                        tab_state.show_add_vlan_dialog = false;
                    }

                    if ui.button("Cancel").clicked() {
                        tab_state.show_add_vlan_dialog = false;
                    }
                });
            });
        ui.add_space(10.0);
    }

    // Modal Dialog: Edit Physical Interface (PIF) Properties
    if tab_state.show_edit_pif_dialog {
        if let Some(pif) = host_pifs.iter().find(|p| p.opaque_ref == tab_state.edit_pif_ref) {
            egui::Frame::none()
                .fill(crate::ui::theme::rgb(245, 248, 252))
                .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 205, 235)))
                .rounding(crate::ui::theme::radius(5.0))
                .inner_margin(egui::Margin::same(14.0))
                .show(ui, |ui| {
                    ui.heading(RichText::new(format!("Edit Physical Network Adapter: {} ({})", pif.device, pif.mac)).size(14.0).color(crate::ui::theme::rgb(20, 35, 60)));
                    ui.label(RichText::new(format!("Modify attached network, MTU frame size, and IPv4 addressing on host '{}'", host.name_label)).size(11.5).color(crate::ui::theme::rgb(85, 95, 110)));
                    ui.add_space(10.0);

                    egui::Grid::new("edit_pif_grid")
                        .num_columns(2)
                        .spacing([20.0, 10.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("Attached Network:").bold());
                            egui::ComboBox::from_id_salt("edit_pif_network_select")
                                .selected_text(
                                    state.networks.iter()
                                        .find(|n| n.opaque_ref == tab_state.edit_pif_network_ref)
                                        .map(|n| format!("{} ({})", n.name_label, n.bridge))
                                        .unwrap_or_else(|| "Select Network...".into())
                                )
                                .show_ui(ui, |ui| {
                                    for net in &state.networks {
                                        let label = format!("{} (Bridge: {}, MTU: {})", net.name_label, net.bridge, net.mtu);
                                        ui.selectable_value(&mut tab_state.edit_pif_network_ref, net.opaque_ref.clone(), label);
                                    }
                                });
                            ui.end_row();

                            ui.label(RichText::new("MTU Frame Size:").bold());
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut tab_state.edit_pif_mtu, 1500, "1500 (Standard Ethernet)");
                                ui.radio_value(&mut tab_state.edit_pif_mtu, 9000, "9000 (Jumbo Frames)");
                            });
                            ui.end_row();

                            ui.label(RichText::new("IP Addressing:").bold());
                            ui.horizontal(|ui| {
                                ui.radio_value(&mut tab_state.edit_pif_mode, "DHCP".into(), "DHCP (Automatic)");
                                ui.radio_value(&mut tab_state.edit_pif_mode, "Static".into(), "Static IP (Manual)");
                            });
                            ui.end_row();

                            if tab_state.edit_pif_mode == "Static" {
                                ui.label(RichText::new("IPv4 Address:").bold());
                                ui.add(egui::TextEdit::singleline(&mut tab_state.edit_pif_ip));
                                ui.end_row();

                                ui.label(RichText::new("Subnet Netmask:").bold());
                                ui.add(egui::TextEdit::singleline(&mut tab_state.edit_pif_netmask));
                                ui.end_row();

                                ui.label(RichText::new("Default Gateway:").bold());
                                ui.add(egui::TextEdit::singleline(&mut tab_state.edit_pif_gateway));
                                ui.end_row();

                                ui.label(RichText::new("Primary DNS:").bold());
                                ui.add(egui::TextEdit::singleline(&mut tab_state.edit_pif_dns));
                                ui.end_row();
                            }
                        });

                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        let btn_save = egui::Button::new(RichText::new("Save NIC Settings").bold().color(crate::ui::theme::on_primary()))
                            .fill(crate::ui::theme::primary(0, 110, 210))
                            .rounding(crate::ui::theme::radius(3.0));

                        if ui.add(btn_save).clicked() {
                            action = NetworkingAction::EditPif {
                                pif_ref: tab_state.edit_pif_ref.clone(),
                                network_ref: tab_state.edit_pif_network_ref.clone(),
                                mtu: tab_state.edit_pif_mtu,
                                mode: tab_state.edit_pif_mode.clone(),
                                ip: if tab_state.edit_pif_mode == "Static" { tab_state.edit_pif_ip.trim().to_string() } else { "".into() },
                                netmask: if tab_state.edit_pif_mode == "Static" { tab_state.edit_pif_netmask.trim().to_string() } else { "".into() },
                                gateway: if tab_state.edit_pif_mode == "Static" { tab_state.edit_pif_gateway.trim().to_string() } else { "".into() },
                                dns: if tab_state.edit_pif_mode == "Static" { tab_state.edit_pif_dns.trim().to_string() } else { "".into() },
                            };
                            tab_state.show_edit_pif_dialog = false;
                        }

                        if ui.button("Cancel").clicked() {
                            tab_state.show_edit_pif_dialog = false;
                        }
                    });
                });
            ui.add_space(10.0);
        }
    }

    // Interactive Table of Physical Network Interfaces (PIFs)
    ui.label(RichText::new("Physical Network Adapters (PIFs):").bold().color(crate::ui::theme::rgb(30, 40, 55)));
    ui.add_space(4.0);

    egui::Frame::none()
        .fill(crate::ui::theme::map(Color32::WHITE))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::same(8.0))
        .show(ui, |ui| {
            // Columns the server does not report (e.g. Proxmox: speed and MAC) are hidden
            let show_speed = host_pifs.iter().any(|p| p.speed_mbps > 0);
            let show_mac = host_pifs.iter().any(|p| !p.mac.is_empty());
            egui::Grid::new("host_pifs_table")
                .num_columns(6 + show_speed as usize + show_mac as usize)
                .spacing([16.0, 10.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.label(RichText::new("NIC / Device").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    if show_mac {
                        ui.label(RichText::new("MAC Address").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    }
                    ui.label(RichText::new("Link State").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    if show_speed {
                        ui.label(RichText::new("Speed & Duplex").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    }
                    ui.label(RichText::new("IP / Netmask").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("Attached Network").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("Role").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("Actions").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.end_row();

                    if host_pifs.is_empty() {
                        ui.label(RichText::new("No physical network interfaces detected on this host.").italics().color(crate::ui::theme::map(Color32::GRAY)));
                        for _ in 0..(5 + show_speed as usize + show_mac as usize) {
                            ui.label("");
                        }
                        ui.end_row();
                    }

                    for pif in &host_pifs {
                        let is_selected = tab_state.selected_pif_ref.as_ref() == Some(&pif.opaque_ref);
                        let net_name = state.networks.iter()
                            .find(|n| n.opaque_ref == pif.network_ref)
                            .map(|n| n.name_label.as_str())
                            .unwrap_or("Unassigned");

                        // NIC Name
                        let dev_text = format!("NIC ({})", pif.device);
                        if ui.selectable_label(is_selected, RichText::new(dev_text).bold()).clicked() {
                            tab_state.selected_pif_ref = Some(pif.opaque_ref.clone());
                        }

                        // MAC address
                        if show_mac {
                            ui.label(RichText::new(&pif.mac).monospace());
                        }

                        // Link State
                        if pif.carrier {
                            ui.label(RichText::new("⏺ Connected").color(crate::ui::theme::rgb(20, 160, 60)).bold());
                        } else {
                            ui.label(RichText::new("○ Disconnected").color(crate::ui::theme::rgb(140, 145, 155)));
                        }

                        // Speed & Duplex (from PIF_metrics; Proxmox does not report it)
                        if show_speed {
                            if pif.carrier && pif.speed_mbps > 0 {
                                ui.label(pif.link_label());
                            } else {
                                ui.label(RichText::new(pif.link_label()).color(crate::ui::theme::map(Color32::GRAY)));
                            }
                        }

                        // IP Address & Netmask
                        if !pif.ip.is_empty() {
                            ui.label(format!("{} / {}", pif.ip, pif.netmask));
                        } else {
                            ui.label(RichText::new("Unconfigured").color(crate::ui::theme::map(Color32::GRAY)));
                        }

                        // Attached Network
                        ui.label(net_name);

                        // Management Flag
                        if pif.management {
                            ui.label(RichText::new("⭐ Management").color(crate::ui::theme::rgb(210, 130, 0)).bold());
                        } else {
                            ui.label("Data / Trunk");
                        }

                        // Action buttons
                        ui.horizontal(|ui| {
                            if ui.small_button("✏ Edit").clicked() {
                                tab_state.selected_pif_ref = Some(pif.opaque_ref.clone());
                                tab_state.edit_pif_ref = pif.opaque_ref.clone();
                                tab_state.edit_pif_device = pif.device.clone();
                                tab_state.edit_pif_network_ref = pif.network_ref.clone();
                                tab_state.edit_pif_mtu = pif.mtu;
                                tab_state.edit_pif_ip = if !pif.ip.is_empty() { pif.ip.clone() } else { host.address.clone() };
                                tab_state.edit_pif_netmask = if !pif.netmask.is_empty() { pif.netmask.clone() } else { "255.255.255.0".into() };
                                tab_state.edit_pif_gateway = if !pif.gateway.is_empty() { pif.gateway.clone() } else { "192.0.2.1".into() };
                                tab_state.edit_pif_dns = if !pif.dns.is_empty() { pif.dns.clone() } else { "192.0.2.1".into() };
                                tab_state.edit_pif_mode = if pif.ip.is_empty() { "DHCP".into() } else { "Static".into() };
                                tab_state.show_edit_pif_dialog = true;
                                tab_state.show_config_pif_dialog = false;
                            }

                            if ui.small_button("IP").clicked() {
                                tab_state.selected_pif_ref = Some(pif.opaque_ref.clone());
                                tab_state.config_pif_ip = if !pif.ip.is_empty() { pif.ip.clone() } else { host.address.clone() };
                                tab_state.config_pif_netmask = if !pif.netmask.is_empty() { pif.netmask.clone() } else { "255.255.255.0".into() };
                                tab_state.config_pif_gateway = if !pif.gateway.is_empty() { pif.gateway.clone() } else { "192.0.2.1".into() };
                                tab_state.config_pif_dns = if !pif.dns.is_empty() { pif.dns.clone() } else { "192.0.2.1".into() };
                                tab_state.config_pif_mode = if pif.ip.is_empty() { "DHCP".into() } else { "Static".into() };
                                tab_state.show_config_pif_dialog = true;
                                tab_state.show_edit_pif_dialog = false;
                            }
                        });

                        ui.end_row();
                    }
                });
        });

    ui.add_space(16.0);

    // Section: Host Virtual Switches & Bridges
    ui.label(RichText::new("Virtual Switches & Bridges (Open vSwitch / Linux Bridge):").bold().color(crate::ui::theme::rgb(30, 40, 55)));
    ui.add_space(4.0);

    egui::Frame::none()
        .fill(crate::ui::theme::map(Color32::WHITE))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::same(8.0))
        .show(ui, |ui| {
            egui::Grid::new("host_bridges_table")
                .num_columns(4)
                .spacing([24.0, 8.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.label(RichText::new("Bridge Device").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("Associated Network").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("MTU").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("VLAN Tag").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.end_row();

                    for net in &state.networks {
                        ui.label(RichText::new(&net.bridge).monospace().bold());
                        ui.label(&net.name_label);
                        ui.label(format!("{} bytes", net.mtu));
                        // VLAN tag of the network's PIFs (XAPI: PIF.VLAN, -1 = untagged)
                        match state.pifs.iter().find(|p| p.network_ref == net.opaque_ref && p.vlan >= 0) {
                            Some(p) => ui.label(format!("VLAN {}", p.vlan)),
                            None => ui.label("Untagged"),
                        };
                        ui.end_row();
                    }
                });
        });

    action
}

// ---------------------------------------------------------------------------
// NETWORK DETAILS VIEW (When a Network is selected in tree)
// ---------------------------------------------------------------------------
fn render_network_view(
    ui: &mut Ui,
    state: &ClusterState,
    net_ref: &str,
    _tab_state: &mut NetworkingTabState,
) -> NetworkingAction {
    let action = NetworkingAction::None;

    let net = match state.networks.iter().find(|n| n.opaque_ref == net_ref) {
        Some(n) => n,
        None => {
            ui.label("Selected Network not found.");
            return action;
        }
    };

    ui.heading(RichText::new(format!("Network Configuration: {}", net.name_label)).size(15.0).color(crate::ui::theme::rgb(25, 35, 50)));
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(8.0);

    egui::Grid::new("net_details_grid")
        .num_columns(2)
        .spacing([24.0, 8.0])
        .striped(true)
        .show(ui, |ui| {
            ui.label(RichText::new("Bridge Interface:").bold());
            ui.label(&net.bridge);
            ui.end_row();

            ui.label(RichText::new("Network MTU:").bold());
            ui.label(format!("{} bytes", net.mtu));
            ui.end_row();

            ui.label(RichText::new("Network Description:").bold());
            ui.label(&net.name_description);
            ui.end_row();

            ui.label(RichText::new("VLAN Tag:").bold());
            ui.label(if net.bridge.starts_with("xapi") { "Tagged (IEEE 802.1Q)" } else { "Untagged (Trunk / Native)" });
            ui.end_row();
        });

    ui.add_space(16.0);
    ui.label(RichText::new("Connected Virtual Machines:").bold().color(crate::ui::theme::rgb(30, 40, 55)));
    ui.add_space(6.0);

    // List VMs connected to this network
    let connected_vifs: Vec<&VifRecord> = state.vifs.iter().filter(|v| v.network_ref == net_ref).collect();

    egui::Frame::none()
        .fill(crate::ui::theme::map(Color32::WHITE))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::same(8.0))
        .show(ui, |ui| {
            egui::Grid::new("net_vms_grid")
                .num_columns(5)
                .spacing([20.0, 8.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.label(RichText::new("Virtual Machine").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("Device").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("MAC Address").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("IP Address").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("State").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.end_row();

                    if connected_vifs.is_empty() {
                        ui.label(RichText::new("No virtual machines currently attached to this network.").italics().color(crate::ui::theme::map(Color32::GRAY)));
                        ui.label(""); ui.label(""); ui.label(""); ui.label("");
                        ui.end_row();
                    }

                    for vif in connected_vifs {
                        let vm_name = state.vms.iter()
                            .find(|vm| vm.opaque_ref == vif.vm_ref)
                            .map(|vm| vm.name_label.as_str())
                            .unwrap_or("Unknown VM");

                        ui.label(RichText::new(vm_name).bold());
                        ui.label(format!("Interface {}", vif.device));
                        ui.label(RichText::new(&vif.mac).monospace());
                        ui.label(&vif.ip_address);
                        if vif.currently_attached {
                            ui.label(RichText::new("⏺ Connected").color(crate::ui::theme::rgb(20, 160, 60)));
                        } else {
                            ui.label(RichText::new("○ Unplugged").color(crate::ui::theme::map(Color32::GRAY)));
                        }
                        ui.end_row();
                    }
                });
        });

    action
}

// ---------------------------------------------------------------------------
// POOL NETWORKING (Cluster-wide network overview)
// ---------------------------------------------------------------------------
fn render_pool_networking(
    ui: &mut Ui,
    state: &ClusterState,
    _tab_state: &mut NetworkingTabState,
) -> NetworkingAction {
    let mut action = NetworkingAction::None;

    if !state.is_proxmox() {
        let btn = egui::Button::new(RichText::new("🔌 Manage networks, VLANs, bonds...").bold().color(crate::ui::theme::on_primary()))
            .fill(crate::ui::theme::primary(0, 110, 210))
            .rounding(crate::ui::theme::radius(3.0));
        if ui.add(btn).on_hover_text("Create or delete pool networks, VLANs and bonds").clicked() {
            action = NetworkingAction::OpenNetworkAdmin;
        }
        ui.add_space(6.0);
    }

    ui.heading(RichText::new("Pool-Wide Networks & Cluster Interfaces").size(15.0).color(crate::ui::theme::rgb(25, 35, 50)));
    ui.label(RichText::new(format!("Pool: {} | Total Networks: {} | Total Physical Interfaces: {}", state.pool.name_label, state.networks.len(), state.pifs.len())).size(11.5).color(crate::ui::theme::rgb(95, 105, 120)));
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(8.0);

    ui.label(RichText::new("Cluster Networks:").bold().color(crate::ui::theme::rgb(30, 40, 55)));
    ui.add_space(4.0);

    egui::Frame::none()
        .fill(crate::ui::theme::map(Color32::WHITE))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::same(8.0))
        .show(ui, |ui| {
            egui::Grid::new("pool_nets_grid")
                .num_columns(5)
                .spacing([24.0, 8.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.label(RichText::new("Network Name").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("Bridge").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("MTU").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("Description").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("Attached VMs").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.end_row();

                    for net in &state.networks {
                        let vm_count = state.vifs.iter().filter(|v| v.network_ref == net.opaque_ref).count();
                        ui.label(RichText::new(&net.name_label).bold());
                        ui.label(RichText::new(&net.bridge).monospace());
                        ui.label(format!("{} bytes", net.mtu));
                        ui.label(&net.name_description);
                        ui.label(format!("{} VMs", vm_count));
                        ui.end_row();
                    }
                });
        });

    ui.add_space(16.0);
    ui.label(RichText::new("Physical Interfaces across Cluster Hosts:").bold().color(crate::ui::theme::rgb(30, 40, 55)));
    ui.add_space(4.0);

    egui::Frame::none()
        .fill(crate::ui::theme::map(Color32::WHITE))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::same(8.0))
        .show(ui, |ui| {
            let show_speed = state.pifs.iter().any(|p| p.speed_mbps > 0);
            let show_mac = state.pifs.iter().any(|p| !p.mac.is_empty());
            egui::Grid::new("pool_pifs_grid")
                .num_columns(5 + show_speed as usize + show_mac as usize)
                .spacing([18.0, 8.0])
                .striped(true)
                .show(ui, |ui| {
                    ui.label(RichText::new("Host Node").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("Device").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    if show_mac {
                        ui.label(RichText::new("MAC Address").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    }
                    ui.label(RichText::new("Link").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    if show_speed {
                        ui.label(RichText::new("Speed").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    }
                    ui.label(RichText::new("IP Address").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.label(RichText::new("Role").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                    ui.end_row();

                    for pif in &state.pifs {
                        let host_name = state.hosts.iter()
                            .find(|h| h.opaque_ref == pif.host_ref)
                            .map(|h| h.name_label.as_str())
                            .unwrap_or("Unknown Host");

                        ui.label(RichText::new(host_name).bold());
                        ui.label(&pif.device);
                        if show_mac {
                            ui.label(RichText::new(&pif.mac).monospace());
                        }
                        if pif.carrier {
                            ui.label(RichText::new("⏺ Connected").color(crate::ui::theme::rgb(20, 160, 60)));
                        } else {
                            ui.label(RichText::new("○ Disconnected").color(crate::ui::theme::map(Color32::GRAY)));
                        }
                        if show_speed {
                            if pif.carrier && pif.speed_mbps > 0 {
                                ui.label(crate::model::PifRecord::speed_text(pif.speed_mbps));
                            } else {
                                ui.label("-");
                            }
                        }
                        ui.label(if !pif.ip.is_empty() { pif.ip.as_str() } else { "-" });
                        if pif.management {
                            ui.label(RichText::new("⭐ Management").color(crate::ui::theme::rgb(210, 130, 0)));
                        } else {
                            ui.label("Data");
                        }
                        ui.end_row();
                    }
                });
        });

    action
}

// Generates a valid dynamic Xen MAC address with the 7a:xx:xx prefix standard in XenServer
fn generate_random_xen_mac() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(123456789);

    let b1 = (nanos & 0xFF) as u8;
    let b2 = ((nanos >> 8) & 0xFF) as u8;
    let b3 = ((nanos >> 16) & 0xFF) as u8;
    let b4 = ((nanos >> 24) & 0xFF) as u8;
    let b5 = ((nanos >> 32) & 0xFF) as u8;

    format!("7a:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", b1, b2, b3, b4, b5)
}

#[cfg(test)]
mod vlan_tests {
    use super::parse_vlan;

    #[test]
    fn vlan_tags() {
        assert_eq!(parse_vlan(""), Ok(0));
        assert_eq!(parse_vlan(" 20 "), Ok(20));
        assert!(parse_vlan("0").is_err() && parse_vlan("4095").is_err() && parse_vlan("x").is_err());
    }
}

#[cfg(test)]
mod remove_tests {
    use super::*;

    #[test]
    fn removing_asks_first_and_shows_the_real_outcome() {
        fn walk(s: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match s {
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0)),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut state = ClusterState::mock_cluster();
        let vif = state.vifs[0].clone();
        let sel = SelectedItem::Vm(vif.vm_ref.clone());
        let mut tab = NetworkingTabState::default();
        let ctx = egui::Context::default();
        let run = |state: &ClusterState, tab: &mut NetworkingTabState, events: Vec<egui::Event>| {
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 800.0))), events, focused: true, ..Default::default() };
            let mut action = NetworkingAction::None;
            let out = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| action = render_networking_tab(ui, state, &sel, tab));
            });
            let mut t = Vec::new();
            out.shapes.iter().for_each(|c| walk(&c.shape, &mut t));
            (t, action)
        };
        let click = |state: &ClusterState, tab: &mut NetworkingTabState, text: &str| {
            run(state, tab, vec![]);
            let t = run(state, tab, vec![]).0;
            let pos = t.iter().find(|x| x.0 == text).unwrap_or_else(|| panic!("no {text}")).1;
            let b = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            [egui::Event::PointerMoved(pos), b(true), b(false)].into_iter().map(|e| run(state, tab, vec![e]).1).find(|a| *a != NetworkingAction::None)
        };
        assert_eq!(click(&state, &mut tab, "🗑"), None, "the bin only asks");
        assert_eq!(click(&state, &mut tab, "Cancel"), None);
        assert!(tab.confirm_remove_vif.is_none());
        click(&state, &mut tab, "🗑");
        assert_eq!(click(&state, &mut tab, "Remove"), Some(NetworkingAction::RemoveVif { vif_ref: vif.opaque_ref.clone() }));

        tab.wait_outcome(&state, VIF_REMOVE, "Removing the interface...");
        run(&state, &mut tab, vec![]);
        assert_eq!(tab.status_message, Some(("Removing the interface...".into(), false)));
        state.push_event("now", "ERROR", "VIF.destroy", "Interface not removed: x".into());
        run(&state, &mut tab, vec![]);
        assert_eq!(tab.status_message, Some(("Interface not removed: x".into(), true)));
    }
}
