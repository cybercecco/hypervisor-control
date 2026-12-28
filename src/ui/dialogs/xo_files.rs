//! File-level restore window: pick disk / partition, browse folders,
//! select files and folders, download them as an archive.

use crate::ui::theme::Bold as _;
use crate::xo::{FileEntry, Partition, RestorePoint};
use egui::{ComboBox, RichText, ScrollArea, Window};
use std::collections::BTreeSet;

#[derive(Default)]
pub struct XoFilesDialog {
    pub is_open: bool,
    pub point: Option<RestorePoint>,
    pub disk: String,
    pub partitions: Option<Result<Vec<Partition>, String>>,
    pub partition: Option<String>,
    pub path: String,
    pub entries: Option<Result<Vec<FileEntry>, String>>,
    pub selected: BTreeSet<String>,
    pub dest_dir: String,
    pub format: String,
}

pub enum XoFilesAction {
    None,
    ListPartitions { remote: String, disk: String },
    ListFiles { remote: String, disk: String, partition: Option<String>, path: String },
    Download { remote: String, disk: String, partition: Option<String>, paths: Vec<String>, format: String, dest: std::path::PathBuf },
}

fn default_download_dir() -> String {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|h| std::path::PathBuf::from(h).join("Downloads"))
        .unwrap_or_else(std::env::temp_dir)
        .display()
        .to_string()
}

impl XoFilesDialog {
    /// Open on a restore point; returns the first request (partitions of the first disk).
    pub fn open(&mut self, p: RestorePoint) -> XoFilesAction {
        self.is_open = true;
        self.disk = p.disks.first().map(|d| d.id.clone()).unwrap_or_default();
        self.partitions = None;
        self.partition = None;
        self.path = "/".into();
        self.entries = None;
        self.selected.clear();
        if self.dest_dir.is_empty() {
            self.dest_dir = default_download_dir();
        }
        if self.format.is_empty() {
            self.format = "zip".into();
        }
        let a = XoFilesAction::ListPartitions { remote: p.remote_id.clone(), disk: self.disk.clone() };
        self.point = Some(p);
        a
    }

    /// Partitions arrived: with none (raw filesystem) list the root right away.
    pub fn on_partitions(&mut self, disk: &str, r: Result<Vec<Partition>, String>) -> XoFilesAction {
        if disk != self.disk {
            return XoFilesAction::None;
        }
        let first = r.as_ref().ok().and_then(|p| p.first().map(|x| x.id.clone()));
        let none = r.as_ref().map(|p| p.is_empty()).unwrap_or(false);
        self.partitions = Some(r);
        if none || first.is_some() {
            self.partition = first;
            return self.list("/".into());
        }
        XoFilesAction::None
    }

    pub fn on_files(&mut self, path: &str, r: Result<Vec<FileEntry>, String>) {
        if path == self.path {
            self.entries = Some(r);
        }
    }

    fn list(&mut self, path: String) -> XoFilesAction {
        let Some(p) = &self.point else { return XoFilesAction::None };
        self.path = path.clone();
        self.entries = None;
        XoFilesAction::ListFiles { remote: p.remote_id.clone(), disk: self.disk.clone(), partition: self.partition.clone(), path }
    }
}

fn join(dir: &str, name: &str) -> String {
    format!("{}/{}", dir.trim_end_matches('/'), name)
}

fn parent(dir: &str) -> String {
    let t = dir.trim_end_matches('/');
    match t.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => t[..i].to_string(),
    }
}

pub fn render_xo_files(ctx: &egui::Context, d: &mut XoFilesDialog) -> XoFilesAction {
    let mut action = XoFilesAction::None;
    if !d.is_open {
        return action;
    }
    let Some(point) = d.point.clone() else {
        d.is_open = false;
        return action;
    };
    let mut open = true;
    Window::new(format!("📂 Restore files — {}", point.vm_name))
        .open(&mut open)
        .default_width(620.0)
        .default_height(520.0)
        .show(ctx, |ui| {
            ui.label(format!("Backup of {}", crate::ui::tabs::backups::fmt_ms(point.timestamp_ms)));
            ui.horizontal(|ui| {
                ui.label("Disk:");
                let before = d.disk.clone();
                ComboBox::from_id_salt("xo_disk")
                    .selected_text(point.disks.iter().find(|x| x.id == d.disk).map(|x| x.name.clone()).unwrap_or_default())
                    .show_ui(ui, |ui| {
                        for disk in &point.disks {
                            ui.selectable_value(&mut d.disk, disk.id.clone(), &disk.name);
                        }
                    });
                if d.disk != before {
                    d.partitions = None;
                    d.entries = None;
                    d.selected.clear();
                    action = XoFilesAction::ListPartitions { remote: point.remote_id.clone(), disk: d.disk.clone() };
                }
            });
            match &d.partitions {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Reading the disk (XO mounts it on its side, this can take a moment)...");
                    });
                    return;
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(format!("Cannot read the disk: {}", e)).color(crate::ui::theme::rgb(200, 40, 40)));
                    return;
                }
                Some(Ok(parts)) if !parts.is_empty() => {
                    let parts = parts.clone();
                    ui.horizontal(|ui| {
                        ui.label("Partition:");
                        let before = d.partition.clone();
                        ComboBox::from_id_salt("xo_part")
                            .selected_text(parts.iter().find(|p| Some(&p.id) == d.partition.as_ref()).map(|p| p.name.clone()).unwrap_or_default())
                            .show_ui(ui, |ui| {
                                for p in &parts {
                                    ui.selectable_value(&mut d.partition, Some(p.id.clone()), format!("{} ({})", p.name, crate::ui::dialogs::cross_pool_copy::format_bytes(p.size)));
                                }
                            });
                        if d.partition != before {
                            d.selected.clear();
                            action = d.list("/".into());
                        }
                    });
                }
                Some(Ok(_)) => {}
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.add_enabled(d.path != "/", egui::Button::new("⬆ Up")).clicked() {
                    action = d.list(parent(&d.path));
                }
                ui.label(RichText::new(&d.path).monospace());
            });
            ScrollArea::vertical().max_height(300.0).auto_shrink([false, false]).show(ui, |ui| match &d.entries {
                None => {
                    ui.spinner();
                }
                Some(Err(e)) => {
                    ui.label(RichText::new(e).color(crate::ui::theme::rgb(200, 40, 40)));
                }
                Some(Ok(entries)) => {
                    let entries = entries.clone();
                    for e in entries {
                        let full = join(&d.path, &e.name);
                        ui.horizontal(|ui| {
                            let mut checked = d.selected.contains(&full);
                            if crate::ui::theme::checkbox(ui, &mut checked, "").changed() {
                                if checked {
                                    d.selected.insert(full.clone());
                                } else {
                                    d.selected.remove(&full);
                                }
                            }
                            if e.is_dir {
                                if ui.link(format!("📁 {}", e.name)).clicked() {
                                    action = d.list(full.clone());
                                }
                            } else {
                                ui.label(format!("📄 {}", e.name));
                            }
                        });
                    }
                }
            });
            ui.separator();
            ui.label(format!("{} item(s) selected", d.selected.len()));
            ui.horizontal(|ui| {
                ui.label("Save to:");
                ui.add(egui::TextEdit::singleline(&mut d.dest_dir).desired_width(330.0));
                ComboBox::from_id_salt("xo_fmt").selected_text(d.format.clone()).width(60.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut d.format, "zip".to_string(), "zip");
                    ui.selectable_value(&mut d.format, "tgz".to_string(), "tgz");
                });
            });
            if ui
                .add_enabled(!d.selected.is_empty() && !d.dest_dir.trim().is_empty(), egui::Button::new(RichText::new("⬇ Download selected").bold()))
                .clicked()
            {
                action = XoFilesAction::Download {
                    remote: point.remote_id.clone(),
                    disk: d.disk.clone(),
                    partition: d.partition.clone(),
                    paths: d.selected.iter().cloned().collect(),
                    format: d.format.clone(),
                    dest: std::path::PathBuf::from(d.dest_dir.trim()),
                };
            }
        });
    if !open {
        d.is_open = false;
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_paths() {
        assert_eq!(join("/", "etc"), "/etc");
        assert_eq!(join("/etc/", "hosts"), "/etc/hosts");
        assert_eq!(parent("/etc/nginx"), "/etc");
        assert_eq!(parent("/etc"), "/");
        assert_eq!(parent("/"), "/");
    }

    #[test]
    fn test_flow_without_partitions() {
        let mut d = XoFilesDialog::default();
        let p = RestorePoint {
            id: "b".into(), remote_id: "r".into(), vm_uuid: "u".into(), vm_name: "web".into(), job_id: "j".into(),
            mode: "delta".into(), size: 1, timestamp_ms: 0, with_memory: false,
            disks: vec![crate::xo::BackupDisk { id: "/d.vhd".into(), name: "disk0".into() }],
        };
        assert!(matches!(d.open(p), XoFilesAction::ListPartitions { .. }));
        // Raw filesystem (no partition table): root listed immediately, no partition
        match d.on_partitions("/d.vhd", Ok(vec![])) {
            XoFilesAction::ListFiles { partition, path, .. } => {
                assert!(partition.is_none());
                assert_eq!(path, "/");
            }
            _ => panic!("expected a file listing"),
        }
    }
}
