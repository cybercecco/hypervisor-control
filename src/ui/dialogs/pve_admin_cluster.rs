//! Proxmox administration window, cluster sections: HA groups and rules,
//! users / groups / roles / ACL / API tokens, SDN, metric servers,
//! notifications, resource mappings, cluster log, datacenter options.

use crate::ui::theme::Bold as _;
use super::pve_admin::{green, pending, red, PveAdminDialog, PveDataCache};
use super::pve_create::node_names;
use crate::model::ClusterState;
use crate::pve::admin::Query;
use crate::pve::cluster::{self as pc, Acl, DcOptions, Endpoint, HaGroup, MetricServer};
use crate::pve::guest::{self as pg, HostDevice};
use crate::pve::map::fmt_unix;
use crate::xenapi::XenCommand;
use egui::{Color32, ComboBox, RichText, ScrollArea};
use serde_json::Value;

#[derive(Default)]
pub struct ClusterUi {
    ha_edit: Option<(HaGroup, bool)>,
    // access
    pub access_tab: u8,
    nu_id: String,
    nu_pass: String,
    nu_email: String,
    nu_groups: String,
    nu_comment: String,
    tok_user: String,
    tok_id: String,
    tok_privsep: bool,
    tok_comment: String,
    ng_id: String,
    ng_comment: String,
    acl: Acl,
    // sdn
    zone_id: String,
    zone_kind: String,
    zone_bridge: String,
    vnet_id: String,
    vnet_zone: String,
    vnet_tag: String,
    vnet_sel: String,
    sub_cidr: String,
    sub_gw: String,
    sub_snat: bool,
    // metrics, notifications
    metric: MetricServer,
    endpoint: Endpoint,
    // mappings
    map_kind: String,
    map_node: String,
    map_dev: String,
    map_id: String,
    map_desc: String,
    // log, options
    log_filter: String,
    opts: Option<DcOptions>,
}

pub fn queries_ha() -> Vec<Query> {
    vec![pc::q_ha_groups(), pc::q_ha_rules()]
}
pub fn queries_access() -> Vec<Query> {
    vec![pc::q_users(), pc::q_groups(), pc::q_roles(), pc::q_acl(), pc::q_realms()]
}
pub fn queries_sdn(ui: &ClusterUi) -> Vec<Query> {
    let mut q = vec![pc::q_zones(), pc::q_vnets()];
    if !ui.vnet_sel.is_empty() {
        q.push(pc::q_subnets(&ui.vnet_sel));
    }
    q
}
pub fn queries_notify() -> Vec<Query> {
    vec![pc::q_metrics(), pc::q_targets(), pc::q_matchers()]
}
pub fn queries_mappings(ui: &ClusterUi) -> Vec<Query> {
    let mut q = vec![pc::q_mappings("pci"), pc::q_mappings("usb")];
    if !ui.map_node.is_empty() {
        q.push(if ui.map_kind == "usb" { pg::q_usb(&ui.map_node) } else { pg::q_pci(&ui.map_node) });
    }
    q
}

fn hint(ui: &mut egui::Ui, t: &str) {
    ui.label(RichText::new(t).small().color(crate::ui::theme::map(Color32::GRAY)));
}

fn take<T>(r: Result<T, String>, d: &mut Option<String>) -> Option<T> {
    match r {
        Ok(v) => {
            *d = None;
            Some(v)
        }
        Err(e) => {
            *d = Some(e);
            None
        }
    }
}

// ---------------------------------------------------------------- HA

pub fn ha(ui: &mut egui::Ui, d: &mut PveAdminDialog, state: &ClusterState, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let gk = pc::q_ha_groups().key;
    let rk = pc::q_ha_rules().key;
    hint(ui, "Which guests HA manages, and placement rules: Pool > High Availability.... Groups (PVE 8) or rules (PVE 9) say where they may run.");
    let groups = cache.ok(&gk).map(pc::parse_ha_groups);
    let rules = cache.ok(&rk).map(pc::parse_ha_rules).unwrap_or_default();
    if groups.is_none() && cache.ok(&rk).is_none() && pending(ui, cache, &gk) {
        return;
    }
    let c = &mut d.cluster_ui;
    if let Some(groups) = &groups {
        ui.label(RichText::new("HA groups").bold());
        egui::Grid::new("pve_hag").num_columns(5).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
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
                    if ui.small_button("✏").clicked() {
                        c.ha_edit = Some((g.clone(), false));
                    }
                    if ui.small_button("🗑").clicked() {
                        d.confirm = Some((format!("Delete HA group {}? Resources in it must be moved first.", g.id), pc::ha_group_delete(&g.id)));
                    }
                });
                ui.end_row();
            }
        });
        if ui.button("➕ New HA group").clicked() {
            c.ha_edit = Some((HaGroup { nodes: node_names(state).join(","), ..Default::default() }, true));
        }
    }
    let mut close = false;
    if let Some((g, new)) = c.ha_edit.as_mut() {
        ui.group(|ui| {
            egui::Grid::new("hag_edit").num_columns(2).spacing([10.0, 5.0]).show(ui, |ui| {
                ui.label("Group");
                ui.add_enabled(*new, egui::TextEdit::singleline(&mut g.id).desired_width(140.0));
                ui.end_row();
                ui.label("Nodes");
                ui.add(egui::TextEdit::singleline(&mut g.nodes).desired_width(260.0)).on_hover_text("node[:priority], higher priority first, e.g. pve1:2,pve2:1");
                ui.end_row();
                ui.label("Comment");
                ui.add(egui::TextEdit::singleline(&mut g.comment).desired_width(260.0));
                ui.end_row();
            });
            crate::ui::theme::checkbox(ui, &mut g.restricted, "Restricted (run only on these nodes)");
            crate::ui::theme::checkbox(ui, &mut g.nofailback, "No failback (stay after the preferred node returns)");
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    if let Some(call) = take(pc::ha_group_save(g, *new), &mut d.error) {
                        out.push(XenCommand::PveCall(call));
                        close = true;
                    }
                } else if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    }
    if close {
        c.ha_edit = None;
    }
    if !rules.is_empty() {
        ui.separator();
        ui.label(RichText::new("HA rules (PVE 9)").bold());
        egui::Grid::new("pve_har").num_columns(5).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
            for r in &rules {
                let id = &r.id;
                ui.label(if r.disabled { RichText::new(id).color(crate::ui::theme::map(Color32::GRAY)) } else { RichText::new(id) });
                ui.label(&r.kind);
                ui.label(&r.resources);
                ui.label(if r.kind == "resource-affinity" { &r.affinity } else { &r.nodes });
                if ui.small_button("🗑").clicked() {
                    d.confirm = Some((format!("Delete HA rule {}?", id), pc::ha_rule_delete(id)));
                }
                ui.end_row();
            }
        });
        hint(ui, "New and edited rules: Pool > High Availability..., Placement rules.");
    }
    ui.separator();
    hint(ui, "Node maintenance mode: from the node shell, ha-manager crm-command node-maintenance enable <node> (not available in the API).");
}

// ---------------------------------------------------------------- access

pub fn access(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let c = &mut d.cluster_ui;
    ui.horizontal(|ui| {
        for (i, l) in ["👤 Users and tokens", "👥 Groups", "🔑 Permissions", "Roles", "Realms"].iter().enumerate() {
            ui.selectable_value(&mut c.access_tab, i as u8, *l);
        }
    });
    ui.separator();
    if let Some((id, secret)) = cache.ok("token-secret").and_then(pc::token_secret) {
        ui.group(|ui| {
            ui.label(green(format!("Token {} created. Copy the secret now: Proxmox shows it only once.", id)).bold());
            ui.horizontal(|ui| {
                ui.label(RichText::new(&secret).monospace());
                if ui.button("📋 Copy").clicked() {
                    ui.ctx().copy_text(secret.clone());
                }
            });
        });
    }
    let roles: Vec<(String, bool, String)> = cache.ok(&pc::q_roles().key).map(pc::parse_roles).unwrap_or_default();
    let groups = cache.ok(&pc::q_groups().key).map(pc::parse_groups).unwrap_or_default();
    match c.access_tab {
        0 => {
            let uk = pc::q_users().key;
            if pending(ui, cache, &uk) {
                return;
            }
            let users = pc::parse_users(cache.ok(&uk).unwrap_or(&Value::Null));
            ScrollArea::vertical().id_salt("users").max_height(230.0).show(ui, |ui| {
                egui::Grid::new("pve_users").num_columns(6).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
                    for h in ["User", "Name / e-mail", "Groups", "Expires", "Tokens", ""] {
                        ui.label(RichText::new(h).bold());
                    }
                    ui.end_row();
                    for u in &users {
                        ui.label(if u.enabled { RichText::new(&u.id) } else { RichText::new(format!("{} (disabled)", u.id)).color(crate::ui::theme::map(Color32::GRAY)) }).on_hover_text(&u.comment);
                        ui.label(format!("{} {}", u.name, u.email));
                        ui.label(&u.groups);
                        ui.label(if u.expire > 0 { fmt_unix(u.expire) } else { "never".into() });
                        ui.vertical(|ui| {
                            for t in &u.tokens {
                                ui.horizontal(|ui| {
                                    ui.label(format!("{}{}", t.id, if t.privsep { "" } else { " (full rights)" })).on_hover_text(&t.comment);
                                    if ui.small_button("✖").on_hover_text("Delete token").clicked() {
                                        d.confirm = Some((format!("Delete token {}!{}? Programs using it lose access.", u.id, t.id), pc::token_delete(&u.id, &t.id)));
                                    }
                                });
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui.small_button(if u.enabled { "Disable" } else { "Enable" }).clicked() {
                                out.push(XenCommand::PveCall(pc::user_enable(&u.id, !u.enabled)));
                            }
                            if ui.small_button("🗑").clicked() {
                                if let Some(call) = take(pc::user_delete(&u.id, &d.current_user), &mut d.error) {
                                    d.confirm = Some((format!("Delete user {} and its tokens?", u.id), call));
                                }
                            }
                        });
                        ui.end_row();
                    }
                });
            });
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("New user").bold());
                ui.add(egui::TextEdit::singleline(&mut c.nu_id).desired_width(130.0).hint_text("name@pve"));
                ui.add_enabled(c.nu_id.ends_with("@pve"), egui::TextEdit::singleline(&mut c.nu_pass).password(true).desired_width(110.0).hint_text("password"));
                ui.add(egui::TextEdit::singleline(&mut c.nu_email).desired_width(140.0).hint_text("e-mail"));
                ComboBox::from_id_salt("nu_group").selected_text(if c.nu_groups.is_empty() { "group...".to_string() } else { c.nu_groups.clone() }).show_ui(ui, |ui| {
                    ui.selectable_value(&mut c.nu_groups, String::new(), "none");
                    for (g, _, _) in &groups {
                        ui.selectable_value(&mut c.nu_groups, g.clone(), g);
                    }
                });
                ui.add(egui::TextEdit::singleline(&mut c.nu_comment).desired_width(110.0).hint_text("comment"));
                if ui.button("➕").clicked() {
                    if let Some(call) = take(pc::create_user(c.nu_id.trim(), &c.nu_pass, &c.nu_email, &c.nu_groups, &c.nu_comment), &mut d.error) {
                        out.push(XenCommand::PveCall(call));
                        c.nu_id.clear();
                        c.nu_pass.clear();
                    }
                }
            });
            hint(ui, "@pam users must also exist as Linux users on every node; @pve users have a password kept by Proxmox.");
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("New API token").bold());
                ComboBox::from_id_salt("tok_user").selected_text(if c.tok_user.is_empty() { "user...".to_string() } else { c.tok_user.clone() }).show_ui(ui, |ui| {
                    for u in &users {
                        ui.selectable_value(&mut c.tok_user, u.id.clone(), &u.id);
                    }
                });
                ui.add(egui::TextEdit::singleline(&mut c.tok_id).desired_width(100.0).hint_text("token id"));
                crate::ui::theme::checkbox(ui, &mut c.tok_privsep, "Separate rights").on_hover_text("On: the token has only the permissions given to it. Off: all the rights of the user.");
                ui.add(egui::TextEdit::singleline(&mut c.tok_comment).desired_width(110.0).hint_text("comment"));
                if ui.button("➕").clicked() {
                    if let Some(call) = take(pc::token_create(&c.tok_user, c.tok_id.trim(), c.tok_privsep, &c.tok_comment), &mut d.error) {
                        out.push(XenCommand::PveCall(call));
                        c.tok_id.clear();
                    }
                }
            });
        }
        1 => {
            if pending(ui, cache, &pc::q_groups().key) {
                return;
            }
            egui::Grid::new("pve_groups").num_columns(4).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
                for (g, users, comment) in &groups {
                    ui.label(RichText::new(g).bold());
                    ui.label(users);
                    ui.label(comment);
                    if ui.small_button("🗑").clicked() {
                        d.confirm = Some((format!("Delete group {}? Its permissions are lost.", g), pc::group_delete(g)));
                    }
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut c.ng_id).desired_width(120.0).hint_text("group"));
                ui.add(egui::TextEdit::singleline(&mut c.ng_comment).desired_width(160.0).hint_text("comment"));
                if ui.button("➕ New group").clicked() {
                    if let Some(call) = take(pc::group_create(c.ng_id.trim(), &c.ng_comment), &mut d.error) {
                        out.push(XenCommand::PveCall(call));
                        c.ng_id.clear();
                        c.ng_comment.clear();
                    }
                }
            });
        }
        2 => {
            let ak = pc::q_acl().key;
            if pending(ui, cache, &ak) {
                return;
            }
            let list = pc::parse_acl(cache.ok(&ak).unwrap_or(&Value::Null));
            ScrollArea::vertical().id_salt("acl").max_height(260.0).show(ui, |ui| {
                egui::Grid::new("pve_acl").num_columns(5).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
                    for h in ["Path", "Who", "Role", "Propagate", ""] {
                        ui.label(RichText::new(h).bold());
                    }
                    ui.end_row();
                    for a in &list {
                        ui.label(&a.path);
                        ui.label(format!("{} ({})", a.who, a.kind));
                        ui.label(&a.role);
                        ui.label(if a.propagate { "yes" } else { "" });
                        if ui.small_button("✖").on_hover_text("Revoke").clicked() {
                            if let Some(call) = take(pc::acl_set(a, true), &mut d.error) {
                                d.confirm = Some((format!("Revoke {} on {} from {}?", a.role, a.path, a.who), call));
                            }
                        }
                        ui.end_row();
                    }
                });
            });
            ui.separator();
            let a = &mut c.acl;
            if a.kind.is_empty() {
                a.kind = "group".into();
                a.path = "/".into();
                a.propagate = true;
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Grant").bold());
                ui.add(egui::TextEdit::singleline(&mut a.path).desired_width(120.0)).on_hover_text("/, /vms/100, /storage/<id>, /pool/<id>, /nodes/<node>");
                for k in ["user", "group", "token"] {
                    ui.radio_value(&mut a.kind, k.to_string(), k);
                }
                ui.add(egui::TextEdit::singleline(&mut a.who).desired_width(140.0).hint_text(if a.kind == "token" { "user@pve!token" } else if a.kind == "group" { "group" } else { "user@realm" }));
                ComboBox::from_id_salt("acl_role").selected_text(if a.role.is_empty() { "role...".to_string() } else { a.role.clone() }).show_ui(ui, |ui| {
                    for (r, _, _) in &roles {
                        ui.selectable_value(&mut a.role, r.clone(), r);
                    }
                });
                crate::ui::theme::checkbox(ui, &mut a.propagate, "Propagate");
                if ui.button("➕ Grant").clicked() {
                    if let Some(call) = take(pc::acl_set(a, false), &mut d.error) {
                        out.push(XenCommand::PveCall(call));
                    }
                }
            });
        }
        3 => {
            if pending(ui, cache, &pc::q_roles().key) {
                return;
            }
            ScrollArea::vertical().id_salt("roles").max_height(380.0).show(ui, |ui| {
                for (r, builtin, privs) in &roles {
                    ui.label(RichText::new(format!("{}{}", r, if *builtin { " (built-in)" } else { "" })).bold());
                    ui.label(RichText::new(privs).small());
                }
            });
        }
        _ => {
            let rk = pc::q_realms().key;
            if pending(ui, cache, &rk) {
                return;
            }
            for (r, t) in pc::parse_realms(cache.ok(&rk).unwrap_or(&Value::Null)) {
                ui.label(format!("{} — {}", r, t));
            }
            hint(ui, "LDAP / AD / OpenID realms: Proxmox web UI (Datacenter > Permissions > Realms).");
        }
    }
}

// ---------------------------------------------------------------- SDN

pub fn sdn(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let (zk, vk) = (pc::q_zones().key, pc::q_vnets().key);
    hint(ui, "SDN changes stay pending until Apply. Needs the SDN packages (standard from PVE 8.1).");
    if pending(ui, cache, &zk) {
        return;
    }
    let zones = pc::parse_sdn(cache.ok(&zk).unwrap_or(&Value::Null), "zone", "type", &["bridge"]);
    let vnets = cache.ok(&vk).map(|v| pc::parse_sdn(v, "vnet", "zone", &["tag", "alias"])).unwrap_or_default();
    let c = &mut d.cluster_ui;
    let pend = zones.iter().chain(vnets.iter()).filter(|x| !x.3.is_empty()).count();
    ui.horizontal(|ui| {
        if ui.add_enabled(pend > 0, egui::Button::new(format!("✔ Apply SDN ({} pending)...", pend))).clicked() {
            d.confirm = Some(("Apply the SDN configuration on every node? The network of the guests on changed VNets is reloaded.".into(), pc::sdn_apply()));
        }
    });
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        ui.label(RichText::new("Zones").bold());
        for (id, kind, det, st) in &zones {
            ui.horizontal(|ui| {
                ui.label(format!("{} — {} {} {}", id, kind, det, if st.is_empty() { String::new() } else { format!("[{}]", st) }));
                if ui.small_button("🗑").clicked() {
                    if let Some(call) = take(pc::sdn_delete("zones", id, ""), &mut d.error) {
                        d.confirm = Some((format!("Delete zone {} (pending)?", id), call));
                    }
                }
            });
        }
        if c.zone_kind.is_empty() {
            c.zone_kind = "simple".into();
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut c.zone_id).desired_width(70.0).hint_text("zone"));
            ui.radio_value(&mut c.zone_kind, "simple".to_string(), "simple");
            ui.radio_value(&mut c.zone_kind, "vlan".to_string(), "vlan");
            if c.zone_kind == "vlan" {
                ui.add(egui::TextEdit::singleline(&mut c.zone_bridge).desired_width(60.0).hint_text("vmbr0"));
            }
            if ui.button("➕").clicked() {
                if let Some(call) = take(pc::zone_create(c.zone_id.trim(), &c.zone_kind, c.zone_bridge.trim()), &mut d.error) {
                    out.push(XenCommand::PveCall(call));
                    c.zone_id.clear();
                }
            }
        });
        ui.separator();
        ui.label(RichText::new("VNets").bold());
        for (id, zone, det, st) in &vnets {
            ui.horizontal(|ui| {
                if ui.selectable_label(c.vnet_sel == *id, format!("{} — {} {} {}", id, zone, det, if st.is_empty() { String::new() } else { format!("[{}]", st) })).clicked() {
                    c.vnet_sel = id.clone();
                    out.push(XenCommand::PveQuery(pc::q_subnets(id)));
                }
                if ui.small_button("🗑").clicked() {
                    if let Some(call) = take(pc::sdn_delete("vnets", id, ""), &mut d.error) {
                        d.confirm = Some((format!("Delete VNet {} (pending)?", id), call));
                    }
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut c.vnet_id).desired_width(70.0).hint_text("vnet"));
            ComboBox::from_id_salt("vnet_zone").selected_text(if c.vnet_zone.is_empty() { "zone...".to_string() } else { c.vnet_zone.clone() }).show_ui(ui, |ui| {
                for (z, _, _, _) in &zones {
                    ui.selectable_value(&mut c.vnet_zone, z.clone(), z);
                }
            });
            ui.add(egui::TextEdit::singleline(&mut c.vnet_tag).desired_width(50.0).hint_text("tag"));
            if ui.button("➕").clicked() {
                let tag = if c.vnet_tag.trim().is_empty() { Ok(None) } else { c.vnet_tag.trim().parse::<u32>().map(Some).map_err(|_| "the VLAN tag is a number".to_string()) };
                if let Some(call) = take(tag.and_then(|t| pc::vnet_create(c.vnet_id.trim(), &c.vnet_zone, t, "")), &mut d.error) {
                    out.push(XenCommand::PveCall(call));
                    c.vnet_id.clear();
                    c.vnet_tag.clear();
                }
            }
        });
        let ui = &mut cols[1];
        if c.vnet_sel.is_empty() {
            ui.label("Select a VNet to see its subnets.");
            return;
        }
        ui.label(RichText::new(format!("Subnets of {}", c.vnet_sel)).bold());
        let sk = pc::q_subnets(&c.vnet_sel).key;
        if !pending(ui, cache, &sk) {
            for (id, cidr, gw, st) in pc::parse_sdn(cache.ok(&sk).unwrap_or(&Value::Null), "subnet", "cidr", &["gateway"]) {
                ui.horizontal(|ui| {
                    ui.label(format!("{} gw {} {}", cidr, gw, if st.is_empty() { String::new() } else { format!("[{}]", st) }));
                    if ui.small_button("🗑").clicked() {
                        if let Some(call) = take(pc::sdn_delete("subnets", &id, &c.vnet_sel), &mut d.error) {
                            d.confirm = Some((format!("Delete subnet {} (pending)?", cidr), call));
                        }
                    }
                });
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut c.sub_cidr).desired_width(110.0).hint_text("10.10.0.0/24"));
            ui.add(egui::TextEdit::singleline(&mut c.sub_gw).desired_width(90.0).hint_text("gateway"));
            crate::ui::theme::checkbox(ui, &mut c.sub_snat, "SNAT");
            if ui.button("➕").clicked() {
                if let Some(call) = take(pc::subnet_create(&c.vnet_sel, &c.sub_cidr, &c.sub_gw, c.sub_snat), &mut d.error) {
                    out.push(XenCommand::PveCall(call));
                    c.sub_cidr.clear();
                    c.sub_gw.clear();
                }
            }
        });
    });
}

// ---------------------------------------------------------------- metrics, notifications

pub fn notify(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let c = &mut d.cluster_ui;
    ui.label(RichText::new("Notification targets").bold());
    let tk = pc::q_targets().key;
    if !pending(ui, cache, &tk) {
        egui::Grid::new("pve_targets").num_columns(4).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
            for (name, kind, comment, off, builtin) in pc::parse_targets(cache.ok(&tk).unwrap_or(&Value::Null)) {
                ui.label(if off { RichText::new(&name).color(crate::ui::theme::map(Color32::GRAY)) } else { RichText::new(&name) });
                ui.label(&kind);
                ui.label(&comment);
                ui.horizontal(|ui| {
                    if ui.small_button("Test").clicked() {
                        out.push(XenCommand::PveCall(pc::target_test(&name)));
                    }
                    if !builtin && ui.small_button("🗑").clicked() {
                        if let Some(call) = take(pc::endpoint_delete(&kind, &name, builtin), &mut d.error) {
                            d.confirm = Some((format!("Delete notification target {}?", name), call));
                        }
                    }
                });
                ui.end_row();
            }
        });
    }
    let e = &mut c.endpoint;
    if e.kind.is_empty() {
        e.kind = "smtp".into();
        e.mode = "starttls".into();
    }
    ui.horizontal_wrapped(|ui| {
        ui.label("New:");
        ui.radio_value(&mut e.kind, "smtp".to_string(), "SMTP");
        ui.radio_value(&mut e.kind, "gotify".to_string(), "Gotify");
        ui.add(egui::TextEdit::singleline(&mut e.name).desired_width(80.0).hint_text("name"));
        ui.add(egui::TextEdit::singleline(&mut e.server).desired_width(150.0).hint_text(if e.kind == "gotify" { "https://gotify..." } else { "smtp server" }));
        if e.kind == "gotify" {
            ui.add(egui::TextEdit::singleline(&mut e.token).password(true).desired_width(120.0).hint_text("app token"));
        } else {
            ComboBox::from_id_salt("smtp_mode").selected_text(e.mode.clone()).width(80.0).show_ui(ui, |ui| {
                for m in ["starttls", "tls", "insecure"] {
                    ui.selectable_value(&mut e.mode, m.to_string(), m);
                }
            });
            ui.add(egui::TextEdit::singleline(&mut e.from).desired_width(130.0).hint_text("from address"));
            ui.add(egui::TextEdit::singleline(&mut e.mailto).desired_width(130.0).hint_text("to address"));
            ui.add(egui::TextEdit::singleline(&mut e.username).desired_width(90.0).hint_text("user (opt.)"));
            ui.add(egui::TextEdit::singleline(&mut e.password).password(true).desired_width(90.0).hint_text("password"));
        }
        if ui.button("➕").clicked() {
            if let Some(call) = take(pc::endpoint_create(e), &mut d.error) {
                out.push(XenCommand::PveCall(call));
                *e = Endpoint::default();
            }
        }
    });
    let mk = pc::q_matchers().key;
    if let Some(v) = cache.ok(&mk) {
        ui.label(RichText::new("Matchers (which events go where)").bold());
        for (name, targets, sev, comment, off) in pc::parse_matchers(v) {
            ui.label(format!("{}{}: {} ➡ {} {}", name, if off { " (off)" } else { "" }, if sev.is_empty() { "all".into() } else { sev }, targets, comment));
        }
        hint(ui, "Matchers are edited in the Proxmox web UI (Datacenter > Notifications).");
    }
    ui.separator();
    ui.label(RichText::new("Metric servers").bold());
    let mk = pc::q_metrics().key;
    if !pending(ui, cache, &mk) {
        for (id, kind, target, off) in pc::parse_metrics(cache.ok(&mk).unwrap_or(&Value::Null)) {
            ui.horizontal(|ui| {
                ui.label(format!("{} — {} {}{}", id, kind, target, if off { " (disabled)" } else { "" }));
                if ui.small_button("🗑").clicked() {
                    d.confirm = Some((format!("Delete metric server {}?", id), pc::metric_delete(&id)));
                }
            });
        }
    }
    let m = &mut c.metric;
    if m.kind.is_empty() {
        m.kind = "influxdb".into();
        m.proto = "udp".into();
        m.port = 8089;
    }
    ui.horizontal_wrapped(|ui| {
        ui.label("New:");
        if ui.radio_value(&mut m.kind, "influxdb".to_string(), "InfluxDB").clicked() {
            m.port = 8089;
        }
        if ui.radio_value(&mut m.kind, "graphite".to_string(), "Graphite").clicked() {
            m.port = 2003;
        }
        ui.add(egui::TextEdit::singleline(&mut m.id).desired_width(80.0).hint_text("id"));
        ui.add(egui::TextEdit::singleline(&mut m.server).desired_width(130.0).hint_text("server"));
        ui.add(egui::DragValue::new(&mut m.port).range(1..=65535));
        if m.kind == "influxdb" {
            ComboBox::from_id_salt("influx_proto").selected_text(m.proto.clone()).width(60.0).show_ui(ui, |ui| {
                for p in ["udp", "http", "https"] {
                    ui.selectable_value(&mut m.proto, p.to_string(), p);
                }
            });
            if m.proto != "udp" {
                ui.add(egui::TextEdit::singleline(&mut m.organization).desired_width(80.0).hint_text("organization"));
                ui.add(egui::TextEdit::singleline(&mut m.bucket).desired_width(80.0).hint_text("bucket"));
                ui.add(egui::TextEdit::singleline(&mut m.token).password(true).desired_width(100.0).hint_text("token"));
            }
        } else {
            ui.add(egui::TextEdit::singleline(&mut m.path).desired_width(80.0).hint_text("path prefix"));
        }
        if ui.button("➕").clicked() {
            if let Some(call) = take(pc::metric_create(m), &mut d.error) {
                out.push(XenCommand::PveCall(call));
                *m = MetricServer::default();
            }
        }
    });
}

// ---------------------------------------------------------------- mappings

pub fn mappings(ui: &mut egui::Ui, d: &mut PveAdminDialog, state: &ClusterState, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    hint(ui, "A mapping gives a host device a cluster-wide name, so a guest using it can be migrated to a node with the same device.");
    let c = &mut d.cluster_ui;
    for kind in ["pci", "usb"] {
        ui.label(RichText::new(format!("{} mappings", kind.to_uppercase())).bold());
        let k = pc::q_mappings(kind).key;
        if pending(ui, cache, &k) {
            continue;
        }
        for (id, desc, map) in pc::parse_mappings(cache.ok(&k).unwrap_or(&Value::Null)) {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&id).bold()).on_hover_text(&desc);
                ui.label(RichText::new(map.join("  |  ")).small());
                if ui.small_button("🗑").clicked() {
                    d.confirm = Some((format!("Delete mapping {}? Guests using it no longer start.", id), pc::mapping_delete(kind, &id)));
                }
            });
        }
    }
    ui.separator();
    if c.map_kind.is_empty() {
        c.map_kind = "pci".into();
    }
    ui.label(RichText::new("New mapping").bold());
    ui.horizontal_wrapped(|ui| {
        let mut changed = ui.radio_value(&mut c.map_kind, "pci".to_string(), "PCI").changed();
        changed |= ui.radio_value(&mut c.map_kind, "usb".to_string(), "USB").changed();
        ComboBox::from_id_salt("map_node").selected_text(if c.map_node.is_empty() { "node...".to_string() } else { c.map_node.clone() }).show_ui(ui, |ui| {
            for n in node_names(state) {
                changed |= ui.selectable_value(&mut c.map_node, n.clone(), n).changed();
            }
        });
        if changed {
            c.map_dev.clear();
            if !c.map_node.is_empty() {
                out.push(XenCommand::PveQuery(if c.map_kind == "usb" { pg::q_usb(&c.map_node) } else { pg::q_pci(&c.map_node) }));
            }
        }
    });
    if c.map_node.is_empty() {
        return;
    }
    let q = if c.map_kind == "usb" { pg::q_usb(&c.map_node) } else { pg::q_pci(&c.map_node) };
    if pending(ui, cache, &q.key) {
        return;
    }
    let devs: Vec<HostDevice> = cache.ok(&q.key).map(|v| if c.map_kind == "usb" { pg::parse_usb(v) } else { pg::parse_pci(v) }).unwrap_or_default();
    ScrollArea::vertical().id_salt("map_devs").max_height(160.0).show(ui, |ui| {
        for dv in &devs {
            ui.radio_value(&mut c.map_dev, dv.id.clone(), format!("{} {} (group {})", dv.id, dv.name, dv.group));
        }
    });
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut c.map_id).desired_width(100.0).hint_text("mapping name"));
        ui.add(egui::TextEdit::singleline(&mut c.map_desc).desired_width(160.0).hint_text("description"));
        if ui.button("➕ Create").clicked() {
            let r = devs.iter().find(|x| x.id == c.map_dev).ok_or_else(|| "choose a device".to_string()).and_then(|dv| pc::mapping_create(&c.map_kind, c.map_id.trim(), &c.map_node, dv, &c.map_desc));
            if let Some(call) = take(r, &mut d.error) {
                out.push(XenCommand::PveCall(call));
                c.map_id.clear();
                c.map_desc.clear();
            }
        }
    });
}

// ---------------------------------------------------------------- log, options

pub fn cluster_log(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &PveDataCache) {
    let k = pc::q_cluster_log().key;
    let c = &mut d.cluster_ui;
    ui.horizontal(|ui| {
        ui.label("Filter:");
        ui.add(egui::TextEdit::singleline(&mut c.log_filter).desired_width(200.0));
        hint(ui, "last 500 entries");
    });
    if pending(ui, cache, &k) {
        return;
    }
    let f = c.log_filter.to_lowercase();
    ScrollArea::both().id_salt("clog").max_height(420.0).show(ui, |ui| {
        for (t, node, user, tag, msg, pri) in pc::parse_cluster_log(cache.ok(&k).unwrap_or(&Value::Null)) {
            let line = format!("{} {} {} {}: {}", fmt_unix(t), node, user, tag, msg);
            if !f.is_empty() && !line.to_lowercase().contains(&f) {
                continue;
            }
            let txt = RichText::new(line).monospace().size(11.0);
            ui.label(if pri <= 3 { txt.color(crate::ui::theme::rgb(200, 40, 40)) } else if pri == 4 { txt.color(crate::ui::theme::rgb(190, 120, 0)) } else { txt });
        }
    });
}

pub fn options(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &mut PveDataCache, out: &mut Vec<XenCommand>) {
    let k = pc::q_options().key;
    if pending(ui, cache, &k) {
        return;
    }
    let c = &mut d.cluster_ui;
    let orig = pc::parse_options(cache.ok(&k).unwrap_or(&Value::Null));
    let o = c.opts.get_or_insert_with(|| orig.clone());
    egui::Grid::new("dcopts").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        let combo = |ui: &mut egui::Ui, id: &str, v: &mut String, items: &[(&str, &str)]| {
            let shown = items.iter().find(|x| x.0 == v.as_str()).map(|x| x.1).unwrap_or(v.as_str()).to_string();
            ComboBox::from_id_salt(id).selected_text(shown).show_ui(ui, |ui| {
                for (val, lbl) in items {
                    ui.selectable_value(v, val.to_string(), *lbl);
                }
            });
        };
        ui.label("Keyboard (noVNC)");
        combo(ui, "kb", &mut o.keyboard, &[("", "default"), ("en-us", "en-us"), ("it", "it"), ("de", "de"), ("fr", "fr"), ("es", "es"), ("en-gb", "en-gb")]);
        ui.end_row();
        ui.label("Console viewer");
        combo(ui, "cons", &mut o.console, &[("", "default"), ("html5", "noVNC"), ("xtermjs", "xterm.js"), ("vv", "SPICE"), ("applet", "applet")]);
        ui.end_row();
        ui.label("E-mail from");
        ui.add(egui::TextEdit::singleline(&mut o.email_from).desired_width(220.0));
        ui.end_row();
        ui.label("MAC prefix");
        ui.add(egui::TextEdit::singleline(&mut o.mac_prefix).desired_width(100.0).hint_text("BC:24:11"));
        ui.end_row();
        ui.label("Max workers (bulk)");
        ui.add(egui::TextEdit::singleline(&mut o.max_workers).desired_width(60.0));
        ui.end_row();
        ui.label("Migration");
        ui.horizontal(|ui| {
            combo(ui, "migtype", &mut o.migration_type, &[("", "default (secure)"), ("secure", "secure"), ("insecure", "insecure")]);
            ui.add(egui::TextEdit::singleline(&mut o.migration_network).desired_width(140.0).hint_text("network CIDR"));
        });
        ui.end_row();
        ui.label("HA shutdown policy");
        combo(ui, "hashut", &mut o.ha_shutdown, &[("", "default (conditional)"), ("conditional", "conditional"), ("freeze", "freeze"), ("failover", "failover"), ("migrate", "migrate")]);
        ui.end_row();
    });
    let mut reset = false;
    ui.horizontal(|ui| {
        if ui.add_enabled(*o != orig, egui::Button::new("Apply")).clicked() {
            if let Some(call) = take(pc::set_options(o), &mut d.error) {
                out.push(XenCommand::PveCall(call));
                cache.forget(&k);
                reset = true;
            }
        }
        if ui.button("Reset").clicked() {
            reset = true;
        }
    });
    if reset {
        c.opts = None;
    }
    if c.opts.as_ref().map(|o| o.migration_type == "insecure").unwrap_or(false) {
        ui.label(red("Insecure migration sends guest memory unencrypted: use it only on a dedicated network."));
    }
}
