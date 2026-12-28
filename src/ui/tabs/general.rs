use crate::ui::theme::Bold as _;
use egui::{Color32, RichText, ScrollArea, Stroke, Ui};
use crate::model::{ClusterState, SelectedItem, VmPowerState};

#[derive(Debug, Clone, PartialEq)]
pub enum GeneralAction {
    None,
    OpenProperties { target: SelectedItem, category: &'static str },
    /// Add (`add`) or remove one tag of the object
    Tag { target: SelectedItem, tag: String, add: bool },
    /// Put the VM in the Remote tab / show it there
    AddToRemote { vm_ref: String },
    /// Pool / cluster: every VM of it into the Remote tab
    AddAllToRemote,
    OpenInRemote { remote_id: String },
    /// Guest tools / QEMU guest agent not there: install it
    InstallAgent { vm_ref: String },
    /// High Availability window of the pool / cluster
    OpenHa,
}

/// Why a running VM whose agent answers has no address.
fn no_address_reason(vm: &crate::model::VmRecord, proxmox: bool) -> Option<&'static str> {
    let crate::model::GuestAgent::Running(_) = &vm.agent else { return None };
    if vm.power_state != VmPowerState::Running || !matches!(vm.ip_address.as_str(), "" | "---") {
        return None;
    }
    Some(if crate::ui::dialogs::guest_agent::misses_enx(vm, proxmox) {
        "The agent runs but reports no address. This version does not know network cards named enX0, used by recent Linux systems: update it."
    } else {
        "The agent runs but reports no address: check the network inside the VM."
    })
}

pub fn render_general_tab(ui: &mut Ui, state: &ClusterState, selected: &SelectedItem, remotes: &[crate::config::RemoteConnection]) -> GeneralAction {
    let mut action = GeneralAction::None;

    ScrollArea::vertical().show(ui, |ui| {
        match selected {
            SelectedItem::None | SelectedItem::Pool(_) => {
                let pool_item = SelectedItem::Pool(state.pool.opaque_ref.clone());
                render_header_card_with_color(
                    ui,
                    "🌐",
                    &state.pool.name_label,
                    &state.pool.name_description,
                    "Connected Pool",
                    crate::ui::theme::rgb(0, 102, 204),
                    &pool_item,
                    &mut action,
                );

                render_section_title(ui, "Pool Properties & Configuration", None, &mut action);
                crate::ui::theme::card(ui, |ui| {
                    egui::Grid::new("pool_general_grid")
                        .num_columns(2)
                        .spacing([24.0, 8.0])
                        .striped(true)
                        .show(ui, |ui| {
                            prop_row(ui, "Pool UUID:", &state.pool.uuid);
                            tags_row(ui, &pool_item, &state.pool.tags, !state.is_proxmox(), &mut action);
                            let master_name = state.hosts.iter().find(|h| h.is_master).map(|h| h.name_label.as_str()).unwrap_or("Unknown");
                            prop_row(ui, "Master Host Coordinator:", master_name);
                            prop_row(ui, "Connected Hypervisor Hosts:", &format!("{} hosts", state.hosts.len()));
                            let guests: Vec<_> = state.vms.iter().filter(|v| !v.is_template).collect();
                            let running = guests.iter().filter(|v| v.power_state == VmPowerState::Running).count();
                            let containers = guests.iter().filter(|v| v.is_container()).count();
                            let total = if containers > 0 {
                                format!("{} total ({} running, {} containers)", guests.len(), running, containers)
                            } else {
                                format!("{} total ({} running)", guests.len(), running)
                            };
                            prop_row(ui, "Managed Virtual Machines:", &total);
                            let in_remote = guests.iter().filter(|v| remotes.iter().any(|r| r.vm_uuid == state.vm_key(v))).count();
                            ui.label(RichText::new("Remote:").bold().size(12.0).color(crate::ui::theme::rgb(50, 60, 75)));
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("{} of {} VMs in the Remote tab", in_remote, guests.len())).size(12.0).color(crate::ui::theme::rgb(20, 25, 35)));
                                ui.add_space(8.0);
                                let btn = ui
                                    .add_enabled(in_remote < guests.len(), egui::Button::new(RichText::new("🔗 Add all VMs to Remote").size(11.0)))
                                    .on_hover_text("Add every VM of this pool not yet in the Remote tab (RDP for Windows, SSH otherwise), under the pool name; VMs without an IP from the guest tools are skipped");
                                if btn.clicked() {
                                    action = GeneralAction::AddAllToRemote;
                                }
                            });
                            ui.end_row();
                            if !state.is_proxmox() {
                                let default_sr = state.srs.iter().find(|s| s.opaque_ref == state.pool.default_sr_ref).map(|s| s.name_label.as_str()).unwrap_or("Not set");
                                prop_row(ui, "Default Storage Repository:", default_sr);
                            }
                            let ha = if state.is_proxmox() {
                                let q = state.pve.ha_status.iter().find(|l| l.kind == "quorum").map(|l| l.status.clone());
                                let n = state.pve.ha.len();
                                match (n, q) {
                                    (0, _) => "No guest managed by the HA manager".to_string(),
                                    (n, Some(q)) => format!("{} guest(s) managed — quorum {}", n, q),
                                    (n, None) => format!("{} guest(s) managed", n),
                                }
                            } else if state.pool.ha_enabled {
                                let protected = state.vms.iter().filter(|v| v.ha_restart_priority == "restart").count();
                                format!(
                                    "Enabled — tolerates {} host failure(s), {} VM(s) protected{}",
                                    state.pool.ha_host_failures_to_tolerate,
                                    protected,
                                    if state.pool.ha_overcommitted { " — OVERCOMMITTED" } else { "" }
                                )
                            } else {
                                "Disabled".to_string()
                            };
                            if ha_row(ui, "High Availability (HA):", &ha) {
                                action = GeneralAction::OpenHa;
                            }
                            let total_ram_gb: f64 = state.hosts.iter().map(|h| h.memory_total_bytes).sum::<u64>() as f64 / (1024.0 * 1024.0 * 1024.0);
                            let free_ram_gb: f64 = state.hosts.iter().map(|h| h.memory_free_bytes).sum::<u64>() as f64 / (1024.0 * 1024.0 * 1024.0);
                            prop_row(ui, "Aggregate Physical Memory:", &format!("{:.1} GB Total ({:.1} GB Free)", total_ram_gb, free_ram_gb));
                        });
                });
            }
            SelectedItem::Host(host_ref) => {
                if let Some(host) = state.hosts.iter().find(|h| &h.opaque_ref == host_ref) {
                    let badge = if host.is_master { "Pool Master" } else { "Member Host" };
                    let host_item = SelectedItem::Host(host.opaque_ref.clone());
                    render_header_card_with_color(
                        ui,
                        "🖥",
                        &host.name_label,
                        &host.name_description,
                        badge,
                        crate::ui::theme::rgb(0, 102, 204),
                        &host_item,
                        &mut action,
                    );

                    render_section_title(ui, "Hypervisor & Hardware Specifications", None, &mut action);
                    crate::ui::theme::card(ui, |ui| {
                        egui::Grid::new("host_general_grid")
                            .num_columns(2)
                            .spacing([24.0, 8.0])
                            .striped(true)
                            .show(ui, |ui| {
                                prop_row(ui, "Host UUID:", &host.uuid);
                                tags_row(ui, &host_item, &host.tags, !state.is_proxmox(), &mut action);
                                prop_row(ui, "IP Address / Management:", &host.address);
                                prop_row(ui, "Software Version:", &host.version);
                                prop_row(ui, "CPU Model & Topology:", &format!("{} ({} logical cores)", host.cpu_model, host.cpu_count));
                                let total_gb = host.memory_total_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                                let free_gb = host.memory_free_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                                prop_row(ui, "Physical Memory (RAM):", &format!("{:.1} GB Total ({:.1} GB Free)", total_gb, free_gb));
                                prop_row(ui, "Host Status:", if host.enabled { "Enabled / Online" } else { "Maintenance Mode" });
                                prop_row(ui, "Virtualization Acceleration:", "Intel VT-x / AMD-V Active, Nested Virtualization Enabled");
                            });
                    });
                }
            }
            SelectedItem::Vm(vm_ref) => {
                if let Some(vm) = state.vms.iter().find(|v| &v.opaque_ref == vm_ref) {
                    let (badge, badge_color) = match vm.power_state {
                        VmPowerState::Running => ("Running", crate::ui::theme::rgb(20, 160, 60)),
                        VmPowerState::Halted => ("Halted", crate::ui::theme::rgb(210, 45, 45)),
                        VmPowerState::Suspended => ("Suspended", crate::ui::theme::rgb(215, 155, 10)),
                        VmPowerState::Paused => ("Paused", crate::ui::theme::rgb(80, 130, 210)),
                    };
                    let (badge, badge_color) = match state.power_pending(vm_ref) {
                        Some(op) => (op.verb(), crate::ui::theme::rgb(215, 155, 10)),
                        None => (badge, badge_color),
                    };
                    let vm_item = SelectedItem::Vm(vm.opaque_ref.clone());
                    render_header_card_with_color(
                        ui,
                        if vm.is_container() { "📦" } else { "💻" },
                        &vm.name_label,
                        &vm.name_description,
                        badge,
                        badge_color,
                        &vm_item,
                        &mut action,
                    );

                    render_section_title(ui, "General Properties", None, &mut action);
                    crate::ui::theme::card(ui, |ui| {
                        egui::Grid::new("vm_general_grid")
                            .num_columns(2)
                            .spacing([24.0, 8.0])
                            .striped(true)
                            .show(ui, |ui| {
                                prop_row(ui, "VM UUID:", &vm.uuid);
                                tags_row(ui, &vm_item, &vm.tags, true, &mut action);
                                let host_name = state.hosts.iter().find(|h| h.opaque_ref == vm.host_ref).map(|h| h.name_label.as_str()).unwrap_or("unknown host");
                                prop_row(ui, "Assigned Home Server:", host_name);
                                prop_row(ui, "Operating System:", &vm.os_name);
                                prop_row(ui, "IP Address:", &vm.ip_address);
                                if let Some(why) = no_address_reason(vm, state.is_proxmox()) {
                                    ui.label("");
                                    ui.add(egui::Label::new(RichText::new(why).size(11.5).color(crate::ui::theme::rgb(190, 110, 0))).wrap());
                                    ui.end_row();
                                }

                                if !vm.is_container() && !vm.is_template {
                                    use crate::model::GuestAgent as A;
                                    let name = if state.is_proxmox() { "QEMU guest agent" } else { "Guest tools" };
                                    let (green, amber, gray) = (crate::ui::theme::rgb(20, 140, 60), crate::ui::theme::rgb(190, 110, 0), crate::ui::theme::rgb(110, 120, 135));
                                    use crate::ui::dialogs::guest_agent::{just_started, problem, Problem};
                                    let problem = problem(vm, state.is_proxmox());
                                    let (text, color) = match (&problem, &vm.agent) {
                                        (Some(Problem::Absent(t) | Problem::Outdated(t)), _) => (t.clone(), amber),
                                        (None, A::Running(v)) if v.is_empty() => (format!("{} running", name), green),
                                        (None, A::Running(v)) => (format!("{} running (version {})", name, v), green),
                                        _ if vm.power_state != VmPowerState::Running => ("Known when the VM is running".to_string(), gray),
                                        (None, A::Missing) if just_started(vm) => ("VM just started: waiting for the agent".to_string(), gray),
                                        _ => ("Not checked yet".to_string(), gray),
                                    };
                                    ui.label(RichText::new("Guest Agent:").bold().size(12.0).color(crate::ui::theme::rgb(50, 60, 75)));
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(text).size(12.0).color(color));
                                        if matches!(problem, Some(Problem::Outdated(_))) {
                                            ui.add_space(8.0);
                                            if ui.button(RichText::new("Update...").size(11.0)).on_hover_text("Update it with the login this VM has in the Remote tab").clicked() {
                                                action = GeneralAction::InstallAgent { vm_ref: vm.opaque_ref.clone() };
                                            }
                                        }
                                        if matches!(problem, Some(Problem::Absent(_))) {
                                            ui.add_space(8.0);
                                            if ui.button(RichText::new("Install...").size(11.0)).on_hover_text("Install it with the login this VM has in the Remote tab").clicked() {
                                                action = GeneralAction::InstallAgent { vm_ref: vm.opaque_ref.clone() };
                                            }
                                        }
                                    });
                                    ui.end_row();
                                }

                                // Remote tab: where this VM is, or a button to add it
                                if !vm.is_template {
                                    ui.label(RichText::new("Remote:").bold().size(12.0).color(crate::ui::theme::rgb(50, 60, 75)));
                                    ui.horizontal(|ui| {
                                        match remotes.iter().find(|r| r.vm_uuid == state.vm_key(vm)) {
                                            Some(r) => {
                                                ui.label(RichText::new(format!("{}  ({})", r.path_label(), r.protocol.label())).size(12.0).color(crate::ui::theme::rgb(20, 25, 35)));
                                                ui.add_space(8.0);
                                                if ui.button(RichText::new("🖧 Open in Remote").size(11.0)).clicked() {
                                                    action = GeneralAction::OpenInRemote { remote_id: r.id.clone() };
                                                }
                                            }
                                            None => {
                                                let btn = ui.button(RichText::new("🔗 Add to Remote").size(11.0)).on_hover_text(
                                                    "Add this VM to the Remote tab (RDP for Windows, SSH otherwise), in the folder you choose",
                                                );
                                                if btn.clicked() {
                                                    action = GeneralAction::AddToRemote { vm_ref: vm.opaque_ref.clone() };
                                                }
                                            }
                                        }
                                    });
                                    ui.end_row();
                                }

                                // vCPU row with inline edit button
                                ui.label(RichText::new("vCPU Count:").bold().size(12.0).color(crate::ui::theme::rgb(50, 60, 75)));
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(format!("{} vCPUs", vm.vcpus)).bold().size(12.0).color(crate::ui::theme::rgb(20, 25, 35)));
                                    ui.add_space(8.0);
                                    let edit_btn = egui::Button::new(RichText::new("✏ Modify vCPUs...").size(11.0).color(crate::ui::theme::rgb(0, 102, 204)))
                                        .fill(crate::ui::theme::rgb(240, 245, 255))
                                        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 210, 245)))
                                        .rounding(crate::ui::theme::radius(2.0));
                                    if ui.add(edit_btn).clicked() {
                                        action = GeneralAction::OpenProperties { target: vm_item.clone(), category: "CPU" };
                                    }
                                });
                                ui.end_row();

                                let ram_gb = vm.memory_actual_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                                prop_row(ui, "Assigned Memory:", &format!("{:.1} GB ({:.0} MB)", ram_gb, ram_gb * 1024.0));
                                let disk_gb = vm.disk_size_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                                prop_row(ui, "Virtual Disk Size:", &format!("{:.1} GB", disk_gb));
                                prop_row(ui, "Guest Uptime:", &format!("{}h {}m", vm.uptime_seconds / 3600, (vm.uptime_seconds % 3600) / 60));
                                if !state.is_proxmox() && !vm.is_template {
                                    let ha = if !state.pool.ha_enabled {
                                        format!("{} (pool HA disabled)", crate::ui::dialogs::ha::priority_label(&vm.ha_restart_priority))
                                    } else {
                                        format!("{} — start order {}, delay {} s", crate::ui::dialogs::ha::priority_label(&vm.ha_restart_priority), vm.ha_order, vm.ha_start_delay)
                                    };
                                    if ha_row(ui, "High Availability (HA):", &ha) {
                                        action = GeneralAction::OpenHa;
                                    }
                                }
                                if let Some((kind, vmid)) = crate::pve::map::parse_vm_ref(&vm.opaque_ref) {
                                    let ha = state
                                        .pve
                                        .ha_for(kind, vmid)
                                        .map(|h| format!("{}{}", h.state, if h.group.is_empty() { String::new() } else { format!(" (group {})", h.group) }))
                                        .unwrap_or_else(|| "not managed".into());
                                    if ha_row(ui, "High Availability (HA):", &ha) {
                                        action = GeneralAction::OpenHa;
                                    }
                                    let last = state
                                        .pve
                                        .last_backup_of(vmid)
                                        .map(|r| format!("{} — {}", crate::pve::map::fmt_unix(r.starttime), if r.running { "running".into() } else { r.status.clone() }))
                                        .unwrap_or_else(|| "no recent backup task".into());
                                    prop_row(ui, "Last backup:", &last);
                                }
                            });
                    });

                }
            }
            SelectedItem::Sr(sr_ref) => {
                if let Some(sr) = state.srs.iter().find(|s| &s.opaque_ref == sr_ref) {
                    let sr_item = SelectedItem::Sr(sr.opaque_ref.clone());
                    render_header_card_with_color(
                        ui,
                        "💾",
                        &sr.name_label,
                        &sr.name_description,
                        &sr.sr_type,
                        crate::ui::theme::rgb(0, 102, 204),
                        &sr_item,
                        &mut action,
                    );

                    render_section_title(ui, "Storage Repository Details", None, &mut action);
                    crate::ui::theme::card(ui, |ui| {
                        egui::Grid::new("sr_general_grid")
                            .num_columns(2)
                            .spacing([24.0, 8.0])
                            .striped(true)
                            .show(ui, |ui| {
                                prop_row(ui, "Repository UUID:", &sr.uuid);
                                tags_row(ui, &sr_item, &sr.tags, !state.is_proxmox(), &mut action);
                                prop_row(ui, "Storage Type:", &sr.sr_type);
                                let used_gb = sr.physical_utilisation_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                                let total_gb = sr.physical_size_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                                prop_row(ui, "Capacity Utilization:", &format!("{:.1} GB used of {:.1} GB ({:.1}%)", used_gb, total_gb, (used_gb / total_gb.max(1.0)) * 100.0));
                                prop_row(ui, "Shared Pool Storage:", if sr.shared { "Yes (Multi-host accessible)" } else { "No (Local to host)" });
                            });
                    });
                }
            }
            SelectedItem::Network(net_ref) => {
                if let Some(net) = state.networks.iter().find(|n| &n.opaque_ref == net_ref) {
                    let net_item = SelectedItem::Network(net.opaque_ref.clone());
                    render_header_card_with_color(
                        ui,
                        "🌐",
                        &net.name_label,
                        &net.name_description,
                        &format!("Bridge: {}", net.bridge),
                        crate::ui::theme::rgb(0, 102, 204),
                        &net_item,
                        &mut action,
                    );

                    render_section_title(ui, "Network Configuration", None, &mut action);
                    crate::ui::theme::card(ui, |ui| {
                        egui::Grid::new("net_general_grid")
                            .num_columns(2)
                            .spacing([24.0, 8.0])
                            .striped(true)
                            .show(ui, |ui| {
                                prop_row(ui, "Network UUID:", &net.uuid);
                                tags_row(ui, &net_item, &net.tags, !state.is_proxmox(), &mut action);
                                prop_row(ui, "Bridge Interface:", &net.bridge);
                                prop_row(ui, "MTU Frame Size:", &format!("{} bytes", net.mtu));
                            });
                    });
                }
            }
        }
    });

    action
}

fn render_header_card_with_color(
    ui: &mut Ui,
    icon: &str,
    title: &str,
    desc: &str,
    badge_text: &str,
    badge_color: Color32,
    selected: &SelectedItem,
    action: &mut GeneralAction,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(icon).size(26.0));
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).bold().size(18.0).color(crate::ui::theme::rgb(20, 30, 45)));
                ui.add_space(8.0);
                crate::ui::theme::badge(ui, badge_text, badge_color);
            });
            if !desc.is_empty() {
                ui.label(RichText::new(desc).size(12.0).color(crate::ui::theme::rgb(90, 100, 115)));
            }
        });

        // Top-right Properties button (as in XCP-ng Center and picture-5.png)
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let prop_btn = egui::Button::new(
                RichText::new("⚙ Properties...").bold().color(crate::ui::theme::rgb(20, 30, 45)),
            )
            .fill(crate::ui::theme::rgb(238, 243, 250))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(175, 195, 220)))
            .rounding(crate::ui::theme::radius(3.0));

            if ui.add_sized([115.0, 26.0], prop_btn).on_hover_text("Open properties dialog to modify CPU, memory, name, description and settings").clicked() {
                *action = GeneralAction::OpenProperties { target: selected.clone(), category: "General" };
            }
        });
    });
    ui.add_space(8.0);
}

fn render_section_title(
    ui: &mut Ui,
    title: &str,
    action_btn: Option<(&str, &SelectedItem, &'static str)>,
    action: &mut GeneralAction,
) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(4.0, 16.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 1.0, crate::ui::theme::rgb(0, 120, 215));
        ui.add_space(4.0);
        ui.label(RichText::new(title).bold().size(13.5).color(crate::ui::theme::rgb(30, 45, 65)));

        if let Some((btn_label, item, cat)) = action_btn {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button(btn_label).clicked() {
                    *action = GeneralAction::OpenProperties { target: item.clone(), category: cat };
                }
            });
        }
    });
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
}

fn prop_row(ui: &mut Ui, label: &str, val: &str) {
    ui.label(RichText::new(label).bold().size(12.0).color(crate::ui::theme::rgb(50, 60, 75)));
    ui.label(RichText::new(val).size(12.0).color(crate::ui::theme::rgb(20, 25, 35)));
    ui.end_row();
}

/// Property row with a "Configure HA..." button; true when it is clicked.
fn ha_row(ui: &mut Ui, label: &str, val: &str) -> bool {
    ui.label(RichText::new(label).bold().size(12.0).color(crate::ui::theme::rgb(50, 60, 75)));
    let clicked = ui
        .horizontal(|ui| {
            ui.label(RichText::new(val).size(12.0).color(crate::ui::theme::rgb(20, 25, 35)));
            ui.add(egui::Button::new(RichText::new("🛡 Configure HA...").size(11.0))).clicked()
        })
        .inner;
    ui.end_row();
    clicked
}

/// "Tags:" grid row: one chip per tag (✖ removes it) and a field to add one.
/// Not `editable` (Proxmox objects other than guests): the tags, or "—".
fn tags_row(ui: &mut Ui, item: &SelectedItem, tags: &[String], editable: bool, action: &mut GeneralAction) {
    ui.label(RichText::new("Tags:").bold().size(12.0).color(crate::ui::theme::rgb(50, 60, 75)));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if tags.is_empty() && !editable {
            ui.label(RichText::new("—").size(12.0).color(crate::ui::theme::map(Color32::GRAY)));
        }
        for t in tags {
            ui.label(
                RichText::new(format!(" 🏷 {} ", t))
                    .size(11.5)
                    .color(crate::ui::theme::rgb(0, 80, 160))
                    .background_color(crate::ui::theme::rgb(225, 238, 252)),
            );
            if editable && crate::ui::close_x(ui, true).on_hover_text(format!("Remove tag '{}'", t)).clicked() {
                *action = GeneralAction::Tag { target: item.clone(), tag: t.clone(), add: false };
            }
            ui.add_space(4.0);
        }
        if editable {
            // text being typed, kept per object between frames
            let id = egui::Id::new(("general_tag_input", format!("{:?}", item)));
            let mut text: String = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
            let resp = ui.add(egui::TextEdit::singleline(&mut text).hint_text("new tag").desired_width(110.0));
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let add = ui.add_enabled(!text.trim().is_empty(), egui::Button::new("➕").small()).on_hover_text("Add tag").clicked();
            if (enter || add) && !text.trim().is_empty() {
                let tag = text.trim().to_string();
                if !tags.contains(&tag) {
                    *action = GeneralAction::Tag { target: item.clone(), tag, add: true };
                }
                text.clear();
            }
            ui.data_mut(|d| d.insert_temp(id, text));
        }
    });
    ui.end_row();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::GuestAgent;

    #[test]
    fn reason_for_a_missing_address() {
        let mut vm = ClusterState::mock_cluster().vms.into_iter().find(|v| v.power_state == VmPowerState::Running).unwrap();
        vm.os_name = "Ubuntu 24.04".into();
        vm.agent = GuestAgent::Running("7.20.2-1".into());
        assert_eq!(no_address_reason(&vm, false), None, "it has an address");
        vm.ip_address = String::new();
        assert!(no_address_reason(&vm, false).unwrap().contains("enX0"));
        vm.agent = GuestAgent::Running("7.31.0".into());
        assert!(!no_address_reason(&vm, false).unwrap().contains("enX0"));
        vm.agent = GuestAgent::Missing;
        assert_eq!(no_address_reason(&vm, false), None);
    }
}
