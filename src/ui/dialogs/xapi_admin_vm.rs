//! XCP-ng administration window, part 2: networks (internal, VLAN, bond),
//! disk moves, snapshot schedules (VMSS), vApps, VM options and USB passthrough.

use crate::ui::theme::Bold as _;
use super::xapi_admin::{green, host_name, pending, red, vm_combo, vm_name, XapiAdminDialog, XapiDataCache};
use crate::model::{ClusterState, VmPowerState};
use crate::xenapi::admin::{self, VmssSpec};
use crate::xenapi::XenCommand;
use egui::{ComboBox, DragValue, RichText, ScrollArea};
use serde_json::Value;

/// Form fields of the VM sections.
pub struct VmUi {
    // networks
    net_name: String,
    net_desc: String,
    net_mtu: u32,
    vlan_name: String,
    vlan_pif: String,
    vlan_tag: i64,
    bond_name: String,
    bond_mode: String,
    bond_pifs: Vec<String>,
    // move disk
    disk_target: std::collections::HashMap<String, String>,
    // schedules
    vmss: VmssSpec,
    vmss_vm: String,
    vmss_sel: String,
    // vApps
    app_name: String,
    app_desc: String,
    app_vm: String,
    app_sel: String,
    // VM options
    boot_order: String,
    boot_for: String,
    // USB
    usb_vm: std::collections::HashMap<String, String>,
}

impl Default for VmUi {
    fn default() -> Self {
        VmUi {
            net_name: String::new(),
            net_desc: String::new(),
            net_mtu: 1500,
            vlan_name: String::new(),
            vlan_pif: String::new(),
            vlan_tag: 100,
            bond_name: "Bond".into(),
            bond_mode: "active-backup".into(),
            bond_pifs: Vec::new(),
            disk_target: Default::default(),
            vmss: VmssSpec {
                name: String::new(),
                kind: "snapshot".into(),
                frequency: "daily".into(),
                retained: 7,
                minute: 0,
                hour: 1,
                days: vec!["Sunday".into()],
                vms: Vec::new(),
            },
            vmss_vm: String::new(),
            vmss_sel: admin::NULL_REF.into(),
            app_name: String::new(),
            app_desc: String::new(),
            app_vm: String::new(),
            app_sel: admin::NULL_REF.into(),
            boot_order: String::new(),
            boot_for: String::new(),
            usb_vm: Default::default(),
        }
    }
}

// ---------------------------------------------------------------- networks

pub fn networks(ui: &mut egui::Ui, d: &mut XapiAdminDialog, state: &ClusterState, cache: &XapiDataCache, out: &mut Vec<XenCommand>) {
    let bkey = admin::q_bonds().key;
    let bonds = cache.ok(&bkey).map(admin::bonds).unwrap_or_default();
    let bond_masters: Vec<&str> = bonds.iter().map(|b| b.master.as_str()).collect();
    let bond_slaves: Vec<&str> = bonds.iter().flat_map(|b| b.slaves.iter().map(|s| s.as_str())).collect();

    ScrollArea::vertical().id_salt("xapi_nets").max_height(230.0).show(ui, |ui| {
        egui::Grid::new("xapi_nets_grid").num_columns(5).striped(true).spacing([14.0, 3.0]).show(ui, |ui| {
            for h in ["Network", "Kind", "Bridge", "MTU", ""] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            let mut nets: Vec<&crate::model::NetworkRecord> = state.networks.iter().collect();
            nets.sort_by(|a, b| a.name_label.to_lowercase().cmp(&b.name_label.to_lowercase()));
            for n in nets {
                let pifs: Vec<&crate::model::PifRecord> = state.pifs.iter().filter(|p| p.network_ref == n.opaque_ref).collect();
                let vlan = pifs.iter().find(|p| p.vlan >= 0).map(|p| p.vlan);
                let bond = pifs.iter().any(|p| bond_masters.contains(&p.opaque_ref.as_str()));
                let kind = if let Some(t) = vlan {
                    format!("VLAN {}", t)
                } else if bond {
                    "bond".to_string()
                } else if pifs.is_empty() {
                    "internal".to_string()
                } else if pifs.iter().any(|p| p.management) {
                    "physical (management)".to_string()
                } else {
                    "physical".to_string()
                };
                ui.label(&n.name_label).on_hover_text(&n.name_description);
                ui.label(kind);
                ui.label(&n.bridge);
                ui.label(n.mtu.to_string());
                let removable = !bond && (vlan.is_some() || pifs.is_empty()) && !pifs.iter().any(|p| p.management);
                if removable {
                    if ui.small_button("Delete").clicked() {
                        let vlan_pifs: Vec<String> = pifs.iter().filter(|p| p.vlan >= 0).map(|p| p.opaque_ref.clone()).collect();
                        d.ask_confirm(
                            format!("Delete network '{}'{}? XAPI refuses if a VM still has a NIC on it.", n.name_label, if vlan_pifs.is_empty() { String::new() } else { format!(" and its VLAN on {} hosts", vlan_pifs.len()) }),
                            admin::destroy_network(&n.opaque_ref, &n.name_label, &vlan_pifs),
                        );
                    }
                } else if bond {
                    if let Some(b) = bonds.iter().find(|b| pifs.iter().any(|p| p.opaque_ref == b.master)) {
                        if ui.small_button("Delete bond").clicked() {
                            let host = pifs.iter().find(|p| p.opaque_ref == b.master).map(|p| host_name(state, &p.host_ref)).unwrap_or_default();
                            d.ask_confirm(
                                format!("Delete bond '{}' on {} ({})? Traffic on it stops until the NICs are reconfigured.", n.name_label, host, b.mode),
                                admin::destroy_bond(&b.opaque_ref, &n.name_label),
                            );
                        }
                    } else {
                        ui.label("");
                    }
                } else {
                    ui.label("");
                }
                ui.end_row();
            }
        });
    });
    if cache.get(&bkey).is_none() {
        pending(ui, cache, &bkey);
    }
    let v = &mut d.vm_ui;
    ui.separator();
    ui.label(RichText::new("New internal network (no physical NIC, VMs on the same host only)").bold());
    ui.horizontal(|ui| {
        ui.label("Name");
        ui.add(egui::TextEdit::singleline(&mut v.net_name).desired_width(160.0));
        ui.label("Description");
        ui.add(egui::TextEdit::singleline(&mut v.net_desc).desired_width(160.0));
        ui.label("MTU");
        ui.add(DragValue::new(&mut v.net_mtu).range(576..=9216));
        if ui.add_enabled(!v.net_name.trim().is_empty(), egui::Button::new("➕ Create")).clicked() {
            out.push(XenCommand::XapiCall(admin::create_network(v.net_name.trim(), v.net_desc.trim(), v.net_mtu)));
            v.net_name.clear();
            v.net_desc.clear();
        }
    });

    // physical NICs of the master (the VLAN is created on the same device of every host)
    let master = state.hosts.iter().find(|h| h.is_master).map(|h| h.opaque_ref.clone()).unwrap_or_default();
    let phys = |host: &str| -> Vec<&crate::model::PifRecord> {
        let mut p: Vec<&crate::model::PifRecord> = state.pifs.iter().filter(|p| p.host_ref == host && p.vlan < 0 && !bond_slaves.contains(&p.opaque_ref.as_str())).collect();
        p.sort_by(|a, b| a.device.cmp(&b.device));
        p
    };
    ui.add_space(4.0);
    ui.label(RichText::new("New VLAN (on every host of the pool)").bold());
    ui.horizontal(|ui| {
        ui.label("Name");
        ui.add(egui::TextEdit::singleline(&mut v.vlan_name).desired_width(140.0));
        ui.label("NIC");
        let sel_dev = state.pifs.iter().find(|p| p.opaque_ref == v.vlan_pif).map(|p| p.device.clone()).unwrap_or_else(|| "(choose)".into());
        ComboBox::from_id_salt("xapi_vlan_pif").selected_text(sel_dev).show_ui(ui, |ui| {
            for p in phys(&master) {
                let net = state.networks.iter().find(|n| n.opaque_ref == p.network_ref).map(|n| n.name_label.clone()).unwrap_or_default();
                ui.selectable_value(&mut v.vlan_pif, p.opaque_ref.clone(), format!("{} ({})", p.device, net));
            }
        });
        ui.label("Tag");
        ui.add(DragValue::new(&mut v.vlan_tag).range(1..=4094));
        ui.label("MTU");
        ui.add(DragValue::new(&mut v.net_mtu).range(576..=9216));
        let taken = state.pifs.iter().any(|p| p.vlan == v.vlan_tag as i32 && state.pifs.iter().any(|q| q.opaque_ref == v.vlan_pif && q.device == p.device));
        if ui.add_enabled(!v.vlan_name.trim().is_empty() && !v.vlan_pif.is_empty() && !taken, egui::Button::new("➕ Create")).clicked() {
            out.push(XenCommand::XapiCall(admin::create_vlan(v.vlan_name.trim(), &format!("VLAN {}", v.vlan_tag), &v.vlan_pif, v.vlan_tag, v.net_mtu)));
            v.vlan_name.clear();
        }
        if taken {
            ui.label(red("tag already used on this NIC"));
        }
    });

    ui.add_space(4.0);
    ui.label(RichText::new(format!("New bond on {} (repeat on every host of the pool)", host_name(state, &d.host))).bold());
    let host = d.host.clone();
    ui.horizontal_wrapped(|ui| {
        for p in phys(&host) {
            if bond_masters.contains(&p.opaque_ref.as_str()) {
                continue;
            }
            let mut on = v.bond_pifs.contains(&p.opaque_ref);
            let label = if p.management { format!("{} (management)", p.device) } else { p.device.clone() };
            if crate::ui::theme::checkbox(ui, &mut on, label).changed() {
                if on {
                    v.bond_pifs.push(p.opaque_ref.clone());
                } else {
                    v.bond_pifs.retain(|x| x != &p.opaque_ref);
                }
            }
        }
    });
    v.bond_pifs.retain(|r| state.pifs.iter().any(|p| &p.opaque_ref == r && p.host_ref == host));
    let mut new_host = d.host.clone();
    let mut confirm: Option<(String, admin::Call)> = None;
    let v = &mut d.vm_ui;
    ui.horizontal(|ui| {
        ui.label("Host");
        ComboBox::from_id_salt("xapi_bond_host").selected_text(host_name(state, &new_host)).show_ui(ui, |ui| {
            for h in &state.hosts {
                ui.selectable_value(&mut new_host, h.opaque_ref.clone(), &h.name_label);
            }
        });
        ui.label("Name");
        ui.add(egui::TextEdit::singleline(&mut v.bond_name).desired_width(120.0));
        ui.label("Mode");
        ComboBox::from_id_salt("xapi_bond_mode").selected_text(v.bond_mode.clone()).show_ui(ui, |ui| {
            for m in admin::BOND_MODES {
                ui.selectable_value(&mut v.bond_mode, m.to_string(), m);
            }
        });
        let ok = v.bond_pifs.len() >= 2 && !v.bond_name.trim().is_empty();
        if ui.add_enabled(ok, egui::Button::new("➕ Create bond")).clicked() {
            let mgmt = state.pifs.iter().any(|p| v.bond_pifs.contains(&p.opaque_ref) && p.management);
            let devs: Vec<String> = state.pifs.iter().filter(|p| v.bond_pifs.contains(&p.opaque_ref)).map(|p| p.device.clone()).collect();
            let call = admin::create_bond(v.bond_name.trim(), &v.bond_pifs, &v.bond_mode, v.net_mtu);
            v.bond_pifs.clear();
            confirm = Some((
                format!(
                    "Bond {} on {} ({})?{} The NICs are reconfigured: the host loses network for a few seconds.",
                    devs.join(" + "),
                    host_name(state, &host),
                    v.bond_mode,
                    if mgmt { " The management interface moves to the bond." } else { "" }
                ),
                call,
            ));
        }
    });
    d.host = new_host;
    if let Some((q, c)) = confirm {
        d.ask_confirm(q, c);
    }
}

// ---------------------------------------------------------------- move disk

pub fn move_disk(ui: &mut egui::Ui, d: &mut XapiAdminDialog, state: &ClusterState) {
    let Some(vm) = state.vms.iter().find(|v| v.opaque_ref == d.vm) else {
        ui.label("Choose a VM.");
        return;
    };
    let running = vm.power_state == VmPowerState::Running;
    ui.label(if running {
        RichText::new("The VM is running: disks are moved live (VDI.pool_migrate), the VM keeps working.")
    } else {
        RichText::new("The VM is not running: a disk is copied (VDI.copy) to the new SR as a new, unattached disk; the original stays attached. Running VMs move their disks live.")
    });
    let srs: Vec<&crate::model::SrRecord> = state.srs.iter().filter(|s| !matches!(s.sr_type.as_str(), "iso" | "udev")).collect();
    let disks: Vec<(&crate::model::VbdRecord, &crate::model::VdiRecord)> = state
        .vbds
        .iter()
        .filter(|b| b.vm_ref == vm.opaque_ref && b.vbd_type == "Disk" && !b.empty)
        .filter_map(|b| state.vdis.iter().find(|v| v.opaque_ref == b.vdi_ref).map(|v| (b, v)))
        .collect();
    if disks.is_empty() {
        ui.label("This VM has no disks.");
        return;
    }
    let mut action: Option<(String, admin::Call)> = None;
    egui::Grid::new("xapi_disks").num_columns(5).striped(true).spacing([14.0, 4.0]).show(ui, |ui| {
        for h in ["Device", "Disk", "Size", "SR", "Move to"] {
            ui.label(RichText::new(h).bold());
        }
        ui.end_row();
        for (b, v) in &disks {
            let sr_name = state.srs.iter().find(|s| s.opaque_ref == v.sr_ref).map(|s| s.name_label.clone()).unwrap_or_default();
            ui.label(&b.userdevice);
            ui.label(&v.name_label);
            ui.label(format!("{:.1} GiB", v.virtual_size_bytes as f64 / 1073741824.0));
            ui.label(&sr_name);
            ui.horizontal(|ui| {
                let target = d.vm_ui.disk_target.entry(v.opaque_ref.clone()).or_default();
                let tname = srs.iter().find(|s| &s.opaque_ref == target).map(|s| s.name_label.clone()).unwrap_or_else(|| "(choose)".into());
                ComboBox::from_id_salt(("xapi_disk_sr", &v.opaque_ref)).selected_text(tname.clone()).show_ui(ui, |ui| {
                    for s in &srs {
                        if s.opaque_ref != v.sr_ref {
                            let free = s.physical_size_bytes.saturating_sub(s.physical_utilisation_bytes) as f64 / 1073741824.0;
                            ui.selectable_value(target, s.opaque_ref.clone(), format!("{} ({:.0} GiB free)", s.name_label, free));
                        }
                    }
                });
                let ok = !target.is_empty() && *target != v.sr_ref;
                let label = if running { "Move live" } else { "Copy" };
                if ui.add_enabled(ok, egui::Button::new(label)).clicked() {
                    let t = target.clone();
                    action = Some(if running {
                        (
                            format!("Move disk '{}' ({}) of {} live from {} to {}? It can take a long time; the VM keeps running.", v.name_label, b.userdevice, vm.name_label, sr_name, tname),
                            admin::vdi_pool_migrate(&v.opaque_ref, &v.name_label, &t, &tname),
                        )
                    } else {
                        (
                            format!("Copy disk '{}' of {} to {}? A new disk is created there; attach it in the Storage tab and delete the old one if you want to move it.", v.name_label, vm.name_label, tname),
                            admin::vdi_copy(&v.opaque_ref, &v.name_label, &t, &tname),
                        )
                    });
                }
            });
            ui.end_row();
        }
    });
    if let Some((q, c)) = action {
        d.ask_confirm(q, c);
    }
}

// ---------------------------------------------------------------- snapshot schedules

pub fn schedules(ui: &mut egui::Ui, d: &mut XapiAdminDialog, state: &ClusterState, cache: &XapiDataCache, out: &mut Vec<XenCommand>) {
    let key = admin::q_vmss().key;
    if pending(ui, cache, &key) {
        return;
    }
    let list = admin::vmss_list(cache.ok(&key).unwrap_or(&Value::Null));
    if list.is_empty() {
        ui.label("No snapshot schedules in this pool.");
    }
    egui::Grid::new("xapi_vmss").num_columns(7).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
        if !list.is_empty() {
            for h in ["Schedule", "On", "Type", "When", "Keep", "VMs", ""] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
        }
        for s in &list {
            ui.label(&s.name).on_hover_text(format!("Last run: {}", admin::fmt_xapi_time(&s.last_run)));
            let mut on = s.enabled;
            if crate::ui::theme::checkbox(ui, &mut on, "").changed() {
                out.push(XenCommand::XapiCall(admin::vmss_set_enabled(&s.opaque_ref, &s.name, on)));
            }
            ui.label(s.kind.replace('_', " "));
            ui.label(s.when());
            ui.label(s.retained.to_string());
            let names: Vec<String> = s.vms.iter().map(|v| vm_name(state, v)).collect();
            ui.label(names.len().to_string()).on_hover_text(names.join("\n"));
            ui.horizontal(|ui| {
                if ui.small_button("Run now").clicked() {
                    out.push(XenCommand::XapiCall(admin::vmss_run_now(&s.opaque_ref, &s.name)));
                }
                if ui.small_button("Delete").clicked() {
                    d.ask_confirm(
                        format!("Delete schedule '{}'? Its {} VMs are unassigned; snapshots already taken are kept.", s.name, s.vms.len()),
                        admin::vmss_destroy(&s.opaque_ref, &s.name, &s.vms),
                    );
                }
            });
            ui.end_row();
        }
    });
    let v = &mut d.vm_ui;
    ui.separator();
    ui.label(RichText::new("Assign a VM").bold());
    ui.horizontal(|ui| {
        vm_combo(ui, "xapi_vmss_vm", state, &mut v.vmss_vm);
        ui.label("➡");
        let cur = list.iter().find(|s| s.opaque_ref == v.vmss_sel).map(|s| s.name.clone()).unwrap_or_else(|| "(none)".into());
        ComboBox::from_id_salt("xapi_vmss_sel").selected_text(cur).show_ui(ui, |ui| {
            ui.selectable_value(&mut v.vmss_sel, admin::NULL_REF.to_string(), "(none)");
            for s in &list {
                ui.selectable_value(&mut v.vmss_sel, s.opaque_ref.clone(), &s.name);
            }
        });
        if ui.add_enabled(!v.vmss_vm.is_empty(), egui::Button::new("Apply")).clicked() {
            out.push(XenCommand::XapiCall(admin::vmss_assign(&v.vmss_vm, &vm_name(state, &v.vmss_vm), &v.vmss_sel)));
        }
    });
    if let Some(s) = list.iter().find(|s| s.vms.contains(&v.vmss_vm)) {
        ui.label(RichText::new(format!("{} currently uses '{}'", vm_name(state, &v.vmss_vm), s.name)).weak());
    }
    ui.separator();
    ui.label(RichText::new("New schedule").bold());
    let spec = &mut v.vmss;
    egui::Grid::new("xapi_vmss_new").num_columns(2).show(ui, |ui| {
        ui.label("Name");
        ui.text_edit_singleline(&mut spec.name);
        ui.end_row();
        ui.label("Type");
        ComboBox::from_id_salt("xapi_vmss_type").selected_text(spec.kind.replace('_', " ")).show_ui(ui, |ui| {
            for t in admin::VMSS_TYPES {
                ui.selectable_value(&mut spec.kind, t.to_string(), t.replace('_', " "));
            }
        });
        ui.end_row();
        ui.label("Frequency");
        ui.horizontal(|ui| {
            for f in admin::VMSS_FREQUENCIES {
                ui.radio_value(&mut spec.frequency, f.to_string(), f);
            }
        });
        ui.end_row();
        ui.label("At");
        ui.horizontal(|ui| {
            if spec.frequency != "hourly" {
                ui.add(DragValue::new(&mut spec.hour).range(0..=23).suffix(" h"));
            }
            ComboBox::from_id_salt("xapi_vmss_min").width(60.0).selected_text(format!(":{:02}", spec.minute)).show_ui(ui, |ui| {
                for m in [0u32, 15, 30, 45] {
                    ui.selectable_value(&mut spec.minute, m, format!(":{:02}", m));
                }
            });
        });
        ui.end_row();
        if spec.frequency == "weekly" {
            ui.label("Days");
            ui.horizontal_wrapped(|ui| {
                for day in admin::WEEKDAYS {
                    let mut on = spec.days.iter().any(|x| x == day);
                    if crate::ui::theme::checkbox(ui, &mut on, &day[..3]).changed() {
                        if on {
                            spec.days.push(day.to_string());
                        } else {
                            spec.days.retain(|x| x != day);
                        }
                    }
                }
            });
            ui.end_row();
        }
        ui.label("Snapshots kept");
        ui.add(DragValue::new(&mut spec.retained).range(1..=10));
        ui.end_row();
    });
    // keep the days in week order
    spec.days.sort_by_key(|x| admin::WEEKDAYS.iter().position(|w| w == x));
    let valid = admin::vmss_validate(spec);
    ui.horizontal(|ui| {
        if ui.add_enabled(valid.is_ok(), egui::Button::new("➕ Create schedule")).clicked() {
            out.push(XenCommand::XapiCall(admin::vmss_create(spec)));
            spec.name.clear();
        }
        if let Err(e) = valid {
            ui.label(RichText::new(e).weak());
        }
    });
    ui.label(RichText::new("Quiesced snapshots need the VSS provider in Windows guests. Assign VMs after creating the schedule.").weak());
}

// ---------------------------------------------------------------- vApps

pub fn vapps(ui: &mut egui::Ui, d: &mut XapiAdminDialog, state: &ClusterState, cache: &XapiDataCache, out: &mut Vec<XenCommand>) {
    let key = admin::q_appliances().key;
    if pending(ui, cache, &key) {
        return;
    }
    let list = admin::appliances(cache.ok(&key).unwrap_or(&Value::Null));
    ui.label(RichText::new("A vApp starts and stops its VMs together, in the order and with the delays set in High Availability (order / start delay).").weak());
    if list.is_empty() {
        ui.label("No vApps in this pool.");
    }
    egui::Grid::new("xapi_vapps").num_columns(3).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
        for a in &list {
            ui.label(&a.name).on_hover_text(&a.description);
            let names: Vec<String> = a.vms.iter().map(|v| vm_name(state, v)).collect();
            ui.label(format!("{} VMs", names.len())).on_hover_text(names.join("\n"));
            ui.horizontal(|ui| {
                for (action, label) in [("start", "▶ Start"), ("clean_shutdown", "⏹ Shut down")] {
                    if ui.small_button(label).clicked() {
                        out.push(XenCommand::XapiCall(admin::appliance_power(&a.opaque_ref, &a.name, action)));
                    }
                }
                if ui.small_button("Force shut down").clicked() {
                    d.ask_confirm(format!("Force shut down every VM of vApp '{}'? Unsaved data in the guests is lost.", a.name), admin::appliance_power(&a.opaque_ref, &a.name, "hard_shutdown"));
                }
                if ui.small_button("Delete").clicked() {
                    d.ask_confirm(format!("Delete vApp '{}'? Its VMs are kept.", a.name), admin::appliance_destroy(&a.opaque_ref, &a.name, &a.vms));
                }
            });
            ui.end_row();
        }
    });
    let v = &mut d.vm_ui;
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Assign a VM").bold());
        vm_combo(ui, "xapi_app_vm", state, &mut v.app_vm);
        ui.label("➡");
        let cur = list.iter().find(|a| a.opaque_ref == v.app_sel).map(|a| a.name.clone()).unwrap_or_else(|| "(none)".into());
        ComboBox::from_id_salt("xapi_app_sel").selected_text(cur).show_ui(ui, |ui| {
            ui.selectable_value(&mut v.app_sel, admin::NULL_REF.to_string(), "(none)");
            for a in &list {
                ui.selectable_value(&mut v.app_sel, a.opaque_ref.clone(), &a.name);
            }
        });
        if ui.add_enabled(!v.app_vm.is_empty(), egui::Button::new("Apply")).clicked() {
            out.push(XenCommand::XapiCall(admin::appliance_assign(&v.app_vm, &vm_name(state, &v.app_vm), &v.app_sel)));
        }
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new("New vApp").bold());
        ui.label("Name");
        ui.add(egui::TextEdit::singleline(&mut v.app_name).desired_width(150.0));
        ui.label("Description");
        ui.add(egui::TextEdit::singleline(&mut v.app_desc).desired_width(180.0));
        if ui.add_enabled(!v.app_name.trim().is_empty(), egui::Button::new("➕ Create")).clicked() {
            out.push(XenCommand::XapiCall(admin::appliance_create(v.app_name.trim(), v.app_desc.trim(), &[])));
            v.app_name.clear();
            v.app_desc.clear();
        }
    });
}

// ---------------------------------------------------------------- VM options

pub fn vm_options(ui: &mut egui::Ui, d: &mut XapiAdminDialog, state: &ClusterState, cache: &XapiDataCache, out: &mut Vec<XenCommand>) {
    let Some(vm) = state.vms.iter().find(|v| v.opaque_ref == d.vm) else {
        ui.label("Choose a VM.");
        return;
    };
    let key = admin::q_vm(&vm.opaque_ref).key;
    if pending(ui, cache, &key) {
        return;
    }
    let o = admin::vm_options(cache.ok(&key).unwrap_or(&Value::Null));
    let name = vm.name_label.clone();
    let r = vm.opaque_ref.clone();
    let halted = vm.power_state == VmPowerState::Halted;

    let mut protected = o.protected;
    if ui
        .checkbox(&mut protected, "Protect from accidental deletion")
        .on_hover_text("blocked_operations: destroy — the VM cannot be deleted until this is cleared")
        .changed()
    {
        out.push(XenCommand::XapiCall(admin::vm_protection(&r, &name, protected)));
    }
    let mut auto = o.auto_poweron;
    if crate::ui::theme::checkbox(ui, &mut auto, "Start automatically with the host (auto power-on)").on_hover_text("other_config:auto_poweron on the VM and on the pool").changed() {
        out.push(XenCommand::XapiCall(admin::vm_auto_poweron(&r, &name, &state.pool.opaque_ref, auto)));
    }
    ui.add_space(4.0);
    if d.vm_ui.boot_for != r {
        d.vm_ui.boot_for = r.clone();
        d.vm_ui.boot_order = o.boot_order.clone();
    }
    ui.horizontal(|ui| {
        ui.label("Boot order");
        ui.add(egui::TextEdit::singleline(&mut d.vm_ui.boot_order).desired_width(60.0));
        ui.label(RichText::new("c = disk, d = DVD, n = network").weak());
        let order = d.vm_ui.boot_order.trim().to_lowercase();
        let ok = admin::valid_boot_order(&order) && order != o.boot_order;
        if ui.add_enabled(ok, egui::Button::new("Apply")).clicked() {
            out.push(XenCommand::XapiCall(admin::vm_boot_order(&r, &name, &order)));
        }
    });
    if o.boot_order.is_empty() {
        ui.label(RichText::new("No HVM boot order set (PV guest or default).").weak());
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("vTPM").bold());
        if o.vtpms.is_empty() {
            ui.label("none");
            let ok = halted && o.uefi;
            if ui.add_enabled(ok, egui::Button::new("➕ Add vTPM")).on_disabled_hover_text("Needs a halted UEFI VM (XCP-ng 8.3)").clicked() {
                out.push(XenCommand::XapiCall(admin::vtpm_add(&r, &name)));
            }
        } else {
            ui.label(green(format!("{} attached", o.vtpms.len())));
            if ui.add_enabled(halted, egui::Button::new("Remove")).on_disabled_hover_text("Shut the VM down first").clicked() {
                d.ask_confirm(
                    format!("Remove the vTPM of {}? Its secrets (BitLocker keys, Windows Hello) are lost.", name),
                    admin::vtpm_remove(&o.vtpms[0], &r, &name),
                );
            }
        }
    });
    ui.label(RichText::new(format!("Firmware: {} · state: {}", if o.uefi { "UEFI" } else { "BIOS" }, o.power_state)).weak());
}

// ---------------------------------------------------------------- USB

pub fn usb(ui: &mut egui::Ui, d: &mut XapiAdminDialog, state: &ClusterState, cache: &XapiDataCache, out: &mut Vec<XenCommand>) {
    let pkey = admin::q_pusbs().key;
    let vkey = admin::q_vusbs().key;
    if pending(ui, cache, &pkey) {
        return;
    }
    let pusbs: Vec<admin::Pusb> = admin::pusbs(cache.ok(&pkey).unwrap_or(&Value::Null)).into_iter().filter(|p| p.host == d.host).collect();
    let vusbs = cache.ok(&vkey).map(admin::vusbs).unwrap_or_default();
    let hname = host_name(state, &d.host);
    ui.horizontal(|ui| {
        ui.label(format!("USB devices of {}", hname));
        if ui.button("🔍 Scan").clicked() {
            out.push(XenCommand::XapiCall(admin::pusb_scan(&d.host, &hname)));
        }
    });
    if pusbs.is_empty() {
        ui.label("No USB devices found (hubs and keyboards are not listed).");
    }
    let mut confirm: Option<(String, admin::Call)> = None;
    egui::Grid::new("xapi_pusb").num_columns(4).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
        for p in &pusbs {
            ui.label(&p.path);
            ui.label(&p.description);
            let mut on = p.passthrough;
            if crate::ui::theme::checkbox(ui, &mut on, "passthrough").changed() {
                out.push(XenCommand::XapiCall(admin::pusb_passthrough(&p.opaque_ref, &p.description, on)));
            }
            let used = vusbs.iter().find(|u| u.group == p.group);
            match used {
                Some(u) => {
                    ui.horizontal(|ui| {
                        ui.label(format!("➡ {}{}", vm_name(state, &u.vm), if u.attached { "" } else { " (attached at boot)" }));
                        if ui.small_button("Detach").clicked() {
                            confirm = Some((format!("Detach {} from {}?", p.description, vm_name(state, &u.vm)), admin::vusb_destroy(&u.opaque_ref)));
                        }
                    });
                }
                None if p.passthrough => {
                    ui.horizontal(|ui| {
                        let sel = d.vm_ui.usb_vm.entry(p.opaque_ref.clone()).or_default();
                        vm_combo(ui, &format!("xapi_usb_vm_{}", p.opaque_ref), state, sel);
                        let halted = state.vms.iter().any(|v| &v.opaque_ref == sel && v.power_state == VmPowerState::Halted);
                        if ui.add_enabled(halted, egui::Button::new("Attach")).on_disabled_hover_text("Choose a halted VM").clicked() {
                            out.push(XenCommand::XapiCall(admin::vusb_create(sel, &vm_name(state, sel), &p.group)));
                        }
                    });
                }
                None => {
                    ui.label(RichText::new("enable passthrough to attach").weak());
                }
            }
            ui.end_row();
        }
    });
    if let Some((q, c)) = confirm {
        d.ask_confirm(q, c);
    }
    let others: Vec<&admin::Vusb> = vusbs.iter().filter(|u| !pusbs.iter().any(|p| p.group == u.group)).collect();
    if !others.is_empty() {
        ui.separator();
        ui.label(RichText::new("USB devices of VMs on other hosts").weak());
        for u in others {
            ui.label(format!("{}{}", vm_name(state, &u.vm), if u.attached { " (attached)" } else { "" }));
        }
    }
}
