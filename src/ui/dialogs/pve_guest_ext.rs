//! Proxmox guest tools, further sections: hardware (CPU, firmware, machine,
//! display, PCI / USB passthrough), cloud-init, QEMU guest agent, unused
//! disks and disk reassignment, remote migration to another cluster.

use crate::ui::theme::Bold as _;
use super::pve_admin::{green, pending, red, PveDataCache};
use super::pve_create::storages;
use super::pve_guest::PveGuestDialog;
use crate::model::ClusterState;
use crate::pve::admin::{self, Query};
use crate::pve::guest::{self as pg, CloudInit, Hardware, HostDevice, RemoteMigrate};
use crate::pve::map::{parse_host_ref, parse_vm_ref};
use crate::xenapi::XenCommand;
use egui::{Color32, ComboBox, RichText, ScrollArea};
use serde_json::Value;

#[derive(Default)]
pub struct GuestExt {
    hw: Option<Hardware>,
    efi_storage: String,
    dev_kind: String,
    dev_source: String,
    dev_pcie: bool,
    ci: Option<CloudInit>,
    ci_storage: String,
    exec_line: String,
    exec_pid: Option<u64>,
    exec_polled: f64,
    reassign_disk: String,
    reassign_vm: String,
    reassign_key: String,
    remote: RemoteMigrate,
    remote_vmid: String,
}

/// Reads for the extra sections (agent info only for running VMs).
pub fn queries(d: &PveGuestDialog, running: bool) -> Vec<Query> {
    let mut q = Vec::new();
    if d.kind == "qemu" && running {
        for c in ["get-osinfo", "get-host-name", "get-fsinfo"] {
            q.push(pg::q_agent(&d.node, d.vmid, c));
        }
    }
    q
}

fn hint(ui: &mut egui::Ui, t: &str) {
    ui.label(RichText::new(t).small().color(crate::ui::theme::map(Color32::GRAY)));
}

fn cfg_of<'a>(cache: &'a PveDataCache, d: &PveGuestDialog) -> Option<&'a Value> {
    cache.ok(&admin::q_guest_config(&d.node, &d.kind, d.vmid).key)
}

fn push(out: &mut Vec<XenCommand>, cfgq: &Query, c: admin::Call) {
    out.push(XenCommand::PveCall(c.then(cfgq.clone())));
}

// ---------------------------------------------------------------- hardware

pub fn hardware(ui: &mut egui::Ui, d: &mut PveGuestDialog, state: &ClusterState, cache: &mut PveDataCache, out: &mut Vec<XenCommand>) {
    let cfgq = admin::q_guest_config(&d.node, &d.kind, d.vmid);
    let key = cfgq.key.clone();
    if pending(ui, cache, &key) {
        return;
    }
    let cfg = cache.ok(&key).cloned().unwrap_or(Value::Null);
    let orig = Hardware::from_config(&cfg);
    let x = &mut d.ext;
    let mut hw = x.hw.take().unwrap_or_else(|| orig.clone());
    hint(ui, "CPU, firmware, machine and display changes apply at the next full stop / start of the VM.");
    egui::Grid::new("pve_hw").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        ui.label("CPU type");
        ComboBox::from_id_salt("hw_cpu").selected_text(if hw.cpu.is_empty() { "default".to_string() } else { hw.cpu.clone() }).show_ui(ui, |ui| {
            ui.selectable_value(&mut hw.cpu, String::new(), "default");
            for c in pg::CPU_TYPES {
                ui.selectable_value(&mut hw.cpu, c.to_string(), c);
            }
        });
        ui.end_row();
        ui.label("Sockets");
        ui.horizontal(|ui| {
            ui.add(egui::DragValue::new(&mut hw.sockets).range(1..=8));
            crate::ui::theme::checkbox(ui, &mut hw.numa, "NUMA");
        });
        ui.end_row();
        ui.label("Firmware");
        ui.horizontal(|ui| {
            ui.radio_value(&mut hw.bios, "seabios".to_string(), "SeaBIOS");
            ui.radio_value(&mut hw.bios, "ovmf".to_string(), "UEFI (OVMF)");
        });
        ui.end_row();
        if hw.bios == "ovmf" && !hw.has_efidisk {
            ui.label("EFI disk on");
            let sts = storages(state, &d.node, "images");
            if !sts.contains(&x.efi_storage) {
                x.efi_storage = sts.first().cloned().unwrap_or_default();
            }
            ComboBox::from_id_salt("hw_efi").selected_text(x.efi_storage.clone()).show_ui(ui, |ui| {
                for s in sts {
                    ui.selectable_value(&mut x.efi_storage, s.clone(), s);
                }
            });
            ui.end_row();
        }
        ui.label("Machine");
        ui.horizontal(|ui| {
            let q35 = hw.is_q35();
            if ui.radio(!q35, "i440fx").clicked() {
                hw.machine.clear();
            }
            if ui.radio(q35, "q35").clicked() && !q35 {
                hw.machine = "q35".into();
            }
            ui.add(egui::TextEdit::singleline(&mut hw.machine).desired_width(120.0).hint_text("default")).on_hover_text("Pinned version, e.g. pc-q35-8.1 (Windows guests)");
        });
        ui.end_row();
        ui.label("Display");
        ComboBox::from_id_salt("hw_vga").selected_text(if hw.vga.is_empty() { "default".to_string() } else { hw.vga.clone() }).show_ui(ui, |ui| {
            ui.selectable_value(&mut hw.vga, String::new(), "default");
            for v in pg::VGA_TYPES {
                ui.selectable_value(&mut hw.vga, v.to_string(), v);
            }
        });
        ui.end_row();
        ui.label("Guest agent");
        crate::ui::theme::checkbox(ui, &mut hw.agent, "QEMU guest agent installed in the VM");
        ui.end_row();
    });
    if hw.bios != orig.bios && orig.bios == "seabios" {
        ui.label(red("Switching an installed OS from BIOS to UEFI usually makes it unbootable."));
    }
    let mut keep = true;
    ui.horizontal(|ui| {
        if ui.add_enabled(hw != orig, egui::Button::new("💾 Apply")).clicked() {
            match pg::set_hardware(&d.node, d.vmid, &hw, &x.efi_storage) {
                Ok(c) => {
                    push(out, &cfgq, c);
                    cache.forget(&key);
                    keep = false;
                    d.error = None;
                }
                Err(e) => d.error = Some(e),
            }
        }
        if ui.button("Reset").clicked() {
            keep = false;
        }
    });
    ui.separator();
    ui.label(RichText::new("Passthrough devices").bold());
    for (k, v) in &orig.devices {
        ui.horizontal(|ui| {
            ui.label(format!("{}: {}", k, v));
            if ui.small_button("✖").on_hover_text("Remove").clicked() {
                d.confirm = Some((format!("Remove {} ({}) from {}?", k, v, d.name), pg::remove_key(&d.node, "qemu", d.vmid, k).then(admin::q_guest_config(&d.node, "qemu", d.vmid))));
            }
        });
    }
    if orig.devices.is_empty() {
        hint(ui, "None.");
    }
    if x.dev_kind.is_empty() {
        x.dev_kind = "hostpci".into();
    }
    ui.horizontal(|ui| {
        let mut changed = ui.radio_value(&mut x.dev_kind, "hostpci".to_string(), "PCI").changed();
        changed |= ui.radio_value(&mut x.dev_kind, "usb".to_string(), "USB").changed();
        if changed {
            x.dev_source.clear();
        }
        if x.dev_kind == "hostpci" {
            ui.add_enabled(orig.is_q35(), egui::Checkbox::new(&mut x.dev_pcie, "PCI Express")).on_disabled_hover_text("needs machine q35");
        }
    });
    let pci = x.dev_kind == "hostpci";
    let (hq, mq) = if pci { (pg::q_pci(&d.node), crate::pve::cluster::q_mappings("pci")) } else { (pg::q_usb(&d.node), crate::pve::cluster::q_mappings("usb")) };
    for q in [&hq, &mq] {
        if cache.get(&q.key).is_none() && !d.asked.contains(&q.key) {
            d.asked.insert(q.key.clone());
            out.push(XenCommand::PveQuery(q.clone()));
        }
    }
    let devs: Vec<HostDevice> = cache.ok(&hq.key).map(|v| if pci { pg::parse_pci(v) } else { pg::parse_usb(v) }).unwrap_or_default();
    let maps = cache.ok(&mq.key).map(crate::pve::cluster::parse_mappings).unwrap_or_default();
    ScrollArea::vertical().id_salt("hw_devs").max_height(150.0).show(ui, |ui| {
        for (id, desc, _) in &maps {
            ui.radio_value(&mut x.dev_source, format!("mapping={}", id), format!("🔗 mapping {} {}", id, desc));
        }
        for dv in &devs {
            ui.radio_value(&mut x.dev_source, dv.id.clone(), format!("{} {} {}", dv.id, dv.name, if pci { format!("(IOMMU group {})", dv.group) } else { String::new() }));
        }
        if devs.is_empty() && maps.is_empty() {
            hint(ui, "Reading the host devices...");
        }
    });
    if pci {
        hint(ui, "PCI passthrough needs IOMMU enabled on the node; the whole IOMMU group goes to the VM, and the VM can no longer be live-migrated.");
    }
    if ui.button("➕ Add device").clicked() {
        let prefix = if pci { "hostpci" } else { "usb" };
        let r = pg::free_dev_key(&orig.devices, prefix, if pci { 16 } else { 14 }).ok_or_else(|| "no free slot".to_string()).and_then(|k| pg::add_device(&d.node, d.vmid, &k, &x.dev_source, x.dev_pcie && pci));
        match r {
            Ok(c) => {
                push(out, &cfgq, c);
                x.dev_source.clear();
                d.error = None;
            }
            Err(e) => d.error = Some(e),
        }
    }
    if keep {
        x.hw = Some(hw);
    }
}

// ---------------------------------------------------------------- cloud-init

pub fn cloudinit(ui: &mut egui::Ui, d: &mut PveGuestDialog, state: &ClusterState, cache: &mut PveDataCache, out: &mut Vec<XenCommand>) {
    let cfgq = admin::q_guest_config(&d.node, &d.kind, d.vmid);
    let key = cfgq.key.clone();
    if pending(ui, cache, &key) {
        return;
    }
    let cfg = cache.ok(&key).cloned().unwrap_or(Value::Null);
    let orig = CloudInit::from_config(&cfg);
    let x = &mut d.ext;
    if orig.drive.is_none() {
        ui.label("This VM has no cloud-init drive. Add one, then fill in user, keys and network.");
        let sts = storages(state, &d.node, "images");
        if !sts.contains(&x.ci_storage) {
            x.ci_storage = sts.first().cloned().unwrap_or_default();
        }
        ui.horizontal(|ui| {
            ComboBox::from_id_salt("ci_st").selected_text(x.ci_storage.clone()).show_ui(ui, |ui| {
                for s in sts {
                    ui.selectable_value(&mut x.ci_storage, s.clone(), s);
                }
            });
            if ui.button("➕ Add cloud-init drive").clicked() {
                match pg::add_cloudinit_drive(&d.node, d.vmid, &cfg, &x.ci_storage) {
                    Ok(c) => {
                        push(out, &cfgq, c);
                        cache.forget(&key);
                    }
                    Err(e) => d.error = Some(e),
                }
            }
        });
        return;
    }
    let mut ci = x.ci.take().unwrap_or_else(|| orig.clone());
    egui::Grid::new("pve_ci").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        ui.label("User");
        ui.add(egui::TextEdit::singleline(&mut ci.user).desired_width(160.0).hint_text("image default"));
        ui.end_row();
        ui.label("Password");
        ui.add(egui::TextEdit::singleline(&mut ci.password).password(true).desired_width(160.0).hint_text(if ci.has_password { "set (leave empty to keep)" } else { "none" }));
        ui.end_row();
        ui.label("SSH keys");
        ui.add(egui::TextEdit::multiline(&mut ci.sshkeys).desired_rows(3).desired_width(420.0).hint_text("one public key per line"));
        ui.end_row();
        ui.label("IP config (net0)");
        ui.add(egui::TextEdit::singleline(&mut ci.ipconfig0).desired_width(320.0).hint_text("ip=dhcp  or  ip=192.168.1.10/24,gw=192.168.1.1"));
        ui.end_row();
        ui.label("DNS server");
        ui.add(egui::TextEdit::singleline(&mut ci.nameserver).desired_width(160.0).hint_text("host settings"));
        ui.end_row();
        ui.label("Search domain");
        ui.add(egui::TextEdit::singleline(&mut ci.searchdomain).desired_width(160.0).hint_text("host settings"));
        ui.end_row();
    });
    if !pg::valid_ipconfig(ci.ipconfig0.trim()) {
        ui.label(red("IP config not valid"));
    }
    let mut keep = true;
    ui.horizontal(|ui| {
        if ui.add_enabled(ci != orig, egui::Button::new("💾 Apply")).clicked() {
            match pg::set_cloudinit(&d.node, d.vmid, &ci) {
                Ok(c) => {
                    push(out, &cfgq, c);
                    cache.forget(&key);
                    keep = false;
                    d.error = None;
                }
                Err(e) => d.error = Some(e),
            }
        }
        if ui.button("🔄 Regenerate image").on_hover_text("Rebuild the cloud-init drive now (otherwise it happens at the next start)").clicked() {
            out.push(XenCommand::PveCall(pg::regenerate_cloudinit(&d.node, d.vmid)));
        }
        if ui.button("Reset").clicked() {
            keep = false;
        }
    });
    hint(ui, "Cloud-init runs inside the guest at boot: changes take effect at the next start (most images apply the network only on first boot).");
    if keep {
        x.ci = Some(ci);
    }
}

// ---------------------------------------------------------------- guest agent

pub fn agent(ui: &mut egui::Ui, d: &mut PveGuestDialog, running: bool, cache: &mut PveDataCache, out: &mut Vec<XenCommand>) {
    if !running {
        ui.label("The VM is not running: the guest agent answers only from a running VM.");
        return;
    }
    let cfg_on = cfg_of(cache, d).map(crate::pve::agent_enabled).unwrap_or(false);
    if !cfg_on {
        ui.label(red("The guest agent is disabled in the VM options (Hardware section)."));
    }
    let osk = pg::q_agent(&d.node, d.vmid, "get-osinfo").key;
    let hk = pg::q_agent(&d.node, d.vmid, "get-host-name").key;
    let fk = pg::q_agent(&d.node, d.vmid, "get-fsinfo").key;
    match cache.get(&osk) {
        Some(Err(e)) => {
            ui.label(red(format!("Agent not answering: {}", e)));
        }
        None => {
            pending(ui, cache, &osk);
        }
        Some(Ok(v)) => {
            let r = pg::agent_result(v);
            let os = admin::st(r, "pretty-name");
            let os = if os.is_empty() { format!("{} {}", admin::st(r, "name"), admin::st(r, "version")) } else { os };
            let host = cache.ok(&hk).map(|v| admin::st(pg::agent_result(v), "host-name")).unwrap_or_default();
            ui.label(green(format!("✔ Agent running — {} — host name {}", os, host)));
            ui.label(format!("Kernel {}", admin::st(r, "kernel-release")));
        }
    }
    if let Some(v) = cache.ok(&fk) {
        egui::Grid::new("agent_fs").num_columns(3).striped(true).spacing([12.0, 2.0]).show(ui, |ui| {
            for f in pg::parse_fsinfo(v) {
                ui.label(&f.mountpoint);
                ui.label(&f.fstype);
                let pct = if f.total > 0 { f.used as f64 * 100.0 / f.total as f64 } else { 0.0 };
                let t = format!("{} / {} ({:.0}%)", super::cross_pool_copy::format_bytes(f.used), super::cross_pool_copy::format_bytes(f.total), pct);
                ui.label(if pct > 90.0 { red(t) } else { RichText::new(t) });
                ui.end_row();
            }
        });
    }
    ui.separator();
    ui.horizontal(|ui| {
        for (cmd, label) in pg::AGENT_ACTIONS {
            if ui.button(label).clicked() {
                match pg::agent_action(&d.node, d.vmid, cmd) {
                    Ok(c) if cmd == "fsfreeze-freeze" => d.confirm = Some((format!("Freeze the filesystems of {}? Writes block until you thaw them.", d.name), c)),
                    Ok(c) => {
                        cache.forget(&format!("agent:{}:{}", d.vmid, cmd));
                        out.push(XenCommand::PveCall(c));
                    }
                    Err(e) => d.error = Some(e),
                }
            }
        }
    });
    for (cmd, label) in pg::AGENT_ACTIONS {
        if let Some(r) = cache.get(&format!("agent:{}:{}", d.vmid, cmd)) {
            match r {
                Ok(v) => ui.label(format!("{}: {}", label, pg::agent_result(v))),
                Err(e) => ui.label(red(format!("{}: {}", label, e))),
            };
        }
    }
    ui.separator();
    ui.label(RichText::new("Run a command in the guest").bold());
    let x = &mut d.ext;
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut x.exec_line).desired_width(380.0).hint_text("e.g. systemctl status nginx   or   ipconfig /all"));
        if ui.button("▶ Run").clicked() {
            match pg::agent_exec(&d.node, d.vmid, &x.exec_line) {
                Ok(c) => {
                    cache.forget(&format!("agent:{}:exec", d.vmid));
                    cache.forget(&format!("agent:{}:exec-status", d.vmid));
                    x.exec_pid = None;
                    out.push(XenCommand::PveCall(c));
                    d.error = None;
                }
                Err(e) => d.error = Some(e),
            }
        }
    });
    hint(ui, "Runs as root / SYSTEM without a shell: write the program and its arguments (use sh -c \"...\" for pipes).");
    let ek = format!("agent:{}:exec", d.vmid);
    if let Some(Err(e)) = cache.get(&ek) {
        ui.label(red(e.clone()));
    }
    if x.exec_pid.is_none() {
        x.exec_pid = cache.ok(&ek).map(|v| admin::num(v, "pid")).filter(|p| *p > 0);
    }
    let Some(pid) = x.exec_pid else { return };
    let sk = pg::q_exec_status(&d.node, d.vmid, pid).key;
    let st = cache.ok(&sk).map(pg::parse_exec_status);
    let now = ui.input(|i| i.time);
    if !st.as_ref().map(|s| s.exited).unwrap_or(false) {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(format!("Running (pid {})...", pid));
        });
        if now - x.exec_polled > 1.0 {
            x.exec_polled = now;
            out.push(XenCommand::PveQuery(pg::q_exec_status(&d.node, d.vmid, pid)));
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
    }
    if let Some(s) = st {
        if s.exited {
            ui.label(if s.exitcode == 0 { green("Exit code 0") } else { red(format!("Exit code {}", s.exitcode)) });
        }
        ScrollArea::both().id_salt("exec_out").max_height(220.0).show(ui, |ui| {
            if !s.out.is_empty() {
                ui.label(RichText::new(&s.out).monospace().size(11.0));
            }
            if !s.err.is_empty() {
                ui.label(RichText::new(&s.err).monospace().size(11.0).color(crate::ui::theme::rgb(200, 40, 40)));
            }
        });
    }
}

// ---------------------------------------------------------------- disks

pub fn disks(ui: &mut egui::Ui, d: &mut PveGuestDialog, state: &ClusterState, cache: &PveDataCache) {
    let key = admin::q_guest_config(&d.node, &d.kind, d.vmid).key;
    if pending(ui, cache, &key) {
        return;
    }
    let cfg = cache.ok(&key).cloned().unwrap_or(Value::Null);
    ui.label(RichText::new("Unused disks").bold());
    let unused = pg::unused_disks(&cfg);
    for (k, vol) in &unused {
        ui.horizontal(|ui| {
            ui.label(format!("{}: {}", k, vol));
            if ui.small_button(red("Destroy...")).clicked() {
                d.confirm = Some((format!("Destroy {} ({})? The data is lost.", vol, k), pg::destroy_unused(&d.node, &d.kind, d.vmid, k, vol).then(admin::q_guest_config(&d.node, &d.kind, d.vmid))));
            }
        });
    }
    if unused.is_empty() {
        hint(ui, "None (a disk detached or left behind by a move shows up here).");
    }
    ui.separator();
    ui.label(RichText::new("Reassign a disk to another guest").bold());
    hint(ui, "Moves the disk (no copy) to another guest of the same node and type. Both should be stopped, or the disk detached.");
    let x = &mut d.ext;
    let mut list = admin::movable_disks(&d.kind, &cfg);
    list.extend(unused.iter().cloned());
    let node = d.node.clone();
    let others: Vec<(u64, String)> = state
        .vms
        .iter()
        .filter(|v| !v.is_template && parse_host_ref(&v.host_ref) == Some(node.as_str()))
        .filter_map(|v| parse_vm_ref(&v.opaque_ref).filter(|(k, id)| *k == d.kind && *id != d.vmid).map(|(_, id)| (id, v.name_label.clone())))
        .collect();
    ui.horizontal_wrapped(|ui| {
        ComboBox::from_id_salt("re_disk").selected_text(if x.reassign_disk.is_empty() { "disk...".to_string() } else { x.reassign_disk.clone() }).show_ui(ui, |ui| {
            for (k, v) in &list {
                ui.selectable_value(&mut x.reassign_disk, k.clone(), format!("{} — {}", k, v));
            }
        });
        ui.label("to");
        ComboBox::from_id_salt("re_vm").selected_text(if x.reassign_vm.is_empty() { "guest...".to_string() } else { x.reassign_vm.clone() }).show_ui(ui, |ui| {
            for (id, name) in &others {
                ui.selectable_value(&mut x.reassign_vm, id.to_string(), format!("{} {}", id, name));
            }
        });
        ui.label("as");
        ui.add(egui::TextEdit::singleline(&mut x.reassign_key).desired_width(70.0).hint_text(if d.kind == "lxc" { "mp1" } else { "scsi1 / unused0" }));
        if ui.button("Reassign...").clicked() {
            let r = x.reassign_vm.parse::<u64>().map_err(|_| "choose the target guest".to_string()).and_then(|t| pg::reassign_disk(&d.node, &d.kind, d.vmid, &x.reassign_disk, t, x.reassign_key.trim()));
            match r {
                Ok(c) => d.confirm = Some((format!("Move {} of {} to guest {} as {}?", x.reassign_disk, d.vmid, x.reassign_vm, x.reassign_key.trim()), c.then(admin::q_guest_config(&d.node, &d.kind, d.vmid)))),
                Err(e) => d.error = Some(e),
            }
        }
    });
}

// ---------------------------------------------------------------- remote migration

pub fn remote(ui: &mut egui::Ui, d: &mut PveGuestDialog, running: bool) {
    ui.label("Moves the guest to another, independent Proxmox cluster (experimental in Proxmox).");
    hint(ui, "The target needs an API token with rights on the target storage / bridge / VMID, and its certificate fingerprint (Node > Certificates).");
    let x = &mut d.ext;
    let r = &mut x.remote;
    egui::Grid::new("pve_remote").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        ui.label("Target node");
        ui.add(egui::TextEdit::singleline(&mut r.host).desired_width(220.0).hint_text("pve.other.lan[:8006]"));
        ui.end_row();
        ui.label("API token");
        ui.add(egui::TextEdit::singleline(&mut r.token).password(true).desired_width(320.0).hint_text("root@pam!migrate=xxxxxxxx-..."));
        ui.end_row();
        ui.label("Fingerprint");
        ui.add(egui::TextEdit::singleline(&mut r.fingerprint).desired_width(420.0).hint_text("AA:BB:CC:... (SHA-256)"));
        ui.end_row();
        ui.label("Target VMID");
        ui.add(egui::TextEdit::singleline(&mut x.remote_vmid).desired_width(80.0).hint_text("same"));
        ui.end_row();
        ui.label("Target storage");
        ui.add(egui::TextEdit::singleline(&mut r.storage).desired_width(140.0).hint_text("local-lvm"));
        ui.end_row();
        ui.label("Target bridge");
        ui.add(egui::TextEdit::singleline(&mut r.bridge).desired_width(140.0).hint_text("vmbr0"));
        ui.end_row();
        ui.label("");
        crate::ui::theme::checkbox(ui, &mut r.online, if d.kind == "lxc" { "restart mode (container stopped and restarted on the target)" } else { "online (live) migration" });
        ui.end_row();
        ui.label("");
        crate::ui::theme::checkbox(ui, &mut r.delete_source, "delete the guest here once migrated");
        ui.end_row();
    });
    if running && !r.online {
        ui.label(red("The guest is running: enable online / restart mode or stop it first."));
    }
    if ui.button("🚚 Migrate to remote cluster...").clicked() {
        let vm = if x.remote_vmid.trim().is_empty() { Ok(0) } else { x.remote_vmid.trim().parse::<u64>().map_err(|_| "the target VMID is a number".to_string()) };
        match vm.and_then(|v| pg::remote_migrate(&d.node, &d.kind, d.vmid, &RemoteMigrate { target_vmid: v, ..r.clone() })) {
            Ok(c) => {
                d.confirm = Some((
                    format!("Migrate {} ({}) to {}{}?", d.name, d.vmid, r.host.trim(), if r.delete_source { ", deleting it here" } else { "" }),
                    c,
                ));
                d.error = None;
            }
            Err(e) => d.error = Some(e),
        }
    }
}
