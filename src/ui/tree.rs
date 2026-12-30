use crate::ui::theme::Bold as _;
use crate::model::{ClusterState, SelectedItem, VmDragPayload, VmPowerState};
use egui::{Color32, Margin, RichText, ScrollArea, Stroke, Ui};

#[derive(Clone, Debug, PartialEq)]
pub enum TreeAction {
    None,
    Select(SelectedItem),
    AddServer,
    NewVm,
    /// New VM wizard with this template already chosen
    NewVmFromTemplate { template_ref: String },
    ConfirmToTemplate { vm_ref: String, name: String },
    ConfirmDeleteTemplate { vm_ref: String, name: String },
    NewSr,
    OpenProperties(SelectedItem),
    ConfirmRemovePool { opaque_ref: String, name: String },
    ConfirmRemoveHost { opaque_ref: String, name: String },
    ConfirmDeleteVm { opaque_ref: String, name: String },
    ConfirmForgetSr { opaque_ref: String },
    VmPower { vm_ref: String, op: &'static str },
    /// The same power action on every VM of the multi-selection (asks first)
    BulkPower { vm_refs: Vec<String>, op: &'static str },
    OpenConsole { vm_ref: String },
    RebootHost { host_ref: String },
    ShutdownHost { host_ref: String },
    /// Restart xapi on an XCP-ng host; the VMs keep running
    RestartToolstack { host_ref: String },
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

/// Id of the search field above the tree (Ctrl+F focuses it).
pub const SEARCH_FIELD_ID: &str = "tree_search_field";

/// True when `q` (already lower case, trimmed) is in the name, description or one of the tags.
pub fn matches_query(q: &str, name: &str, description: &str, tags: &[String]) -> bool {
    q.is_empty()
        || name.to_lowercase().contains(q)
        || description.to_lowercase().contains(q)
        || tags.iter().any(|t| t.to_lowercase().contains(q))
}

/// True when `q` can be (part of) an IP address: only digits, hex letters and separators, with at
/// least one separator. A plain "10" stays a name search: it would match nearly every address.
pub fn looks_like_ip(q: &str) -> bool {
    q.contains(['.', ':']) && q.chars().any(|c| c.is_ascii_hexdigit()) && q.chars().all(|c| c.is_ascii_hexdigit() || matches!(c, '.' | ':'))
}

/// `q` (lower case, trimmed) is in address `ip`, starting at the start of a group:
/// "10.0.0" finds 10.0.0.5 but not 110.0.0.5. A "/24" suffix of the address is ignored.
pub fn ip_matches(q: &str, ip: &str) -> bool {
    let ip = ip.split('/').next().unwrap_or("").trim().to_lowercase();
    looks_like_ip(q)
        && ip.parse::<std::net::IpAddr>().is_ok()
        && ip.match_indices(q).any(|(i, _)| i == 0 || q.starts_with(['.', ':']) || matches!(ip.as_bytes()[i - 1], b'.' | b':'))
}

/// First address of `vm` (guest tools / agent, or one of its NICs) matching `q`.
fn vm_ip_match(state: &ClusterState, vm: &crate::model::VmRecord, q: &str) -> Option<String> {
    if !looks_like_ip(q) {
        return None;
    }
    // Proxmox NICs list several addresses: "192.0.2.5, fe80::1"
    std::iter::once(vm.ip_address.as_str())
        .chain(vm.ip_addresses.iter().map(|s| s.as_str()))
        .chain(state.vifs.iter().filter(|f| f.vm_ref == vm.opaque_ref).flat_map(|f| f.ip_address.split(',')))
        .map(|ip| ip.trim())
        .find(|ip| ip_matches(q, ip))
        .map(|ip| ip.split('/').next().unwrap_or(ip).to_string())
}

/// Objects of one pool that stay visible while searching: the matches and their ancestors.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PoolMatches {
    /// The pool itself matches
    pub pool: bool,
    /// Hosts shown: matching ones and the hosts of matching VMs
    pub hosts: std::collections::HashSet<String>,
    pub vms: std::collections::HashSet<String>,
    pub srs: std::collections::HashSet<String>,
    pub networks: std::collections::HashSet<String>,
    /// VMs found by address: VM ref -> the matching IP, shown next to the name
    pub vm_ips: std::collections::HashMap<String, String>,
}

impl PoolMatches {
    /// Something of this pool is shown (the pool header at least).
    pub fn any(&self) -> bool {
        self.pool || !self.hosts.is_empty() || !self.vms.is_empty() || !self.srs.is_empty() || !self.networks.is_empty()
    }
}

/// Search `query` (any case) in a pool shown as `pool_name`. Templates are not in the tree, so they never match.
pub fn search_pool(state: &ClusterState, pool_name: &str, query: &str) -> PoolMatches {
    let q = query.trim().to_lowercase();
    let mut m = PoolMatches {
        pool: matches_query(&q, pool_name, &state.pool.name_description, &state.pool.tags),
        ..Default::default()
    };
    for h in &state.hosts {
        if matches_query(&q, &h.name_label, &h.name_description, &h.tags) || ip_matches(&q, &h.address) {
            m.hosts.insert(h.opaque_ref.clone());
        }
    }
    // VMs and custom templates (built-in templates are not in the tree)
    for v in state.vms.iter().filter(|v| !v.is_default_template) {
        let ip = vm_ip_match(state, v, &q);
        if ip.is_some() || matches_query(&q, &v.name_label, &v.name_description, &v.tags) {
            if let Some(ip) = ip {
                m.vm_ips.insert(v.opaque_ref.clone(), ip);
            }
            m.vms.insert(v.opaque_ref.clone());
            // ancestor: the host it runs on (VMs on no host hang from the pool)
            if state.hosts.iter().any(|h| h.opaque_ref == v.host_ref) {
                m.hosts.insert(v.host_ref.clone());
            }
        }
    }
    for s in &state.srs {
        if matches_query(&q, &s.name_label, &s.name_description, &s.tags) {
            m.srs.insert(s.opaque_ref.clone());
        }
    }
    for n in &state.networks {
        if matches_query(&q, &n.name_label, &n.name_description, &n.tags) {
            m.networks.insert(n.opaque_ref.clone());
        }
    }
    m
}

/// Collapsing state of a tree node: while searching a separate, always-open state,
/// so clearing the search gives back the tree as the user left it.
fn node_state(ui: &Ui, id: egui::Id, default_open: bool, searching: bool) -> egui::collapsing_header::CollapsingState {
    if searching {
        let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id.with("search"), true);
        st.set_open(true);
        st
    } else {
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, default_open)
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
        DropOutcome::Move => Some(("drop to move here", crate::ui::theme::rgb(0, 102, 204), crate::ui::theme::rgb(235, 245, 255))),
        DropOutcome::Copy => Some(("drop to copy to this pool", crate::ui::theme::rgb(16, 140, 60), crate::ui::theme::rgb(235, 252, 240))),
        DropOutcome::Unsupported(_) => Some(("copy not supported", crate::ui::theme::rgb(190, 40, 40), crate::ui::theme::rgb(253, 236, 236))),
        DropOutcome::Nothing => None,
    }
}

/// Render every connected pool. Returns the action and the slot it targets.
pub fn render_tree_multi(
    ui: &mut Ui,
    pools: &[TreePool],
    selected: &mut SelectedItem,
    filter_text: &mut String,
    dragged_vm: &mut Option<VmDragPayload>,
    multi: &mut VmMultiSelect,
) -> (u64, TreeAction) {
    let mut result = (pools.first().map(|p| p.slot_id).unwrap_or(0), TreeAction::None);
    multi.order_next.clear();

    // SEARCH: name, IP, description and tags of VMs, hosts, storage, networks and pools
    // Fixed row: the field takes the width the panel already has and never widens it.
    let row_w = ui.available_width();
    ui.allocate_ui_with_layout(egui::vec2(row_w, 22.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.set_max_width(row_w);
        ui.spacing_mut().item_spacing.x = 4.0;
        let clear = crate::ui::close_x(ui, !filter_text.is_empty())
            .on_hover_text("Clear the search");
        if clear.clicked() {
            filter_text.clear();
        }
        let field_w = (ui.available_width() - 2.0).max(40.0);
        let resp = ui.add_sized(
            [field_w, 20.0],
            egui::TextEdit::singleline(filter_text)
                .id(egui::Id::new(SEARCH_FIELD_ID))
                .hint_text("🔍 Search name, IP, description, tag…")
                .desired_width(field_w),
        );
        if resp.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            filter_text.clear();
        }
    });
    ui.add_space(4.0);
    let filter_text: &str = filter_text.as_str();
    let searching = !filter_text.trim().is_empty();

    ui.horizontal(|ui| {
        if pools.len() > 1 {
            ui.label(RichText::new(format!("({} pools)", pools.len())).small().color(crate::ui::theme::map(Color32::GRAY)));
        }
        if dragged_vm.is_some() {
            ui.add_space(4.0);
            ui.label(RichText::new("🚚 moving VM…").small().color(crate::ui::theme::rgb(0, 102, 204)));
        }
    });
    ui.add_space(2.0);
    ui.separator();
    ui.add_space(4.0);

    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        // Nothing connected: an empty tree with the logo
        if pools.iter().all(|p| p.state.is_offline()) {
            let area = ui.available_rect_before_wrap();
            let size = (area.width() * 0.5).clamp(64.0, 130.0);
            crate::branding::mark_with_halo(ui, area.center() - egui::vec2(0.0, 14.0), size);
            ui.painter().text(
                area.center() + egui::vec2(0.0, size / 2.0 + 10.0),
                egui::Align2::CENTER_CENTER,
                "No pool connected",
                egui::FontId::proportional(13.0),
                crate::ui::theme::rgb(110, 120, 135),
            );
            return;
        }
        let mut shown = 0;
        for pool in pools.iter().filter(|p| !p.state.is_placeholder()) {
            // Selection highlight only applies to the active pool (refs are per pool)
            let mut local_sel = if pool.active { selected.clone() } else { SelectedItem::None };
            let matches = searching.then(|| search_pool(pool.state, &pool_display_name(pool.state), filter_text));
            if matches.as_ref().is_some_and(|m| !m.any()) {
                continue;
            }
            shown += 1;
            let action = render_pool(ui, pool.state, pool.slot_id, &mut local_sel, matches.as_ref(), dragged_vm, multi, pool.backups);
            if action != TreeAction::None {
                if let TreeAction::Select(sel) = &action {
                    *selected = sel.clone();
                }
                result = (pool.slot_id, action);
            }
            ui.add_space(8.0);
        }
        if searching && shown == 0 && pools.iter().any(|p| !p.state.is_placeholder()) {
            ui.add_space(8.0);
            ui.label(RichText::new(format!("No object matches \"{}\"", filter_text.trim())).italics().color(crate::ui::theme::map(Color32::GRAY)));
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
    let mut filter = filter_text.to_string();
    render_tree_multi(ui, &[TreePool { slot_id: 0, state, active: true, backups: None }], selected, &mut filter, dragged_vm, &mut VmMultiSelect::default()).1
}

fn render_pool(
    ui: &mut Ui,
    state: &ClusterState,
    slot_id: u64,
    selected: &mut SelectedItem,
    matches: Option<&PoolMatches>,
    dragged_vm: &mut Option<VmDragPayload>,
    multi: &mut VmMultiSelect,
    backups: Option<&crate::xo::XoState>,
) -> TreeAction {
    let mut action = TreeAction::None;
    // Each level is well inside the one above (egui's default is 18)
    ui.spacing_mut().indent = 24.0;
    {
        let searching = matches.is_some();
        let host_shown = |r: &str| matches.is_none_or(|m| m.hosts.contains(r));
        let vm_shown = |r: &str| matches.is_none_or(|m| m.vms.contains(r));
        let sr_shown = |r: &str| matches.is_none_or(|m| m.srs.contains(r));
        let net_shown = |r: &str| matches.is_none_or(|m| m.networks.contains(r));

        // 1. POOL LEVEL (Also a Drop Zone for copying/cloning VMs)
        let pool_name = pool_display_name(state);
        let pool_name = &pool_name;

        let pool_id = egui::Id::new(("pool", slot_id));
        let pool_open = true;

        {
            let pool_drop = dragged_vm.as_ref().map(|d| drop_on_pool(d, slot_id, state.is_proxmox())).unwrap_or(DropOutcome::Nothing);
            let pool_hint = drop_hint(&pool_drop);

            node_state(ui, pool_id, pool_open, searching)
                .show_header(ui, |ui| {
                    let is_sel = matches!(selected, SelectedItem::Pool(r) if r == &state.pool.opaque_ref);

                    // Connection status of this pool
                    let (dot, tip) = pool_status(state);
                    let (dot_rect, dot_resp) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle_filled(dot_rect.center(), 4.5, dot);
                    ui.painter().circle_stroke(dot_rect.center(), 4.5, Stroke::new(1.0_f32, Color32::from_rgba_premultiplied(0, 0, 0, 50)));
                    dot_resp.on_hover_text(tip);

                    let mut label = RichText::new(format!("🌐 {}", pool_name))
                        .bold()
                        .size(13.0)
                        .color(if is_sel { crate::ui::theme::active_text(0, 102, 204) } else { crate::ui::theme::rgb(25, 30, 40) });

                    if let Some((hint, fg, _)) = pool_hint {
                        label = RichText::new(format!("🌐 {} [{}]", pool_name, hint)).bold().size(13.0).color(fg);
                    }

                    let btn = if is_sel {
                        egui::Button::new(label)
                            .fill(crate::ui::theme::active_fill())
                            .stroke(crate::ui::theme::active_stroke())
                            .rounding(crate::ui::theme::radius(2.0))
                    } else if let Some((_, fg, bg)) = pool_hint {
                        egui::Button::new(label).fill(bg).stroke(Stroke::new(1.5_f32, fg)).rounding(crate::ui::theme::radius(3.0))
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
                        ui.label(RichText::new(format!("Pool: {}", p_name)).bold().color(crate::ui::theme::rgb(0, 90, 180)));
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
                        if ui.button("🛡 High Availability...").clicked() {
                            action = TreeAction::OpenHa;
                            ui.close_menu();
                        }
                        if !state.is_demo && ui.button("🔌 Disconnect this pool").clicked() {
                            action = TreeAction::DisconnectPool;
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new(RichText::new("🗑 Remove / Forget Pool...").color(crate::ui::theme::rgb(200, 30, 30)))).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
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
                    for host in state.hosts.iter().filter(|h| host_shown(&h.opaque_ref)) {
                        let host_name = &host.name_label;
                        let host_id = egui::Id::new(("host", slot_id, &host.opaque_ref));
                        let host_drop = dragged_vm
                            .as_ref()
                            .map(|d| drop_on_host(d, slot_id, &host.opaque_ref, state.is_proxmox()))
                            .unwrap_or(DropOutcome::Nothing);
                        let host_hint = drop_hint(&host_drop);

                        node_state(ui, host_id, true, searching)
                            .show_header(ui, |ui| {
                                let is_sel = matches!(selected, SelectedItem::Host(r) if r == &host.opaque_ref);
                                // A server icon and a blue name on a plate: not to be taken for a VM
                                let master_tag = if host.is_master { "  ★ Master" } else { "" };

                                let mut label_text = format!("🗄 {}{}", host_name, master_tag);
                                if let Some((hint, _, _)) = host_hint {
                                    label_text.push_str(&format!(" [{}]", hint));
                                }

                                let label = RichText::new(label_text)
                                    .bold()
                                    .size(12.5)
                                    .color(if let Some((_, fg, _)) = host_hint {
                                        fg
                                    } else if is_sel {
                                        crate::ui::theme::active_text(0, 102, 204)
                                    } else {
                                        crate::ui::theme::rgb(0, 80, 165)
                                    });

                                let btn = if is_sel {
                                    egui::Button::new(label)
                                        .fill(crate::ui::theme::active_fill())
                                        .stroke(crate::ui::theme::active_stroke())
                                        .rounding(crate::ui::theme::radius(2.0))
                                } else if let Some((_, fg, bg)) = host_hint {
                                    egui::Button::new(label).fill(bg).stroke(Stroke::new(1.5_f32, fg)).rounding(crate::ui::theme::radius(3.0))
                                } else {
                                    egui::Button::new(label)
                                        .fill(crate::ui::theme::rgb(232, 235, 240))
                                        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(200, 206, 216)))
                                        .rounding(crate::ui::theme::radius(3.0))
                                };

                                let (dot, status) = host_status(state, host);
                                status_dot(ui, dot).on_hover_text(status);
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
                                    ui.label(RichText::new(format!("Server: {}", h_name)).bold().color(crate::ui::theme::rgb(0, 90, 180)));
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
                                    if ui.button("🔄 Reboot Host...").clicked() {
                                        action = TreeAction::RebootHost { host_ref: h_ref.clone() };
                                        ui.close_menu();
                                    }
                                    if ui.button("⏹ Shut Down Host...").clicked() {
                                        action = TreeAction::ShutdownHost { host_ref: h_ref.clone() };
                                        ui.close_menu();
                                    }
                                    if ui
                                        .add_enabled(!state.is_proxmox(), egui::Button::new("🔄 Restart Toolstack (xapi)"))
                                        .on_hover_text("Restarts the management service only: the VMs keep running")
                                        .on_disabled_hover_text(crate::ui::PVE_NA)
                                        .clicked()
                                    {
                                        action = TreeAction::RestartToolstack { host_ref: h_ref.clone() };
                                        ui.close_menu();
                                    }
                                    if let Some(node) = crate::pve::map::parse_host_ref(&h_ref) {
                                        if ui.button("🔧 Updates, Services, Syslog...").clicked() {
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
                                    if ui.add_enabled(!state.is_proxmox(), egui::Button::new(RichText::new("❌ Remove Server...").color(crate::ui::theme::rgb(200, 30, 30)))).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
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
                                for vm in state.vms.iter().filter(|v| v.host_ref == host.opaque_ref && !v.is_template && vm_shown(&v.opaque_ref)) {
                                    render_vm_row(ui, state, slot_id, vm, &host.opaque_ref, selected, dragged_vm, multi, &mut action, backups, matches.and_then(|m| m.vm_ips.get(&vm.opaque_ref)).map(|s| s.as_str()));
                                }
                            });
                    }

                    // HALTED VMs NOT RESIDENT ON ANY HOST (shown under the pool, like XenCenter)
                    let host_refs: Vec<&str> = state.hosts.iter().map(|h| h.opaque_ref.as_str()).collect();
                    for vm in state.vms.iter().filter(|v| !v.is_template && !host_refs.contains(&v.host_ref.as_str()) && vm_shown(&v.opaque_ref)) {
                        render_vm_row(ui, state, slot_id, vm, "", selected, dragged_vm, multi, &mut action, backups, matches.and_then(|m| m.vm_ips.get(&vm.opaque_ref)).map(|s| s.as_str()));
                    }

                    ui.add_space(6.0);

                    // CUSTOM TEMPLATES FOLDER (XCP-ng; built-in templates are in the New VM wizard)
                    if !state.is_proxmox() {
                        let tpls: Vec<&crate::model::VmRecord> = state.vms.iter()
                            .filter(|v| v.is_template && !v.is_default_template && vm_shown(&v.opaque_ref))
                            .collect();
                        if !tpls.is_empty() || !searching {
                            let tpl_folder_id = egui::Id::new(("tpl_folder", slot_id));
                            node_state(ui, tpl_folder_id, false, searching)
                                .show_header(ui, |ui| {
                                    let resp = ui.label(RichText::new(format!("📋 Templates ({})", tpls.len())).bold().size(12.5).color(crate::ui::theme::rgb(40, 50, 65)));
                                    resp.context_menu(|ui| {
                                        if ui.button("🖥 New VM from Template...").clicked() {
                                            action = TreeAction::NewVm;
                                            ui.close_menu();
                                        }
                                    });
                                })
                                .body(|ui| {
                                    if tpls.is_empty() {
                                        ui.label(RichText::new("No custom templates. Right-click a halted VM: Convert to Template, or use Save as Template on a snapshot.").size(11.0).color(crate::ui::theme::rgb(120, 130, 145)));
                                    }
                                    let mut sorted = tpls.clone();
                                    sorted.sort_by_key(|v| v.name_label.to_lowercase());
                                    for tpl in sorted {
                                        let is_sel = matches!(selected, SelectedItem::Vm(r) if r == &tpl.opaque_ref);
                                        let resp = ui.selectable_label(is_sel, RichText::new(format!("📋 {}", tpl.name_label)).size(12.0));
                                        if resp.clicked() {
                                            *selected = SelectedItem::Vm(tpl.opaque_ref.clone());
                                            action = TreeAction::Select(selected.clone());
                                        }
                                        let (t_ref, t_name) = (tpl.opaque_ref.clone(), tpl.name_label.clone());
                                        resp.on_hover_text(&tpl.name_description).context_menu(|ui| {
                                            if ui.button("🖥 New VM from this Template...").clicked() {
                                                action = TreeAction::NewVmFromTemplate { template_ref: t_ref.clone() };
                                                ui.close_menu();
                                            }
                                            ui.separator();
                                            if ui.button(RichText::new("🗑 Delete Template...").color(crate::ui::theme::rgb(200, 30, 30))).clicked() {
                                                action = TreeAction::ConfirmDeleteTemplate { vm_ref: t_ref.clone(), name: t_name.clone() };
                                                ui.close_menu();
                                            }
                                        });
                                    }
                                });
                        }
                    }

                    // While searching a folder shows only when something in it matches
                    if !searching || state.srs.iter().any(|s| sr_shown(&s.opaque_ref)) {

                    // STORAGE REPOSITORIES FOLDER
                    let sr_folder_id = egui::Id::new(("sr_folder", slot_id));
                    node_state(ui, sr_folder_id, false, searching)
                        .show_header(ui, |ui| {
                            ui.label(RichText::new("📁 Storage Repositories").bold().size(12.5).color(crate::ui::theme::rgb(40, 50, 65)));
                        })
                        .body(|ui| {
                            for sr in state.srs.iter().filter(|s| sr_shown(&s.opaque_ref)) {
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
                                        .color(if is_sel { crate::ui::theme::active_text(0, 90, 190) } else { crate::ui::theme::rgb(45, 55, 70) });

                                    let resp = if is_sel {
                                        let btn = egui::Button::new(label)
                                            .fill(crate::ui::theme::active_fill())
                                            .stroke(crate::ui::theme::active_stroke())
                                            .rounding(crate::ui::theme::radius(2.0));
                                        ui.add(btn)
                                    } else {
                                        ui.selectable_label(false, label)
                                    };

                                    // Right-click context menu on SR
                                    let s_ref = sr.opaque_ref.clone();
                                    let s_name = sr.name_label.clone();
                                    resp.context_menu(|ui| {
                                        ui.label(RichText::new(format!("SR: {}", s_name)).bold().color(crate::ui::theme::rgb(0, 90, 180)));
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
                                        if ui.add_enabled(!state.is_proxmox(), egui::Button::new(RichText::new("❌ Forget / Detach Storage...").color(crate::ui::theme::rgb(200, 30, 30)))).on_disabled_hover_text(crate::ui::PVE_NA).clicked() {
                                            action = TreeAction::ConfirmForgetSr {
                                                opaque_ref: s_ref.clone(),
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

                    }

                    ui.add_space(6.0);

                    // NETWORKS FOLDER
                    if !searching || state.networks.iter().any(|n| net_shown(&n.opaque_ref)) {
                    let net_folder_id = egui::Id::new(("net_folder", slot_id));
                    node_state(ui, net_folder_id, false, searching)
                        .show_header(ui, |ui| {
                            ui.label(RichText::new("📁 Networks").bold().size(12.5).color(crate::ui::theme::rgb(40, 50, 65)));
                        })
                        .body(|ui| {
                            for net in state.networks.iter().filter(|n| net_shown(&n.opaque_ref)) {
                                let is_sel = matches!(selected, SelectedItem::Network(r) if r == &net.opaque_ref);
                                ui.horizontal(|ui| {
                                    ui.add_space(6.0);
                                    let label = RichText::new(format!("🔌 {}", net.name_label))
                                        .size(12.0)
                                        .color(if is_sel { crate::ui::theme::active_text(0, 90, 190) } else { crate::ui::theme::rgb(45, 55, 70) });

                                    let resp = if is_sel {
                                        let btn = egui::Button::new(label)
                                            .fill(crate::ui::theme::active_fill())
                                            .stroke(crate::ui::theme::active_stroke())
                                            .rounding(crate::ui::theme::radius(2.0));
                                        ui.add(btn)
                                    } else {
                                        ui.selectable_label(false, label)
                                    };

                                    // Right-click context menu on Network
                                    let n_name = net.name_label.clone();
                                    resp.context_menu(|ui| {
                                        ui.label(RichText::new(format!("Network: {}", n_name)).bold().color(crate::ui::theme::rgb(0, 90, 180)));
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
                    }
                });
        }
    }

    action
}

/// Pool name as the tree shows it (the address while not connected).
fn pool_display_name(state: &ClusterState) -> String {
    if state.connected || state.is_demo {
        state.pool.name_label.clone()
    } else if state.connection_address.contains(&state.pool.name_label) {
        state.connection_address.clone()
    } else {
        format!("{} ({})", state.pool.name_label, state.connection_address)
    }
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
    dragged_vm: &mut Option<VmDragPayload>,
    multi: &mut VmMultiSelect,
    action: &mut TreeAction,
    backups: Option<&crate::xo::XoState>,
    found_ip: Option<&str>,
) {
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
                                        // as wide as the arrow of a host: the VMs sit under its name
                                        ui.add_space(24.0);

                                        // 1. Crisp vector circle status badge ("bollino")
                                        let power = state.power_ops.get(&vm.opaque_ref);
                                        let dot = match power {
                                            Some(op) if op.is_pending() => crate::ui::theme::pending_blink(ui),
                                            _ => badge.color(),
                                        };
                                        let dot_resp = status_dot(ui, dot);
                                        match power {
                                            Some(op) => dot_resp.on_hover_text(op.describe()),
                                            None => dot_resp.on_hover_text(badge.label_it()),
                                        };

                                        ui.add_space(2.0);

                                        // 2. VM Label with PC icon
                                        let label = RichText::new(format!("{} {}", if vm.is_container() { "📦" } else { "💻" }, vm.name_label))
                                            .size(12.0)
                                            .color(if is_sel {
                                                crate::ui::theme::active_text(0, 90, 190)
                                            } else if is_being_dragged {
                                                crate::ui::theme::rgb(200, 120, 0)
                                            } else {
                                                crate::ui::theme::rgb(35, 40, 50)
                                            });

                                        let btn = if is_sel {
                                            egui::Button::new(label)
                                                .fill(crate::ui::theme::active_fill())
                                                .stroke(crate::ui::theme::active_stroke())
                                                .rounding(crate::ui::theme::radius(2.0))
                                        } else if is_being_dragged {
                                            egui::Button::new(label)
                                                .fill(crate::ui::theme::rgb(255, 245, 220))
                                                .stroke(Stroke::new(1.5_f32, crate::ui::theme::rgb(243, 156, 18)))
                                                .rounding(crate::ui::theme::radius(3.0))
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
                                                    ui.label(RichText::new("🛡").size(11.0).color(crate::ui::theme::map(Color32::from_gray(190))))
                                                        .on_hover_text("No backup in the last 14 days");
                                                }
                                            }
                                        } else if let Some((_, vmid)) = crate::pve::map::parse_vm_ref(&vm.opaque_ref).filter(|_| !vm.is_template) {
                                            // Proxmox: last vzdump task of the guest
                                            use crate::pve::extra::BackupShield as B;
                                            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                                            let on = |s: &Option<String>| s.as_ref().map(|s| format!(" on {}", s)).unwrap_or_default();
                                            let (col, tip) = match state.pve.backup_shield(vmid, now) {
                                                B::Running(t) => (crate::ui::theme::rgb(0, 110, 200), format!("Backup running since {}", crate::pve::map::fmt_unix(t))),
                                                B::Ok(t, s) => (crate::ui::theme::rgb(30, 150, 60), format!("Backup OK — {}{}", crate::pve::map::fmt_unix(t), on(&s))),
                                                B::Stale(t, s) => (crate::ui::theme::rgb(230, 140, 0), format!("Last backup {}{} — older than {} hours", crate::pve::map::fmt_unix(t), on(&s), crate::pve::extra::STALE_BACKUP_SECS / 3600)),
                                                B::Failed(t, why) => (crate::ui::theme::rgb(200, 40, 40), format!("Backup failed — {}\n{}", crate::pve::map::fmt_unix(t), why)),
                                                B::None => (crate::ui::theme::map(Color32::from_gray(190)), "No backup found (tasks and archives)".to_string()),
                                            };
                                            ui.label(RichText::new("🛡").size(11.0).color(col)).on_hover_text(tip);
                                        }

                                        // Guest agent absent or too old
                                        {
                                            use crate::ui::dialogs::guest_agent::{problem, Problem as P};
                                            let mark = problem(vm, state.is_proxmox()).map(|p| match p {
                                                P::Absent(t) => (AGENT_ABSENT, format!("{}\nInstall it from the General tab", t)),
                                                P::Outdated(t) => (AGENT_OLD, format!("{}\nUpdate it from the General tab", t)),
                                            });
                                            if let Some((colors, tip)) = mark {
                                                wrench_badge(ui, colors).on_hover_text(tip);
                                            }
                                        }

                                        // Found by address: show which one
                                        if let Some(ip) = found_ip {
                                            ui.label(RichText::new(ip).size(11.0).color(crate::ui::theme::rgb(0, 102, 204)));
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
                                                ui.label(RichText::new(format!("{} VMs selected", refs.len())).bold().color(crate::ui::theme::rgb(0, 90, 180)));
                                                ui.separator();
                                                for (label, op) in BULK_OPS {
                                                    if ui.button(*label).clicked() {
                                                        *action = TreeAction::BulkPower { vm_refs: refs.clone(), op };
                                                        ui.close_menu();
                                                    }
                                                }
                                                return;
                                            }
                                            ui.label(RichText::new(format!("VM: {}", v_name)).bold().color(crate::ui::theme::rgb(0, 90, 180)));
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
                                                if ui.button("🔧 Guest Tools (options, disks, firewall)...").clicked() {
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
                                            if !state.is_proxmox() {
                                                let halted = pstate == VmPowerState::Halted;
                                                if ui.add_enabled(halted, egui::Button::new("📋 Convert to Template..."))
                                                    .on_disabled_hover_text("Shut the VM down first")
                                                    .clicked()
                                                {
                                                    *action = TreeAction::ConfirmToTemplate { vm_ref: v_ref.clone(), name: v_name.clone() };
                                                    ui.close_menu();
                                                }
                                            }
                                            ui.separator();
                                            if ui.button(RichText::new("🗑 Delete VM...").color(crate::ui::theme::rgb(200, 30, 30))).clicked() {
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
                        .fill(crate::ui::theme::rgb(245, 250, 255))
                        .stroke(Stroke::new(1.5_f32, crate::ui::theme::rgb(0, 120, 215)))
                        .rounding(crate::ui::theme::radius(6.0))
                        .inner_margin(Margin::symmetric(10.0, 6.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("🚚").size(16.0));
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(&payload.vm_name).bold().color(crate::ui::theme::rgb(0, 90, 180)));
                                    ui.label(
                                        RichText::new("Drop on a host of the same pool to move it, on another pool or its hosts to copy it")
                                            .size(11.0)
                                            .color(crate::ui::theme::rgb(80, 90, 100)),
                                    );
                                });
                            });
                        });
                });
        }
    }

}

/// Colour and description of a physical host: on, in maintenance, off (as the VM dots).
pub fn host_status(state: &ClusterState, host: &crate::model::HostRecord) -> (Color32, &'static str) {
    use crate::model::VmBadgeStatus as B;
    if state.link_lost.is_some() || state.login_refused.is_some() {
        (crate::ui::theme::rgb(150, 155, 165), "Unknown: the pool does not answer")
    } else if !host.live {
        (B::Halted.color(), "Off or not reachable")
    } else if !host.enabled {
        (B::Transitioning.color(), "On, in maintenance mode")
    } else {
        (B::OkRunning.color(), "On")
    }
}

/// Guest agent marks: (badge, wrench). Fixed colours, not adapted to the theme: the
/// adapted red and orange look alike on dark backgrounds. They differ in lightness too.
const AGENT_ABSENT: (Color32, Color32) = (Color32::from_rgb(214, 30, 40), Color32::WHITE);
const AGENT_OLD: (Color32, Color32) = (Color32::from_rgb(255, 205, 0), Color32::BLACK);

fn wrench_badge(ui: &mut Ui, (fill, wrench): (Color32, Color32)) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(17.0, 15.0), egui::Sense::hover());
    ui.painter().rect(rect, 4.0, fill, Stroke::new(1.0_f32, Color32::from_rgba_premultiplied(0, 0, 0, 60)));
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "🔧", egui::FontId::proportional(10.5), wrench);
    resp
}

/// Status dot in front of a VM or a host.
fn status_dot(ui: &mut Ui, color: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.5, color);
    ui.painter().circle_stroke(rect.center(), 4.5, Stroke::new(1.0_f32, Color32::from_rgba_premultiplied(0, 0, 0, 50)));
    resp
}

/// Colour and tooltip of a pool's connection indicator.
pub fn pool_status(state: &ClusterState) -> (Color32, String) {
    if state.is_demo {
        (crate::ui::theme::rgb(120, 140, 170), "Demo data (not a real pool)".to_string())
    } else if let Some(why) = &state.login_refused {
        (crate::ui::theme::rgb(210, 50, 50), format!("Disconnected: {}, {}. Connect again to retry.", state.connection_address, why))
    } else if let Some(why) = &state.link_lost {
        (crate::ui::theme::rgb(210, 50, 50), format!("Disconnected: {} does not answer ({}). Retrying automatically.", state.connection_address, why))
    } else if state.connected {
        let redirected = if state.is_slave_redirected { " — redirected to the pool master" } else { "" };
        (crate::ui::theme::rgb(46, 170, 90), format!("Connected: {}{}", state.connection_address, redirected))
    } else if state.connection_address.starts_with("Connecting") {
        (crate::ui::theme::rgb(230, 160, 20), state.connection_address.clone())
    } else {
        (crate::ui::theme::rgb(210, 50, 50), format!("Not connected: {}", state.connection_address))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_dot_colours() {
        use crate::model::VmBadgeStatus as B;
        let mut s = ClusterState::mock_cluster();
        let mut h = s.hosts[0].clone();
        assert_eq!(host_status(&s, &h).0, B::OkRunning.color());
        h.enabled = false;
        assert_eq!(host_status(&s, &h).0, B::Transitioning.color());
        h.live = false;
        assert_eq!(host_status(&s, &h).0, B::Halted.color());
        s.link_lost = Some("timeout".into());
        assert!(host_status(&s, &h).1.starts_with("Unknown"));
    }

    #[test]
    fn test_pool_status_colours() {
        let mut s = ClusterState::empty("10.0.0.1:443");
        assert_eq!(pool_status(&s).0, crate::ui::theme::rgb(230, 160, 20));
        s.connected = true;
        s.connection_address = "10.0.0.1:443".into();
        assert_eq!(pool_status(&s).0, crate::ui::theme::rgb(46, 170, 90));
        s.connected = false;
        s.connection_address = "Connection failed".into();
        assert_eq!(pool_status(&s).0, crate::ui::theme::rgb(210, 50, 50));
        assert!(pool_status(&ClusterState::mock_cluster()).1.contains("Demo"));
    }

    /// Right-click on a host, then a click on the entry: the action names that host.
    #[test]
    fn restart_toolstack_from_the_host_menu() {
        fn find(shape: &egui::Shape, text: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text().contains(text) => Some(t.pos + t.galley.size() / 2.0),
                egui::Shape::Vec(v) => v.iter().find_map(|s| find(s, text)),
                _ => None,
            }
        }
        let state = ClusterState::mock_cluster();
        let host = state.hosts[0].clone();
        let ctx = egui::Context::default();
        let (mut selected, mut dragged) = (SelectedItem::Host(String::new()), None);
        let mut frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 1400.0))), events, focused: true, ..Default::default() };
            let mut action = TreeAction::None;
            let out = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let pools = [TreePool { slot_id: 0, state: &state, active: true, backups: None }];
                    action = render_tree_multi(ui, &pools, &mut selected, &mut String::new(), &mut dragged, &mut VmMultiSelect::default()).1;
                });
            });
            (action, out.shapes)
        };
        let click = |pos, button| {
            let b = |pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
            [vec![egui::Event::PointerMoved(pos)], vec![b(true)], vec![b(false)]]
        };
        let at = |shapes: &[egui::epaint::ClippedShape], text: &str| shapes.iter().find_map(|c| find(&c.shape, text)).unwrap_or_else(|| panic!("{text} not drawn"));

        frame(vec![]);
        let pos = at(&frame(vec![]).1, &host.name_label);
        for ev in click(pos, egui::PointerButton::Secondary) {
            frame(ev);
        }
        frame(vec![]);
        let pos = at(&frame(vec![]).1, "Restart Toolstack");
        let mut got = TreeAction::None;
        for ev in click(pos, egui::PointerButton::Primary) {
            let a = frame(ev).0;
            if a != TreeAction::None {
                got = a;
            }
        }
        assert_eq!(got, TreeAction::RestartToolstack { host_ref: host.opaque_ref });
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

    fn set(v: &[&str]) -> std::collections::HashSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn test_matches_query() {
        let tags = vec!["Prod".to_string(), "web".to_string()];
        assert!(matches_query("", "x", "", &[]));
        assert!(matches_query("front", "Web-FRONTEND-01", "", &[]));
        assert!(matches_query("domain", "dc", "Active Directory Domain Controller", &[]));
        assert!(matches_query("prod", "a", "", &tags));
        assert!(!matches_query("db", "web-01", "frontend", &tags));
    }

    #[test]
    fn test_ip_matches() {
        assert!(ip_matches("10.0.0", "10.0.0.5"));
        assert!(ip_matches("0.5", "10.0.0.5/24"));
        assert!(ip_matches(".5", "10.0.0.5"));
        assert!(ip_matches("fe80:", "FE80::1"));
        assert!(!ip_matches("10.0.0.5", "110.0.0.5"));
        assert!(!ip_matches("10", "10.0.0.5"), "a plain number is a name search");
        assert!(!ip_matches(".", "---") && !ip_matches("web.lan", "10.0.0.5"));
    }

    #[test]
    fn test_search_by_ip() {
        let mut st = ClusterState::mock_cluster();
        let i = st.vms.iter().position(|v| v.opaque_ref == "OpaqueRef:vm_3").unwrap();
        st.vms[i].ip_address = "10.77.0.5".into();
        st.vms[i].ip_addresses = vec!["10.77.0.5".into(), "10.88.0.5".into()];
        let host = st.vms[i].host_ref.clone();
        for (q, ip) in [("10.77.0.5", "10.77.0.5"), (" 10.88. ", "10.88.0.5")] {
            let m = search_pool(&st, "p", q);
            assert_eq!(m.vms, set(&["OpaqueRef:vm_3"]));
            assert_eq!(m.hosts, set(&[host.as_str()]));
            assert_eq!(m.vm_ips["OpaqueRef:vm_3"], ip);
        }
        // an address known only from the NIC, in a list
        let mut nic = st.vifs[0].clone();
        nic.vm_ref = "OpaqueRef:vm_3".into();
        nic.ip_address = "10.99.0.7, fe80::abcd".into();
        st.vifs.push(nic);
        assert_eq!(search_pool(&st, "p", "10.99.0.7").vms, set(&["OpaqueRef:vm_3"]));
        assert_eq!(search_pool(&st, "p", "FE80::AB").vms, set(&["OpaqueRef:vm_3"]));
        assert!(!search_pool(&st, "p", "10.77.0.6").any());
    }

    #[test]
    fn test_search_by_name_keeps_ancestors() {
        let st = ClusterState::mock_cluster();
        let m = search_pool(&st, "inXpire Cloud Pool", "WIN-DC");
        assert_eq!(m.vms, set(&["OpaqueRef:vm_3"]));
        // the host the VM runs on stays visible, the other hosts do not
        assert_eq!(m.hosts, set(&["OpaqueRef:host_2"]));
        assert!(m.srs.is_empty() && m.networks.is_empty() && !m.pool);
        assert!(m.any());
    }

    #[test]
    fn test_search_by_description_and_tags() {
        let mut st = ClusterState::mock_cluster();
        // description
        let m = search_pool(&st, "inXpire Cloud Pool", "domain controller");
        assert_eq!(m.vms, set(&["OpaqueRef:vm_3"]));
        // tags, on a VM, an SR and a network
        st.vms.iter_mut().find(|v| v.opaque_ref == "OpaqueRef:vm_1").unwrap().tags = vec!["Customer-ACME".into()];
        st.srs[1].tags = vec!["acme".into()];
        st.networks[0].tags = vec!["acme-lan".into()];
        let m = search_pool(&st, "inXpire Cloud Pool", "acme");
        assert_eq!(m.vms, set(&["OpaqueRef:vm_1"]));
        assert_eq!(m.hosts, set(&["OpaqueRef:host_1"]));
        assert_eq!(m.srs, set(&[st.srs[1].opaque_ref.as_str()]));
        assert_eq!(m.networks, set(&[st.networks[0].opaque_ref.as_str()]));
        // a host matching by itself, without its VMs
        let m = search_pool(&st, "inXpire Cloud Pool", "host-03");
        assert_eq!(m.hosts, set(&["OpaqueRef:host_3"]));
        assert!(m.vms.is_empty());
    }

    #[test]
    fn test_search_pool_and_no_match() {
        let mut st = ClusterState::mock_cluster();
        st.pool.tags = vec!["datacenter-a".into()];
        let m = search_pool(&st, "inXpire Cloud Pool", "DATACENTER");
        assert!(m.pool && m.vms.is_empty() && m.any());
        assert!(search_pool(&st, "inXpire Cloud Pool", "cloud pool").pool);
        let none = search_pool(&st, "inXpire Cloud Pool", "zzz-nothing");
        assert!(!none.any());
        // built-in templates are not in the tree: never a match
        st.vms[0].is_template = true;
        st.vms[0].is_default_template = true;
        let name = st.vms[0].name_label.clone();
        assert!(!search_pool(&st, "p", &name).vms.contains(&st.vms[0].opaque_ref));
        // custom templates are, in the Templates folder
        st.vms[0].is_default_template = false;
        assert!(search_pool(&st, "p", &name).vms.contains(&st.vms[0].opaque_ref));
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
