//! Proxmox VE High Availability: HA manager status, which guests it keeps
//! running (requested state, restart / relocate limits, failback, group) and
//! where they may run: HA groups on PVE 8, node / resource affinity rules on PVE 9.

use crate::ui::theme::Bold as _;
use crate::model::ClusterState;
use crate::pve::admin::Call;
use crate::pve::cluster::{self as pc, HaGroup, HaResourceSpec, HaRule, HA_STATES};
use crate::pve::map::{parse_host_ref, parse_vm_ref};
use egui::{Color32, ComboBox, DragValue, RichText, ScrollArea, TextEdit, Window};
use std::collections::HashMap;

/// Edited HA setting of one guest: managed or not, and its settings.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    managed: bool,
    spec: HaResourceSpec,
}

/// Node checkboxes with a priority, edited as `node[:priority],...`.
#[derive(Debug, Clone, Default)]
struct NodePick {
    nodes: Vec<(String, bool, u32)>,
}

impl NodePick {
    fn new(all: &[String], current: &str) -> Self {
        let chosen: HashMap<String, u32> = current
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (n, pr) = p.split_once(':').unwrap_or((p, "0"));
                (n.trim().to_string(), pr.trim().parse().unwrap_or(0))
            })
            .collect();
        let mut nodes: Vec<(String, bool, u32)> = all.iter().map(|n| (n.clone(), chosen.contains_key(n), chosen.get(n).copied().unwrap_or(0))).collect();
        // Nodes in the rule that are not (or no longer) in the cluster stay visible
        for (n, pr) in &chosen {
            if !all.contains(n) {
                nodes.push((n.clone(), true, *pr));
            }
        }
        NodePick { nodes }
    }

    fn text(&self) -> String {
        self.nodes
            .iter()
            .filter(|(_, on, _)| *on)
            .map(|(n, _, pr)| if *pr == 0 { n.clone() } else { format!("{}:{}", n, pr) })
            .collect::<Vec<_>>()
            .join(",")
    }

    fn ui(&mut self, ui: &mut egui::Ui, id: &str) {
        egui::Grid::new(id).num_columns(2).spacing([10.0, 2.0]).show(ui, |ui| {
            for (n, on, pr) in self.nodes.iter_mut() {
                crate::ui::theme::checkbox(ui, on, n.as_str());
                ui.add_enabled(*on, DragValue::new(pr).range(0..=1000).prefix("priority "));
                ui.end_row();
            }
        });
    }
}

#[derive(Default)]
pub struct PveHaDialog {
    pub is_open: bool,
    tab: u8,
    filter: String,
    /// sid -> edited setting
    rows: HashMap<String, Row>,
    rule_edit: Option<(HaRule, NodePick, bool)>,
    group_edit: Option<(HaGroup, NodePick, bool)>,
    confirm: Option<(String, Vec<Call>)>,
    error: Option<String>,
}

impl PveHaDialog {
    pub fn open(&mut self) {
        *self = PveHaDialog { is_open: true, ..Default::default() };
    }
}

/// Every node of the cluster (also the ones in maintenance or offline).
fn all_nodes(state: &ClusterState) -> Vec<String> {
    let mut n: Vec<String> = state.hosts.iter().filter_map(|h| parse_host_ref(&h.opaque_ref).map(String::from)).collect();
    n.sort();
    n
}

/// HA id of a guest (`vm:100` / `ct:200`).
fn sid_of(vm_ref: &str) -> Option<String> {
    parse_vm_ref(vm_ref).map(|(kind, vmid)| format!("{}:{}", if kind == "lxc" { "ct" } else { "vm" }, vmid))
}

fn current(state: &ClusterState, sid: &str) -> Row {
    match state.pve.ha.iter().find(|h| h.sid == sid) {
        Some(h) => Row { managed: true, spec: h.spec() },
        None => Row { managed: false, spec: HaResourceSpec::default() },
    }
}

/// Calls that turn `before` into `after` for one guest.
fn row_call(sid: &str, before: &Row, after: &Row, pve9: bool) -> Result<Option<Call>, String> {
    if before == after || (!before.managed && !after.managed) {
        return Ok(None);
    }
    if !after.managed {
        return Ok(Some(pc::ha_resource_remove(sid)));
    }
    pc::ha_resource_save(sid, &after.spec, before.managed.then_some(&before.spec), pve9).map(Some)
}

fn ok_col() -> Color32 {
    crate::ui::theme::rgb(30, 150, 60)
}
fn bad_col() -> Color32 {
    crate::ui::theme::rgb(200, 60, 30)
}
fn grey() -> Color32 {
    crate::ui::theme::map(Color32::GRAY)
}
fn hint(ui: &mut egui::Ui, t: &str) {
    ui.label(RichText::new(t).small().color(grey()));
}

pub fn render_pve_ha(ctx: &egui::Context, d: &mut PveHaDialog, state: &ClusterState) -> Vec<Call> {
    let mut out = Vec::new();
    if !d.is_open {
        return out;
    }
    let pve9 = state.pve.ha_rules_api;
    let can_act = state.connected && !state.is_demo;
    let mut open = true;
    Window::new(format!("🛡 High Availability — {}", state.pool.name_label))
        .open(&mut open)
        .default_width(860.0)
        .default_height(560.0)
        .show(ctx, |ui| {
            status_header(ui, state);
            if state.is_demo {
                hint(ui, "Demo data: connect to a real cluster to change HA.");
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.selectable_value(&mut d.tab, 0, "🖥 Protected guests");
                ui.selectable_value(&mut d.tab, 1, if pve9 { "📍 Placement rules" } else { "📍 HA groups" });
            });
            ui.separator();
            if let Some(e) = &d.error {
                ui.label(RichText::new(format!("⚠ {}", e)).color(bad_col()));
            }
            if let Some((q, calls)) = d.confirm.clone() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(q).color(bad_col()));
                    if ui.button(RichText::new("Confirm").bold()).clicked() {
                        out.extend(calls);
                        d.confirm = None;
                    }
                    if ui.button("Cancel").clicked() {
                        d.confirm = None;
                    }
                });
                ui.separator();
            }
            match d.tab {
                0 => resources_tab(ui, d, state, pve9, can_act, &mut out),
                _ if pve9 => rules_tab(ui, d, state, can_act, &mut out),
                _ => groups_tab(ui, d, state, can_act, &mut out),
            }
        });
    if !open {
        d.is_open = false;
    }
    out
}

fn status_header(ui: &mut egui::Ui, state: &ClusterState) {
    let st = &state.pve.ha_status;
    ui.horizontal_wrapped(|ui| {
        if st.is_empty() {
            ui.label(RichText::new("○ HA manager status not available").color(grey()));
            return;
        }
        for l in st {
            let good = matches!(l.status.as_str(), "OK" | "active") || l.status.starts_with("active");
            let idle = l.status.starts_with("idle") || l.status.starts_with("wait");
            let col = if good { ok_col() } else if idle { grey() } else { bad_col() };
            let txt = match l.kind.as_str() {
                "quorum" => format!("Quorum: {}", l.status),
                "master" => format!("Manager: {} ({})", l.node, l.status),
                _ => format!("{}: {}", l.node, l.status),
            };
            ui.label(RichText::new(format!("⏺ {}", txt)).color(col));
            ui.add_space(8.0);
        }
    });
    let managed = state.pve.ha.len();
    hint(
        ui,
        &format!(
            "{} guest(s) managed. HA restarts them on another node when theirs fails: it needs a quorate cluster of 3+ votes and storage shared by the nodes. An idle node runs no HA guest.",
            managed
        ),
    );
}

fn resources_tab(ui: &mut egui::Ui, d: &mut PveHaDialog, state: &ClusterState, pve9: bool, can_act: bool, out: &mut Vec<Call>) {
    let show_groups = !pve9 || !state.pve.ha_groups.is_empty();
    let mut guests: Vec<(&crate::model::VmRecord, String)> = state.vms.iter().filter(|v| !v.is_template).filter_map(|v| sid_of(&v.opaque_ref).map(|s| (v, s))).collect();
    guests.sort_by(|a, b| a.0.name_label.to_lowercase().cmp(&b.0.name_label.to_lowercase()));
    for (_, sid) in &guests {
        d.rows.entry(sid.clone()).or_insert_with(|| current(state, sid));
    }
    ui.horizontal(|ui| {
        ui.label("🔍");
        ui.add(TextEdit::singleline(&mut d.filter).hint_text("filter guests").desired_width(180.0));
        if ui.button("Manage all").on_hover_text("Mark every guest as managed (state started); nothing is sent until Apply").clicked() {
            for (_, sid) in &guests {
                if let Some(r) = d.rows.get_mut(sid) {
                    r.managed = true;
                }
            }
        }
        if ui.button("Undo changes").clicked() {
            d.rows.clear();
            d.error = None;
        }
    });
    let filter = d.filter.to_lowercase();
    ScrollArea::vertical().max_height(360.0).auto_shrink([false, true]).show(ui, |ui| {
        let cols = 7 + usize::from(show_groups) + usize::from(pve9);
        egui::Grid::new("pve_ha_res").num_columns(cols).striped(true).spacing([10.0, 4.0]).show(ui, |ui| {
            let mut heads = vec!["Guest", "Node", "HA status", "Managed", "Requested"];
            if show_groups {
                heads.push("Group");
            }
            heads.extend(["Max restart", "Max relocate"]);
            if pve9 {
                heads.push("Failback");
            }
            heads.push("Comment");
            for h in heads {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for (vm, sid) in &guests {
                if !filter.is_empty() && !vm.name_label.to_lowercase().contains(&filter) && !sid.contains(&filter) {
                    continue;
                }
                let before = current(state, sid);
                let Some(row) = d.rows.get_mut(sid) else { continue };
                let changed = *row != before;
                let name = format!("{} {} ({})", if vm.is_container() { "📦" } else { "💻" }, vm.name_label, sid);
                ui.label(if changed { RichText::new(format!("✏ {}", name)).bold() } else { RichText::new(name) });
                let node = state.hosts.iter().find(|h| h.opaque_ref == vm.host_ref).map(|h| h.name_label.as_str()).unwrap_or("-");
                ui.label(node);
                let cur = state.pve.ha.iter().find(|h| &h.sid == sid).map(|h| if h.status.is_empty() { h.state.clone() } else { h.status.clone() });
                match cur {
                    Some(s) => {
                        let col = if s == "started" || s == "stopped" { ok_col() } else if s.contains("error") || s.contains("fence") { bad_col() } else { grey() };
                        ui.label(RichText::new(s).color(col));
                    }
                    None => {
                        ui.label(RichText::new("—").color(grey()));
                    }
                }
                crate::ui::theme::checkbox(ui, &mut row.managed, "");
                ui.add_enabled_ui(row.managed, |ui| {
                    ComboBox::from_id_salt(("pve_ha_state", sid.as_str())).selected_text(row.spec.state.as_str()).width(90.0).show_ui(ui, |ui| {
                        for s in HA_STATES {
                            ui.selectable_value(&mut row.spec.state, s.to_string(), s);
                        }
                    });
                });
                if show_groups {
                    ui.add_enabled_ui(row.managed, |ui| {
                        let g = if row.spec.group.is_empty() { "(any node)".to_string() } else { row.spec.group.clone() };
                        ComboBox::from_id_salt(("pve_ha_group", sid.as_str())).selected_text(g).width(110.0).show_ui(ui, |ui| {
                            ui.selectable_value(&mut row.spec.group, String::new(), "(any node)");
                            for g in &state.pve.ha_groups {
                                ui.selectable_value(&mut row.spec.group, g.clone(), g);
                            }
                        });
                    });
                }
                ui.add_enabled(row.managed, DragValue::new(&mut row.spec.max_restart).range(0..=10))
                    .on_hover_text("Restarts on the same node before moving the guest");
                ui.add_enabled(row.managed, DragValue::new(&mut row.spec.max_relocate).range(0..=10))
                    .on_hover_text("Moves to other nodes before giving up");
                if pve9 {
                    ui.add_enabled(row.managed, egui::Checkbox::without_text(&mut row.spec.failback))
                        .on_hover_text("Move back to the preferred node when it returns");
                }
                ui.add_enabled(row.managed, TextEdit::singleline(&mut row.spec.comment).desired_width(140.0));
                ui.end_row();
            }
        });
    });
    // Changes, in guest order
    let mut calls = Vec::new();
    let mut errors = Vec::new();
    for (_, sid) in &guests {
        if let Some(row) = d.rows.get(sid) {
            match row_call(sid, &current(state, sid), row, pve9) {
                Ok(Some(c)) => calls.push(c),
                Ok(None) => {}
                Err(e) => errors.push(e),
            }
        }
    }
    ui.separator();
    ui.horizontal(|ui| {
        let removes = calls.iter().filter(|c| c.method == crate::pve::admin::Method::Delete).count();
        let label = format!("💾 Apply {} change(s)", calls.len());
        if ui.add_enabled(can_act && !calls.is_empty() && errors.is_empty(), egui::Button::new(RichText::new(label).bold())).clicked() {
            d.error = None;
            if removes > 0 {
                // Removing guests from HA is confirmed first; the other changes go with it
                d.confirm = Some((format!("{} guest(s) will no longer be restarted by HA ({} change(s) in all). Apply?", removes, calls.len()), calls.clone()));
            } else {
                out.extend(calls.clone());
            }
        }
        if let Some(e) = errors.first() {
            ui.label(RichText::new(e).color(bad_col()));
        } else if calls.is_empty() {
            hint(ui, "Tick Managed to protect a guest; changes are sent with Apply.");
        }
    });
}

fn rules_tab(ui: &mut egui::Ui, d: &mut PveHaDialog, state: &ClusterState, can_act: bool, out: &mut Vec<Call>) {
    hint(ui, "Node affinity: the guests run on the chosen nodes (higher priority first; strict = never elsewhere). Resource affinity: the guests run together (positive) or always on different nodes (negative).");
    let rules = &state.pve.ha_rules;
    if rules.is_empty() {
        hint(ui, "No rules: managed guests may run on any node.");
    } else {
        egui::Grid::new("pve_ha_rules").num_columns(6).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
            for h in ["Rule", "Type", "Guests", "Nodes / affinity", "State", ""] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for r in rules {
                ui.label(&r.id).on_hover_text(&r.comment);
                ui.label(if r.kind == "node-affinity" { "node affinity" } else { "resource affinity" });
                ui.label(&r.resources);
                ui.label(if r.kind == "node-affinity" { format!("{}{}", r.nodes, if r.strict { " (strict)" } else { "" }) } else if r.affinity == "negative" { "apart".into() } else { "together".into() });
                ui.label(if r.disabled { RichText::new("disabled").color(grey()) } else { RichText::new("active").color(ok_col()) });
                ui.horizontal(|ui| {
                    if ui.add_enabled(can_act, egui::Button::new("✏").small()).clicked() {
                        d.rule_edit = Some((r.clone(), NodePick::new(&all_nodes(state), &r.nodes), false));
                    }
                    if ui.add_enabled(can_act, egui::Button::new("🗑").small()).clicked() {
                        d.confirm = Some((format!("Delete HA rule {}?", r.id), vec![pc::ha_rule_delete(&r.id)]));
                    }
                });
                ui.end_row();
            }
        });
    }
    if d.rule_edit.is_none() && ui.add_enabled(can_act, egui::Button::new("➕ New rule")).clicked() {
        d.rule_edit = Some((HaRule::default(), NodePick::new(&all_nodes(state), ""), true));
    }
    let mut close = false;
    if let Some((r, pick, new)) = d.rule_edit.as_mut() {
        ui.separator();
        ui.group(|ui| {
            ui.label(RichText::new(if *new { "New rule" } else { "Edit rule" }).bold());
            egui::Grid::new("pve_ha_rule_edit").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Rule id");
                ui.add_enabled(*new, TextEdit::singleline(&mut r.id).desired_width(180.0));
                ui.end_row();
                ui.label("Type");
                ui.add_enabled_ui(*new, |ui| {
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut r.kind, "node-affinity".to_string(), "Node affinity");
                        ui.radio_value(&mut r.kind, "resource-affinity".to_string(), "Resource affinity");
                    });
                });
                ui.end_row();
                ui.label("Guests");
                ui.horizontal(|ui| {
                    ui.add(TextEdit::singleline(&mut r.resources).desired_width(260.0).hint_text("vm:100,ct:101"));
                    ui.menu_button("➕ guest", |ui| {
                        ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                            for vm in state.vms.iter().filter(|v| !v.is_template) {
                                let Some(sid) = sid_of(&vm.opaque_ref) else { continue };
                                let has = r.resources.split(',').any(|x| x.trim() == sid);
                                if ui.add_enabled(!has, egui::Button::new(format!("{} ({})", vm.name_label, sid))).clicked() {
                                    r.resources = if r.resources.trim().is_empty() { sid } else { format!("{},{}", r.resources.trim_end_matches(','), sid) };
                                    ui.close_menu();
                                }
                            }
                        });
                    });
                });
                ui.end_row();
                if r.kind == "node-affinity" {
                    ui.label("Nodes");
                    pick.ui(ui, "pve_ha_rule_nodes");
                    ui.end_row();
                    ui.label("");
                    crate::ui::theme::checkbox(ui, &mut r.strict, "Strict: never run on other nodes");
                    ui.end_row();
                } else {
                    ui.label("Affinity");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut r.affinity, "positive".to_string(), "Together (same node)");
                        ui.radio_value(&mut r.affinity, "negative".to_string(), "Apart (different nodes)");
                    });
                    ui.end_row();
                }
                ui.label("Comment");
                ui.add(TextEdit::singleline(&mut r.comment).desired_width(260.0));
                ui.end_row();
                ui.label("");
                crate::ui::theme::checkbox(ui, &mut r.disabled, "Disabled");
                ui.end_row();
            });
            ui.horizontal(|ui| {
                if ui.add_enabled(can_act, egui::Button::new("💾 Save rule")).clicked() {
                    r.nodes = pick.text();
                    match pc::ha_rule_save(r, *new) {
                        Ok(c) => {
                            out.push(c);
                            d.error = None;
                            close = true;
                        }
                        Err(e) => d.error = Some(e),
                    }
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    }
    if close {
        d.rule_edit = None;
    }
}

fn groups_tab(ui: &mut egui::Ui, d: &mut PveHaDialog, state: &ClusterState, can_act: bool, out: &mut Vec<Call>) {
    hint(ui, "An HA group lists the nodes a guest may run on, higher priority first. Restricted: only on these nodes. No failback: stay where it is when a preferred node returns.");
    let groups = &state.pve.ha_group_defs;
    if groups.is_empty() {
        hint(ui, "No HA groups: managed guests may run on any node.");
    } else {
        egui::Grid::new("pve_ha_groups").num_columns(5).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
            for h in ["Group", "Nodes (priority)", "Restricted", "No failback", ""] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for g in groups {
                ui.label(&g.id).on_hover_text(&g.comment);
                ui.label(&g.nodes);
                ui.label(if g.restricted { "yes" } else { "" });
                ui.label(if g.nofailback { "yes" } else { "" });
                ui.horizontal(|ui| {
                    if ui.add_enabled(can_act, egui::Button::new("✏").small()).clicked() {
                        d.group_edit = Some((g.clone(), NodePick::new(&all_nodes(state), &g.nodes), false));
                    }
                    if ui.add_enabled(can_act, egui::Button::new("🗑").small()).clicked() {
                        d.confirm = Some((format!("Delete HA group {}? Guests in it must be moved to another group first.", g.id), vec![pc::ha_group_delete(&g.id)]));
                    }
                });
                ui.end_row();
            }
        });
    }
    if d.group_edit.is_none() && ui.add_enabled(can_act, egui::Button::new("➕ New HA group")).clicked() {
        d.group_edit = Some((HaGroup::default(), NodePick::new(&all_nodes(state), ""), true));
    }
    let mut close = false;
    if let Some((g, pick, new)) = d.group_edit.as_mut() {
        ui.separator();
        ui.group(|ui| {
            ui.label(RichText::new(if *new { "New HA group" } else { "Edit HA group" }).bold());
            egui::Grid::new("pve_ha_group_edit").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Group");
                ui.add_enabled(*new, TextEdit::singleline(&mut g.id).desired_width(180.0));
                ui.end_row();
                ui.label("Nodes");
                pick.ui(ui, "pve_ha_group_nodes");
                ui.end_row();
                ui.label("Comment");
                ui.add(TextEdit::singleline(&mut g.comment).desired_width(260.0));
                ui.end_row();
            });
            crate::ui::theme::checkbox(ui, &mut g.restricted, "Restricted (run only on these nodes)");
            crate::ui::theme::checkbox(ui, &mut g.nofailback, "No failback (stay after the preferred node returns)");
            ui.horizontal(|ui| {
                if ui.add_enabled(can_act, egui::Button::new("💾 Save group")).clicked() {
                    g.nodes = pick.text();
                    match pc::ha_group_save(g, *new) {
                        Ok(c) => {
                            out.push(c);
                            d.error = None;
                            close = true;
                        }
                        Err(e) => d.error = Some(e),
                    }
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    }
    if close {
        d.group_edit = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_pick_round_trips_priorities() {
        let all = vec!["pve1".to_string(), "pve2".to_string(), "pve3".to_string()];
        let p = NodePick::new(&all, "pve2:5, pve1,old");
        assert_eq!(p.nodes.len(), 4, "a node no longer in the cluster stays visible");
        assert_eq!(p.text(), "pve1,pve2:5,old");
    }

    #[test]
    fn guest_changes_become_calls() {
        let unmanaged = Row { managed: false, spec: HaResourceSpec::default() };
        assert!(row_call("vm:100", &unmanaged, &unmanaged, false).unwrap().is_none());
        let managed = Row { managed: true, spec: HaResourceSpec::default() };
        let add = row_call("vm:100", &unmanaged, &managed, false).unwrap().unwrap();
        assert_eq!(add.method, crate::pve::admin::Method::Post);
        let rm = row_call("vm:100", &managed, &unmanaged, false).unwrap().unwrap();
        assert_eq!(rm.method, crate::pve::admin::Method::Delete);
        let mut stopped = managed.clone();
        stopped.spec.state = "stopped".into();
        assert_eq!(row_call("vm:100", &managed, &stopped, true).unwrap().unwrap().method, crate::pve::admin::Method::Put);
        assert_eq!(sid_of("pve:lxc:200").as_deref(), Some("ct:200"));
        assert_eq!(sid_of("pve:qemu:100").as_deref(), Some("vm:100"));
    }
}
