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
    /// The same power action on every VM of the multi-selection (asks first)
    BulkPower { vm_refs: Vec<String>, op: &'static str },
    OpenConsole { vm_ref: String },
    RebootHost { host_ref: String },
    ShutdownHost { host_ref: String },
    EnterMaintenance { host_ref: String },
    ExitMaintenance { host_ref: String },
    TakeSnapshot { vm_ref: String, name: String },
    RescanSr { sr_ref: String },
    NewVdi { sr_ref: String },
    MigrateVm { vm_ref: String, target_host_ref: String },
    /// A VM dropped on another host of its pool: ask before moving it
    ConfirmMoveVm { vm_ref: String, vm_name: String, target_host_ref: String },
    CopyVmToPool { vm_ref: String, target_pool_ref: String },
    /// Copy a VM from another connected pool into this one (export/import)
    CrossPoolCopy { source_slot: u64, vm_ref: String, vm_name: String },
    OpenHa,
    DisconnectPool,
    /// Proxmox guest tools (clone = open on the Clone section)
    PveGuestTools { vm_ref: String, clone: bool },
    /// Proxmox administration window on a node
    PveAdmin { node: String },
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

/// VMs selected together with Ctrl / Shift + click (one pool at a time).
#[derive(Clone, Debug, Default)]
pub struct VmMultiSelect {
    /// Connection slot of the selected VMs
    pub slot: u64,
    pub refs: Vec<String>,
    /// Last VM clicked, start of a Shift + click range
    anchor: Option<String>,
    /// VM rows in the order drawn last frame, for Shift + click ranges
    order: Vec<(u64, String)>,
    order_next: Vec<(u64, String)>,
}

impl VmMultiSelect {
    pub fn clear(&mut self) {
        self.refs.clear();
        self.anchor = None;
    }

    /// Selected VMs when more than one is selected in `slot`.
    pub fn many(&self, slot: u64) -> Option<&[String]> {
        (self.slot == slot && self.refs.len() > 1).then_some(self.refs.as_slice())
    }

    /// Apply a click on `vm_ref` of pool `slot`; `current` is the VM selected before.
    pub fn click(&mut self, slot: u64, vm_ref: &str, ctrl: bool, shift: bool, current: Option<&str>) {
        // the VM shown before belongs to the old pool: it cannot join a selection here
        let current = if self.slot != slot && (!self.refs.is_empty() || self.anchor.is_some()) {
            self.clear();
            None
        } else {
            current
        };
        self.slot = slot;
        if shift {
            let anchor = self.anchor.clone().or_else(|| current.map(str::to_string));
            let rows: Vec<&String> = self.order.iter().filter(|(s, _)| *s == slot).map(|(_, r)| r).collect();
            let pos = |r: &str| rows.iter().position(|x| x.as_str() == r);
            match anchor.as_deref().and_then(|a| pos(a).zip(pos(vm_ref))) {
                Some((a, b)) => {
                    let (lo, hi) = (a.min(b), a.max(b));
                    if !ctrl {
                        self.refs.clear();
                    }
                    for r in &rows[lo..=hi] {
                        if !self.refs.contains(r) {
                            self.refs.push((*r).clone());
                        }
                    }
                }
                None => self.refs = vec![vm_ref.to_string()],
            }
            // the anchor stays where the range started
            if self.anchor.is_none() {
                self.anchor = anchor;
            }
        } else if ctrl {
            if self.refs.is_empty() {
                if let Some(c) = current.filter(|c| *c != vm_ref) {
                    self.refs.push(c.to_string());
                }
            }
            match self.refs.iter().position(|r| r == vm_ref) {
                Some(i) => {
                    self.refs.remove(i);
                }
                None => self.refs.push(vm_ref.to_string()),
            }
            self.anchor = Some(vm_ref.to_string());
        } else {
            self.refs = vec![vm_ref.to_string()];
            self.anchor = Some(vm_ref.to_string());
        }
    }
}

/// What dropping a dragged VM on a tree item does.
#[derive(Clone, Debug, PartialEq)]
pub enum DropOutcome {
    /// Same pool, another host: move (live migration / home server)
    Move,
    /// Another pool: copy (export / import), after asking
    Copy,
    /// Not possible; the text explains why
    Unsupported(&'static str),
    /// Dropped where it already is
    Nothing,
}

const CROSS_COPY_NA: &str = "Copy between pools works only between XCP-ng / XenServer pools";

/// Dropping `d` on host `host_ref` of pool `slot` (`dst_pve`: that pool is Proxmox VE).
pub fn drop_on_host(d: &VmDragPayload, slot: u64, host_ref: &str, dst_pve: bool) -> DropOutcome {
    if d.source_slot != slot {
        cross_pool(d, dst_pve)
    } else if d.source_host_ref == host_ref {
        DropOutcome::Nothing
    } else {
        DropOutcome::Move
    }
}

/// Dropping `d` on the header of pool `slot`.
pub fn drop_on_pool(d: &VmDragPayload, slot: u64, dst_pve: bool) -> DropOutcome {
    if d.source_slot != slot {
        cross_pool(d, dst_pve)
    } else {
        DropOutcome::Nothing
    }
}

fn cross_pool(d: &VmDragPayload, dst_pve: bool) -> DropOutcome {
    if d.source_pve || dst_pve {
        DropOutcome::Unsupported(CROSS_COPY_NA)
    } else {
        DropOutcome::Copy
    }
}

/// Visual hint of a drop target.
fn drop_hint(o: &DropOutcome) -> Option<(&'static str, Color32, Color32)> {
    match o {
        DropOutcome::Move => Some(("drop to move here", Color32::from_rgb(0, 102, 204), Color32::from_rgb(235, 245, 255))),
        DropOutcome::Copy => Some(("drop to copy to this pool", Color32::from_rgb(16, 140, 60), Color32::from_rgb(235, 252, 240))),
        DropOutcome::Unsupported(_) => Some(("copy not supported", Color32::from_rgb(190, 40, 40), Color32::from_rgb(253, 236, 236))),
        DropOutcome::Nothing => None,
    }
}

/// Render every connected pool. Returns the action and the slot it targets.
pub fn render_tree_multi(
    ui: &mut Ui,
    pools: &[TreePool],
    selected: &mut SelectedItem,
    filter_text: &str,
    dragged_vm: &mut Option<VmDragPayload>,
    multi: &mut VmMultiSelect,
) -> (u64, TreeAction) {
    let mut result = (pools.first().map(|p| p.slot_id).unwrap_or(0), TreeAction::None);
    multi.order_next.clear();

    ui.horizontal(|ui| {
        ui.label(RichText::new("🗄 Infrastructure").strong().size(14.0).color(Color32::from_rgb(30, 40, 55)));
        if pools.len() > 1 {
            ui.label(RichText::new(format!("({} pools)", pools.len())).small().color(Color32::GRAY));
        }
        if dragged_vm.is_some() {
            ui.add_space(4.0);
            ui.label(RichText::new("🚚 moving VM…").small().color(Color32::from_rgb(0, 102, 204)));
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
            let action = render_pool(ui, pool.state, pool.slot_id, &mut local_sel, filter_text, dragged_vm, multi, pool.backups);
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
    multi.order = std::mem::take(&mut multi.order_next);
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
    render_tree_multi(ui, &[TreePool { slot_id: 0, state, active: true, backups: None }], selected, filter_text, dragged_vm, &mut VmMultiSelect::default()).1
}

fn render_pool(
    ui: &mut Ui,
    state: &ClusterState,
    slot_id: u64,
    selected: &mut SelectedItem,
    filter_text: &str,
    dragged_vm: &mut Option<VmDragPayload>,
    multi: &mut VmMultiSelect,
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
            let pool_drop = dragged_vm.as_ref().map(|d| drop_on_pool(d, slot_id, state.is_proxmox())).unwrap_or(DropOutcome::Nothing);
            let pool_hint = drop_hint(&pool_drop);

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

                    if let Some((hint, fg, _)) = pool_hint {
                        label = RichText::new(format!("🌐 {} [{}]", pool_name, hint)).strong().size(13.0).color(fg);
                    }

                    let btn = if is_sel {
                        egui::Button::new(label)
                            .fill(Color32::from_rgb(204, 232, 255))
                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(153, 204, 255)))
                            .rounding(Rounding::same(2.0))
                    } else if let Some((_, fg, bg)) = pool_hint {
                        egui::Button::new(label).fill(bg).stroke(Stroke::new(1.5_f32, fg)).rounding(Rounding::same(3.0))
                    } else {
                        egui::Button::new(label).frame(false)
                    };

                    let resp = ui.add(btn);

                    // POOL DROP ZONE: a VM from another pool is copied here (after asking).
                    // contains_pointer(): hovered() is false while another widget is dragged.
                    if let Some(drag) = dragged_vm.clone() {
                        if pool_drop != DropOutcome::Nothing && resp.contains_pointer() {
                            if let DropOutcome::Unsupported(why) = pool_drop {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
                                egui::show_tooltip_text(ui.ctx(), ui.layer_id(), egui::Id::new("drop_na_pool"), why);
                            } else {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
                                if ui.input(|i| i.pointer.any_released()) {
                                    action = TreeAction::CrossPoolCopy {
                                        source_slot: drag.source_slot,
                                        vm_ref: drag.vm_ref.clone(),
                                        vm_name: drag.vm_name.clone(),
                                    };
                                    *dragged_vm = None;
                                }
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
                        let host_drop = dragged_vm
                            .as_ref()
                            .map(|d| drop_on_host(d, slot_id, &host.opaque_ref, state.is_proxmox()))
                            .unwrap_or(DropOutcome::Nothing);
                        let host_hint = drop_hint(&host_drop);

                        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), host_id, true)
                            .show_header(ui, |ui| {
                                let is_sel = matches!(selected, SelectedItem::Host(r) if r == &host.opaque_ref);
                                let icon = if host.is_master { "🖥★" } else { "🖥" };
                                let master_tag = if host.is_master { " (Master)" } else { "" };

                                let mut label_text = format!("{} {}{}", icon, host_name, master_tag);
                                if let Some((hint, _, _)) = host_hint {
                                    label_text.push_str(&format!(" [{}]", hint));
                                }

                                let label = RichText::new(label_text)
                                    .strong()
                                    .size(12.5)
                                    .color(if let Some((_, fg, _)) = host_hint {
                                        fg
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
                                } else if let Some((_, fg, bg)) = host_hint {
                                    egui::Button::new(label).fill(bg).stroke(Stroke::new(1.5_f32, fg)).rounding(Rounding::same(3.0))
                                } else {
                                    egui::Button::new(label).frame(false)
                                };

                                let resp = ui.add(btn);

                                // HOST DROP ZONE: same pool = move (asks first), other pool = copy (asks first)
                                if let Some(drag) = dragged_vm.clone() {
                                    if host_drop != DropOutcome::Nothing && resp.contains_pointer() {
                                        let released = ui.input(|i| i.pointer.any_released());
                                        match host_drop {
                                            DropOutcome::Unsupported(why) => {
                                                ui.ctx().set_cursor_icon(egui::CursorIcon::NotAllowed);
                                                egui::show_tooltip_text(ui.ctx(), ui.layer_id(), egui::Id::new("drop_na_host"), why);
                                            }
                                            DropOutcome::Copy => {
                                                ui.ctx().set_cursor_icon(egui::CursorIcon::Copy);
                                                if released {
                                                    action = TreeAction::CrossPoolCopy {
                                                        source_slot: drag.source_slot,
                                                        vm_ref: drag.vm_ref.clone(),
                                                        vm_name: drag.vm_name.clone(),
                                                    };
                                                    *dragged_vm = None;
                                                }
                                            }
                                            DropOutcome::Move => {
                                                ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
                                                if released {
                                                    action = TreeAction::ConfirmMoveVm {
                                                        vm_ref: drag.vm_ref.clone(),
                                                        vm_name: drag.vm_name.clone(),
                                                        target_host_ref: host.opaque_ref.clone(),
                                                    };
                                                    *dragged_vm = None;
                                                }
                                            }
                                            DropOutcome::Nothing => {}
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
                                    if let Some(node) = crate::pve::map::parse_host_ref(&h_ref) {
                                        if ui.button("🧰 Updates, Services, Syslog...").clicked() {
                                            action = TreeAction::PveAdmin { node: node.to_string() };
                                            ui.close_menu();
                                        }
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
                                    render_vm_row(ui, state, slot_id, vm, &host.opaque_ref, selected, &filter, dragged_vm, multi, &mut action, backups);
                                }
                            });
                    }

                    // HALTED VMs NOT RESIDENT ON ANY HOST (shown under the pool, like XenCenter)
                    let host_refs: Vec<&str> = state.hosts.iter().map(|h| h.opaque_ref.as_str()).collect();
                    for vm in state.vms.iter().filter(|v| !v.is_template && !host_refs.contains(&v.host_ref.as_str())) {
                        render_vm_row(ui, state, slot_id, vm, "", selected, &filter, dragged_vm, multi, &mut action, backups);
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
    multi: &mut VmMultiSelect,
    action: &mut TreeAction,
    backups: Option<&crate::xo::XoState>,
) {
                                    let vm_match = filter.is_empty() || vm.name_label.to_lowercase().contains(filter);
                                    if !vm_match {
                                        return;
                                    }
                                    multi.order_next.push((slot_id, vm.opaque_ref.clone()));
                                    let bulk = multi.many(slot_id).map(|r| r.to_vec());
                                    let is_sel = match &bulk {
                                        Some(refs) => refs.contains(&vm.opaque_ref),
                                        None => matches!(selected, SelectedItem::Vm(r) if r == &vm.opaque_ref),
                                    };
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

                                        // click_and_drag: a plain Button senses clicks only, so drags never started
                                        let resp = ui.add(btn).interact(egui::Sense::click_and_drag());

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
                                        if resp.drag_started() && !vm.is_template {
                                            *dragged_vm = Some(VmDragPayload {
                                                vm_ref: vm.opaque_ref.clone(),
                                                source_host_ref: host_ref.to_string(),
                                                source_slot: slot_id,
                                                vm_name: vm.name_label.clone(),
                                                source_pve: state.is_proxmox(),
                                            });
                                        }

                                        // Right-click context menu on VM
                                        let v_ref = vm.opaque_ref.clone();
                                        let v_name = vm.name_label.clone();
                                        let pstate = vm.power_state.clone();
                                        let current_host_ref = host_ref.to_string();

                                        let bulk_here = bulk.clone().filter(|r| r.contains(&v_ref));
                                        resp.context_menu(|ui| {
                                            if let Some(refs) = &bulk_here {
                                                ui.label(RichText::new(format!("{} VMs selected", refs.len())).strong().color(Color32::from_rgb(0, 90, 180)));
                                                ui.separator();
                                                for (label, op) in BULK_OPS {
                                                    if ui.button(*label).clicked() {
                                                        *action = TreeAction::BulkPower { vm_refs: refs.clone(), op };
                                                        ui.close_menu();
                                                    }
                                                }
                                                return;
                                            }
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

                                            if state.is_proxmox() {
                                                if ui.button("📋 Clone...").clicked() {
                                                    *action = TreeAction::PveGuestTools { vm_ref: v_ref.clone(), clone: true };
                                                    ui.close_menu();
                                                }
                                                if ui.button("🧰 Guest Tools (options, disks, firewall)...").clicked() {
                                                    *action = TreeAction::PveGuestTools { vm_ref: v_ref.clone(), clone: false };
                                                    ui.close_menu();
                                                }
                                            } else if ui.button("📑 Copia / Clona nel Pool...").clicked() {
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
                                            if ui.button("📸 Take Snapshot...").clicked() {
                                                *action = TreeAction::TakeSnapshot {
                                                    vm_ref: v_ref.clone(),
                                                    name: format!("{}-snapshot", v_name),
                                                };
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            if ui.button(RichText::new("🗑 Delete VM...").color(Color32::from_rgb(200, 30, 30))).clicked() {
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
                                            let m = ui.input(|i| i.modifiers);
                                            let current = match &*selected {
                                                SelectedItem::Vm(r) => Some(r.clone()),
                                                _ => None,
                                            };
                                            multi.click(slot_id, &vm.opaque_ref, m.command || m.ctrl, m.shift, current.as_deref());
                                            *selected = SelectedItem::Vm(vm.opaque_ref.clone());
                                            *action = TreeAction::Select(selected.clone());
                                        }
                                    });
}

/// Power actions offered on a multi-selection (label, XAPI-style operation).
pub const BULK_OPS: &[(&str, &str)] = &[
    ("▶ Start", "start"),
    ("⏹ Shut Down", "shutdown"),
    ("🔄 Reboot", "reboot"),
    ("⚡ Force Shutdown", "force_shutdown"),
    ("⚡ Force Reboot", "force_reboot"),
];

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
                                        RichText::new("Drop on a host of the same pool to move it, on another pool or its hosts to copy it")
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
    } else if let Some(why) = &state.link_lost {
        (Color32::from_rgb(210, 50, 50), format!("Disconnected: {} does not answer ({}). Retrying automatically.", state.connection_address, why))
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

    fn payload(slot: u64, host: &str, pve: bool) -> VmDragPayload {
        VmDragPayload { vm_ref: "OpaqueRef:vm".into(), source_host_ref: host.into(), vm_name: "vm".into(), source_slot: slot, source_pve: pve }
    }

    #[test]
    fn test_multi_select_clicks() {
        let mut m = VmMultiSelect::default();
        m.order = ["a", "b", "c", "d"].iter().map(|r| (1, r.to_string())).collect();
        m.click(1, "b", false, false, None);
        assert_eq!(m.refs, vec!["b"]);
        assert!(m.many(1).is_none());
        // Ctrl adds and removes
        m.click(1, "d", true, false, Some("b"));
        assert_eq!(m.many(1).unwrap(), ["b", "d"]);
        m.click(1, "b", true, false, Some("d"));
        assert_eq!(m.refs, vec!["d"]);
        // Shift selects the range from the anchor (the last VM clicked: b)
        m.click(1, "a", false, true, Some("d"));
        assert_eq!(m.refs, vec!["a", "b"]);
        m.click(1, "d", false, true, Some("a"));
        assert_eq!(m.refs, vec!["b", "c", "d"]);
        // Ctrl on a VM selected alone first adds the VM shown in the details
        let mut n = VmMultiSelect::default();
        n.click(1, "c", true, false, Some("a"));
        assert_eq!(n.refs, vec!["a", "c"]);
        // another pool starts a new selection; a plain click resets it
        n.click(2, "x", true, false, Some("c"));
        assert_eq!((n.slot, n.refs.clone()), (2, vec!["x".to_string()]));
        n.click(2, "y", false, false, None);
        assert_eq!(n.refs, vec!["y"]);
    }

    #[test]
    fn test_drop_outcomes() {
        let d = payload(1, "OpaqueRef:h1", false);
        // same pool
        assert_eq!(drop_on_host(&d, 1, "OpaqueRef:h2", false), DropOutcome::Move);
        assert_eq!(drop_on_host(&d, 1, "OpaqueRef:h1", false), DropOutcome::Nothing);
        assert_eq!(drop_on_pool(&d, 1, false), DropOutcome::Nothing);
        // another XCP-ng pool: copy, on the pool or on any of its hosts
        assert_eq!(drop_on_host(&d, 2, "OpaqueRef:x", false), DropOutcome::Copy);
        assert_eq!(drop_on_host(&d, 2, "OpaqueRef:h1", false), DropOutcome::Copy);
        assert_eq!(drop_on_pool(&d, 2, false), DropOutcome::Copy);
        // Proxmox on either side: no cross-pool copy
        assert!(matches!(drop_on_pool(&d, 2, true), DropOutcome::Unsupported(_)));
        let p = payload(3, "pve:node:a", true);
        assert!(matches!(drop_on_host(&p, 2, "OpaqueRef:x", false), DropOutcome::Unsupported(_)));
        // Proxmox nodes of the same cluster: move
        assert_eq!(drop_on_host(&p, 3, "pve:node:b", true), DropOutcome::Move);
    }
}
