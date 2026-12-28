//! Proxmox guest tools: options (start at boot, order, protection, tags),
//! clone, convert to template, move a disk to another storage, firewall.
//! Hardware, cloud-init, guest agent, disks and remote migration are in
//! `pve_guest_ext`.

use crate::ui::theme::Bold as _;
use super::pve_admin::PveDataCache;
use super::pve_guest_ext::{self as ext, GuestExt};
use super::pve_create::{node_names, storages};
use crate::model::ClusterState;
use crate::pve::admin::{self, CloneSpec, FwRule, GuestOptions};
use crate::pve::map::{parse_host_ref, parse_vm_ref};
use crate::xenapi::XenCommand;
use egui::{Color32, ComboBox, RichText, ScrollArea, Window};

#[derive(Default, Clone, Copy, PartialEq)]
pub enum Section {
    #[default]
    Options,
    Clone,
    MoveDisk,
    Firewall,
    Hardware,
    CloudInit,
    Agent,
    Disks,
    Remote,
}

#[derive(Default)]
pub struct PveGuestDialog {
    pub is_open: bool,
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) vmid: u64,
    pub(super) node: String,
    pub(super) ext: GuestExt,
    /// Reads sent while their answer is missing
    pub(super) asked: std::collections::HashSet<String>,
    is_template: bool,
    section: Section,
    /// Edited options (None until the configuration arrived)
    opts: Option<GuestOptions>,
    tags_text: String,
    order_text: String,
    up_text: String,
    down_text: String,
    clone: CloneSpec,
    newid_text: String,
    move_disk: String,
    move_storage: String,
    move_delete: bool,
    rule: FwRule,
    /// Action waiting for a second click
    pub(super) confirm: Option<(String, admin::Call)>,
    pub(super) error: Option<String>,
}

fn guest_key(kind: &str, vmid: u64) -> String {
    format!("g:{}:{}", kind, vmid)
}

impl PveGuestDialog {
    /// Open for a guest; returns the reads to send.
    pub fn open(&mut self, state: &ClusterState, vm_ref: &str, section: Section) -> Vec<XenCommand> {
        let Some(vm) = state.vms.iter().find(|v| v.opaque_ref == vm_ref) else { return Vec::new() };
        let Some((kind, vmid)) = parse_vm_ref(vm_ref) else { return Vec::new() };
        let node = parse_host_ref(&vm.host_ref).unwrap_or_default().to_string();
        *self = PveGuestDialog {
            is_open: true,
            name: vm.name_label.clone(),
            kind: kind.to_string(),
            vmid,
            node: node.clone(),
            is_template: vm.is_template,
            section,
            clone: CloneSpec {
                node: node.clone(),
                kind: kind.to_string(),
                vmid,
                newid: state.pve.next_vmid,
                name: format!("{}-clone", vm.name_label),
                target: node.clone(),
                full: !vm.is_template,
                ..Default::default()
            },
            newid_text: state.pve.next_vmid.to_string(),
            rule: FwRule { dir: "in".into(), action: "ACCEPT".into(), enable: true, proto: "tcp".into(), ..Default::default() },
            ..Default::default()
        };
        self.reads()
    }

    /// Ask for the convert-to-template confirmation at once.
    pub fn ask_template(&mut self) {
        if !self.is_template {
            self.confirm = Some((
                format!("Convert {} to a template? It can then only be cloned, not started (this cannot be undone).", self.name),
                admin::convert_to_template(&self.node, &self.kind, self.vmid),
            ));
        }
    }

    fn fw_base(&self) -> String {
        admin::guest_fw_base(&self.node, &self.kind, self.vmid)
    }

    fn reads(&self) -> Vec<XenCommand> {
        let key = guest_key(&self.kind, self.vmid);
        vec![
            XenCommand::PveQuery(admin::q_guest_config(&self.node, &self.kind, self.vmid)),
            XenCommand::PveQuery(admin::q_fw_options(&key, &self.fw_base())),
            XenCommand::PveQuery(admin::q_fw_rules(&key, &self.fw_base())),
        ]
    }

    fn with_config(&self, call: admin::Call) -> admin::Call {
        call.then(admin::q_guest_config(&self.node, &self.kind, self.vmid))
    }
}

pub fn render_pve_guest(ctx: &egui::Context, d: &mut PveGuestDialog, state: &ClusterState, cache: &mut PveDataCache) -> Vec<XenCommand> {
    let mut out = Vec::new();
    if !d.is_open {
        return out;
    }
    let mut open = true;
    let icon = if d.kind == "lxc" { "📦" } else { "💻" };
    Window::new(format!("🔧 Proxmox guest tools — {} {} ({})", icon, d.name, d.vmid))
        .id(egui::Id::new("pve_guest_tools"))
        .open(&mut open)
        .default_width(640.0)
        .default_height(460.0)
        .show(ctx, |ui| {
            let running = state.vms.iter().find(|v| parse_vm_ref(&v.opaque_ref) == Some((d.kind.as_str(), d.vmid))).map(|v| v.power_state == crate::model::VmPowerState::Running).unwrap_or(false);
            let qemu = d.kind == "qemu";
            ui.horizontal_wrapped(|ui| {
                let mut list = vec![(Section::Options, "⚙ Options"), (Section::Clone, "📋 Clone / template"), (Section::MoveDisk, "💾 Move disk"), (Section::Disks, "🗑 Unused / reassign disks")];
                if qemu {
                    list.extend([(Section::Hardware, "🖥 Hardware"), (Section::CloudInit, "☁ Cloud-init"), (Section::Agent, "💬 Guest agent")]);
                }
                list.extend([(Section::Firewall, "🔥 Firewall"), (Section::Remote, "🚚 Remote migration")]);
                for (s, label) in list {
                    if ui.selectable_label(d.section == s, label).clicked() {
                        d.section = s;
                        d.error = None;
                        d.confirm = None;
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("🔄").on_hover_text("Reload from Proxmox").clicked() {
                        d.opts = None;
                        d.ext = GuestExt::default();
                        d.asked.clear();
                        for q in ext::queries(d, running) {
                            cache.forget(&q.key);
                        }
                        for c in d.reads() {
                            if let XenCommand::PveQuery(q) = &c {
                                cache.forget(&q.key);
                            }
                            out.push(c);
                        }
                    }
                });
            });
            ui.separator();

            if let Some((question, call)) = d.confirm.clone() {
                ui.label(RichText::new(question).color(crate::ui::theme::rgb(190, 90, 0)).bold());
                ui.horizontal(|ui| {
                    if ui.button("Yes, continue").clicked() {
                        out.push(XenCommand::PveCall(call));
                        d.confirm = None;
                    }
                    if ui.button("Cancel").clicked() {
                        d.confirm = None;
                    }
                });
                ui.separator();
            }

            if d.section == Section::Agent {
                for q in ext::queries(d, running) {
                    if cache.get(&q.key).is_none() && d.asked.insert(q.key.clone()) {
                        out.push(XenCommand::PveQuery(q));
                    }
                }
            }
            let cfg_key = admin::q_guest_config(&d.node, &d.kind, d.vmid).key;
            match d.section {
                Section::Hardware => ext::hardware(ui, d, state, cache, &mut out),
                Section::CloudInit => ext::cloudinit(ui, d, state, cache, &mut out),
                Section::Agent => ext::agent(ui, d, running, cache, &mut out),
                Section::Disks => ext::disks(ui, d, state, cache),
                Section::Remote => ext::remote(ui, d, running),
                Section::Options => options(ui, d, cache, &cfg_key, &mut out),
                Section::Clone => clone_section(ui, d, state, &mut out),
                Section::MoveDisk => move_section(ui, d, state, cache, &cfg_key, &mut out),
                Section::Firewall => firewall(ui, d, cache, &mut out),
            }
            if let Some(e) = &d.error {
                ui.add_space(6.0);
                ui.label(RichText::new(format!("⚠ {}", e)).color(crate::ui::theme::rgb(200, 40, 40)));
            }
        });
    if !open {
        d.is_open = false;
    }
    out
}

fn loading(ui: &mut egui::Ui, cache: &PveDataCache, key: &str) -> bool {
    match cache.get(key) {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Reading from Proxmox...");
            });
            true
        }
        Some(Err(e)) => {
            ui.label(RichText::new(format!("⚠ {}", e)).color(crate::ui::theme::rgb(200, 40, 40)));
            true
        }
        Some(Ok(_)) => false,
    }
}

fn opt_num(s: &str) -> Result<Option<u32>, String> {
    let s = s.trim();
    if s.is_empty() {
        Ok(None)
    } else {
        s.parse().map(Some).map_err(|_| format!("'{}' is not a number", s))
    }
}

fn options(ui: &mut egui::Ui, d: &mut PveGuestDialog, cache: &mut PveDataCache, key: &str, out: &mut Vec<XenCommand>) {
    if loading(ui, cache, key) {
        return;
    }
    if d.opts.is_none() {
        let o = GuestOptions::from_config(cache.ok(key).unwrap_or(&serde_json::Value::Null));
        d.tags_text = o.tags.join(" ");
        d.order_text = o.order.map(|n| n.to_string()).unwrap_or_default();
        d.up_text = o.up.map(|n| n.to_string()).unwrap_or_default();
        d.down_text = o.down.map(|n| n.to_string()).unwrap_or_default();
        d.opts = Some(o);
    }
    let Some(mut opts) = d.opts.take() else { return };
    let o = &mut opts;
    let mut reload = false;
    egui::Grid::new("pve_guest_opts").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
        ui.label("Start at boot");
        crate::ui::theme::checkbox(ui, &mut o.onboot, "start this guest when its node boots");
        ui.end_row();
        ui.label("Start order");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut d.order_text).desired_width(50.0).hint_text("any"));
            ui.label("then wait");
            ui.add(egui::TextEdit::singleline(&mut d.up_text).desired_width(50.0));
            ui.label("s; shutdown timeout");
            ui.add(egui::TextEdit::singleline(&mut d.down_text).desired_width(50.0));
            ui.label("s");
        });
        ui.end_row();
        ui.label("Protection");
        crate::ui::theme::checkbox(ui, &mut o.protection, "block deletion of the guest and its disks");
        ui.end_row();
        ui.label("Tags");
        ui.add(egui::TextEdit::singleline(&mut d.tags_text).desired_width(320.0).hint_text("prod web (separated by spaces)"));
        ui.end_row();
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button("💾 Apply").clicked() {
            let r = (|| {
                o.tags = admin::parse_tags(&d.tags_text);
                o.order = opt_num(&d.order_text)?;
                o.up = opt_num(&d.up_text)?;
                o.down = opt_num(&d.down_text)?;
                admin::set_options(&d.node, &d.kind, d.vmid, o)
            })();
            match r {
                Ok(c) => {
                    out.push(XenCommand::PveCall(c.then(admin::q_guest_config(&d.node, &d.kind, d.vmid))));
                    d.error = None;
                    reload = true;
                }
                Err(e) => d.error = Some(e),
            }
        }
        if !d.is_template && ui.button("📋 Convert to template...").clicked() {
            d.ask_template();
        }
    });
    if reload {
        // shown as loading until the re-read configuration arrives
        cache.forget(key);
    } else {
        d.opts = Some(opts);
    }
}

fn clone_section(ui: &mut egui::Ui, d: &mut PveGuestDialog, state: &ClusterState, out: &mut Vec<XenCommand>) {
    if d.is_template {
        ui.label("This is a template: a linked clone shares its disks (fast, little space); a full clone is independent.");
    } else {
        ui.label("Full copy of the guest (its disks are copied). Linked clones are only possible from a template.");
    }
    ui.add_space(6.0);
    let content = if d.kind == "lxc" { "rootdir" } else { "images" };
    egui::Grid::new("pve_clone").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
        ui.label("New VMID");
        ui.add(egui::TextEdit::singleline(&mut d.newid_text).desired_width(80.0));
        ui.end_row();
        ui.label("Name");
        ui.add(egui::TextEdit::singleline(&mut d.clone.name).desired_width(260.0));
        ui.end_row();
        ui.label("Target node");
        ComboBox::from_id_salt("pve_clone_node").selected_text(d.clone.target.clone()).show_ui(ui, |ui| {
            for n in node_names(state) {
                ui.selectable_value(&mut d.clone.target, n.clone(), n);
            }
        });
        ui.end_row();
        ui.label("Mode");
        ui.horizontal(|ui| {
            ui.radio_value(&mut d.clone.full, true, "Full clone");
            ui.add_enabled_ui(d.is_template, |ui| {
                ui.radio_value(&mut d.clone.full, false, "Linked clone");
            });
        });
        ui.end_row();
        ui.label("Target storage");
        ui.add_enabled_ui(d.clone.full, |ui| {
            let shown = if d.clone.storage.is_empty() { "same as source".to_string() } else { d.clone.storage.clone() };
            ComboBox::from_id_salt("pve_clone_storage").selected_text(shown).show_ui(ui, |ui| {
                ui.selectable_value(&mut d.clone.storage, String::new(), "same as source");
                for s in storages(state, &d.clone.target, content) {
                    ui.selectable_value(&mut d.clone.storage, s.clone(), s);
                }
            });
        });
        ui.end_row();
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button("📋 Clone").clicked() {
            let r = d.newid_text.trim().parse::<u64>().map_err(|_| "the new VMID must be a number".to_string()).and_then(|id| {
                if state.vms.iter().any(|v| parse_vm_ref(&v.opaque_ref).map(|x| x.1) == Some(id)) {
                    return Err(format!("VMID {} is already in use", id));
                }
                admin::clone(&CloneSpec { newid: id, ..d.clone.clone() })
            });
            match r {
                Ok(c) => {
                    out.push(XenCommand::PveCall(c));
                    d.error = None;
                    d.is_open = false;
                }
                Err(e) => d.error = Some(e),
            }
        }
        if !d.is_template && ui.button("Convert to template...").clicked() {
            d.ask_template();
        }
    });
}

fn move_section(ui: &mut egui::Ui, d: &mut PveGuestDialog, state: &ClusterState, cache: &PveDataCache, key: &str, out: &mut Vec<XenCommand>) {
    if loading(ui, cache, key) {
        return;
    }
    let disks = admin::movable_disks(&d.kind, cache.ok(key).unwrap_or(&serde_json::Value::Null));
    if disks.is_empty() {
        ui.label("No movable disk.");
        return;
    }
    if !disks.iter().any(|(k, _)| *k == d.move_disk) {
        d.move_disk = disks[0].0.clone();
    }
    ui.label(if d.kind == "lxc" { "Containers must be stopped to move a volume." } else { "Running VMs move their disks online." });
    ui.add_space(6.0);
    let content = if d.kind == "lxc" { "rootdir" } else { "images" };
    let current_storage = disks.iter().find(|(k, _)| *k == d.move_disk).and_then(|(_, v)| v.split(':').next()).unwrap_or("").to_string();
    egui::Grid::new("pve_move").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
        ui.label("Disk");
        ComboBox::from_id_salt("pve_move_disk").selected_text(d.move_disk.clone()).width(360.0).show_ui(ui, |ui| {
            for (k, v) in &disks {
                ui.selectable_value(&mut d.move_disk, k.clone(), format!("{} — {}", k, v));
            }
        });
        ui.end_row();
        ui.label("From");
        ui.label(&current_storage);
        ui.end_row();
        ui.label("To storage");
        ComboBox::from_id_salt("pve_move_storage").selected_text(d.move_storage.clone()).show_ui(ui, |ui| {
            for s in storages(state, &d.node, content).into_iter().filter(|s| *s != current_storage) {
                ui.selectable_value(&mut d.move_storage, s.clone(), s);
            }
        });
        ui.end_row();
        ui.label("");
        crate::ui::theme::checkbox(ui, &mut d.move_delete, "delete the source copy afterwards (otherwise it stays as an unused disk)");
        ui.end_row();
    });
    ui.add_space(8.0);
    if ui.add_enabled(!d.move_storage.is_empty() && d.move_storage != current_storage, egui::Button::new("💾 Move")).clicked() {
        let c = admin::move_disk(&d.node, &d.kind, d.vmid, &d.move_disk, &d.move_storage, d.move_delete);
        out.push(XenCommand::PveCall(d.with_config(c)));
    }
}

fn firewall(ui: &mut egui::Ui, d: &mut PveGuestDialog, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let key = guest_key(&d.kind, d.vmid);
    let base = d.fw_base();
    let opt_q = admin::q_fw_options(&key, &base);
    let rules_q = admin::q_fw_rules(&key, &base);
    ui.label(RichText::new("The guest firewall acts only on NICs with 'firewall=1' and when the cluster firewall is enabled.").small().color(crate::ui::theme::map(Color32::GRAY)));
    if !loading(ui, cache, &opt_q.key) {
        let enabled = cache.ok(&opt_q.key).map(|v| v.get("enable").map(|e| e.as_u64() == Some(1) || e.as_str() == Some("1")).unwrap_or(false)).unwrap_or(false);
        ui.horizontal(|ui| {
            ui.label(if enabled { RichText::new("🔥 Firewall enabled").color(crate::ui::theme::rgb(30, 150, 60)) } else { RichText::new("Firewall disabled").color(crate::ui::theme::map(Color32::GRAY)) });
            if ui.button(if enabled { "Disable" } else { "Enable" }).clicked() {
                out.push(XenCommand::PveCall(admin::fw_enable(&base, !enabled).then(opt_q.clone())));
            }
        });
    }
    ui.separator();
    if loading(ui, cache, &rules_q.key) {
        return;
    }
    let rules = admin::parse_fw_rules(cache.ok(&rules_q.key).unwrap_or(&serde_json::Value::Null));
    ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
        egui::Grid::new("pve_fw_rules").num_columns(8).striped(true).spacing([10.0, 4.0]).show(ui, |ui| {
            for h in ["#", "On", "Dir", "Action", "Proto / macro", "Source", "Dest : port", ""] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for r in &rules {
                ui.label(r.pos.to_string());
                let mut on = r.enable;
                if crate::ui::theme::checkbox(ui, &mut on, "").changed() {
                    out.push(XenCommand::PveCall(admin::fw_rule_toggle(&base, r.pos, on).then(rules_q.clone())));
                }
                ui.label(&r.dir);
                ui.label(&r.action);
                ui.label(if r.macro_.is_empty() { r.proto.clone() } else { r.macro_.clone() });
                ui.label(if r.source.is_empty() { "any".into() } else { r.source.clone() });
                ui.label(format!("{}{}", if r.dest.is_empty() { "any" } else { r.dest.as_str() }, if r.dport.is_empty() { String::new() } else { format!(" : {}", r.dport) }))
                    .on_hover_text(&r.comment);
                if ui.small_button("🗑").on_hover_text("Delete rule").clicked() {
                    d.confirm = Some((format!("Delete firewall rule {}?", r.pos), admin::fw_rule_delete(&base, r.pos).then(rules_q.clone())));
                }
                ui.end_row();
            }
        });
        if rules.is_empty() {
            ui.label(RichText::new("No rules.").color(crate::ui::theme::map(Color32::GRAY)));
        }
    });
    ui.separator();
    ui.label(RichText::new("New rule").bold());
    ui.horizontal_wrapped(|ui| {
        ComboBox::from_id_salt("fw_dir").selected_text(d.rule.dir.clone()).width(50.0).show_ui(ui, |ui| {
            for x in ["in", "out"] {
                ui.selectable_value(&mut d.rule.dir, x.to_string(), x);
            }
        });
        ComboBox::from_id_salt("fw_act").selected_text(d.rule.action.clone()).width(80.0).show_ui(ui, |ui| {
            for x in ["ACCEPT", "DROP", "REJECT"] {
                ui.selectable_value(&mut d.rule.action, x.to_string(), x);
            }
        });
        ComboBox::from_id_salt("fw_proto").selected_text(if d.rule.proto.is_empty() { "any".to_string() } else { d.rule.proto.clone() }).width(60.0).show_ui(ui, |ui| {
            for x in ["", "tcp", "udp", "icmp"] {
                ui.selectable_value(&mut d.rule.proto, x.to_string(), if x.is_empty() { "any" } else { x });
            }
        });
        ui.add(egui::TextEdit::singleline(&mut d.rule.source).desired_width(110.0).hint_text("source (any)"));
        ui.add(egui::TextEdit::singleline(&mut d.rule.dport).desired_width(70.0).hint_text("port"));
        ui.add(egui::TextEdit::singleline(&mut d.rule.comment).desired_width(120.0).hint_text("comment"));
        if ui.button("➕ Add").clicked() {
            match admin::fw_rule_add(&base, &d.rule) {
                Ok(c) => {
                    out.push(XenCommand::PveCall(c.then(rules_q.clone())));
                    d.error = None;
                }
                Err(e) => d.error = Some(e),
            }
        }
    });
}
