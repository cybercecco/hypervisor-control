//! Proxmox administration window, storage sections: content browser
//! (delete, notes, protection, prune, upload from this PC, appliance
//! templates) and storage definitions.

use crate::ui::theme::Bold as _;
use super::pve_admin::{green, pending, red, PveAdminDialog, PveDataCache};
use crate::pve::admin::Query;
use crate::pve::map::fmt_unix;
use crate::pve::node::{self as pn, NewStorage};
use crate::xenapi::XenCommand;
use egui::{Color32, ComboBox, RichText, ScrollArea};
use serde_json::Value;

#[derive(Default)]
pub struct StorageUi {
    pub storage: String,
    filter: String,
    /// volid being edited, notes, protected
    edit: Option<(String, String, bool)>,
    prune_vmid: String,
    show_prune: bool,
    upload_path: String,
    upload_content: String,
    apl_filter: String,
    show_apl: bool,
    new: NewStorage,
}

fn fmt_bytes(b: u64) -> String {
    super::cross_pool_copy::format_bytes(b)
}

/// Storages active on `node`, from the storage definitions.
fn node_storages(cache: &PveDataCache, node: &str) -> Vec<pn::StorageDef> {
    cache
        .ok(&pn::q_storages().key)
        .map(pn::parse_storages)
        .unwrap_or_default()
        .into_iter()
        .filter(|s| !s.disabled && (s.nodes.is_empty() || s.nodes.split(',').any(|n| n.trim() == node)))
        .collect()
}

pub fn queries_content(node: &str, ui: &StorageUi) -> Vec<Query> {
    let mut q = vec![pn::q_storages()];
    if !ui.storage.is_empty() {
        q.push(pn::q_content(node, &ui.storage));
        if ui.show_prune {
            q.push(pn::q_prune(node, &ui.storage, ui.prune_vmid.trim().parse().ok()));
        }
    }
    if ui.show_apl {
        q.push(pn::q_aplinfo(node));
    }
    q
}

pub fn content(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &mut PveDataCache, out: &mut Vec<XenCommand>) {
    let node = d.node.clone();
    let sk = pn::q_storages().key;
    if pending(ui, cache, &sk) {
        return;
    }
    let sts = node_storages(cache, &node);
    let s = &mut d.storage_ui;
    if !sts.iter().any(|x| x.id == s.storage) {
        s.storage = sts.first().map(|x| x.id.clone()).unwrap_or_default();
        s.edit = None;
    }
    let def = sts.iter().find(|x| x.id == s.storage).cloned().unwrap_or_default();
    ui.horizontal(|ui| {
        ui.label("Storage:");
        ComboBox::from_id_salt("st_sel").selected_text(s.storage.clone()).show_ui(ui, |ui| {
            for x in &sts {
                if ui.selectable_value(&mut s.storage, x.id.clone(), format!("{} ({}: {})", x.id, x.kind, x.content)).clicked() {
                    s.edit = None;
                    s.show_prune = false;
                }
            }
        });
        ui.label("Filter:");
        ui.add(egui::TextEdit::singleline(&mut s.filter).desired_width(140.0));
    });
    if s.storage.is_empty() {
        ui.label(RichText::new(format!("No active storage on {}.", node)).color(crate::ui::theme::map(Color32::GRAY)));
        return;
    }
    let storage = s.storage.clone();
    let ck = pn::q_content(&node, &storage).key;
    if pending(ui, cache, &ck) {
        return;
    }
    let f = s.filter.to_lowercase();
    let list: Vec<pn::Content> = pn::parse_content(cache.ok(&ck).unwrap_or(&Value::Null)).into_iter().filter(|c| f.is_empty() || c.volid.to_lowercase().contains(&f) || c.notes.to_lowercase().contains(&f)).collect();
    ScrollArea::vertical().id_salt("content").max_height(240.0).show(ui, |ui| {
        egui::Grid::new("pve_content").num_columns(6).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
            for h in ["Volume", "Type", "Size", "Date", "Notes", ""] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for c in &list {
                let name = c.volid.split_once(':').map(|x| x.1).unwrap_or(&c.volid);
                ui.label(format!("{}{}", if c.protected { "🔒 " } else { "" }, name)).on_hover_text(&c.volid);
                ui.label(&c.content);
                ui.label(fmt_bytes(c.size));
                ui.label(if c.ctime > 0 { fmt_unix(c.ctime) } else { String::new() });
                ui.label(c.notes.lines().next().unwrap_or(""));
                ui.horizontal(|ui| {
                    if c.content == "backup" && ui.small_button("✏").on_hover_text("Notes and protection").clicked() {
                        s.edit = Some((c.volid.clone(), c.notes.clone(), c.protected));
                    }
                    if ui.small_button("🗑").clicked() {
                        match pn::delete_volume(&node, &storage, c) {
                            Ok(call) => d.confirm = Some((format!("Delete {} ({})? This cannot be undone.", c.volid, fmt_bytes(c.size)), call)),
                            Err(e) => d.error = Some(e),
                        }
                    }
                });
                ui.end_row();
            }
        });
        if list.is_empty() {
            ui.label(RichText::new("Empty.").color(crate::ui::theme::map(Color32::GRAY)));
        }
    });
    let s = &mut d.storage_ui;
    let mut close = false;
    if let Some((volid, notes, prot)) = s.edit.as_mut() {
        ui.group(|ui| {
            ui.label(RichText::new(volid.as_str()).bold());
            ui.add(egui::TextEdit::multiline(notes).desired_rows(2).desired_width(f32::INFINITY).hint_text("notes"));
            ui.horizontal(|ui| {
                crate::ui::theme::checkbox(ui, prot, "Protected (not pruned, not deletable)");
                if ui.button("Save").clicked() {
                    out.push(XenCommand::PveCall(pn::set_volume_attrs(&node, &storage, volid, notes, *prot)));
                    close = true;
                } else if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
    }
    if close {
        s.edit = None;
    }
    ui.separator();
    let s = &mut d.storage_ui;
    let content_types: Vec<&str> = def.content.split(',').collect();
    if content_types.contains(&"backup") {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Prune backups").bold());
            ui.add(egui::TextEdit::singleline(&mut s.prune_vmid).desired_width(60.0).hint_text("all VMIDs"));
            if ui.button("Simulate").on_hover_text("Shows what the storage retention keeps and removes").clicked() {
                s.show_prune = true;
                let q = pn::q_prune(&node, &storage, s.prune_vmid.trim().parse().ok());
                cache.forget(&q.key);
                out.push(XenCommand::PveQuery(q));
            }
        });
        if s.show_prune {
            let q = pn::q_prune(&node, &storage, s.prune_vmid.trim().parse().ok());
            if !pending(ui, cache, &q.key) {
                let marks = pn::parse_prune(cache.ok(&q.key).unwrap_or(&Value::Null));
                let rm = marks.iter().filter(|m| m.mark == "remove").count();
                ScrollArea::vertical().id_salt("prune").max_height(120.0).show(ui, |ui| {
                    for m in &marks {
                        let t = format!("{} {} {}", m.vmid, fmt_unix(m.ctime), m.volid.split_once(':').map(|x| x.1).unwrap_or(&m.volid));
                        ui.label(match m.mark.as_str() {
                            "remove" => red(format!("✖ {}", t)),
                            "keep" => green(format!("✔ {}", t)),
                            other => RichText::new(format!("{} {}", other, t)).color(crate::ui::theme::map(Color32::GRAY)),
                        });
                    }
                });
                if ui.add_enabled(rm > 0, egui::Button::new(red(format!("Prune now ({} backups)...", rm)))).clicked() {
                    d.confirm = Some((format!("Remove {} backups from {} as the retention says? This cannot be undone.", rm, storage), pn::prune(&node, &storage, s.prune_vmid.trim().parse().ok())));
                }
            }
        }
        ui.separator();
    }
    let s = &mut d.storage_ui;
    let up_types: Vec<&str> = ["iso", "vztmpl"].into_iter().filter(|t| content_types.contains(t)).collect();
    if !up_types.is_empty() {
        if !up_types.contains(&s.upload_content.as_str()) {
            s.upload_content = up_types[0].to_string();
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Upload from this PC").bold());
            for t in &up_types {
                ui.radio_value(&mut s.upload_content, t.to_string(), if *t == "iso" { "ISO" } else { "CT template" });
            }
            ui.add(egui::TextEdit::singleline(&mut s.upload_path).desired_width(300.0).hint_text("/path/to/file.iso"));
            if ui.button("⬆ Upload").clicked() {
                let p = std::path::PathBuf::from(s.upload_path.trim());
                if !p.is_file() {
                    d.error = Some(format!("{} is not a readable file", p.display()));
                } else {
                    out.push(XenCommand::PveUpload { node: node.clone(), storage: storage.clone(), content: s.upload_content.clone(), file: p });
                    s.upload_path.clear();
                    d.error = None;
                }
            }
        });
    }
    if content_types.contains(&"vztmpl") {
        ui.horizontal(|ui| {
            if ui.toggle_value(&mut s.show_apl, "📦 Container templates catalogue").clicked() && s.show_apl {
                out.push(XenCommand::PveQuery(pn::q_aplinfo(&node)));
            }
            if s.show_apl {
                ui.add(egui::TextEdit::singleline(&mut s.apl_filter).desired_width(160.0).hint_text("filter"));
            }
        });
        if s.show_apl {
            let ak = pn::q_aplinfo(&node).key;
            if !pending(ui, cache, &ak) {
                let f = s.apl_filter.to_lowercase();
                ScrollArea::vertical().id_salt("apl").max_height(160.0).show(ui, |ui| {
                    for a in pn::parse_aplinfo(cache.ok(&ak).unwrap_or(&Value::Null)).iter().filter(|a| f.is_empty() || a.template.to_lowercase().contains(&f) || a.headline.to_lowercase().contains(&f)) {
                        ui.horizontal(|ui| {
                            if ui.small_button("📥").on_hover_text(format!("Download to {}", storage)).clicked() {
                                out.push(XenCommand::PveCall(pn::download_appliance(&node, &storage, &a.template)));
                            }
                            ui.label(format!("[{}] {} — {}", a.section, a.template, a.headline));
                        });
                    }
                });
            }
        }
    }
}

pub fn definitions(ui: &mut egui::Ui, d: &mut PveAdminDialog, cache: &PveDataCache, out: &mut Vec<XenCommand>) {
    let key = pn::q_storages().key;
    if pending(ui, cache, &key) {
        return;
    }
    let list = pn::parse_storages(cache.ok(&key).unwrap_or(&Value::Null));
    ScrollArea::vertical().id_salt("stdefs").max_height(240.0).show(ui, |ui| {
        egui::Grid::new("pve_stdefs").num_columns(7).striped(true).spacing([12.0, 3.0]).show(ui, |ui| {
            for h in ["ID", "Type", "Content", "Target", "Shared", "Nodes", ""] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for s in &list {
                ui.label(if s.disabled { RichText::new(&s.id).color(crate::ui::theme::map(Color32::GRAY)) } else { RichText::new(&s.id) });
                ui.label(&s.kind);
                ui.label(&s.content);
                ui.label(&s.target);
                ui.label(if s.shared { "yes" } else { "" });
                ui.label(if s.nodes.is_empty() { "all" } else { &s.nodes });
                ui.horizontal(|ui| {
                    if ui.small_button(if s.disabled { "Enable" } else { "Disable" }).clicked() {
                        if s.disabled {
                            out.push(XenCommand::PveCall(pn::storage_enable(&s.id, true)));
                        } else {
                            d.confirm = Some((format!("Disable storage {}? Guests with disks on it cannot start.", s.id), pn::storage_enable(&s.id, false)));
                        }
                    }
                    if ui.small_button("🗑").on_hover_text("Remove the definition (the data stays on the target)").clicked() {
                        d.confirm = Some((format!("Remove storage {} from the cluster configuration? The data on {} stays, guests using it lose their disks.", s.id, s.target), pn::storage_remove(&s.id)));
                    }
                });
                ui.end_row();
            }
        });
    });
    ui.separator();
    let n = &mut d.storage_ui.new;
    if n.kind.is_empty() {
        n.kind = "nfs".into();
        n.content = vec!["images".into(), "iso".into(), "backup".into()];
    }
    ui.label(RichText::new("New storage").bold());
    ui.horizontal(|ui| {
        for (k, l) in [("dir", "Directory"), ("nfs", "NFS"), ("cifs", "SMB/CIFS"), ("pbs", "Proxmox Backup Server")] {
            ui.radio_value(&mut n.kind, k.to_string(), l);
        }
    });
    egui::Grid::new("pve_newst").num_columns(2).spacing([10.0, 5.0]).show(ui, |ui| {
        ui.label("ID");
        ui.add(egui::TextEdit::singleline(&mut n.id).desired_width(140.0));
        ui.end_row();
        if n.kind == "dir" {
            ui.label("Path");
            ui.add(egui::TextEdit::singleline(&mut n.path).desired_width(260.0).hint_text("/mnt/data"));
            ui.end_row();
        } else {
            ui.label("Server");
            ui.add(egui::TextEdit::singleline(&mut n.server).desired_width(200.0));
            ui.end_row();
            ui.label(match n.kind.as_str() {
                "nfs" => "Export",
                "cifs" => "Share",
                _ => "Datastore",
            });
            ui.add(egui::TextEdit::singleline(&mut n.export).desired_width(200.0));
            ui.end_row();
        }
        if matches!(n.kind.as_str(), "cifs" | "pbs") {
            ui.label("User");
            ui.add(egui::TextEdit::singleline(&mut n.username).desired_width(200.0).hint_text(if n.kind == "pbs" { "backup@pbs or user@pbs!token" } else { "" }));
            ui.end_row();
            ui.label(if n.kind == "pbs" { "Password / secret" } else { "Password" });
            ui.add(egui::TextEdit::singleline(&mut n.password).password(true).desired_width(200.0));
            ui.end_row();
        }
        if n.kind == "cifs" {
            ui.label("Domain");
            ui.add(egui::TextEdit::singleline(&mut n.domain).desired_width(140.0));
            ui.end_row();
        }
        if n.kind == "pbs" {
            ui.label("Fingerprint");
            ui.add(egui::TextEdit::singleline(&mut n.fingerprint).desired_width(380.0).hint_text("needed for a self-signed PBS certificate"));
            ui.end_row();
        } else {
            ui.label("Content");
            ui.horizontal_wrapped(|ui| {
                for c in ["images", "rootdir", "iso", "vztmpl", "backup", "snippets"] {
                    let mut on = n.content.iter().any(|x| x == c);
                    if crate::ui::theme::checkbox(ui, &mut on, c).changed() {
                        if on {
                            n.content.push(c.to_string());
                        } else {
                            n.content.retain(|x| x != c);
                        }
                    }
                }
            });
            ui.end_row();
        }
    });
    if ui.button("➕ Add storage").clicked() {
        match pn::create_storage(n) {
            Ok(c) => {
                out.push(XenCommand::PveCall(c));
                *n = NewStorage::default();
                d.error = None;
            }
            Err(e) => d.error = Some(e),
        }
    }
}
