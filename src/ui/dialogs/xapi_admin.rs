//! XCP-ng administration window: alerts, host maintenance / evacuation,
//! XCP-ng updates, host kernel log, access (AD / RBAC), certificates,
//! hardware inventory. Networks, disks, snapshot schedules, vApps, VM options
//! and USB passthrough live in `xapi_admin_vm`. Plus the cache of the answers
//! to `XapiQuery`.

use crate::ui::theme::Bold as _;
use super::xapi_admin_vm::{self as vmui, VmUi};
use crate::model::{ClusterState, VmPowerState};
use crate::xenapi::admin::{self, Call, Query};
use crate::xenapi::XenCommand;
use egui::{Color32, ComboBox, RichText, ScrollArea, Window};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Answers to `XapiQuery`, for the pool shown in the detail tabs.
#[derive(Default)]
pub struct XapiDataCache {
    slot: u64,
    data: HashMap<String, Result<Value, String>>,
}

impl XapiDataCache {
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
    /// The next `get` waits for a new answer
    pub fn forget(&mut self, key: &str) {
        self.data.remove(key);
    }
    /// None = still loading
    pub fn get(&self, key: &str) -> Option<&Result<Value, String>> {
        self.data.get(key)
    }
    pub fn ok(&self, key: &str) -> Option<&Value> {
        self.data.get(key).and_then(|r| r.as_ref().ok())
    }
}

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub enum Section {
    #[default]
    Alerts,
    Maintenance,
    Updates,
    HostLog,
    Usb,
    Networks,
    MoveDisk,
    Schedules,
    Vapps,
    VmOptions,
    Access,
    Certificates,
    Hardware,
}

const POOL_SECTIONS: [(Section, &str); 5] = [
    (Section::Alerts, "🔔 Alerts"),
    (Section::Networks, "🔌 Networks"),
    (Section::Access, "👤 Access"),
    (Section::Certificates, "🔐 Certificates"),
    (Section::Hardware, "🔩 Hardware"),
];
const HOST_SECTIONS: [(Section, &str); 4] = [
    (Section::Maintenance, "🚚 Maintenance"),
    (Section::Updates, "⬆ Updates"),
    (Section::HostLog, "📜 Host log"),
    (Section::Usb, "🔌 USB"),
];
const VM_SECTIONS: [(Section, &str); 4] = [
    (Section::VmOptions, "⚙ VM options"),
    (Section::MoveDisk, "💽 Move disk"),
    (Section::Schedules, "⏰ Snapshot schedules"),
    (Section::Vapps, "📦 vApps"),
];

#[derive(Default)]
pub struct XapiAdminDialog {
    pub is_open: bool,
    pub(super) section: Section,
    pub(super) host: String,
    pub(super) vm: String,
    /// Queries already sent while their answer is missing (no resend each frame)
    asked: HashSet<String>,
    pub(super) confirm: Option<(String, Call)>,
    pub(super) error: Option<String>,
    pub(super) vm_ui: VmUi,
    // alerts
    alert_filter: String,
    alert_min: i64,
    // host log
    log_filter: String,
    // access
    ad_domain: String,
    ad_user: String,
    ad_pass: String,
    ad_ou: String,
    subject_new: String,
    subject_role: String,
    // hardware
    hw: usize,
}

impl XapiAdminDialog {
    /// Open on a host / VM (None = keep the previous one, or the first).
    pub fn open(&mut self, state: &ClusterState, host: Option<&str>, vm: Option<&str>, section: Option<Section>) {
        match host {
            Some(h) => self.host = h.to_string(),
            None if !state.hosts.iter().any(|h| h.opaque_ref == self.host) => {
                self.host = state.hosts.iter().find(|h| h.is_master).or(state.hosts.first()).map(|h| h.opaque_ref.clone()).unwrap_or_default()
            }
            None => {}
        }
        match vm {
            Some(v) => self.vm = v.to_string(),
            None if !state.vms.iter().any(|v| v.opaque_ref == self.vm) => self.vm = vms(state).first().map(|v| v.0.clone()).unwrap_or_default(),
            None => {}
        }
        if let Some(s) = section {
            self.section = s;
        }
        if self.alert_min == 0 {
            self.alert_min = 5;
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

    pub(super) fn ask_confirm(&mut self, question: impl Into<String>, call: Call) {
        self.confirm = Some((question.into(), call));
    }
}

pub(super) fn red(t: impl Into<String>) -> RichText {
    RichText::new(t.into()).color(crate::ui::theme::rgb(200, 40, 40))
}

pub(super) fn green(t: impl Into<String>) -> RichText {
    RichText::new(t.into()).color(crate::ui::theme::rgb(30, 150, 60))
}

pub(super) fn orange(t: impl Into<String>) -> RichText {
    RichText::new(t.into()).color(crate::ui::theme::rgb(190, 110, 0))
}

/// Spinner / error; true when there is nothing to show yet.
pub(super) fn pending(ui: &mut egui::Ui, cache: &XapiDataCache, key: &str) -> bool {
    match cache.get(key) {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Reading from the pool...");
            });
            true
        }
        Some(Err(e)) => {
            let msg = if e.contains("MESSAGE_METHOD_UNKNOWN") || e.contains("UNKNOWN_CLASS") {
                format!("Not supported by this XCP-ng / XenServer version ({})", e)
            } else {
                e.clone()
            };
            ui.label(red(format!("⚠ {}", msg)));
            true
        }
        Some(Ok(_)) => false,
    }
}

pub(super) fn host_name(state: &ClusterState, r: &str) -> String {
    state.hosts.iter().find(|h| h.opaque_ref == r).map(|h| h.name_label.clone()).unwrap_or_else(|| short_ref(r))
}

pub(super) fn vm_name(state: &ClusterState, r: &str) -> String {
    state.vms.iter().find(|v| v.opaque_ref == r).map(|v| v.name_label.clone()).unwrap_or_else(|| short_ref(r))
}

pub(super) fn short_ref(r: &str) -> String {
    let t = r.trim_start_matches("OpaqueRef:");
    t.chars().take(8).collect()
}

/// VMs (not templates), sorted by name: (ref, name)
pub(super) fn vms(state: &ClusterState) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = state.vms.iter().filter(|v| !v.is_template).map(|v| (v.opaque_ref.clone(), v.name_label.clone())).collect();
    v.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
    v
}

/// Name of the object an alert is about (by uuid).
fn object_name(state: &ClusterState, uuid: &str) -> String {
    if uuid.is_empty() {
        return String::new();
    }
    if let Some(v) = state.vms.iter().find(|v| v.uuid == uuid) {
        return v.name_label.clone();
    }
    if let Some(h) = state.hosts.iter().find(|h| h.uuid == uuid) {
        return h.name_label.clone();
    }
    if let Some(s) = state.srs.iter().find(|s| s.uuid == uuid) {
        return s.name_label.clone();
    }
    if state.pool.uuid == uuid {
        return state.pool.name_label.clone();
    }
    uuid.chars().take(8).collect()
}

pub(super) fn vm_combo(ui: &mut egui::Ui, id: &str, state: &ClusterState, sel: &mut String) {
    ComboBox::from_id_salt(id).width(220.0).selected_text(if sel.is_empty() { "(choose)".to_string() } else { vm_name(state, sel) }).show_ui(ui, |ui| {
        for (r, n) in vms(state) {
            ui.selectable_value(sel, r, n);
        }
    });
}

fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn render_xapi_admin(ctx: &egui::Context, d: &mut XapiAdminDialog, state: &ClusterState, cache: &XapiDataCache) -> Vec<XenCommand> {
    let mut out = Vec::new();
    if !d.is_open {
        return out;
    }
    let mut open = true;
    Window::new(format!("🔧 XCP-ng administration — {}", state.pool.name_label))
        .id(egui::Id::new("xapi_admin"))
        .open(&mut open)
        .default_width(880.0)
        .default_height(580.0)
        .show(ctx, |ui| {
            for (group, list) in [("Pool", &POOL_SECTIONS[..]), ("Host", &HOST_SECTIONS[..]), ("VM", &VM_SECTIONS[..])] {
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
            let host_scoped = HOST_SECTIONS.iter().any(|x| x.0 == d.section);
            let vm_scoped = matches!(d.section, Section::VmOptions | Section::MoveDisk);
            ui.horizontal(|ui| {
                if host_scoped {
                    ui.label("Host:");
                    ComboBox::from_id_salt("xapi_admin_host").selected_text(host_name(state, &d.host)).show_ui(ui, |ui| {
                        for h in &state.hosts {
                            let label = if h.is_master { format!("{} (master)", h.name_label) } else { h.name_label.clone() };
                            ui.selectable_value(&mut d.host, h.opaque_ref.clone(), label);
                        }
                    });
                }
                if vm_scoped {
                    ui.label("VM:");
                    vm_combo(ui, "xapi_admin_vm", state, &mut d.vm);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("🔄 Refresh").clicked() {
                        for q in queries(d, state) {
                            d.asked.insert(q.key.clone());
                            out.push(XenCommand::XapiQuery(q));
                        }
                    }
                });
            });
            ui.separator();
            for q in queries(d, state) {
                if cache.get(&q.key).is_none() && d.asked.insert(q.key.clone()) {
                    out.push(XenCommand::XapiQuery(q));
                }
            }

            if let Some((question, call)) = d.confirm.clone() {
                ui.label(orange(question).bold());
                ui.horizontal(|ui| {
                    if ui.button("Yes, continue").clicked() {
                        out.push(XenCommand::XapiCall(call));
                        d.confirm = None;
                    }
                    if ui.button("Cancel").clicked() {
                        d.confirm = None;
                    }
                });
                ui.separator();
            }

            match d.section {
                Section::Alerts => alerts(ui, d, state, cache, &mut out),
                Section::Maintenance => maintenance(ui, d, state, cache),
                Section::Updates => updates(ui, d, state, cache),
                Section::HostLog => host_log(ui, d, cache),
                Section::Access => access(ui, d, state, cache, &mut out),
                Section::Certificates => certificates(ui, state, cache),
                Section::Hardware => hardware(ui, d, state, cache),
                Section::Usb => vmui::usb(ui, d, state, cache, &mut out),
                Section::Networks => vmui::networks(ui, d, state, cache, &mut out),
                Section::MoveDisk => vmui::move_disk(ui, d, state),
                Section::Schedules => vmui::schedules(ui, d, state, cache, &mut out),
                Section::Vapps => vmui::vapps(ui, d, state, cache, &mut out),
                Section::VmOptions => vmui::vm_options(ui, d, state, cache, &mut out),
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
fn queries(d: &XapiAdminDialog, state: &ClusterState) -> Vec<Query> {
    let h = d.host.as_str();
    let master = state.hosts.iter().find(|h| h.is_master).map(|h| h.opaque_ref.clone()).unwrap_or_else(|| state.pool.master_host_ref.clone());
    match d.section {
        Section::Alerts => vec![admin::q_messages()],
        Section::Maintenance if !h.is_empty() => vec![admin::q_evac_blockers(h)],
        Section::Updates if !h.is_empty() => vec![admin::q_updates(h)],
        Section::HostLog if !h.is_empty() => vec![admin::q_dmesg(h)],
        Section::Usb => vec![admin::q_pusbs(), admin::q_vusbs()],
        Section::Networks => vec![admin::q_bonds()],
        Section::Schedules => vec![admin::q_vmss()],
        Section::Vapps => vec![admin::q_appliances()],
        Section::VmOptions if !d.vm.is_empty() => vec![admin::q_vm(&d.vm)],
        Section::Access if !master.is_empty() => vec![admin::q_auth_type(&master), admin::q_auth_domain(&master), admin::q_subjects(), admin::q_roles()],
        Section::Certificates => vec![admin::q_certificates()],
        Section::Hardware => vec![admin::q_hardware(d.hw.min(admin::HARDWARE.len() - 1))],
        _ => vec![],
    }
}

// ---------------------------------------------------------------- alerts

fn alerts(ui: &mut egui::Ui, d: &mut XapiAdminDialog, state: &ClusterState, cache: &XapiDataCache, out: &mut Vec<XenCommand>) {
    let key = admin::q_messages().key;
    if pending(ui, cache, &key) {
        return;
    }
    let all = admin::messages(cache.ok(&key).unwrap_or(&Value::Null));
    ui.horizontal(|ui| {
        ui.label("Filter:");
        ui.text_edit_singleline(&mut d.alert_filter);
        ui.label("Minimum severity:");
        ComboBox::from_id_salt("xapi_alert_min")
            .selected_text(match d.alert_min {
                1 => "Critical",
                2 => "Major",
                3 => "Warning",
                4 => "Minor",
                _ => "All",
            })
            .show_ui(ui, |ui| {
                for (v, l) in [(5, "All"), (4, "Minor"), (3, "Warning"), (2, "Major"), (1, "Critical")] {
                    ui.selectable_value(&mut d.alert_min, v, l);
                }
            });
    });
    let f = d.alert_filter.to_lowercase();
    let shown: Vec<&admin::Message> = all
        .iter()
        .filter(|m| m.priority <= d.alert_min || m.priority == 0)
        .filter(|m| f.is_empty() || m.name.to_lowercase().contains(&f) || m.body.to_lowercase().contains(&f) || object_name(state, &m.obj_uuid).to_lowercase().contains(&f))
        .collect();
    ui.horizontal(|ui| {
        ui.label(format!("{} alerts ({} shown)", all.len(), shown.len()));
        if !shown.is_empty() && ui.button(format!("🗑 Dismiss the {} shown", shown.len())).clicked() {
            let refs: Vec<String> = shown.iter().map(|m| m.opaque_ref.clone()).collect();
            d.ask_confirm(format!("Dismiss {} alerts? They are deleted from the pool for every user.", refs.len()), admin::dismiss_messages(&refs));
        }
    });
    let mut dismiss: Option<String> = None;
    ScrollArea::vertical().id_salt("xapi_alerts").max_height(400.0).show(ui, |ui| {
        egui::Grid::new("xapi_alerts_grid").num_columns(5).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
            for h in ["Severity", "Time", "Alert", "Object", ""] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for m in shown.iter().take(500) {
                let sev = match m.priority {
                    1 | 2 => red(m.severity()),
                    3 => orange(m.severity()),
                    _ => RichText::new(m.severity()),
                };
                ui.label(sev);
                ui.label(admin::fmt_xapi_time(&m.timestamp));
                let body: String = m.body.chars().take(400).collect();
                ui.label(&m.name).on_hover_text(if body.is_empty() { m.name.clone() } else { body });
                ui.label(format!("{} {}", m.class, object_name(state, &m.obj_uuid)));
                if ui.small_button("Dismiss").clicked() {
                    dismiss = Some(m.opaque_ref.clone());
                }
                ui.end_row();
            }
        });
    });
    if let Some(r) = dismiss {
        // single alert: no confirmation
        out.push(XenCommand::XapiCall(admin::dismiss_messages(&[r])));
    }
}

// ---------------------------------------------------------------- maintenance

fn maintenance(ui: &mut egui::Ui, d: &mut XapiAdminDialog, state: &ClusterState, cache: &XapiDataCache) {
    let Some(host) = state.hosts.iter().find(|h| h.opaque_ref == d.host) else {
        ui.label("Choose a host.");
        return;
    };
    let running: Vec<&crate::model::VmRecord> = state.vms.iter().filter(|v| v.host_ref == host.opaque_ref && v.power_state == VmPowerState::Running && !v.is_template).collect();
    ui.horizontal(|ui| {
        ui.label(RichText::new(&host.name_label).bold());
        if host.is_master {
            ui.label(orange("pool master"));
        }
        if host.enabled {
            ui.label(green("enabled"));
        } else {
            ui.label(orange("disabled (maintenance)"));
        }
        ui.label(format!("· {} running VMs", running.len()));
    });
    ui.add_space(4.0);
    let key = admin::q_evac_blockers(&host.opaque_ref).key;
    ui.label(RichText::new("Evacuation check").bold());
    if !pending(ui, cache, &key) {
        let blockers = admin::evac_blockers(cache.ok(&key).unwrap_or(&Value::Null));
        if blockers.is_empty() {
            ui.label(green("✔ Every running VM can be migrated to another host."));
        } else {
            for (vm, why) in &blockers {
                ui.label(red(format!("✖ {}: {}", vm_name(state, vm), why)));
            }
            ui.label("Shut down these VMs or fix the cause (local disks, CD in a local SR, missing network) before evacuating.");
        }
    }
    ui.add_space(6.0);
    let name = host.name_label.clone();
    ui.horizontal_wrapped(|ui| {
        if host.enabled {
            if ui.button("⏸ Enter maintenance mode").on_hover_text("host.disable, then host.evacuate").clicked() {
                let mut q = format!("Enter maintenance mode on {}? No new VMs will start there and its {} running VMs are live-migrated to the other hosts.", name, running.len());
                if host.is_master {
                    q.push_str(" This host is the pool master: make another host master first if you will reboot it.");
                }
                d.ask_confirm(q, admin::enter_maintenance(&host.opaque_ref, &name));
            }
        } else if ui.button("▶ Exit maintenance mode").on_hover_text("host.enable").clicked() {
            d.ask_confirm(format!("Exit maintenance mode on {}?", name), admin::exit_maintenance(&host.opaque_ref, &name));
        }
        if ui.add_enabled(!running.is_empty(), egui::Button::new("🚚 Evacuate only")).on_hover_text("host.evacuate, the host stays enabled").clicked() {
            d.ask_confirm(format!("Live-migrate the {} running VMs of {} to the other hosts?", running.len(), name), admin::evacuate(&host.opaque_ref, &name));
        }
        if !host.is_master
            && state.hosts.len() > 1
            && ui.button("👑 Make pool master").on_hover_text("pool.designate_new_master").clicked()
        {
            d.ask_confirm(
                format!("Make {} the new pool master? The connection moves to the new master; the pool is briefly unavailable to management tools.", name),
                admin::designate_master(&host.opaque_ref, &name),
            );
        }
    });
}

// ---------------------------------------------------------------- updates

fn updates(ui: &mut egui::Ui, d: &mut XapiAdminDialog, state: &ClusterState, cache: &XapiDataCache) {
    if d.host.is_empty() {
        return;
    }
    let name = host_name(state, &d.host);
    let key = admin::q_updates(&d.host).key;
    ui.label(RichText::new("XCP-ng updates (yum, through the updater.py plugin)").weak());
    match cache.get(&key) {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("Checking the repositories from {} (may take a minute)...", name));
            });
        }
        Some(Err(e)) => {
            ui.label(red(format!("⚠ {}", e)));
            if e.contains("UNKNOWN_XENAPI_PLUGIN") || e.contains("XENAPI_MISSING_PLUGIN") {
                ui.label("The updater.py plugin exists on XCP-ng only (XenServer uses pool updates).");
            }
        }
        Some(Ok(v)) => match admin::updates(v) {
            Err(e) => {
                ui.label(red(format!("⚠ {}", e)));
            }
            Ok(list) if list.is_empty() => {
                ui.label(green(format!("✔ {} is up to date.", name)));
            }
            Ok(list) => {
                ui.horizontal(|ui| {
                    ui.label(orange(format!("{} packages to update on {}", list.len(), name)));
                    if ui.button(format!("⬆ Install {} updates", list.len())).clicked() {
                        d.ask_confirm(
                            format!(
                                "Install {} packages on {}? It runs yum on the host and can take several minutes. Reboot the host afterwards (enter maintenance mode first); update every host of the pool, master first.",
                                list.len(),
                                name
                            ),
                            admin::install_updates(&d.host, &name),
                        );
                    }
                });
                ScrollArea::vertical().id_salt("xapi_updates").max_height(380.0).show(ui, |ui| {
                    egui::Grid::new("xapi_updates_grid").num_columns(3).striped(true).spacing([14.0, 3.0]).show(ui, |ui| {
                        for h in ["Package", "Version", "Description"] {
                            ui.label(RichText::new(h).bold());
                        }
                        ui.end_row();
                        for u in &list {
                            ui.label(&u.name);
                            ui.label(&u.version);
                            ui.label(&u.description);
                            ui.end_row();
                        }
                    });
                });
            }
        },
    }
}

// ---------------------------------------------------------------- host log

fn host_log(ui: &mut egui::Ui, d: &mut XapiAdminDialog, cache: &XapiDataCache) {
    let key = admin::q_dmesg(&d.host).key;
    if pending(ui, cache, &key) {
        return;
    }
    let text = cache.ok(&key).and_then(|v| v.as_str()).unwrap_or("");
    ui.horizontal(|ui| {
        ui.label("Kernel log (dmesg). Filter:");
        ui.text_edit_singleline(&mut d.log_filter);
    });
    let f = d.log_filter.to_lowercase();
    let lines: Vec<&str> = text.lines().filter(|l| f.is_empty() || l.to_lowercase().contains(&f)).collect();
    ScrollArea::both().id_salt("xapi_dmesg").max_height(420.0).stick_to_bottom(true).show(ui, |ui| {
        for l in lines.iter().rev().take(3000).rev() {
            ui.label(RichText::new(*l).monospace().size(11.0));
        }
    });
}

// ---------------------------------------------------------------- access

fn access(ui: &mut egui::Ui, d: &mut XapiAdminDialog, state: &ClusterState, cache: &XapiDataCache, out: &mut Vec<XenCommand>) {
    let master = state.hosts.iter().find(|h| h.is_master).map(|h| h.opaque_ref.clone()).unwrap_or_else(|| state.pool.master_host_ref.clone());
    if master.is_empty() {
        return;
    }
    let auth_type = cache.ok(&admin::q_auth_type(&master).key).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let domain = cache.ok(&admin::q_auth_domain(&master).key).and_then(|v| v.as_str()).unwrap_or("").to_string();
    ui.label(RichText::new("Active Directory").bold());
    if pending(ui, cache, &admin::q_auth_type(&master).key) {
        return;
    }
    let pool = state.pool.opaque_ref.clone();
    if auth_type.is_empty() {
        ui.label("External authentication is not configured: only root can log in.");
        egui::Grid::new("xapi_ad_join").num_columns(2).show(ui, |ui| {
            ui.label("Domain:");
            ui.text_edit_singleline(&mut d.ad_domain);
            ui.end_row();
            ui.label("User (join rights):");
            ui.text_edit_singleline(&mut d.ad_user);
            ui.end_row();
            ui.label("Password:");
            ui.add(egui::TextEdit::singleline(&mut d.ad_pass).password(true));
            ui.end_row();
            ui.label("OU (optional):");
            ui.text_edit_singleline(&mut d.ad_ou);
            ui.end_row();
        });
        let ok = !d.ad_domain.trim().is_empty() && !d.ad_user.trim().is_empty() && !d.ad_pass.is_empty();
        if ui.add_enabled(ok, egui::Button::new("🔗 Join domain")).clicked() {
            d.ask_confirm(
                format!("Join every host of the pool to {}? A computer account is created in AD for each host.", d.ad_domain.trim()),
                admin::enable_ad(&pool, d.ad_domain.trim(), d.ad_user.trim(), &d.ad_pass, &d.ad_ou),
            );
            d.ad_pass.clear();
        }
    } else {
        ui.horizontal(|ui| {
            ui.label(green(format!("✔ {} — {}", auth_type, domain)));
            if ui.button("Leave domain...").clicked() {
                d.ask_confirm(
                    format!("Leave {}? AD users can no longer log in. Fill user / password above to disable the computer accounts in AD too.", domain),
                    admin::disable_ad(&pool, d.ad_user.trim(), &d.ad_pass),
                );
                d.ad_pass.clear();
            }
        });
        ui.horizontal(|ui| {
            ui.label("Leave with AD credentials (optional): user");
            ui.add(egui::TextEdit::singleline(&mut d.ad_user).desired_width(140.0));
            ui.label("password");
            ui.add(egui::TextEdit::singleline(&mut d.ad_pass).password(true).desired_width(120.0));
        });
    }
    ui.separator();
    ui.label(RichText::new("Users and roles (RBAC)").bold());
    let skey = admin::q_subjects().key;
    let rkey = admin::q_roles().key;
    if pending(ui, cache, &skey) || pending(ui, cache, &rkey) {
        return;
    }
    let subjects = admin::subjects(cache.ok(&skey).unwrap_or(&Value::Null));
    let roles = admin::roles(cache.ok(&rkey).unwrap_or(&Value::Null));
    let role_name = |r: &str| roles.iter().find(|(_, x)| x == r).map(|(n, _)| n.clone()).unwrap_or_else(|| short_ref(r));
    if subjects.is_empty() {
        ui.label("No AD users or groups have access to this pool.");
    }
    egui::Grid::new("xapi_subjects").num_columns(4).striped(true).spacing([14.0, 3.0]).show(ui, |ui| {
        for s in &subjects {
            ui.label(&s.name);
            ui.label(if s.is_group { "group" } else { "user" });
            let current = s.roles.first().cloned().unwrap_or_default();
            let mut sel = current.clone();
            ComboBox::from_id_salt(("xapi_role", &s.opaque_ref)).selected_text(if sel.is_empty() { "(no role)".to_string() } else { role_name(&sel) }).show_ui(ui, |ui| {
                for (n, r) in &roles {
                    ui.selectable_value(&mut sel, r.clone(), n);
                }
            });
            if sel != current {
                out.push(XenCommand::XapiCall(admin::set_subject_role(&s.opaque_ref, &s.name, &s.roles, &sel)));
            }
            if ui.small_button("Remove").clicked() {
                d.ask_confirm(format!("Remove {} from the pool? Its sessions are closed.", s.name), admin::remove_subject(&s.opaque_ref, &s.name));
            }
            ui.end_row();
        }
    });
    if !auth_type.is_empty() {
        ui.horizontal(|ui| {
            ui.label("Add user or group (DOMAIN\\name):");
            ui.add(egui::TextEdit::singleline(&mut d.subject_new).desired_width(180.0));
            if d.subject_role.is_empty() {
                d.subject_role = roles.iter().find(|(n, _)| n == "read-only").map(|(_, r)| r.clone()).unwrap_or_default();
            }
            ComboBox::from_id_salt("xapi_new_role").selected_text(role_name(&d.subject_role)).show_ui(ui, |ui| {
                for (n, r) in &roles {
                    ui.selectable_value(&mut d.subject_role, r.clone(), n);
                }
            });
            if ui.add_enabled(!d.subject_new.trim().is_empty() && !d.subject_role.is_empty(), egui::Button::new("➕ Add")).clicked() {
                out.push(XenCommand::XapiCall(admin::add_subject(d.subject_new.trim(), &d.subject_role)));
                d.subject_new.clear();
            }
        });
    }
}

// ---------------------------------------------------------------- certificates

fn certificates(ui: &mut egui::Ui, state: &ClusterState, cache: &XapiDataCache) {
    let key = admin::q_certificates().key;
    if pending(ui, cache, &key) {
        return;
    }
    let certs = admin::certificates(cache.ok(&key).unwrap_or(&Value::Null));
    let now = now_unix();
    egui::Grid::new("xapi_certs").num_columns(5).striped(true).spacing([14.0, 3.0]).show(ui, |ui| {
        for h in ["Type", "Host / name", "Valid from", "Expires", "Days left"] {
            ui.label(RichText::new(h).bold());
        }
        ui.end_row();
        for c in &certs {
            ui.label(&c.kind);
            let who = if c.host.is_empty() || c.host == admin::NULL_REF { c.name.clone() } else { host_name(state, &c.host) };
            ui.label(who).on_hover_text(format!("SHA-256 {}", c.fingerprint));
            ui.label(admin::fmt_xapi_time(&c.not_before));
            ui.label(admin::fmt_xapi_time(&c.not_after));
            match c.days_left(now) {
                Some(n) if n < 0 => ui.label(red("expired")),
                Some(n) if n < 30 => ui.label(red(n.to_string())),
                Some(n) if n < 90 => ui.label(orange(n.to_string())),
                Some(n) => ui.label(n.to_string()),
                None => ui.label("?"),
            };
            ui.end_row();
        }
    });
    ui.add_space(4.0);
    ui.label(RichText::new("Install / renew a certificate: `xe host-server-certificate-install` or `xe host-reset-server-certificate` on the host.").weak());
}

// ---------------------------------------------------------------- hardware

fn hardware(ui: &mut egui::Ui, d: &mut XapiAdminDialog, state: &ClusterState, cache: &XapiDataCache) {
    ui.horizontal_wrapped(|ui| {
        for (i, (_, _, title)) in admin::HARDWARE.iter().enumerate() {
            if ui.selectable_label(d.hw == i, *title).clicked() {
                d.hw = i;
            }
        }
    });
    let i = d.hw.min(admin::HARDWARE.len() - 1);
    let key = admin::HARDWARE[i].0;
    if pending(ui, cache, key) {
        return;
    }
    let fields = admin::hardware_fields(i);
    let rows = admin::table(cache.ok(key).unwrap_or(&Value::Null), fields);
    if rows.is_empty() {
        ui.label("None in this pool.");
        return;
    }
    ScrollArea::vertical().id_salt("xapi_hw").max_height(400.0).show(ui, |ui| {
        egui::Grid::new(("xapi_hw_grid", i)).num_columns(fields.len()).striped(true).spacing([14.0, 3.0]).show(ui, |ui| {
            for f in fields {
                ui.label(RichText::new(*f).bold());
            }
            ui.end_row();
            for r in &rows {
                for c in r {
                    if c.starts_with("OpaqueRef:") {
                        ui.label(host_name(state, c));
                    } else {
                        ui.label(c);
                    }
                }
                ui.end_row();
            }
        });
    });
    ui.add_space(4.0);
    ui.label(RichText::new("Read-only: PCI / GPU passthrough and SR-IOV are configured with `xe` on the hosts (they need a reboot).").weak());
}
