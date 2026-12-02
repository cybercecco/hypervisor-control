use crate::model::{ClusterState, SelectedItem, VmDragPayload, VmPowerState};
use egui::{Color32, Margin, RichText, Rounding, ScrollArea, Stroke, Ui};

#[derive(Clone, Debug, PartialEq)]
pub enum TreeAction {
    None,
    Select(SelectedItem),
    AddServer,
    NewVm,
    NewSr,
    OpenProperties(SelectedItem),
    ConfirmRemovePool { opaque_ref: String, name: String },
    ConfirmRemoveHost { opaque_ref: String, name: String },
    ConfirmDeleteVm { opaque_ref: String, name: String },
    ConfirmForgetSr { opaque_ref: String, name: String },
    VmPower { vm_ref: String, op: &'static str },
    OpenConsole { vm_ref: String },
    RebootHost { host_ref: String },
    ShutdownHost { host_ref: String },
    EnterMaintenance { host_ref: String },
    ExitMaintenance { host_ref: String },
    TakeSnapshot { vm_ref: String, name: String },
    RescanSr { sr_ref: String },
    NewVdi { sr_ref: String },
    MigrateVm { vm_ref: String, target_host_ref: String },
    CopyVmToPool { vm_ref: String, target_pool_ref: String },
    /// Copy a VM from another connected pool into this one (export/import)
    CrossPoolCopy { source_slot: u64, vm_ref: String, vm_name: String },
    OpenHa,
    DisconnectPool,
}

/// One connected pool as shown in the tree.
pub struct TreePool<'a> {
    pub slot_id: u64,
    pub state: &'a ClusterState,
    /// The pool whose objects the detail tabs currently show
    pub active: bool,
    /// Backup status from Xen Orchestra, when connected
    pub backups: Option<&'a crate::xo::XoState>,
}

/// Render every connected pool. Returns the action and the slot it targets.
pub fn render_tree_multi(
    ui: &mut Ui,
    pools: &[TreePool],
    selected: &mut SelectedItem,
    filter_text: &str,
    dragged_vm: &mut Option<VmDragPayload>,
) -> (u64, TreeAction) {
    let mut result = (pools.first().map(|p| p.slot_id).unwrap_or(0), TreeAction::None);

    ui.horizontal(|ui| {
        ui.label(RichText::new("🗄 Infrastructure").strong().size(14.0).color(Color32::from_rgb(30, 40, 55)));
        if pools.len() > 1 {
            ui.label(RichText::new(format!("({} pools)", pools.len())).small().color(Color32::GRAY));
        }
        if dragged_vm.is_some() {
            ui.add_space(4.0);
            ui.label(RichText::new("🚚 DND Attivo").small().color(Color32::from_rgb(0, 102, 204)));
        }
    });
    ui.add_space(2.0);
    ui.separator();
    ui.add_space(4.0);

    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if pools.iter().all(|p| p.state.is_placeholder()) {
            ui.add_space(12.0);
            ui.label(RichText::new("🔴 Disconnected").strong().color(Color32::from_rgb(210, 40, 40)));
        }
        for pool in pools.iter().filter(|p| !p.state.is_placeholder()) {
            // Selection highlight only applies to the active pool (refs are per pool)
            let mut local_sel = if pool.active { selected.clone() } else { SelectedItem::None };
            let action = render_pool(ui, pool.state, pool.slot_id, &mut local_sel, filter_text, dragged_vm, pool.backups);
            if action != TreeAction::None {
                if let TreeAction::Select(sel) = &action {
                    *selected = sel.clone();
                }
                result = (pool.slot_id, action);
            }
            ui.add_space(8.0);
        }
    });

    // Reset drag state if mouse released outside any drop target
    if ui.input(|i| i.pointer.any_released()) && dragged_vm.is_some() {
        *dragged_vm = None;
    }
    render_drag_preview(ui, dragged_vm);
    result
}

/// Single-pool rendering (kept for callers and tests that only have one pool).
#[allow(dead_code)]
pub fn render_tree(
    ui: &mut Ui,
    state: &ClusterState,
    selected: &mut SelectedItem,
    filter_text: &str,
    dragged_vm: &mut Option<VmDragPayload>,
) -> TreeAction {
    render_tree_multi(ui, &[TreePool { slot_id: 0, state, active: true, backups: None }], selected, filter_text, dragged_vm).1
}

fn render_pool(
    ui: &mut Ui,
    state: &ClusterState,
    slot_id: u64,
    selected: &mut SelectedItem,
    filter_text: &str,
    dragged_vm: &mut Option<VmDragPayload>,
    backups: Option<&crate::xo::XoState>,
) -> TreeAction {
    let mut action = TreeAction::None;
    {
        let filter = filter_text.to_lowercase();

        // 1. POOL LEVEL (Also a Drop Zone for copying/cloning VMs)
        let pool_name = if state.connected || state.is_demo {
            state.pool.name_label.clone()
        } else if state.connection_address.contains(&state.pool.name_label) {
            state.connection_address.clone()
        } else {
            format!("{} ({})", state.pool.name_label, state.connection_address)
        };
        let pool_name = &pool_name;
        let pool_match = filter.is_empty() || pool_name.to_lowercase().contains(&filter);

        let pool_id = egui::Id::new(("pool", slot_id));
        let pool_open = true;

        if pool_match || filter.is_empty() {
            let is_drag_active = dragged_vm.is_some();
            let is_cross_drag = matches!(dragged_vm, Some(d) if d.source_slot != slot_id);

            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), pool_id, pool_open)
                .show_header(ui, |ui| {
                    let is_sel = matches!(selected, SelectedItem::Pool(r) if r == &state.pool.opaque_ref);

                    // Connection status of this pool
                    let (dot, tip) = pool_status(state);
                    let (dot_rect, dot_resp) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot_rect.center(), 4.5, dot);
                    ui.painter().circle_stroke(dot_rect.center(), 4.5, Stroke::new(1.0_f32, Color32::from_rgba_premultiplied(0, 0, 0, 50)));
                    dot_resp.on_hover_text(tip);

                    let mut label = RichText::new(format!("🌐 {}", pool_name))
                        .strong()
                        .size(13.0)
                        .color(if is_sel { Color32::from_rgb(0, 102, 204) } else { Color32::from_rgb(25, 30, 40) });

                    if is_drag_active {
                        let hint = if is_cross_drag { "Rilascia per Copiare da altro pool" } else { "Rilascia per Copiare" };
                        label = RichText::new(format!("🌐 {} [{}]", pool_name, hint))
                            .strong()
                            .size(13.0)
                            .color(Color32::from_rgb(16, 140, 60));
                    }

                    let btn = if is_sel {
                        egui::Button::new(label)
                            .fill(Color32::from_rgb(204, 232, 255))
                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(153, 204, 255)))
                            .rounding(Rounding::same(2.0))
                    } else if is_drag_active {
                        egui::Button::new(label)
                            .fill(Color32::from_rgb(235, 252, 240))
                            .stroke(Stroke::new(1.5_f32, Color32::from_rgb(46, 204, 113)))
                            .rounding(Rounding::same(3.0))
                    } else {
                        egui::Button::new(label).frame(false)
                    };

                    let resp = ui.add(btn);

                    // POOL DROP ZONE: Dropping a dragged VM on the Pool executes COPY / CLONE
                    if let Some(drag) = dragged_vm {
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
                            if ui.input(|i| i.pointer.any_released()) {
                                action = if drag.source_slot != slot_id {
                                    TreeAction::CrossPoolCopy {
                                        source_slot: drag.source_slot,
                                        vm_ref: drag.vm_ref.clone(),
                                        vm_name: drag.vm_name.clone(),
                                    }
                                } else {
                                    TreeAction::CopyVmToPool {
                                        vm_ref: drag.vm_ref.clone(),
                                        target_pool_ref: state.pool.opaque_ref.clone(),
                                    }
                                };
                                *dragged_vm = None;
                            }
                        }
                    }

                    // Right-click context menu on Pool
                    let p_ref = state.pool.opaque_ref.clone();
                    let p_name = state.pool.name_label.clone();
                    resp.context_menu(|ui| {
                        ui.label(RichText::new(format!("Pool: {}", p_name)).strong().color(Color32::from_rgb(0, 90, 180)));
                        ui.separator();
                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new("💻 New VM...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            action = TreeAction::NewVm;
                            ui.close_menu();
                        }
                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new("💾 New Storage...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            action = TreeAction::NewSr;
                            ui.close_menu();
                        }
                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new("➕ Add Server to Pool...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            action = TreeAction::AddServer;
                            ui.close_menu();
                        }
                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new("🛡 High Availability...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            action = TreeAction::OpenHa;
                            ui.close_menu();
                        }
                        if !state.is_demo && ui.button("🔌 Disconnect this pool").clicked() {
                            action = TreeAction::DisconnectPool;
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new(RichText::new("🗑 Remove / Forget Pool...").color(Color32::from_rgb(200, 30, 30)))).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            action = TreeAction::ConfirmRemovePool {
                                opaque_ref: p_ref.clone(),
                                name: p_name.clone(),
                            };
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new("⚙ Properties...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                            action = TreeAction::OpenProperties(SelectedItem::Pool(p_ref.clone()));
                            ui.close_menu();
                        }
                    });

                    if resp.clicked() && !resp.dragged() {
                        *selected = SelectedItem::Pool(state.pool.opaque_ref.clone());
                        action = TreeAction::Select(selected.clone());
                    }
                })
                .body(|ui| {
                    // HOSTS (Servers) - Also Drop Zones for Live Migration (Spostamento)
                    for host in &state.hosts {
                        let host_name = &host.name_label;
                        let host_id = egui::Id::new(("host", slot_id, &host.opaque_ref));
                        let is_other_host_from_drag = match dragged_vm {
                            Some(ref d) => d.source_slot != slot_id || d.source_host_ref != host.opaque_ref,
                            None => false,
                        };
                        let host_cross_drag = matches!(dragged_vm, Some(d) if d.source_slot != slot_id);

                        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), host_id, true)
                            .show_header(ui, |ui| {
                                let is_sel = matches!(selected, SelectedItem::Host(r) if r == &host.opaque_ref);
                                let icon = if host.is_master { "🖥★" } else { "🖥" };
                                let master_tag = if host.is_master { " (Master)" } else { "" };

                                let mut label_text = format!("{} {}{}", icon, host_name, master_tag);
                                if host_cross_drag {
                                    label_text.push_str(" [Rilascia per Copiare]");
                                } else if is_other_host_from_drag {
                                    label_text.push_str(" [Rilascia per Spostare]");
                                }

                                let label = RichText::new(label_text)
                                    .strong()
                                    .size(12.5)
                                    .color(if is_other_host_from_drag {
                                        Color32::from_rgb(0, 102, 204)
                                    } else if is_sel {
                                        Color32::from_rgb(0, 102, 204)
                                    } else {
                                        Color32::from_rgb(30, 40, 50)
                                    });

                                let btn = if is_sel {
                                    egui::Button::new(label)
                                        .fill(Color32::from_rgb(204, 232, 255))
                                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(153, 204, 255)))
                                        .rounding(Rounding::same(2.0))
                                } else if is_other_host_from_drag {
                                    egui::Button::new(label)
                                        .fill(Color32::from_rgb(235, 245, 255))
                                        .stroke(Stroke::new(1.5_f32, Color32::from_rgb(0, 120, 215)))
                                        .rounding(Rounding::same(3.0))
                                } else {
                                    egui::Button::new(label).frame(false)
                                };

                                let resp = ui.add(btn);

                                // HOST DROP ZONE: Dropping on another host executes LIVE MIGRATION (Spostamento)
                                if let Some(drag) = dragged_vm {
                                    if drag.source_slot != slot_id && resp.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
                                        if ui.input(|i| i.pointer.any_released()) {
                                            action = TreeAction::CrossPoolCopy {
                                                source_slot: drag.source_slot,
                                                vm_ref: drag.vm_ref.clone(),
                                                vm_name: drag.vm_name.clone(),
                                            };
                                            *dragged_vm = None;
                                        }
                                    } else if drag.source_host_ref != host.opaque_ref && resp.hovered() {
                                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                        if ui.input(|i| i.pointer.any_released()) {
                                            action = TreeAction::MigrateVm {
                                                vm_ref: drag.vm_ref.clone(),
                                                target_host_ref: host.opaque_ref.clone(),
                                            };
                                            *dragged_vm = None;
                                        }
                                    }
                                }

                                // Right-click context menu on Host (Server)
                                let h_ref = host.opaque_ref.clone();
                                let h_name = host.name_label.clone();
                                resp.context_menu(|ui| {
                                    ui.label(RichText::new(format!("Server: {}", h_name)).strong().color(Color32::from_rgb(0, 90, 180)));
                                    ui.separator();
                                    if ui.add_enabled(!state.is_proxmox(), egui::Button::new("💻 New VM...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                        action = TreeAction::NewVm;
                                        ui.close_menu();
                                    }
                                    if ui.add_enabled(!state.is_proxmox(), egui::Button::new("💾 New Storage...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                        action = TreeAction::NewSr;
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.button("🔄 Reboot Host").clicked() {
                                        action = TreeAction::RebootHost { host_ref: h_ref.clone() };
                                        ui.close_menu();
                                    }
                                    if ui.button("⏹ Shut Down Host").clicked() {
                                        action = TreeAction::ShutdownHost { host_ref: h_ref.clone() };
                                        ui.close_menu();
                                    }
                                    if host.enabled {
                                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new("⏸ Enter Maintenance Mode")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                            action = TreeAction::EnterMaintenance { host_ref: h_ref.clone() };
                                            ui.close_menu();
                                        }
                                    } else if ui.add_enabled(!state.is_proxmox(), egui::Button::new("▶ Exit Maintenance Mode")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                        action = TreeAction::ExitMaintenance { host_ref: h_ref.clone() };
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.add_enabled(!state.is_proxmox(), egui::Button::new(RichText::new("❌ Remove Server...").color(Color32::from_rgb(200, 30, 30)))).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                        action = TreeAction::ConfirmRemoveHost {
                                            opaque_ref: h_ref.clone(),
                                            name: h_name.clone(),
                                        };
                                        ui.close_menu();
                                    }
                                    ui.separator();
                                    if ui.add_enabled(!state.is_proxmox(), egui::Button::new("⚙ Properties...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                        action = TreeAction::OpenProperties(SelectedItem::Host(h_ref.clone()));
                                        ui.close_menu();
                                    }
                                });

                                if resp.clicked() && !resp.dragged() {
                                    *selected = SelectedItem::Host(host.opaque_ref.clone());
                                    action = TreeAction::Select(selected.clone());
                                }
                            })
                            .body(|ui| {
                                // VMs ON THIS HOST
                                for vm in state.vms.iter().filter(|v| v.host_ref == host.opaque_ref && !v.is_template) {
                                    render_vm_row(ui, state, slot_id, vm, &host.opaque_ref, selected, &filter, dragged_vm, &mut action, backups);
                                }
                            });
                    }

                    // HALTED VMs NOT RESIDENT ON ANY HOST (shown under the pool, like XenCenter)
                    let host_refs: Vec<&str> = state.hosts.iter().map(|h| h.opaque_ref.as_str()).collect();
                    for vm in state.vms.iter().filter(|v| !v.is_template && !host_refs.contains(&v.host_ref.as_str())) {
                        render_vm_row(ui, state, slot_id, vm, "", selected, &filter, dragged_vm, &mut action, backups);
                    }

                    ui.add_space(6.0);

                    // STORAGE REPOSITORIES FOLDER
                    let sr_folder_id = egui::Id::new(("sr_folder", slot_id));
                    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), sr_folder_id, false)
                        .show_header(ui, |ui| {
                            ui.label(RichText::new("📁 Storage Repositories").strong().size(12.5).color(Color32::from_rgb(40, 50, 65)));
                        })
                        .body(|ui| {
                            for sr in &state.srs {
                                let sr_match = filter.is_empty() || sr.name_label.to_lowercase().contains(&filter);
                                if !sr_match {
                                    continue;
                                }
                                let is_sel = matches!(selected, SelectedItem::Sr(r) if r == &sr.opaque_ref);
                                let util_pct = if sr.physical_size_bytes > 0 {
                                    (sr.physical_utilisation_bytes as f64 / sr.physical_size_bytes as f64) * 100.0
                                } else {
                                    0.0
                                };
                                ui.horizontal(|ui| {
                                    ui.add_space(6.0);
                                    let label = RichText::new(format!("💾 {} ({:.0}%)", sr.name_label, util_pct))
                                        .size(12.0)
                                        .color(if is_sel { Color32::from_rgb(0, 90, 190) } else { Color32::from_rgb(45, 55, 70) });

                                    let resp = if is_sel {
                                        let btn = egui::Button::new(label)
                                            .fill(Color32::from_rgb(204, 232, 255))
                                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(153, 204, 255)))
                                            .rounding(Rounding::same(2.0));
                                        ui.add(btn)
                                    } else {
                                        ui.selectable_label(false, label)
                                    };

                                    // Right-click context menu on SR
                                    let s_ref = sr.opaque_ref.clone();
                                    let s_name = sr.name_label.clone();
                                    resp.context_menu(|ui| {
                                        ui.label(RichText::new(format!("SR: {}", s_name)).strong().color(Color32::from_rgb(0, 90, 180)));
                                        ui.separator();
                                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new("🔄 Rescan Storage Repository")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                            action = TreeAction::RescanSr { sr_ref: s_ref.clone() };
                                            ui.close_menu();
                                        }
                                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new("💾 New Virtual Disk (VDI)...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                            action = TreeAction::NewVdi { sr_ref: s_ref.clone() };
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new(RichText::new("❌ Forget / Detach Storage...").color(Color32::from_rgb(200, 30, 30)))).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                            action = TreeAction::ConfirmForgetSr {
                                                opaque_ref: s_ref.clone(),
                                                name: s_name.clone(),
                                            };
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new("⚙ Properties...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                            action = TreeAction::OpenProperties(SelectedItem::Sr(s_ref.clone()));
                                            ui.close_menu();
                                        }
                                    });

                                    if resp.clicked() {
                                        *selected = SelectedItem::Sr(sr.opaque_ref.clone());
                                        action = TreeAction::Select(selected.clone());
                                    }
                                });
                            }
                        });

                    ui.add_space(6.0);

                    // NETWORKS FOLDER
                    let net_folder_id = egui::Id::new(("net_folder", slot_id));
                    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), net_folder_id, false)
                        .show_header(ui, |ui| {
                            ui.label(RichText::new("📁 Networks").strong().size(12.5).color(Color32::from_rgb(40, 50, 65)));
                        })
                        .body(|ui| {
                            for net in &state.networks {
                                let net_match = filter.is_empty() || net.name_label.to_lowercase().contains(&filter);
                                if !net_match {
                                    continue;
                                }
                                let is_sel = matches!(selected, SelectedItem::Network(r) if r == &net.opaque_ref);
                                ui.horizontal(|ui| {
                                    ui.add_space(6.0);
                                    let label = RichText::new(format!("🔌 {}", net.name_label))
                                        .size(12.0)
                                        .color(if is_sel { Color32::from_rgb(0, 90, 190) } else { Color32::from_rgb(45, 55, 70) });

                                    let resp = if is_sel {
                                        let btn = egui::Button::new(label)
                                            .fill(Color32::from_rgb(204, 232, 255))
                                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(153, 204, 255)))
                                            .rounding(Rounding::same(2.0));
                                        ui.add(btn)
                                    } else {
                                        ui.selectable_label(false, label)
                                    };

                                    // Right-click context menu on Network
                                    let n_name = net.name_label.clone();
                                    resp.context_menu(|ui| {
                                        ui.label(RichText::new(format!("Network: {}", n_name)).strong().color(Color32::from_rgb(0, 90, 180)));
                                        ui.separator();
                                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new("🔌 Add Interface...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new("⚙ Properties...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                            action = TreeAction::OpenProperties(SelectedItem::Network(net.opaque_ref.clone()));
                                            ui.close_menu();
                                        }
                                    });

                                    if resp.clicked() {
                                        *selected = SelectedItem::Network(net.opaque_ref.clone());
                                        action = TreeAction::Select(selected.clone());
                                    }
                                });
                            }
                        });
                });
        }
    }

    action
}

/// One VM line (status badge, drag source, context menu).
#[allow(clippy::too_many_arguments)]
fn render_vm_row(
    ui: &mut Ui,
    state: &ClusterState,
    slot_id: u64,
    vm: &crate::model::VmRecord,
    host_ref: &str,
    selected: &mut SelectedItem,
    filter: &str,
    dragged_vm: &mut Option<VmDragPayload>,
    action: &mut TreeAction,
    backups: Option<&crate::xo::XoState>,
) {
                                    let vm_match = filter.is_empty() || vm.name_label.to_lowercase().contains(filter);
                                    if !vm_match {
                                        return;
                                    }
                                    let is_sel = matches!(selected, SelectedItem::Vm(r) if r == &vm.opaque_ref);
                                    let is_being_dragged = matches!(dragged_vm, Some(d) if d.vm_ref == vm.opaque_ref && d.source_slot == slot_id);

                                    // Resolve Status Badge ("Bollino")
                                    // - Verde: se ok (Running)
                                    // - Giallo: se in snapshot o migrazione (o suspended/paused)
                                    // - Rosso: se spenta (Halted)
                                    let badge = state.vm_badge_status(vm);

                                    ui.horizontal(|ui| {
                                        ui.add_space(4.0);

                                        // 1. Crisp vector circle status badge ("bollino")
                                        let (dot_rect, dot_resp) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                                        ui.painter().circle_filled(dot_rect.center(), 4.5, badge.color());
                                        ui.painter().circle_stroke(
                                            dot_rect.center(),
                                            4.5,
                                            Stroke::new(1.0_f32, Color32::from_rgba_premultiplied(0, 0, 0, 50)),
                                        );
                                        dot_resp.on_hover_text(badge.label_it());

                                        ui.add_space(2.0);

                                        // 2. VM Label with PC icon
                                        let label = RichText::new(format!("{} {}", if vm.is_container() { "📦" } else { "💻" }, vm.name_label))
                                            .size(12.0)
                                            .color(if is_sel {
                                                Color32::from_rgb(0, 90, 190)
                                            } else if is_being_dragged {
                                                Color32::from_rgb(200, 120, 0)
                                            } else {
                                                Color32::from_rgb(35, 40, 50)
                                            });

                                        let btn = if is_sel {
                                            egui::Button::new(label)
                                                .fill(Color32::from_rgb(204, 232, 255))
                                                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(153, 204, 255)))
                                                .rounding(Rounding::same(2.0))
                                        } else if is_being_dragged {
                                            egui::Button::new(label)
                                                .fill(Color32::from_rgb(255, 245, 220))
                                                .stroke(Stroke::new(1.5_f32, Color32::from_rgb(243, 156, 18)))
                                                .rounding(Rounding::same(3.0))
                                        } else {
                                            egui::Button::new(label).frame(false)
                                        };

                                        let resp = ui.add(btn);

                                        // Backup status from Xen Orchestra
                                        if let Some(xo) = backups.filter(|x| x.connected) {
                                            match xo.last_run(&vm.uuid) {
                                                Some(r) => {
                                                    ui.label(RichText::new("🛡").size(11.0).color(crate::ui::tabs::backups::state_color(&r.state))).on_hover_text(format!(
                                                        "Backup {} — {} ({}){}",
                                                        r.state.label(),
                                                        crate::ui::tabs::backups::fmt_ms(r.start_ms),
                                                        r.job_name,
                                                        if r.message.is_empty() { String::new() } else { format!("\n{}", r.message) }
                                                    ));
                                                }
                                                None => {
                                                    ui.label(RichText::new("🛡").size(11.0).color(Color32::from_gray(190)))
                                                        .on_hover_text("No backup in the last 14 days");
                                                }
                                            }
                                        } else if let Some((_, vmid)) = crate::pve::map::parse_vm_ref(&vm.opaque_ref).filter(|_| !vm.is_template) {
                                            // Proxmox: last vzdump task of the guest
                                            let (col, tip) = match state.pve.last_backup_of(vmid) {
                                                Some(r) if r.running => (Color32::from_rgb(0, 110, 200), format!("Backup running since {}", crate::pve::map::fmt_unix(r.starttime))),
                                                Some(r) if r.status == "OK" => (Color32::from_rgb(30, 150, 60), format!("Backup OK — {}", crate::pve::map::fmt_unix(r.starttime))),
                                                Some(r) => (Color32::from_rgb(200, 40, 40), format!("Backup failed — {}\n{}", crate::pve::map::fmt_unix(r.starttime), r.status)),
                                                None => (Color32::from_gray(190), "No backup task in the recent cluster log".to_string()),
                                            };
                                            ui.label(RichText::new("🛡").size(11.0).color(col)).on_hover_text(tip);
                                        }

                                        // DRAG START: user clicks and drags the VM
                                        if resp.drag_started() {
                                            *dragged_vm = Some(VmDragPayload {
                                                vm_ref: vm.opaque_ref.clone(),
                                                source_host_ref: host_ref.to_string(),
                                                source_slot: slot_id,
                                                vm_name: vm.name_label.clone(),
                                            });
                                        }

                                        // Right-click context menu on VM
                                        let v_ref = vm.opaque_ref.clone();
                                        let v_name = vm.name_label.clone();
                                        let pstate = vm.power_state.clone();
                                        let current_host_ref = host_ref.to_string();

                                        resp.context_menu(|ui| {
                                            ui.label(RichText::new(format!("VM: {}", v_name)).strong().color(Color32::from_rgb(0, 90, 180)));
                                            ui.label(RichText::new(badge.label_it()).small().color(badge.color()));
                                            ui.separator();

                                            // Direct Drag & Drop equivalents in context menu
                                            let other_hosts: Vec<_> = state.hosts.iter().filter(|h| h.opaque_ref != current_host_ref).collect();
                                            if !other_hosts.is_empty() {
                                                ui.menu_button("🚚 Sposta su altro Host (Live Migration)...", |ui| {
                                                    for target_h in other_hosts {
                                                        if ui.button(format!("➡ Sposta su {}", target_h.name_label)).clicked() {
                                                            *action = TreeAction::MigrateVm {
                                                                vm_ref: v_ref.clone(),
                                                                target_host_ref: target_h.opaque_ref.clone(),
                                                            };
                                                            ui.close_menu();
                                                        }
                                                    }
                                                });
                                            }

                                            if ui.add_enabled(!state.is_proxmox(), egui::Button::new("📑 Copia / Clona nel Pool...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                                *action = TreeAction::CopyVmToPool {
                                                    vm_ref: v_ref.clone(),
                                                    target_pool_ref: state.pool.opaque_ref.clone(),
                                                };
                                                ui.close_menu();
                                            }

                                            ui.separator();

                                            if pstate != VmPowerState::Running
                                                && ui.button("▶ Start").clicked() {
                                                    *action = TreeAction::VmPower { vm_ref: v_ref.clone(), op: "start" };
                                                    ui.close_menu();
                                                }
                                            if pstate == VmPowerState::Running {
                                                if ui.button("⏹ Shut Down (Clean)").clicked() {
                                                    *action = TreeAction::VmPower { vm_ref: v_ref.clone(), op: "shutdown" };
                                                    ui.close_menu();
                                                }
                                                if ui.button("⚡ Force Shut Down").clicked() {
                                                    *action = TreeAction::VmPower { vm_ref: v_ref.clone(), op: "force_shutdown" };
                                                    ui.close_menu();
                                                }
                                                if ui.button("🔄 Reboot").clicked() {
                                                    *action = TreeAction::VmPower { vm_ref: v_ref.clone(), op: "reboot" };
                                                    ui.close_menu();
                                                }
                                                if ui.button("⏸ Suspend").clicked() {
                                                    *action = TreeAction::VmPower { vm_ref: v_ref.clone(), op: "suspend" };
                                                    ui.close_menu();
                                                }
                                            }
                                            if pstate == VmPowerState::Suspended
                                                && ui.button("▶ Resume").clicked() {
                                                    *action = TreeAction::VmPower { vm_ref: v_ref.clone(), op: "resume" };
                                                    ui.close_menu();
                                                }
                                            ui.separator();
                                            if ui.button("🖥 Open Console").clicked() {
                                                *action = TreeAction::OpenConsole { vm_ref: v_ref.clone() };
                                                ui.close_menu();
                                            }
                                            if ui.add_enabled(!state.is_proxmox(), egui::Button::new("📸 Take Snapshot...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                                *action = TreeAction::TakeSnapshot {
                                                    vm_ref: v_ref.clone(),
                                                    name: format!("{}-snapshot", v_name),
                                                };
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            if ui.add_enabled(!state.is_proxmox(), egui::Button::new(RichText::new("🗑 Delete VM...").color(Color32::from_rgb(200, 30, 30)))).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                                *action = TreeAction::ConfirmDeleteVm {
                                                    opaque_ref: v_ref.clone(),
                                                    name: v_name.clone(),
                                                };
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            if ui.add_enabled(!state.is_proxmox(), egui::Button::new("⚙ Properties...")).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                                *action = TreeAction::OpenProperties(SelectedItem::Vm(v_ref.clone()));
                                                ui.close_menu();
                                            }
                                        });

                                        if resp.clicked() && !resp.dragged() {
                                            *selected = SelectedItem::Vm(vm.opaque_ref.clone());
                                            *action = TreeAction::Select(selected.clone());
                                        }
                                    });
}

fn render_drag_preview(ui: &mut Ui, dragged_vm: &Option<VmDragPayload>) {
    // FLOATING DRAG PREVIEW CARD: Follows cursor during drag & drop operation
    if let Some(payload) = dragged_vm {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        if let Some(pos) = ui.ctx().pointer_latest_pos() {
            egui::Area::new(egui::Id::new("floating_vm_drag_preview"))
                .fixed_pos(pos + egui::vec2(16.0, 16.0))
                .order(egui::Order::Tooltip)
                .interactable(false)
                .show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style())
                        .fill(Color32::from_rgb(245, 250, 255))
                        .stroke(Stroke::new(1.5_f32, Color32::from_rgb(0, 120, 215)))
                        .rounding(Rounding::same(6.0))
                        .inner_margin(Margin::symmetric(10.0, 6.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("🚚").size(16.0));
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(&payload.vm_name).strong().color(Color32::from_rgb(0, 90, 180)));
                                    ui.label(
                                        RichText::new("Rilascia su un Host (Sposta) o su un Pool (Copia, anche tra pool)")
                                            .size(11.0)
                                            .color(Color32::from_rgb(80, 90, 100)),
                                    );
                                });
                            });
                        });
                });
        }
    }

}

/// Colour and tooltip of a pool's connection indicator.
pub fn pool_status(state: &ClusterState) -> (Color32, String) {
    if state.is_demo {
        (Color32::from_rgb(120, 140, 170), "Demo data (not a real pool)".to_string())
    } else if state.connected {
        let redirected = if state.is_slave_redirected { " — redirected to the pool master" } else { "" };
        (Color32::from_rgb(46, 170, 90), format!("Connected: {}{}", state.connection_address, redirected))
    } else if state.connection_address.starts_with("Connecting") {
        (Color32::from_rgb(230, 160, 20), state.connection_address.clone())
    } else {
        (Color32::from_rgb(210, 50, 50), format!("Not connected: {}", state.connection_address))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pool_status_colours() {
        let mut s = ClusterState::empty("10.0.0.1:443");
        assert_eq!(pool_status(&s).0, Color32::from_rgb(230, 160, 20));
        s.connected = true;
        s.connection_address = "10.0.0.1:443".into();
        assert_eq!(pool_status(&s).0, Color32::from_rgb(46, 170, 90));
        s.connected = false;
        s.connection_address = "Connection failed".into();
        assert_eq!(pool_status(&s).0, Color32::from_rgb(210, 50, 50));
        assert!(pool_status(&ClusterState::mock_cluster()).1.contains("Demo"));
    }
}
