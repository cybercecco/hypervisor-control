//! New VM wizard (XCP-ng): a VM is always made from a template, like
//! XenCenter does. Custom templates are cloned (fast clone) or copied to an
//! SR; built-in templates get their disks from VM.provision and an empty DVD
//! drive for the install ISO.
use crate::ui::theme::Bold as _;
use egui::{RichText, Window};

use crate::model::{ClusterState, VmRecord};
use crate::xenapi::NewVmSpec;

const GIB: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub struct NewVmDialog {
    pub is_open: bool,
    pub template_ref: String,
    pub filter: String,
    pub name: String,
    pub description: String,
    /// Home server; empty: any host
    pub affinity: String,
    pub vcpus: u32,
    pub memory_gib: f64,
    /// SR for the disks; empty: the template's / pool default SR
    pub sr_ref: String,
    pub full_copy: bool,
    /// Network for a first interface when the template has none
    pub network_ref: String,
    pub start: bool,
}

pub enum NewVmAction {
    None,
    Create(Box<NewVmSpec>),
    Cancel,
}

impl NewVmDialog {
    /// Open the wizard, with `template` already chosen when given.
    pub fn open_with(&mut self, state: &ClusterState, template: Option<&str>) {
        *self = Self {
            is_open: true,
            start: false,
            sr_ref: crate::ui::tabs::storage::default_disk_sr(state).unwrap_or_default(),
            network_ref: default_network(state),
            ..Default::default()
        };
        let first = template
            .map(str::to_string)
            .or_else(|| templates(state).first().map(|t| t.opaque_ref.clone()));
        if let Some(t) = first {
            self.pick(state, &t);
        }
    }

    /// Choose a template and take its settings as the starting values.
    fn pick(&mut self, state: &ClusterState, tpl_ref: &str) {
        let Some(t) = state.vms.iter().find(|v| v.opaque_ref == tpl_ref) else { return };
        self.template_ref = t.opaque_ref.clone();
        self.vcpus = t.vcpus.max(1);
        let mem = if t.memory_static_max > 0 { t.memory_static_max } else { t.memory_dynamic_max };
        self.memory_gib = ((mem as f64 / GIB as f64) * 4.0).round().max(1.0) / 4.0;
        if self.name.trim().is_empty() || self.name.starts_with("New VM") {
            self.name = format!("New VM ({})", t.name_label);
        }
        self.full_copy = false;
    }
}

/// Templates of the pool: custom ones first, then built-in, each by name.
pub fn templates(state: &ClusterState) -> Vec<&VmRecord> {
    let mut v: Vec<&VmRecord> = state.vms.iter().filter(|v| v.is_template).collect();
    v.sort_by_key(|t| (t.is_default_template, t.name_label.to_lowercase()));
    v
}

/// The network with a physical interface on the master, else the first one.
fn default_network(state: &ClusterState) -> String {
    let master = &state.pool.master_host_ref;
    state
        .pifs
        .iter()
        .find(|p| &p.host_ref == master && !p.network_ref.is_empty())
        .map(|p| p.network_ref.clone())
        .or_else(|| state.networks.first().map(|n| n.opaque_ref.clone()))
        .unwrap_or_default()
}

pub fn render_new_vm_dialog(ctx: &egui::Context, dialog: &mut NewVmDialog, state: &ClusterState) -> NewVmAction {
    if !dialog.is_open {
        return NewVmAction::None;
    }
    let mut action = NewVmAction::None;
    let mut open = true;
    let all = templates(state);
    let tpl = all.iter().find(|t| t.opaque_ref == dialog.template_ref).copied();
    let tpl_has_vif = tpl.is_some_and(|t| state.vifs.iter().any(|v| v.vm_ref == t.opaque_ref));
    let mut picked: Option<String> = None;

    Window::new("New VM")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            if all.is_empty() {
                ui.label("This pool reports no templates.");
                return;
            }
            ui.label(RichText::new("1. Template").bold());
            ui.add(egui::TextEdit::singleline(&mut dialog.filter).hint_text("Search templates...").desired_width(f32::INFINITY));
            let q = dialog.filter.trim().to_lowercase();
            egui::ScrollArea::vertical().max_height(170.0).id_salt("tpl_list").show(ui, |ui| {
                let mut last_kind: Option<bool> = None;
                for t in all.iter().filter(|t| q.is_empty() || t.name_label.to_lowercase().contains(&q)) {
                    if last_kind != Some(t.is_default_template) {
                        last_kind = Some(t.is_default_template);
                        ui.label(RichText::new(if t.is_default_template { "Built-in templates" } else { "Custom templates" })
                            .size(11.0).color(crate::ui::theme::rgb(110, 120, 135)));
                    }
                    let label = if t.is_default_template {
                        t.name_label.clone()
                    } else {
                        format!("📋 {}  ({:.0} GB disks)", t.name_label, t.disk_size_bytes as f64 / GIB as f64)
                    };
                    if ui.selectable_label(t.opaque_ref == dialog.template_ref, label).on_hover_text(&t.name_description).clicked() {
                        picked = Some(t.opaque_ref.clone());
                    }
                }
            });
            ui.add_space(6.0);
            ui.separator();

            ui.label(RichText::new("2. Settings").bold());
            egui::Grid::new("new_vm_grid").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                ui.label("Name:");
                ui.add(egui::TextEdit::singleline(&mut dialog.name).desired_width(320.0));
                ui.end_row();
                ui.label("Description:");
                ui.add(egui::TextEdit::singleline(&mut dialog.description).desired_width(320.0));
                ui.end_row();
                ui.label("Home server:");
                egui::ComboBox::from_id_salt("new_vm_host")
                    .selected_text(state.hosts.iter().find(|h| h.opaque_ref == dialog.affinity).map(|h| h.name_label.as_str()).unwrap_or("Any server in the pool"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut dialog.affinity, String::new(), "Any server in the pool");
                        for h in &state.hosts {
                            ui.selectable_value(&mut dialog.affinity, h.opaque_ref.clone(), &h.name_label);
                        }
                    });
                ui.end_row();
                ui.label("vCPUs:");
                ui.add(egui::DragValue::new(&mut dialog.vcpus).range(1..=64));
                ui.end_row();
                ui.label("Memory:");
                ui.add(egui::DragValue::new(&mut dialog.memory_gib).range(0.25..=1024.0).speed(0.25).suffix(" GiB"));
                ui.end_row();
                ui.label("Disks on:");
                egui::ComboBox::from_id_salt("new_vm_sr")
                    .selected_text(state.srs.iter().find(|s| s.opaque_ref == dialog.sr_ref).map(|s| s.name_label.as_str()).unwrap_or("Template default"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut dialog.sr_ref, String::new(), "Template default");
                        for sr in state.srs.iter().filter(|s| crate::ui::tabs::storage::sr_holds_disks(s)) {
                            let free = sr.physical_size_bytes.saturating_sub(sr.physical_utilisation_bytes) as f64 / GIB as f64;
                            ui.selectable_value(&mut dialog.sr_ref, sr.opaque_ref.clone(), format!("{} ({}, {:.0} GB free)", sr.name_label, sr.sr_type, free));
                        }
                    });
                ui.end_row();
                if tpl.is_some_and(|t| !t.is_default_template) {
                    ui.label("Disk copy:");
                    ui.vertical(|ui| {
                        ui.radio_value(&mut dialog.full_copy, false, "Fast clone (shares the template's disks)");
                        ui.add_enabled(!dialog.sr_ref.is_empty(), egui::RadioButton::new(dialog.full_copy, "Full copy on the chosen SR"))
                            .on_disabled_hover_text("Choose an SR for the disks first")
                            .clicked()
                            .then(|| dialog.full_copy = true);
                    });
                    ui.end_row();
                }
                if !tpl_has_vif {
                    ui.label("Network:");
                    egui::ComboBox::from_id_salt("new_vm_net")
                        .selected_text(state.networks.iter().find(|n| n.opaque_ref == dialog.network_ref).map(|n| n.name_label.as_str()).unwrap_or("No network interface"))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut dialog.network_ref, String::new(), "No network interface");
                            for n in &state.networks {
                                ui.selectable_value(&mut dialog.network_ref, n.opaque_ref.clone(), &n.name_label);
                            }
                        });
                    ui.end_row();
                }
                ui.label("");
                crate::ui::theme::checkbox(ui, &mut dialog.start, "Start the VM when it is created");
                ui.end_row();
            });
            if tpl.is_some_and(|t| t.is_default_template) {
                ui.label(RichText::new("Built-in template: the VM gets empty disks and an empty DVD drive. Insert the install ISO from the Storage tab, then start it.")
                    .size(11.0).color(crate::ui::theme::rgb(110, 120, 135)));
            }
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                let ok = tpl.is_some() && !dialog.name.trim().is_empty();
                if ui.add_enabled(ok, egui::Button::new(RichText::new("Create VM").bold())).clicked() {
                    let t = tpl.unwrap();
                    let sr_uuid = state.srs.iter().find(|s| s.opaque_ref == dialog.sr_ref).map(|s| s.uuid.clone()).unwrap_or_default();
                    action = NewVmAction::Create(Box::new(NewVmSpec {
                        template_ref: t.opaque_ref.clone(),
                        is_default_template: t.is_default_template,
                        name: dialog.name.trim().to_string(),
                        description: dialog.description.trim().to_string(),
                        affinity: dialog.affinity.clone(),
                        vcpus: Some(dialog.vcpus),
                        memory_bytes: Some((dialog.memory_gib * GIB as f64) as u64),
                        sr_ref: dialog.sr_ref.clone(),
                        sr_uuid,
                        full_copy: dialog.full_copy && !dialog.sr_ref.is_empty(),
                        network_ref: if tpl_has_vif { String::new() } else { dialog.network_ref.clone() },
                        start: dialog.start,
                    }));
                    dialog.is_open = false;
                }
                if ui.button("Cancel").clicked() {
                    action = NewVmAction::Cancel;
                    dialog.is_open = false;
                }
            });
        });
    if let Some(r) = picked {
        dialog.pick(state, &r);
    }
    if !open {
        dialog.is_open = false;
        action = NewVmAction::Cancel;
    }
    action
}
