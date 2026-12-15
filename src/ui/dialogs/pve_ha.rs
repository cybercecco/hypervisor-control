//! Proxmox VE High Availability: which guests the HA manager keeps running.

use crate::model::ClusterState;
use crate::pve::map::parse_vm_ref;
use egui::{Color32, ComboBox, RichText, ScrollArea, Window};
use std::collections::HashMap;

/// Requested states offered (plus "not managed").
const STATES: [&str; 4] = ["started", "stopped", "ignored", "disabled"];

#[derive(Default)]
pub struct PveHaDialog {
    pub is_open: bool,
    /// VM ref -> (requested state, "" = not managed; group)
    edits: HashMap<String, (String, String)>,
}

pub struct HaChange {
    pub vm_ref: String,
    pub state: Option<String>,
    pub group: String,
}

impl PveHaDialog {
    pub fn open(&mut self) {
        self.edits.clear();
        self.is_open = true;
    }
}

pub fn render_pve_ha(ctx: &egui::Context, d: &mut PveHaDialog, state: &ClusterState) -> Vec<HaChange> {
    let mut changes = Vec::new();
    if !d.is_open {
        return changes;
    }
    let mut open = true;
    Window::new("🛡 Proxmox High Availability").open(&mut open).default_width(720.0).default_height(460.0).show(ctx, |ui| {
        ui.label("Guests managed by the Proxmox HA manager are restarted on another node if theirs fails (needs shared storage and a quorate cluster).");
        if state.pve.ha_groups.is_empty() {
            ui.label(RichText::new("No HA groups defined: resources may run on any node.").small().color(crate::ui::theme::map(Color32::GRAY)));
        }
        ui.add_space(6.0);
        ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
            egui::Grid::new("pve_ha_grid").num_columns(5).striped(true).spacing([14.0, 6.0]).show(ui, |ui| {
                for h in ["Guest", "Current", "Requested", "Group", ""] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for vm in state.vms.iter().filter(|v| !v.is_template) {
                    let Some((kind, vmid)) = parse_vm_ref(&vm.opaque_ref) else { continue };
                    let cur = state.pve.ha_for(kind, vmid);
                    let entry = d
                        .edits
                        .entry(vm.opaque_ref.clone())
                        .or_insert_with(|| (cur.map(|h| h.state.clone()).unwrap_or_default(), cur.map(|h| h.group.clone()).unwrap_or_default()));
                    ui.label(format!("{} {} ({})", if vm.is_container() { "📦" } else { "💻" }, vm.name_label, vmid));
                    ui.label(cur.map(|h| if h.status.is_empty() { h.state.clone() } else { h.status.clone() }).unwrap_or_else(|| "—".into()));
                    let shown = if entry.0.is_empty() { "not managed".to_string() } else { entry.0.clone() };
                    ComboBox::from_id_salt(("pve_ha_state", vmid)).selected_text(shown).width(120.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut entry.0, String::new(), "not managed");
                        for s in STATES {
                            ui.selectable_value(&mut entry.0, s.to_string(), s);
                        }
                    });
                    let gshown = if entry.1.is_empty() { "(any node)".to_string() } else { entry.1.clone() };
                    ui.add_enabled_ui(!entry.0.is_empty(), |ui| {
                        ComboBox::from_id_salt(("pve_ha_group", vmid)).selected_text(gshown).width(120.0).show_ui(ui, |ui| {
                            ui.selectable_value(&mut entry.1, String::new(), "(any node)");
                            for g in &state.pve.ha_groups {
                                ui.selectable_value(&mut entry.1, g.clone(), g);
                            }
                        });
                    });
                    let before = (cur.map(|h| h.state.clone()).unwrap_or_default(), cur.map(|h| h.group.clone()).unwrap_or_default());
                    let changed = *entry != before;
                    if ui.add_enabled(changed, egui::Button::new("Apply")).clicked() {
                        changes.push(HaChange {
                            vm_ref: vm.opaque_ref.clone(),
                            state: (!entry.0.is_empty()).then(|| entry.0.clone()),
                            group: entry.1.clone(),
                        });
                    }
                    ui.end_row();
                }
            });
        });
    });
    if !open {
        d.is_open = false;
    }
    changes
}
