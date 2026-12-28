//! Proxmox administration window: node updates, services, syslog,
//! certificates, replication, resource pools, Ceph, cluster firewall,
//! downloads to a storage. Plus the cache of the answers to `PveQuery`.
//! Node, storage and cluster sections live in `pve_admin_node`,
//! `pve_admin_storage` and `pve_admin_cluster`.

use crate::ui::theme::Bold as _;
use super::pve_admin_cluster::{self as cl, ClusterUi};
use super::pve_admin_node::{self as nd, NodeUi};
use super::pve_admin_storage::{self as sto, StorageUi};
use super::pve_create::{node_names, storages};
use crate::model::ClusterState;
use crate::pve::admin::{self, Query};
use crate::pve::map::{fmt_unix, parse_vm_ref};
use crate::xenapi::XenCommand;
use egui::{Color32, ComboBox, RichText, ScrollArea, Window};
use serde_json::Value;
use std::collections::HashMap;

/// Answers to `PveQuery`, for the pool shown in the detail tabs.
#[derive(Default)]
pub struct PveDataCache {
    slot: u64,
    data: HashMap<String, Result<Value, String>>,
}

impl PveDataCache {
    /// Forget everything when another pool becomes active.
    pub fn use_slot(&mut self, slot: u64) {
        if self.slot != slot {
            self.slot = slot;
            self.data.clear();
        }
    }
    pub fn put(&mut self, key: String, data: Result<Value, String>) {
        self.data.insert(key, data);
    }
    /// None = still loading
    pub fn get(&self, key: &str) -> Option<&Result<Value, String>> {
        self.data.get(key)
    }
    /// Drop an answer (shown as loading until the next one arrives).
    pub fn forget(&mut self, key: &str) {
        self.data.remove(key);
    }
    pub fn ok(&self, key: &str) -> Option<&Value> {
        self.data.get(key).and_then(|r| r.as_ref().ok())
    }
    /// Query, marking it as loading (an old answer stays shown until then)
    pub(super) fn ask(&mut self, q: Query, out: &mut Vec<XenCommand>) {
        out.push(XenCommand::PveQuery(q));
    }
    /// Query once (when nothing is cached yet).
    fn ensure(&mut self, q: Query, out: &mut Vec<XenCommand>, asked: &mut std::collections::HashSet<String>) {
        if !self.data.contains_key(&q.key) && asked.insert(q.key.clone()) {
            self.ask(q, out);
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
pub enum Section {
    #[default]
    Updates,
    Services,
    Syslog,
    Certificates,
    Disks,
    System,
    Network,
    Bulk,
    Download,
    Content,
    Storages,
    Replication,
    Pools,
    Ha,
    Access,
    Sdn,
    Firewall,
    Notify,
    Mappings,
    Ceph,
    ClusterLog,
    Options,
    Tasks,
}

const NODE_SECTIONS: [(Section, &str); 9] = [
    (Section::Updates, "⬆ Updates"),
    (Section::Services, "⚙ Services"),
    (Section::Syslog, "📜 Syslog"),
    (Section::Certificates, "🔐 Certificates"),
    (Section::Disks, "💽 Disks"),
    (Section::System, "🕒 DNS / time / hosts"),
    (Section::Network, "🔌 Network"),
    (Section::Bulk, "▶ Bulk actions"),
    (Section::Download, "📥 Download URL"),
];
const STORAGE_SECTIONS: [(Section, &str); 2] = [(Section::Content, "🗄 Content"), (Section::Storages, "📦 Storages")];
const CLUSTER_SECTIONS: [(Section, &str); 12] = [
    (Section::Replication, "🔁 Replication"),
    (Section::Pools, "📂 Pools"),
    (Section::Ha, "🛡 HA"),
    (Section::Access, "👤 Access"),
    (Section::Sdn, "🕸 SDN"),
    (Section::Firewall, "🔥 Firewall"),
    (Section::Notify, "🔔 Notifications / metrics"),
    (Section::Mappings, "🔗 Mappings"),
    (Section::Ceph, "🐙 Ceph"),
    (Section::ClusterLog, "📋 Cluster log"),
    (Section::Options, "🛠 Options"),
    (Section::Tasks, "⏱ Tasks"),
];

#[derive(Default)]
pub struct PveAdminDialog {
    pub is_open: bool,
    section: Section,
    pub(super) node: String,
    /// User of this connection (cannot be deleted from here)
    pub current_user: String,
    /// Node whose upgrade shell main.rs must open
    pub upgrade_shell: Option<String>,
    pub(super) node_ui: NodeUi,
    pub(super) storage_ui: StorageUi,
    pub(super) cluster_ui: ClusterUi,
    /// Queries already sent while their answer is missing (no resend each frame)
    asked: std::collections::HashSet<String>,
    syslog_filter: String,
    // replication form
    repl_vm: String,
    repl_target: String,
    repl_schedule: String,
    repl_rate: String,
    // pools
    pool_sel: String,
    pool_new: String,
    pool_comment: String,
    pool_add_vm: String,
    // download
    dl_url: String,
    dl_name: String,
    dl_storage: String,
    dl_content: String,
    pub(super) confirm: Option<(String, admin::Call)>,
    pub(super) error: Option<String>,
}

impl PveAdminDialog {
    /// Open on `node` (None = the node shown before, or the first one).
    pub fn open(&mut self, state: &ClusterState, node: Option<&str>, section: Option<Section>) {
        let nodes = node_names(state);
        match node {
            Some(n) => self.node = n.to_string(),
            None if !nodes.contains(&self.node) => self.node = nodes.first().cloned().unwrap_or_default(),
            None => {}
        }
        if let Some(s) = section {
            self.section = s;
        }
        if self.repl_schedule.is_empty() {
            self.repl_schedule = "*/15".into();
        }
        if self.dl_content.is_empty() {
            self.dl_content = "iso".into();
        }
        self.asked.clear();
        self.confirm = None;
        self.error = None;
        self.is_open = true;
    }

    /// An answer arrived: it may be asked again later.
    pub fn on_data(&mut self, key: &str) {
        self.asked.remove(key);
    }
}

pub(super) fn red(t: impl Into<String>) -> RichText {
    RichText::new(t.into()).color(crate::ui::theme::rgb(200, 40, 40))
}

pub(super) fn green(t: impl Into<String>) -> RichText {
    RichText::new(t.into()).color(crate::ui::theme::rgb(30, 150, 60))
}

/// Spinner / error; true when there is nothing to show yet.
pub(super) fn pending(ui: &mut egui::Ui, cache: &PveDataCache, key: &str) -> bool {
    match cache.get(key) {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Reading from Proxmox...");
            });
            true
        }
        Some(Err(e)) => {
            ui.label(red(format!("⚠ {}", e)));
            true
        }
        Some(Ok(_)) => false,
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn render_pve_admin(ctx: &egui::Context, d: &mut PveAdminDialog, state: &ClusterState, cache: &mut PveDataCache) -> Vec<XenCommand> {
    let mut out = Vec::new();
    if !d.is_open {
        return out;
    }
    let mut open = true;
    Window::new(format!("🔧 Proxmox administration — {}", state.pool.name_label))
        .id(egui::Id::new("pve_admin"))
        .open(&mut open)
        .default_width(860.0)
        .default_height(560.0)
        .show(ctx, |ui| {
            for (group, list) in [("Node", &NODE_SECTIONS[..]), ("Storage", &STORAGE_SECTIONS[..]), ("Cluster", &CLUSTER_SECTIONS[..])] {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{}:", group)).bold().color(crate::ui::theme::map(Color32::GRAY)));
                    for (s, label) in list {
                        if ui.selectable_label(d.section == *s, *label).clicked() {
                            d.section = *s;
                            d.error = None;
                            d.confirm = None;
                        }
                    }
                });
            }
            let node_scoped = NODE_SECTIONS.iter().any(|x| x.0 == d.section) || d.section == Section::Content;
            ui.horizontal(|ui| {
                if node_scoped {
                    ui.label("Node:");
                    ComboBox::from_id_salt("pve_admin_node").selected_text(d.node.clone()).show_ui(ui, |ui| {
                        for n in node_names(state) {
                            ui.selectable_value(&mut d.node, n.clone(), n);
                        }
                    });
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !matches!(d.section, Section::Download | Section::Bulk) && ui.button("🔄 Refresh").clicked() {
                        for q in queries(d, state) {
                            d.asked.insert(q.key.clone());
                            out.push(XenCommand::PveQuery(q));
                        }
                    }
                });
            });
            ui.separator();
            for q in queries(d, state) {
                cache.ensure(q, &mut out, &mut d.asked);
            }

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

            match d.section {
                Section::Updates => updates(ui, d, cache, &mut out),
                Section::Services => services(ui, d, cache, &mut out),
                Section::Syslog => syslog(ui, d, cache),
                Section::Certificates => certificates(ui, d, cache),
                Section::Replication => replication(ui, d, state, cache, &mut out),
                Section::Pools => pools(ui, d, state, cache, &mut out),
                Section::Ceph => ceph(ui, cache),
                Section::Firewall => cluster_firewall(ui, cache),
                Section::Download => download(ui, d, state, &mut out),
                Section::Disks => nd::disks(ui, d, cache, &mut out),
                Section::System => nd::system(ui, d, cache, &mut out),
                Section::Network => nd::network(ui, d, cache, &mut out),
                Section::Bulk => nd::bulk(ui, d, state),
                Section::Tasks => nd::tasks(ui, d, cache, &mut out),
                Section::Content => sto::content(ui, d, cache, &mut out),
                Section::Storages => sto::definitions(ui, d, cache, &mut out),
                Section::Ha => cl::ha(ui, d, state, cache, &mut out),
                Section::Access => cl::access(ui, d, cache, &mut out),
                Section::Sdn => cl::sdn(ui, d, cache, &mut out),
                Section::Notify => cl::notify(ui, d, cache, &mut out),
                Section::Mappings => cl::mappings(ui, d, state, cache, &mut out),
                Section::ClusterLog => cl::cluster_log(ui, d, cache),
                Section::Options => cl::options(ui, d, cache, &mut out),
            }
            if d.section == Section::Certificates {
                ui.separator();
                nd::acme(ui, d, cache, &mut out);
            }
            if let Some(e) = &d.error {
                ui.add_space(6.0);
                ui.label(red(format!("⚠ {}", e)));
            }
        });
    if !open {
        d.is_open = false;
    }
    out
}

/// Reads the current section shows.
fn queries(d: &PveAdminDialog, state: &ClusterState) -> Vec<Query> {
    let n = d.node.as_str();
    match d.section {
        Section::Updates if !n.is_empty() => vec![admin::q_updates(n)],
        Section::Services if !n.is_empty() => vec![admin::q_services(n)],
        Section::Syslog if !n.is_empty() => vec![admin::q_syslog(n, 500)],
        Section::Certificates if !n.is_empty() => {
            let mut q = vec![admin::q_certs(n)];
            q.extend(nd::queries_acme(n));
            q
        }
        Section::Disks if !n.is_empty() => nd::queries_disks(n, &d.node_ui),
        Section::System if !n.is_empty() => nd::queries_system(n),
        Section::Network if !n.is_empty() => vec![crate::pve::node::q_network(n)],
        Section::Content if !n.is_empty() => sto::queries_content(n, &d.storage_ui),
        Section::Storages => vec![crate::pve::node::q_storages()],
        Section::Tasks => nd::queries_tasks(&d.node_ui),
        Section::Ha => cl::queries_ha(),
        Section::Access => cl::queries_access(),
        Section::Sdn => cl::queries_sdn(&d.cluster_ui),
        Section::Notify => cl::queries_notify(),
        Section::Mappings => cl::queries_mappings(&d.cluster_ui),
        Section::ClusterLog => vec![crate::pve::cluster::q_cluster_log()],
        Section::Options => vec![crate::pve::cluster::q_options()],
        Section::Replication => {
            let mut q = vec![admin::q_replication()];
            q.extend(node_names(state).iter().map(|n| admin::q_replication_status(n)));
            q
        }
        Section::Pools => {
            let mut q = vec![admin::q_pools()];
            if !d.pool_sel.is_empty() {
                q.push(admin::q_pool(&d.pool_sel));
            }
            q
        }
        Section::Ceph => vec![admin::q_ceph()],
        Section::Firewall => vec![admin::q_fw_options("cluster", "/cluster/firewall"), admin::q_fw_rules("cluster", "/cluster/firewall")],
        _ => Vec::new(),
    }
}

fn updates(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let key = admin::q_updates(&d.node).key;
    ui.horizontal(|ui| {
        if ui.button("🔄 Refresh package index (apt update)").clicked() {
            out.push(XenCommand::PveCall(admin::apt_refresh(&d.node)));
        }
        if ui.button("⬆ Install updates...").on_hover_text("Opens the node console running apt dist-upgrade (answer its questions there)").clicked() {
            d.upgrade_shell = Some(d.node.clone());
        }
    });
    ui.add_space(4.0);
    if pending(ui, cache, &key) {
        return;
    }
    let list = admin::parse_updates(cache.ok(&key).unwrap_or(&Value::Null));
    if list.is_empty() {
        ui.label(green("✔ The node is up to date (as of the last package index refresh)."));
        return;
    }
    let pve = list.iter().filter(|u| u.origin == "Proxmox").count();
    ui.label(RichText::new(format!("{} updates available ({} from Proxmox)", list.len(), pve)).bold());
    ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
        egui::Grid::new("pve_apt").num_columns(4).striped(true).spacing([14.0, 3.0]).show(ui, |ui| {
            for h in ["Package", "Installed", "New", "Origin"] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for u in &list {
                ui.label(&u.package).on_hover_text(&u.title);
                ui.label(&u.old);
                ui.label(&u.new);
                ui.label(&u.origin);
                ui.end_row();
            }
        });
    });
}

fn services(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let key = admin::q_services(&d.node).key;
    if pending(ui, cache, &key) {
        return;
    }
    let list = admin::parse_services(cache.ok(&key).unwrap_or(&Value::Null));
    ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
        egui::Grid::new("pve_svc").num_columns(5).striped(true).spacing([14.0, 4.0]).show(ui, |ui| {
            for h in ["Service", "State", "Unit", "Description", ""] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for s in &list {
                ui.label(&s.name);
                ui.label(if s.state == "running" { green(&s.state) } else { RichText::new(&s.state).color(crate::ui::theme::map(Color32::GRAY)) });
                ui.label(&s.unit_state);
                ui.label(&s.desc);
                ui.horizontal(|ui| {
                    let running = s.state == "running";
                    for cmd in ["start", "stop", "restart"] {
                        let enabled = if cmd == "start" { !running } else { running };
                        if ui.add_enabled(enabled, egui::Button::new(cmd).small()).clicked() {
                            match admin::service_cmd(&d.node, &s.name, cmd) {
                                Ok(c) if admin::critical_service(&s.name) && cmd != "start" => {
                                    d.confirm = Some((format!("{} {} on {}? This console or the cluster may lose the connection for a while.", cmd, s.name, d.node), c));
                                }
                                Ok(c) => out.push(XenCommand::PveCall(c)),
                                Err(e) => d.error = Some(e),
                            }
                        }
                    }
                });
                ui.end_row();
            }
        });
    });
}

fn syslog(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &PveDataCache) {
    let key = admin::q_syslog(&d.node, 500).key;
    ui.horizontal(|ui| {
        ui.label("Filter:");
        ui.add(egui::TextEdit::singleline(&mut d.syslog_filter).desired_width(240.0));
        ui.label(RichText::new("last 500 lines").small().color(crate::ui::theme::map(Color32::GRAY)));
    });
    if pending(ui, cache, &key) {
        return;
    }
    let f = d.syslog_filter.to_lowercase();
    let lines: Vec<String> = admin::parse_syslog(cache.ok(&key).unwrap_or(&Value::Null)).into_iter().filter(|l| f.is_empty() || l.to_lowercase().contains(&f)).collect();
    ScrollArea::both().max_height(420.0).stick_to_bottom(true).show(ui, |ui| {
        for l in &lines {
            let low = l.to_lowercase();
            let t = RichText::new(l).monospace().size(11.0);
            ui.label(if low.contains("error") || low.contains("fail") { t.color(crate::ui::theme::rgb(200, 40, 40)) } else if low.contains("warn") { t.color(crate::ui::theme::rgb(190, 120, 0)) } else { t });
        }
    });
}

fn certificates(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &PveDataCache) {
    let key = admin::q_certs(&d.node).key;
    if pending(ui, cache, &key) {
        return;
    }
    let now = now();
    for c in admin::parse_certs(cache.ok(&key).unwrap_or(&Value::Null)) {
        let days = admin::days_left(c.notafter, now);
        ui.group(|ui| {
            ui.label(RichText::new(&c.filename).bold());
            ui.label(format!("Subject: {}", c.subject));
            ui.label(format!("Issuer: {}", c.issuer));
            if !c.san.is_empty() {
                ui.label(format!("Names: {}", c.san.join(", ")));
            }
            let exp = format!("Expires {} ({} days)", fmt_unix(c.notafter), days);
            ui.label(if days < 0 { red(format!("EXPIRED — {}", exp)) } else if days < 30 { RichText::new(exp).color(crate::ui::theme::rgb(190, 120, 0)) } else { green(exp) });
        });
    }
}

fn replication(ui: &mut egui::Ui, d: &mut PveAdminDialog, state: &ClusterState, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let key = admin::q_replication().key;
    ui.label(RichText::new("Storage replication copies ZFS disks of a guest to another node on a schedule (local ZFS storage only).").small().color(crate::ui::theme::map(Color32::GRAY)));
    if pending(ui, cache, &key) {
        return;
    }
    let jobs = admin::parse_replication(cache.ok(&key).unwrap_or(&Value::Null));
    let status: Vec<admin::ReplStatus> = node_names(state).iter().filter_map(|n| cache.ok(&admin::q_replication_status(n).key)).flat_map(admin::parse_replication_status).collect();
    let guest_name = |vmid: u64| state.vms.iter().find(|v| parse_vm_ref(&v.opaque_ref).map(|x| x.1) == Some(vmid)).map(|v| v.name_label.clone()).unwrap_or_default();
    let guest_node = |vmid: u64| {
        state
            .vms
            .iter()
            .find(|v| parse_vm_ref(&v.opaque_ref).map(|x| x.1) == Some(vmid))
            .and_then(|v| crate::pve::map::parse_host_ref(&v.host_ref).map(String::from))
            .unwrap_or_default()
    };
    ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
        egui::Grid::new("pve_repl").num_columns(7).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
            for h in ["Job", "Guest", "Target", "Schedule", "Last sync", "State", ""] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for j in &jobs {
                let s = status.iter().find(|s| s.id == j.id);
                ui.label(&j.id);
                ui.label(format!("{} {}", j.guest, guest_name(j.guest)));
                ui.label(&j.target);
                ui.label(format!("{}{}", j.schedule, if j.rate.is_empty() { String::new() } else { format!(" ({} MB/s)", j.rate) }));
                ui.label(s.filter(|s| s.last_sync > 0).map(|s| fmt_unix(s.last_sync)).unwrap_or_else(|| "—".into()));
                match s {
                    _ if j.disabled => {
                        ui.label(RichText::new("disabled").color(crate::ui::theme::map(Color32::GRAY)));
                    }
                    Some(s) if s.fail_count > 0 => {
                        ui.label(red(format!("{} failures", s.fail_count))).on_hover_text(&s.error);
                    }
                    Some(_) => {
                        ui.label(green("OK"));
                    }
                    None => {
                        ui.label("—");
                    }
                }
                ui.horizontal(|ui| {
                    let src = if j.source.is_empty() { guest_node(j.guest) } else { j.source.clone() };
                    if ui.add_enabled(!j.disabled && !src.is_empty(), egui::Button::new("▶").small()).on_hover_text("Run now").clicked() {
                        out.push(XenCommand::PveCall(admin::replication_run_now(&src, &j.id)));
                    }
                    if ui.small_button(if j.disabled { "Enable" } else { "Disable" }).clicked() {
                        out.push(XenCommand::PveCall(admin::replication_toggle(&j.id, j.disabled)));
                    }
                    if ui.small_button("🗑").on_hover_text("Delete job (also removes the replicated disks on the target)").clicked() {
                        d.confirm = Some((format!("Delete replication job {}? The replicated disks on {} are removed.", j.id, j.target), admin::replication_delete(&j.id)));
                    }
                });
                ui.end_row();
            }
        });
        if jobs.is_empty() {
            ui.label(RichText::new("No replication jobs.").color(crate::ui::theme::map(Color32::GRAY)));
        }
    });
    ui.separator();
    ui.label(RichText::new("New replication job").bold());
    ui.horizontal_wrapped(|ui| {
        let shown = d.repl_vm.parse::<u64>().ok().map(|id| format!("{} {}", id, guest_name(id))).unwrap_or_else(|| "guest...".into());
        ComboBox::from_id_salt("repl_vm").selected_text(shown).width(180.0).show_ui(ui, |ui| {
            for v in state.vms.iter().filter(|v| !v.is_template) {
                if let Some((_, id)) = parse_vm_ref(&v.opaque_ref) {
                    ui.selectable_value(&mut d.repl_vm, id.to_string(), format!("{} {}", id, v.name_label));
                }
            }
        });
        let src = d.repl_vm.parse().map(guest_node).unwrap_or_default();
        ui.label("to");
        ComboBox::from_id_salt("repl_target").selected_text(if d.repl_target.is_empty() { "node...".to_string() } else { d.repl_target.clone() }).show_ui(ui, |ui| {
            for n in node_names(state).into_iter().filter(|n| *n != src) {
                ui.selectable_value(&mut d.repl_target, n.clone(), n);
            }
        });
        ui.label("schedule");
        ui.add(egui::TextEdit::singleline(&mut d.repl_schedule).desired_width(90.0)).on_hover_text("Proxmox calendar event: */15, hourly, 22:30, mon..fri 23:00");
        ui.label("MB/s");
        ui.add(egui::TextEdit::singleline(&mut d.repl_rate).desired_width(50.0).hint_text("∞"));
        if ui.button("➕ Create").clicked() {
            let r = (|| {
                let vmid: u64 = d.repl_vm.parse().map_err(|_| "choose a guest".to_string())?;
                if d.repl_target == src {
                    return Err("the target must be another node".to_string());
                }
                let rate = if d.repl_rate.trim().is_empty() { None } else { Some(d.repl_rate.trim().parse::<f64>().map_err(|_| "the rate must be a number".to_string())?) };
                admin::replication_create(&admin::next_repl_id(&jobs, vmid), &d.repl_target, &d.repl_schedule, rate, "")
            })();
            match r {
                Ok(c) => {
                    out.push(XenCommand::PveCall(c));
                    d.error = None;
                }
                Err(e) => d.error = Some(e),
            }
        }
    });
}

fn pools(ui: &mut egui::Ui, d: &mut PveAdminDialog, state: &ClusterState, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let key = admin::q_pools().key;
    ui.label(RichText::new("Resource pools group guests and storages, mainly to give permissions on a whole group.").small().color(crate::ui::theme::map(Color32::GRAY)));
    if pending(ui, cache, &key) {
        return;
    }
    let list = admin::parse_pools(cache.ok(&key).unwrap_or(&Value::Null));
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        ScrollArea::vertical().id_salt("pools_list").max_height(300.0).show(ui, |ui| {
            for p in &list {
                let label = if p.comment.is_empty() { p.id.clone() } else { format!("{} — {}", p.id, p.comment) };
                if ui.selectable_label(d.pool_sel == p.id, label).clicked() {
                    d.pool_sel = p.id.clone();
                }
            }
            if list.is_empty() {
                ui.label(RichText::new("No pools.").color(crate::ui::theme::map(Color32::GRAY)));
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut d.pool_new).desired_width(100.0).hint_text("name"));
            ui.add(egui::TextEdit::singleline(&mut d.pool_comment).desired_width(120.0).hint_text("comment"));
            if ui.button("➕").on_hover_text("New pool").clicked() {
                match admin::pool_create(d.pool_new.trim(), &d.pool_comment) {
                    Ok(c) => {
                        out.push(XenCommand::PveCall(c));
                        d.pool_new.clear();
                        d.pool_comment.clear();
                        d.error = None;
                    }
                    Err(e) => d.error = Some(e),
                }
            }
        });

        let ui = &mut cols[1];
        if d.pool_sel.is_empty() || !list.iter().any(|p| p.id == d.pool_sel) {
            ui.label("Select a pool.");
            return;
        }
        let pkey = admin::q_pool(&d.pool_sel).key;
        if pending(ui, cache, &pkey) {
            return;
        }
        let (vms, sts) = admin::parse_pool_members(cache.ok(&pkey).unwrap_or(&Value::Null));
        ui.label(RichText::new(format!("Pool {}", d.pool_sel)).bold());
        for id in &vms {
            ui.horizontal(|ui| {
                let name = state.vms.iter().find(|v| parse_vm_ref(&v.opaque_ref).map(|x| x.1) == Some(*id)).map(|v| v.name_label.clone()).unwrap_or_default();
                ui.label(format!("{} {}", id, name));
                if ui.small_button("✖").on_hover_text("Remove from pool").clicked() {
                    out.push(XenCommand::PveCall(admin::pool_member(&d.pool_sel, *id, true)));
                }
            });
        }
        for s in &sts {
            ui.label(format!("💾 {}", s));
        }
        ui.horizontal(|ui| {
            let shown = d.pool_add_vm.parse::<u64>().map(|id| id.to_string()).unwrap_or_else(|_| "add guest...".into());
            ComboBox::from_id_salt("pool_add").selected_text(shown).show_ui(ui, |ui| {
                for v in &state.vms {
                    if let Some((_, id)) = parse_vm_ref(&v.opaque_ref).filter(|(_, id)| !vms.contains(id)) {
                        ui.selectable_value(&mut d.pool_add_vm, id.to_string(), format!("{} {}", id, v.name_label));
                    }
                }
            });
            if ui.add_enabled(d.pool_add_vm.parse::<u64>().is_ok(), egui::Button::new("➕ Add")).clicked() {
                if let Ok(id) = d.pool_add_vm.parse() {
                    out.push(XenCommand::PveCall(admin::pool_member(&d.pool_sel, id, false)));
                    d.pool_add_vm.clear();
                }
            }
        });
        ui.add_space(8.0);
        if ui.button(red("🗑 Delete pool")).on_hover_text("Only empty pools can be deleted").clicked() {
            d.confirm = Some((format!("Delete pool {}? (it must be empty)", d.pool_sel), admin::pool_delete(&d.pool_sel)));
        }
    });
}

fn ceph(ui: &mut egui::Ui, cache: &PveDataCache) {
    let key = admin::q_ceph().key;
    match cache.get(&key) {
        Some(Err(e)) if e.contains("500") || e.to_lowercase().contains("not installed") || e.to_lowercase().contains("not initialized") => {
            ui.label("Ceph is not installed or not configured on this cluster.");
            return;
        }
        _ => {}
    }
    if pending(ui, cache, &key) {
        return;
    }
    let c = admin::parse_ceph(cache.ok(&key).unwrap_or(&Value::Null));
    let h = match c.health.as_str() {
        "HEALTH_OK" => green("✔ HEALTH_OK"),
        "HEALTH_WARN" => RichText::new("⚠ HEALTH_WARN").color(crate::ui::theme::rgb(190, 120, 0)),
        "" => RichText::new("unknown"),
        other => red(format!("✖ {}", other)),
    };
    ui.label(h.size(18.0).bold());
    egui::Grid::new("ceph").num_columns(2).spacing([14.0, 4.0]).show(ui, |ui| {
        ui.label("Monitors");
        ui.label(c.monitors.to_string());
        ui.end_row();
        ui.label("OSDs");
        ui.label(format!("{} total, {} up, {} in", c.osds, c.osds_up, c.osds_in));
        ui.end_row();
        ui.label("Placement groups");
        ui.label(c.pgs.to_string());
        ui.end_row();
        ui.label("Used");
        let pct = if c.bytes_total > 0 { c.bytes_used as f64 * 100.0 / c.bytes_total as f64 } else { 0.0 };
        ui.label(format!("{} of {} ({:.1}%)", super::cross_pool_copy::format_bytes(c.bytes_used), super::cross_pool_copy::format_bytes(c.bytes_total), pct));
        ui.end_row();
    });
    for (name, sev, msg) in &c.checks {
        let t = format!("{}: {}", name, msg);
        ui.label(if sev == "HEALTH_ERR" { red(t) } else { RichText::new(t).color(crate::ui::theme::rgb(190, 120, 0)) });
    }
    ui.label(RichText::new("OSD, pool and monitor management: Proxmox web UI.").small().color(crate::ui::theme::map(Color32::GRAY)));
}

fn cluster_firewall(ui: &mut egui::Ui, cache: &PveDataCache) {
    let opt = admin::q_fw_options("cluster", "/cluster/firewall").key;
    let rules = admin::q_fw_rules("cluster", "/cluster/firewall").key;
    ui.label(RichText::new("Read-only: enabling the cluster firewall with a wrong rule set can cut the nodes off. Change it from the Proxmox web UI.").small().color(crate::ui::theme::map(Color32::GRAY)));
    if !pending(ui, cache, &opt) {
        let o = cache.ok(&opt).cloned().unwrap_or(Value::Null);
        let on = o.get("enable").map(|e| e.as_u64() == Some(1) || e.as_str() == Some("1")).unwrap_or(false);
        ui.label(if on { green("🔥 Cluster firewall enabled") } else { RichText::new("Cluster firewall disabled").color(crate::ui::theme::map(Color32::GRAY)) });
        let s = |k: &str| o.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        ui.label(format!("Policy in: {}   out: {}", if s("policy_in").is_empty() { "DROP".into() } else { s("policy_in") }, if s("policy_out").is_empty() { "ACCEPT".into() } else { s("policy_out") }));
    }
    ui.separator();
    if pending(ui, cache, &rules) {
        return;
    }
    let list = admin::parse_fw_rules(cache.ok(&rules).unwrap_or(&Value::Null));
    ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
        egui::Grid::new("pve_cfw").num_columns(7).striped(true).spacing([10.0, 4.0]).show(ui, |ui| {
            for h in ["#", "On", "Dir", "Action", "Proto / macro", "Source ➡ Dest : port", "Comment"] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for r in &list {
                ui.label(r.pos.to_string());
                ui.label(if r.enable { "✔" } else { "" });
                ui.label(&r.dir);
                ui.label(&r.action);
                ui.label(if r.macro_.is_empty() { r.proto.as_str() } else { r.macro_.as_str() });
                let any = |s: &str| if s.is_empty() { "any".to_string() } else { s.to_string() };
                ui.label(format!("{} ➡ {}{}", any(&r.source), any(&r.dest), if r.dport.is_empty() { String::new() } else { format!(" : {}", r.dport) }));
                ui.label(&r.comment);
                ui.end_row();
            }
        });
        if list.is_empty() {
            ui.label(RichText::new("No cluster rules.").color(crate::ui::theme::map(Color32::GRAY)));
        }
    });
}

fn download(ui: &mut egui::Ui, d: &mut PveAdminDialog, state: &ClusterState, out: &mut Vec<XenCommand>) {
    ui.label("The node downloads the file itself (it needs Internet access); progress is in the Tasks tab.");
    ui.add_space(6.0);
    let sts = storages(state, &d.node, &d.dl_content);
    if !sts.contains(&d.dl_storage) {
        d.dl_storage = sts.first().cloned().unwrap_or_default();
    }
    egui::Grid::new("pve_dl").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
        ui.label("Content");
        ui.horizontal(|ui| {
            ui.radio_value(&mut d.dl_content, "iso".to_string(), "ISO image");
            ui.radio_value(&mut d.dl_content, "vztmpl".to_string(), "Container template");
        });
        ui.end_row();
        ui.label("URL");
        let r = ui.add(egui::TextEdit::singleline(&mut d.dl_url).desired_width(480.0).hint_text("https://..."));
        if r.changed() {
            d.dl_name = admin::file_name_of(d.dl_url.trim());
        }
        ui.end_row();
        ui.label("File name");
        ui.add(egui::TextEdit::singleline(&mut d.dl_name).desired_width(300.0));
        ui.end_row();
        ui.label("Storage");
        ComboBox::from_id_salt("pve_dl_storage").selected_text(d.dl_storage.clone()).show_ui(ui, |ui| {
            for s in &sts {
                ui.selectable_value(&mut d.dl_storage, s.clone(), s);
            }
        });
        ui.end_row();
    });
    if sts.is_empty() {
        ui.label(red(format!("No storage on {} accepts this content.", d.node)));
    }
    ui.add_space(8.0);
    if ui.add_enabled(!d.dl_storage.is_empty(), egui::Button::new("📥 Download")).clicked() {
        match admin::download_url(&d.node, &d.dl_storage, &d.dl_url, &d.dl_name, &d.dl_content) {
            Ok(c) => {
                out.push(XenCommand::PveCall(c));
                d.dl_url.clear();
                d.dl_name.clear();
                d.error = None;
            }
            Err(e) => d.error = Some(e),
        }
    }
}
