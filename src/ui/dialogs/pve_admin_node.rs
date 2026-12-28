//! Proxmox administration window, node sections: physical disks, system
//! (DNS, time, hosts, subscription), network interfaces, bulk actions,
//! ACME, task log.

use crate::ui::theme::Bold as _;
use super::pve_admin::{green, pending, red, PveAdminDialog, PveDataCache};
use super::pve_create::node_names;
use crate::model::ClusterState;
use crate::pve::admin::Query;
use crate::pve::map::fmt_unix;
use crate::pve::node::{self as pn, Disk, Dns, NewIface};
use crate::xenapi::XenCommand;
use egui::{Color32, ComboBox, RichText, ScrollArea};
use serde_json::Value;

#[derive(Default)]
pub struct NodeUi {
    smart_dev: String,
    zfs_name: String,
    zfs_raid: String,
    zfs_devs: Vec<String>,
    thin_name: String,
    thin_dev: String,
    dns: Option<(String, Dns)>,
    tz: String,
    hosts: Option<(String, String)>,
    new_if: NewIface,
    bulk_target: String,
    task_sel: String,
    task_filter: String,
}

fn fmt_bytes(b: u64) -> String {
    super::cross_pool_copy::format_bytes(b)
}

pub fn queries_disks(n: &str, ui: &NodeUi) -> Vec<Query> {
    let mut q = vec![pn::q_disks(n), pn::q_zfs(n), pn::q_lvm(n), pn::q_lvmthin(n)];
    if !ui.smart_dev.is_empty() {
        q.push(pn::q_smart(n, &ui.smart_dev));
    }
    q
}

pub fn queries_system(n: &str) -> Vec<Query> {
    vec![pn::q_dns(n), pn::q_time(n), pn::q_hosts(n), pn::q_subscription(n)]
}

pub fn queries_acme(n: &str) -> Vec<Query> {
    vec![pn::q_node_config(n), pn::q_acme_accounts(), pn::q_acme_plugins()]
}

pub fn queries_tasks(ui: &NodeUi) -> Vec<Query> {
    let mut q = vec![pn::q_tasks()];
    if let Some(l) = pn::q_task_log(&ui.task_sel) {
        q.push(l);
    }
    q
}

pub fn disks(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let node = d.node.clone();
    let key = pn::q_disks(&node).key;
    if pending(ui, cache, &key) {
        return;
    }
    let list = pn::parse_disks(cache.ok(&key).unwrap_or(&Value::Null));
    let s = &mut d.node_ui;
    ScrollArea::vertical().id_salt("disks").max_height(200.0).show(ui, |ui| {
        egui::Grid::new("pve_disks").num_columns(7).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
            for h in ["Device", "Type", "Model / serial", "Size", "Health", "Wear left", "Usage"] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for k in &list {
                if ui.selectable_label(s.smart_dev == k.dev, &k.dev).on_hover_text("Show SMART data").clicked() {
                    s.smart_dev = k.dev.clone();
                    out.push(XenCommand::PveQuery(pn::q_smart(&node, &k.dev)));
                }
                ui.label(&k.kind);
                ui.label(format!("{} {}", k.model, k.serial));
                ui.label(fmt_bytes(k.size));
                ui.label(match k.health.as_str() {
                    "PASSED" | "OK" => green(&k.health),
                    "" | "UNKNOWN" => RichText::new(if k.health.is_empty() { "—" } else { "UNKNOWN" }).color(crate::ui::theme::map(Color32::GRAY)),
                    other => red(other),
                });
                ui.label(k.wearout.map(|w| format!("{}%", w)).unwrap_or_else(|| "—".into()));
                ui.label(if k.used.is_empty() { RichText::new("unused").color(crate::ui::theme::rgb(0, 110, 200)) } else { RichText::new(&k.used) });
                ui.end_row();
            }
        });
    });
    if let Some(k) = list.iter().find(|k| k.dev == s.smart_dev).cloned() {
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("SMART of {}", k.dev)).bold());
            if ui.add_enabled(k.used.is_empty() || k.used == "partitions", egui::Button::new(red("Wipe disk..."))).on_hover_text("Erase partitions and signatures (only unused disks)").clicked() {
                match pn::wipe_disk(&node, &k) {
                    Ok(c) => d.confirm = Some((format!("Wipe {} ({} {})? All its data is lost.", k.dev, k.model, fmt_bytes(k.size)), c)),
                    Err(e) => d.error = Some(e),
                }
            }
            if ui.add_enabled(k.used.is_empty(), egui::Button::new("Initialize GPT")).clicked() {
                match pn::init_gpt(&node, &k) {
                    Ok(c) => out.push(XenCommand::PveCall(c)),
                    Err(e) => d.error = Some(e),
                }
            }
        });
        let sk = pn::q_smart(&node, &k.dev).key;
        if !pending(ui, cache, &sk) {
            let (h, lines) = pn::parse_smart(cache.ok(&sk).unwrap_or(&Value::Null));
            ui.label(format!("Health: {}", h));
            ScrollArea::vertical().id_salt("smart").max_height(140.0).show(ui, |ui| {
                for l in lines {
                    ui.label(RichText::new(l).monospace().size(11.0));
                }
            });
        }
    }
    ui.separator();
    let s = &mut d.node_ui;
    let mut pools = Vec::new();
    for (q, f) in [(pn::q_zfs(&node), pn::parse_zfs as fn(&Value) -> Vec<pn::Pool>), (pn::q_lvm(&node), pn::parse_lvm), (pn::q_lvmthin(&node), pn::parse_lvmthin)] {
        if let Some(v) = cache.ok(&q.key) {
            pools.extend(f(v));
        }
    }
    egui::Grid::new("pve_pools").num_columns(4).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
        for h in ["Pool / VG", "Kind", "Used / size", "Health"] {
            ui.label(RichText::new(h).bold());
        }
        ui.end_row();
        for p in &pools {
            ui.label(&p.name);
            ui.label(&p.kind);
            ui.label(format!("{} / {}", fmt_bytes(p.used), fmt_bytes(p.size)));
            ui.label(if p.health.is_empty() || p.health == "ONLINE" { green(if p.health.is_empty() { "—" } else { "ONLINE" }) } else { red(&p.health) });
            ui.end_row();
        }
    });
    let unused: Vec<&Disk> = list.iter().filter(|k| k.used.is_empty()).collect();
    if unused.is_empty() {
        return;
    }
    ui.separator();
    ui.label(RichText::new("New pool on unused disks").bold());
    if s.zfs_raid.is_empty() {
        s.zfs_raid = "mirror".into();
    }
    s.zfs_devs.retain(|x| unused.iter().any(|k| &k.dev == x));
    ui.horizontal_wrapped(|ui| {
        ui.label("ZFS");
        ui.add(egui::TextEdit::singleline(&mut s.zfs_name).desired_width(80.0).hint_text("name"));
        ComboBox::from_id_salt("zfs_raid").selected_text(s.zfs_raid.clone()).width(80.0).show_ui(ui, |ui| {
            for (r, _) in pn::RAID_LEVELS {
                ui.selectable_value(&mut s.zfs_raid, r.to_string(), r);
            }
        });
        for k in &unused {
            let mut on = s.zfs_devs.contains(&k.dev);
            if crate::ui::theme::checkbox(ui, &mut on, &k.dev).changed() {
                if on {
                    s.zfs_devs.push(k.dev.clone());
                } else {
                    s.zfs_devs.retain(|x| x != &k.dev);
                }
            }
        }
        if ui.button("Create ZFS pool...").clicked() {
            match pn::create_zfs(&node, s.zfs_name.trim(), &s.zfs_raid, &s.zfs_devs, "", true) {
                Ok(c) => d.confirm = Some((format!("Create ZFS pool {} ({}) on {}? These disks are erased.", s.zfs_name.trim(), s.zfs_raid, s.zfs_devs.join(", ")), c)),
                Err(e) => d.error = Some(e),
            }
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("LVM-thin");
        ui.add(egui::TextEdit::singleline(&mut s.thin_name).desired_width(80.0).hint_text("name"));
        ComboBox::from_id_salt("thin_dev").selected_text(if s.thin_dev.is_empty() { "disk...".to_string() } else { s.thin_dev.clone() }).show_ui(ui, |ui| {
            for k in &unused {
                ui.selectable_value(&mut s.thin_dev, k.dev.clone(), format!("{} {}", k.dev, fmt_bytes(k.size)));
            }
        });
        if ui.button("Create LVM-thin...").clicked() {
            match pn::create_lvmthin(&node, s.thin_name.trim(), &s.thin_dev, true) {
                Ok(c) => d.confirm = Some((format!("Create LVM-thin {} on {}? The disk is erased.", s.thin_name.trim(), s.thin_dev), c)),
                Err(e) => d.error = Some(e),
            }
        }
    });
}

pub fn system(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let node = d.node.clone();
    let s = &mut d.node_ui;
    let (dk, tk, hk, sk) = (pn::q_dns(&node).key, pn::q_time(&node).key, pn::q_hosts(&node).key, pn::q_subscription(&node).key);
    ui.label(RichText::new("DNS").bold());
    if !pending(ui, cache, &dk) {
        if s.dns.as_ref().map(|x| x.0 != node).unwrap_or(true) {
            s.dns = Some((node.clone(), pn::parse_dns(cache.ok(&dk).unwrap_or(&Value::Null))));
        }
        if let Some((_, dns)) = s.dns.as_mut() {
            ui.horizontal(|ui| {
                ui.label("Search domain");
                ui.add(egui::TextEdit::singleline(&mut dns.search).desired_width(140.0));
                for (i, sv) in dns.servers.iter_mut().enumerate() {
                    ui.label(format!("DNS {}", i + 1));
                    ui.add(egui::TextEdit::singleline(sv).desired_width(110.0));
                }
                if ui.button("Apply").clicked() {
                    match pn::set_dns(&node, dns) {
                        Ok(c) => out.push(XenCommand::PveCall(c)),
                        Err(e) => d.error = Some(e),
                    }
                }
            });
        }
    }
    ui.separator();
    ui.label(RichText::new("Time").bold());
    if !pending(ui, cache, &tk) {
        let t = cache.ok(&tk).cloned().unwrap_or(Value::Null);
        let tz = crate::pve::admin::st(&t, "timezone");
        if s.tz.is_empty() {
            s.tz = tz.clone();
        }
        ui.horizontal(|ui| {
            ui.label(format!("Node time: {}  (UTC {})", fmt_unix(crate::pve::admin::num(&t, "localtime")), fmt_unix(crate::pve::admin::num(&t, "time"))));
            ui.label("Time zone");
            ui.add(egui::TextEdit::singleline(&mut s.tz).desired_width(140.0));
            if ui.add_enabled(s.tz != tz, egui::Button::new("Apply")).clicked() {
                match pn::set_timezone(&node, &s.tz) {
                    Ok(c) => out.push(XenCommand::PveCall(c)),
                    Err(e) => d.error = Some(e),
                }
            }
        });
    }
    ui.separator();
    ui.label(RichText::new("Subscription").bold());
    if !pending(ui, cache, &sk) {
        let v = cache.ok(&sk).cloned().unwrap_or(Value::Null);
        let st = |k: &str| crate::pve::admin::st(&v, k);
        let status = st("status");
        ui.label(if status == "active" { green(format!("active — {} {} (due {})", st("productname"), st("level"), st("nextduedate"))) } else { RichText::new(format!("{} {}", if status.is_empty() { "none" } else { &status }, st("message"))).color(crate::ui::theme::map(Color32::GRAY)) });
    }
    ui.separator();
    ui.label(RichText::new("/etc/hosts").bold());
    if !pending(ui, cache, &hk) {
        let v = cache.ok(&hk).cloned().unwrap_or(Value::Null);
        let digest = crate::pve::admin::st(&v, "digest");
        if s.hosts.as_ref().map(|h| h.0 != digest).unwrap_or(true) {
            s.hosts = Some((digest.clone(), crate::pve::admin::st(&v, "data")));
        }
        if let Some((dg, text)) = s.hosts.as_mut() {
            ScrollArea::vertical().id_salt("hosts").max_height(140.0).show(ui, |ui| {
                ui.add(egui::TextEdit::multiline(text).code_editor().desired_width(f32::INFINITY).desired_rows(6));
            });
            if ui.button("Save /etc/hosts...").clicked() {
                d.confirm = Some((format!("Write /etc/hosts of {}? A wrong entry for the node name breaks the cluster.", node), pn::set_hosts(&node, text, dg)));
            }
        }
    }
}

pub fn network(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let node = d.node.clone();
    let key = pn::q_network(&node).key;
    ui.label(RichText::new("Changes stay pending until Apply (ifreload). The interfaces carrying the node address cannot be deleted here.").small().color(crate::ui::theme::map(Color32::GRAY)));
    if pending(ui, cache, &key) {
        return;
    }
    let list = pn::parse_network(cache.ok(&key).unwrap_or(&Value::Null));
    let prot = pn::protected_ifaces(&list);
    ScrollArea::vertical().id_salt("ifaces").max_height(220.0).show(ui, |ui| {
        egui::Grid::new("pve_ifaces").num_columns(7).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
            for h in ["Name", "Type", "Active", "Address", "Gateway", "Ports / slaves", ""] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for i in &list {
                ui.label(&i.name).on_hover_text(&i.comment);
                ui.label(format!("{}{}", i.kind, if i.vlan_aware { " (VLAN aware)" } else { "" }));
                ui.label(if i.active { green("yes") } else { RichText::new("no").color(crate::ui::theme::map(Color32::GRAY)) });
                ui.label(&i.cidr);
                ui.label(&i.gateway);
                ui.label(&i.ports);
                if prot.contains(&i.name) {
                    ui.label(RichText::new("🔒").color(crate::ui::theme::map(Color32::GRAY))).on_hover_text("Management connection");
                } else if matches!(i.kind.as_str(), "bridge" | "bond" | "vlan") && ui.small_button("🗑").clicked() {
                    match pn::delete_iface(&node, &i.name, &list) {
                        Ok(c) => d.confirm = Some((format!("Delete {} on {} (pending until Apply)? Guests using it lose the network.", i.name, node), c)),
                        Err(e) => d.error = Some(e),
                    }
                }
                ui.end_row();
            }
        });
    });
    ui.horizontal(|ui| {
        if ui.button("✔ Apply configuration...").clicked() {
            d.confirm = Some((format!("Apply the pending network changes on {}? A wrong change can make the node unreachable.", node), pn::network_apply(&node)));
        }
        if ui.button("↩ Revert pending changes").clicked() {
            out.push(XenCommand::PveCall(pn::network_revert(&node)));
        }
    });
    ui.separator();
    let n = &mut d.node_ui.new_if;
    if n.kind.is_empty() {
        n.kind = "bridge".into();
    }
    ui.label(RichText::new("New interface").bold());
    ui.horizontal_wrapped(|ui| {
        for k in ["bridge", "vlan", "bond"] {
            ui.radio_value(&mut n.kind, k.to_string(), k);
        }
        let hint = match n.kind.as_str() {
            "bridge" => "vmbr1",
            "bond" => "bond1",
            _ => "eno1.20",
        };
        ui.add(egui::TextEdit::singleline(&mut n.name).desired_width(80.0).hint_text(hint));
        if n.kind != "vlan" {
            ui.add(egui::TextEdit::singleline(&mut n.ports).desired_width(120.0).hint_text(if n.kind == "bond" { "slaves: eno3 eno4" } else { "ports: eno3" }));
        }
        if n.kind == "bridge" {
            crate::ui::theme::checkbox(ui, &mut n.vlan_aware, "VLAN aware");
        }
        if n.kind == "bond" {
            ComboBox::from_id_salt("bond_mode").selected_text(if n.bond_mode.is_empty() { "active-backup".to_string() } else { n.bond_mode.clone() }).show_ui(ui, |ui| {
                for m in ["active-backup", "802.3ad", "balance-rr", "balance-xor", "balance-alb", "balance-tlb", "broadcast"] {
                    ui.selectable_value(&mut n.bond_mode, m.to_string(), m);
                }
            });
        }
        ui.add(egui::TextEdit::singleline(&mut n.cidr).desired_width(120.0).hint_text("address/prefix (opt.)"));
        ui.add(egui::TextEdit::singleline(&mut n.comment).desired_width(100.0).hint_text("comment"));
        if ui.button("➕ Create (pending)").clicked() {
            match pn::create_iface(&node, n, &list) {
                Ok(c) => {
                    out.push(XenCommand::PveCall(c));
                    *n = NewIface { kind: n.kind.clone(), ..Default::default() };
                    d.error = None;
                }
                Err(e) => d.error = Some(e),
            }
        }
    });
}

pub fn bulk(ui: &mut egui::Ui, d: &mut PveAdminDialog, state: &ClusterState) {
    let node = d.node.clone();
    ui.label("Actions on every guest of the node (guests with 'start at boot' for Start all, in their start order).");
    ui.add_space(6.0);
    let s = &mut d.node_ui;
    ui.horizontal(|ui| {
        if ui.button("▶ Start all...").clicked() {
            if let Ok(c) = pn::bulk(&node, "startall", "") {
                d.confirm = Some((format!("Start every guest marked 'start at boot' on {}?", node), c));
            }
        }
        if ui.button(red("⏹ Stop all...")).clicked() {
            if let Ok(c) = pn::bulk(&node, "stopall", "") {
                d.confirm = Some((format!("Shut down EVERY guest on {}?", node), c));
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label("Migrate all to");
        ComboBox::from_id_salt("migall").selected_text(if s.bulk_target.is_empty() { "node...".to_string() } else { s.bulk_target.clone() }).show_ui(ui, |ui| {
            for n in node_names(state).into_iter().filter(|n| *n != node) {
                ui.selectable_value(&mut s.bulk_target, n.clone(), n);
            }
        });
        if ui.button("🚚 Migrate all...").clicked() {
            match pn::bulk(&node, "migrateall", &s.bulk_target) {
                Ok(c) => d.confirm = Some((format!("Migrate every guest of {} to {} (running VMs live, local disks copied)?", node, s.bulk_target), c)),
                Err(e) => d.error = Some(e),
            }
        }
    });
    ui.add_space(6.0);
    ui.label(RichText::new("HA maintenance mode of a node is only available from the node shell: ha-manager crm-command node-maintenance enable <node>.").small().color(crate::ui::theme::map(Color32::GRAY)));
}

pub fn acme(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let node = d.node.clone();
    ui.label(RichText::new("ACME (Let's Encrypt)").bold());
    let ck = pn::q_node_config(&node).key;
    if pending(ui, cache, &ck) {
        return;
    }
    let doms = pn::acme_domains(cache.ok(&ck).unwrap_or(&Value::Null));
    let accounts: Vec<String> = cache.ok(&pn::q_acme_accounts().key).map(|v| crate::pve::admin::arr(v).iter().map(|a| crate::pve::admin::st(a, "name")).collect()).unwrap_or_default();
    let plugins: Vec<String> = cache.ok(&pn::q_acme_plugins().key).map(|v| crate::pve::admin::arr(v).iter().map(|a| format!("{} ({})", crate::pve::admin::st(a, "plugin"), crate::pve::admin::st(a, "type"))).collect()).unwrap_or_default();
    ui.label(format!("Accounts: {}", if accounts.is_empty() { "none".to_string() } else { accounts.join(", ") }));
    ui.label(format!("Challenge plugins: {}", if plugins.is_empty() { "standalone HTTP only".to_string() } else { plugins.join(", ") }));
    ui.label(format!("Domains of {}: {}", node, if doms.is_empty() { "none".to_string() } else { doms.join(", ") }));
    ui.horizontal(|ui| {
        let ok = !doms.is_empty() && !accounts.is_empty();
        if ui.add_enabled(ok, egui::Button::new("Order certificate")).clicked() {
            out.push(XenCommand::PveCall(pn::acme_certificate(&node, false)));
        }
        if ui.add_enabled(ok, egui::Button::new("Renew now")).clicked() {
            out.push(XenCommand::PveCall(pn::acme_certificate(&node, true)));
        }
    });
    ui.label(RichText::new("Accounts, plugins and domains are configured in the Proxmox web UI (Datacenter > ACME, Node > Certificates). pveproxy restarts with the new certificate: this console reconnects by itself.").small().color(crate::ui::theme::map(Color32::GRAY)));
}

pub fn tasks(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let key = pn::q_tasks().key;
    if pending(ui, cache, &key) {
        return;
    }
    let s = &mut d.node_ui;
    ui.horizontal(|ui| {
        ui.label("Filter:");
        ui.add(egui::TextEdit::singleline(&mut s.task_filter).desired_width(160.0).hint_text("type, guest, node, user"));
    });
    let f = s.task_filter.to_lowercase();
    let list: Vec<pn::TaskRow> = pn::parse_tasks(cache.ok(&key).unwrap_or(&Value::Null))
        .into_iter()
        .filter(|t| f.is_empty() || [&t.kind, &t.id, &t.node, &t.user, &t.status].iter().any(|x| x.to_lowercase().contains(&f)))
        .collect();
    ui.columns(2, |cols| {
        ScrollArea::vertical().id_salt("tasklist").max_height(400.0).show(&mut cols[0], |ui| {
            for t in &list {
                let st = if t.end == 0 { RichText::new("running").color(crate::ui::theme::rgb(0, 110, 200)) } else if t.status == "OK" { green("OK") } else { red(&t.status) };
                ui.horizontal(|ui| {
                    if ui.selectable_label(s.task_sel == t.upid, format!("{} {} {} {}", fmt_unix(t.start), t.node, t.kind, t.id)).on_hover_text(&t.user).clicked() {
                        s.task_sel = t.upid.clone();
                        if let Some(q) = pn::q_task_log(&t.upid) {
                            out.push(XenCommand::PveQuery(q));
                        }
                    }
                    ui.label(st);
                });
            }
        });
        let ui = &mut cols[1];
        match pn::q_task_log(&s.task_sel) {
            None => {
                ui.label("Select a task to see its log.");
            }
            Some(q) => {
                if ui.button("🔄 Reload log").clicked() {
                    out.push(XenCommand::PveQuery(q.clone()));
                }
                if !pending(ui, cache, &q.key) {
                    ScrollArea::both().id_salt("tasklog").max_height(380.0).stick_to_bottom(true).show(ui, |ui| {
                        for l in crate::pve::admin::parse_syslog(cache.ok(&q.key).unwrap_or(&Value::Null)) {
                            ui.label(RichText::new(l).monospace().size(11.0));
                        }
                    });
                }
            }
        }
    });
}
