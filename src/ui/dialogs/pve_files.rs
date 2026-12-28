//! File-level restore from a Proxmox Backup Server backup: browse and download.

use crate::ui::theme::Bold as _;
use crate::pve::extra::{FileEntry, Volume};
use egui::{Color32, RichText, ScrollArea, Window};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct PveFilesDialog {
    pub is_open: bool,
    pub volume: Volume,
    /// Breadcrumb: (shown name, filepath); the root is ("/", "/")
    pub stack: Vec<(String, String)>,
    pub entries: Vec<FileEntry>,
    pub loading: bool,
    pub error: Option<String>,
    /// filepath -> (name, is_dir)
    pub selected: BTreeMap<String, (String, bool)>,
    pub dest_dir: String,
}

pub enum PveFilesAction {
    None,
    List(String),
    Download(Vec<(String, String, bool)>, std::path::PathBuf),
}

fn default_download_dir() -> String {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|h| std::path::PathBuf::from(h).join("Downloads"))
        .unwrap_or_else(std::env::temp_dir)
        .display()
        .to_string()
}

impl PveFilesDialog {
    /// Open a backup; returns the first list request.
    pub fn open(&mut self, volume: Volume) -> String {
        self.volume = volume;
        self.stack = vec![("/".into(), "/".into())];
        self.entries.clear();
        self.selected.clear();
        self.error = None;
        self.loading = true;
        if self.dest_dir.is_empty() {
            self.dest_dir = default_download_dir();
        }
        self.is_open = true;
        "/".into()
    }

    /// Answer of a list request (ignored if the user moved elsewhere meanwhile).
    pub fn on_files(&mut self, volid: &str, filepath: &str, entries: &Result<Vec<FileEntry>, String>) {
        if !self.is_open || volid != self.volume.volid || self.stack.last().map(|s| s.1.as_str()) != Some(filepath) {
            return;
        }
        self.loading = false;
        match entries {
            Ok(e) => {
                self.entries = e.clone();
                self.error = None;
            }
            Err(e) => self.error = Some(e.clone()),
        }
    }
}

fn fmt_size(b: u64) -> String {
    match b {
        0 => String::new(),
        b if b < 1 << 20 => format!("{:.1} KB", b as f64 / 1024.0),
        b if b < 1 << 30 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b => format!("{:.2} GB", b as f64 / (1u64 << 30) as f64),
    }
}

pub fn render_pve_files(ctx: &egui::Context, d: &mut PveFilesDialog) -> PveFilesAction {
    let mut action = PveFilesAction::None;
    if !d.is_open {
        return action;
    }
    let mut open = true;
    Window::new("📂 Restore files from backup").open(&mut open).default_width(680.0).default_height(520.0).show(ctx, |ui| {
        ui.label(RichText::new(&d.volume.volid).monospace().small());
        ui.label(
            RichText::new("Proxmox mounts the backup read-only (for a VM it starts a small helper VM on the node: the first listing can take a minute).")
                .small()
                .color(crate::ui::theme::map(Color32::GRAY)),
        );
        ui.add_space(4.0);

        // Breadcrumb
        ui.horizontal_wrapped(|ui| {
            let mut go: Option<usize> = None;
            for (i, (name, _)) in d.stack.iter().enumerate() {
                if i > 0 {
                    ui.label("›");
                }
                if ui.link(name).clicked() {
                    go = Some(i);
                }
            }
            if let Some(i) = go {
                if i + 1 < d.stack.len() {
                    d.stack.truncate(i + 1);
                    d.loading = true;
                    d.entries.clear();
                    action = PveFilesAction::List(d.stack[i].1.clone());
                }
            }
        });
        ui.separator();

        if d.loading {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Reading the backup...");
            });
        }
        if let Some(e) = &d.error {
            ui.colored_label(crate::ui::theme::rgb(200, 40, 40), e);
        }

        ScrollArea::vertical().max_height(330.0).id_salt("pve_files_list").show(ui, |ui| {
            egui::Grid::new("pve_files_grid").num_columns(4).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
                let mut open_dir: Option<(String, String)> = None;
                for e in &d.entries {
                    let mut on = d.selected.contains_key(&e.filepath);
                    // Disk images / partitions are containers to open, not things to download
                    let selectable = e.kind != "v";
                    if ui.add_enabled(selectable, egui::Checkbox::without_text(&mut on)).changed() {
                        if on {
                            d.selected.insert(e.filepath.clone(), (e.name.clone(), e.is_dir()));
                        } else {
                            d.selected.remove(&e.filepath);
                        }
                    }
                    let icon = match e.kind.as_str() {
                        "v" => "💾",
                        _ if e.is_dir() => "📁",
                        "l" => "🔗",
                        _ => "📄",
                    };
                    if e.is_dir() {
                        if ui.link(format!("{} {}", icon, e.name)).clicked() {
                            open_dir = Some((e.name.clone(), e.filepath.clone()));
                        }
                    } else {
                        ui.label(format!("{} {}", icon, e.name));
                    }
                    ui.label(fmt_size(e.size));
                    ui.label(if e.mtime > 0 { crate::pve::map::fmt_unix(e.mtime) } else { String::new() });
                    ui.end_row();
                }
                if let Some((name, fp)) = open_dir {
                    d.stack.push((name, fp.clone()));
                    d.loading = true;
                    d.entries.clear();
                    action = PveFilesAction::List(fp);
                }
            });
        });

        ui.separator();
        ui.label(format!("{} selected (folders are downloaded as .zip)", d.selected.len()));
        ui.horizontal(|ui| {
            ui.label("Save to:");
            ui.add(egui::TextEdit::singleline(&mut d.dest_dir).desired_width(360.0));
        });
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!d.selected.is_empty() && !d.dest_dir.trim().is_empty(), egui::Button::new(RichText::new("⬇ Download selected").bold()))
                .clicked()
            {
                let items = d.selected.iter().map(|(fp, (n, dir))| (fp.clone(), n.clone(), *dir)).collect();
                action = PveFilesAction::Download(items, std::path::PathBuf::from(d.dest_dir.trim()));
                d.selected.clear();
            }
            if ui.button("Close").clicked() {
                d.is_open = false;
            }
        });
    });
    if !open {
        d.is_open = false;
    }
    action
}
