//! New VM / container on a Proxmox VE cluster.

use crate::ui::theme::Bold as _;
use crate::model::ClusterState;
use crate::pve::map::{parse_host_ref, parse_sr_ref};
use crate::pve::CreateSpec;
use egui::{Color32, ComboBox, RichText, Window};

#[derive(Default)]
pub struct PveCreateDialog {
    pub is_open: bool,
    pub spec: CreateSpec,
    pub error: Option<String>,
}

const OSTYPES: [(&str, &str); 6] = [
    ("l26", "Linux (kernel 2.6+)"),
    ("win11", "Windows 11 / Server 2022+"),
    ("win10", "Windows 10 / Server 2016-2019"),
    ("win8", "Windows 8 / Server 2012"),
    ("solaris", "Solaris"),
    ("other", "Other"),
];

/// Storages usable on `node` for `content` ("images" for VM disks, "rootdir" for containers).
pub fn storages(state: &ClusterState, node: &str, content: &str) -> Vec<String> {
    let mut v: Vec<String> = state
        .srs
        .iter()
        .filter(|s| s.name_description.split(',').any(|c| c == content))
        .filter_map(|s| {
            let (n, st) = parse_sr_ref(&s.opaque_ref)?;
            (n.as_deref().is_none_or(|n| n == node)).then_some(st)
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

pub fn node_names(state: &ClusterState) -> Vec<String> {
    state.hosts.iter().filter(|h| h.enabled).filter_map(|h| parse_host_ref(&h.opaque_ref).map(String::from)).collect()
}

impl PveCreateDialog {
    pub fn open_for(&mut self, state: &ClusterState, container: bool) {
        let node = state
            .hosts
            .iter()
            .find(|h| h.is_master)
            .and_then(|h| parse_host_ref(&h.opaque_ref))
            .map(String::from)
            .or_else(|| node_names(state).into_iter().next())
            .unwrap_or_default();
        let content = if container { "rootdir" } else { "images" };
        self.spec = CreateSpec {
            container,
            storage: storages(state, &node, content).into_iter().next().unwrap_or_default(),
            node,
            vmid: state.pve.next_vmid,
            name: String::new(),
            cores: 2,
            memory_mb: if container { 1024 } else { 4096 },
            disk_gb: if container { 8 } else { 32 },
            media: String::new(),
            bridge: state.networks.first().map(|n| n.bridge.clone()).unwrap_or_default(),
            ostype: "l26".into(),
            password: String::new(),
            start: false,
        };
        self.error = None;
        self.is_open = true;
    }
}

/// Valid DNS name for a guest (Proxmox rejects others).
fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 63
        && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        && !n.starts_with('-')
        && !n.ends_with('-')
}

pub fn render_pve_create(ctx: &egui::Context, d: &mut PveCreateDialog, state: &ClusterState) -> Option<CreateSpec> {
    if !d.is_open {
        return None;
    }
    let mut result = None;
    let mut open = true;
    let title = if d.spec.container { "📦 New Proxmox container" } else { "💻 New Proxmox VM" };
    Window::new(title).open(&mut open).collapsible(false).resizable(false).default_width(520.0).show(ctx, |ui| {
        ui.horizontal(|ui| {
            let was = d.spec.container;
            ui.radio_value(&mut d.spec.container, false, "QEMU virtual machine");
            ui.radio_value(&mut d.spec.container, true, "LXC container");
            if was != d.spec.container {
                d.open_for(state, d.spec.container);
            }
        });
        ui.add_space(6.0);
        let nodes = node_names(state);
        let content = if d.spec.container { "rootdir" } else { "images" };
        egui::Grid::new("pve_create_grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label("Node:");
            ComboBox::from_id_salt("pve_create_node").selected_text(&d.spec.node).show_ui(ui, |ui| {
                for n in &nodes {
                    ui.selectable_value(&mut d.spec.node, n.clone(), n);
                }
            });
            ui.end_row();

            ui.label("VMID:");
            ui.add(egui::DragValue::new(&mut d.spec.vmid).range(100..=999_999_999));
            ui.end_row();

            ui.label(if d.spec.container { "Hostname:" } else { "Name:" });
            ui.add(egui::TextEdit::singleline(&mut d.spec.name).hint_text("letters, digits, '-' and '.'").desired_width(260.0));
            ui.end_row();

            ui.label("CPU cores:");
            ui.add(egui::DragValue::new(&mut d.spec.cores).range(1..=128));
            ui.end_row();

            ui.label("Memory (MB):");
            ui.add(egui::DragValue::new(&mut d.spec.memory_mb).range(64..=4_194_304).speed(64));
            ui.end_row();

            ui.label(if d.spec.container { "Root disk:" } else { "Disk:" });
            ui.horizontal(|ui| {
                ComboBox::from_id_salt("pve_create_storage").selected_text(&d.spec.storage).width(180.0).show_ui(ui, |ui| {
                    for s in storages(state, &d.spec.node, content) {
                        ui.selectable_value(&mut d.spec.storage, s.clone(), s);
                    }
                });
                ui.add(egui::DragValue::new(&mut d.spec.disk_gb).range(1..=65_536).suffix(" GB"));
            });
            ui.end_row();

            let media: Vec<&crate::pve::extra::Volume> = if d.spec.container { state.pve.ct_templates.iter().collect() } else { state.pve.isos.iter().collect() };
            ui.label(if d.spec.container { "Template:" } else { "ISO image:" });
            let label = if d.spec.media.is_empty() { if d.spec.container { "— select —".to_string() } else { "(none)".to_string() } } else { d.spec.media.clone() };
            ComboBox::from_id_salt("pve_create_media").selected_text(label).width(320.0).show_ui(ui, |ui| {
                if !d.spec.container {
                    ui.selectable_value(&mut d.spec.media, String::new(), "(none)");
                }
                for m in media {
                    ui.selectable_value(&mut d.spec.media, m.volid.clone(), &m.volid);
                }
            });
            ui.end_row();

            if !d.spec.container {
                ui.label("Guest OS:");
                let cur = OSTYPES.iter().find(|(k, _)| *k == d.spec.ostype).map(|(_, l)| *l).unwrap_or("Linux");
                ComboBox::from_id_salt("pve_create_ostype").selected_text(cur).show_ui(ui, |ui| {
                    for (k, l) in OSTYPES {
                        ui.selectable_value(&mut d.spec.ostype, k.to_string(), l);
                    }
                });
                ui.end_row();
            }

            ui.label("Network bridge:");
            ComboBox::from_id_salt("pve_create_bridge").selected_text(&d.spec.bridge).show_ui(ui, |ui| {
                ui.selectable_value(&mut d.spec.bridge, String::new(), "(no network)");
                for n in &state.networks {
                    ui.selectable_value(&mut d.spec.bridge, n.bridge.clone(), &n.bridge);
                }
            });
            ui.end_row();

            if d.spec.container {
                ui.label("Root password:");
                ui.add(egui::TextEdit::singleline(&mut d.spec.password).password(true).hint_text("sent once, not saved").desired_width(260.0));
                ui.end_row();
            }
        });
        crate::ui::theme::checkbox(ui, &mut d.spec.start, "Start after creation");
        if d.spec.container {
            ui.label(RichText::new("Unprivileged container, IPv4 by DHCP.").small().color(crate::ui::theme::map(Color32::GRAY)));
        }
        if let Some(e) = &d.error {
            ui.colored_label(crate::ui::theme::rgb(200, 40, 40), e);
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Create").bold()).clicked() {
                let s = &d.spec;
                d.error = if !valid_name(&s.name) {
                    Some("Enter a valid name (letters, digits, '-' and '.').".into())
                } else if s.storage.is_empty() {
                    Some("Choose a storage.".into())
                } else if s.container && s.media.is_empty() {
                    Some("Choose a container template.".into())
                } else if state.vms.iter().any(|v| v.uuid.ends_with(&format!("-{}", s.vmid))) {
                    Some(format!("VMID {} is already used.", s.vmid))
                } else {
                    None
                };
                if d.error.is_none() {
                    result = Some(std::mem::take(&mut d.spec));
                    d.is_open = false;
                }
            }
            if ui.button("Cancel").clicked() {
                d.spec.password.clear();
                d.is_open = false;
            }
        });
    });
    if !open {
        d.spec.password.clear();
        d.is_open = false;
    }
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn names() {
        assert!(super::valid_name("web-01.lab"));
        assert!(!super::valid_name("web 01"));
        assert!(!super::valid_name("-web"));
        assert!(!super::valid_name(""));
    }
}
