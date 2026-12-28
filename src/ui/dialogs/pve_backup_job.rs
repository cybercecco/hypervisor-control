//! Proxmox backup job editor: schedule, guests, storage, mode and retention.

use crate::ui::theme::Bold as _;
use crate::model::ClusterState;
use crate::pve::extra::{BackupJob, JobSpec, Retention};
use crate::pve::map::parse_vm_ref;
use egui::{Color32, ComboBox, RichText, ScrollArea, Window};

#[derive(Default)]
pub struct PveJobDialog {
    pub is_open: bool,
    pub spec: JobSpec,
    /// 0 = storage default, 1 = keep all, 2 = custom
    retention_mode: u8,
    error: Option<String>,
}

const SCHEDULES: [(&str, &str); 6] = [
    ("Every day at 01:00", "01:00"),
    ("Monday to Friday at 21:00", "mon..fri 21:00"),
    ("Every Saturday at 02:30", "sat 02:30"),
    ("Every Sunday at 03:00", "sun 03:00"),
    ("Every 6 hours", "*/6:00"),
    ("Every hour", "hourly"),
];

fn retention_mode(r: &Retention) -> u8 {
    if r.keep_all {
        1
    } else if r.format().is_empty() {
        0
    } else {
        2
    }
}

/// The storage is a Proxmox Backup Server datastore.
pub fn is_pbs(state: &ClusterState, storage: &str) -> bool {
    state
        .srs
        .iter()
        .any(|s| s.sr_type == "pbs" && crate::pve::map::parse_sr_ref(&s.opaque_ref).is_some_and(|(_, st)| st == storage))
}

/// Storages that accept backups (shared ones once, local ones per node).
pub fn backup_storages(state: &ClusterState) -> Vec<String> {
    let mut v: Vec<String> = state
        .srs
        .iter()
        .filter(|s| s.name_description.split(',').any(|c| c == "backup"))
        .filter_map(|s| crate::pve::map::parse_sr_ref(&s.opaque_ref).map(|(_, st)| st))
        .collect();
    v.sort();
    v.dedup();
    v
}

impl PveJobDialog {
    pub fn open_new(&mut self, state: &ClusterState) {
        self.spec = JobSpec {
            id: None,
            enabled: true,
            schedule: "01:00".into(),
            storage: backup_storages(state).into_iter().next().unwrap_or_default(),
            all: false,
            vmids: Vec::new(),
            mode: "snapshot".into(),
            compress: "zstd".into(),
            retention: Retention { daily: Some(7), weekly: Some(4), monthly: Some(3), ..Default::default() },
            comment: String::new(),
        };
        self.retention_mode = 2;
        self.error = None;
        self.is_open = true;
    }

    pub fn open_edit(&mut self, job: &BackupJob) {
        self.spec = JobSpec {
            id: Some(job.id.clone()),
            enabled: job.enabled,
            schedule: job.schedule.clone(),
            storage: job.storage.clone(),
            all: job.all,
            vmids: job.vmids.split(',').filter_map(|v| v.trim().parse().ok()).collect(),
            mode: if job.mode.is_empty() { "snapshot".into() } else { job.mode.clone() },
            compress: if job.compress.is_empty() { "zstd".into() } else { job.compress.clone() },
            retention: Retention::parse(&job.prune),
            comment: job.comment.clone(),
        };
        self.retention_mode = retention_mode(&self.spec.retention);
        self.error = None;
        self.is_open = true;
    }
}

fn keep_field(ui: &mut egui::Ui, label: &str, v: &mut Option<u32>) {
    let mut n = v.unwrap_or(0);
    ui.label(label);
    if ui.add(egui::DragValue::new(&mut n).range(0..=9999)).changed() {
        *v = (n > 0).then_some(n);
    }
}

pub fn render_pve_job(ctx: &egui::Context, d: &mut PveJobDialog, state: &ClusterState) -> Option<JobSpec> {
    if !d.is_open {
        return None;
    }
    let mut result = None;
    let mut open = true;
    let title = match &d.spec.id {
        Some(id) => format!("📅 Backup job {}", id),
        None => "📅 New backup job".to_string(),
    };
    Window::new(title).open(&mut open).collapsible(false).default_width(560.0).show(ctx, |ui| {
        crate::ui::theme::checkbox(ui, &mut d.spec.enabled, "Enabled");
        egui::Grid::new("pve_job_grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label("Schedule:");
            ui.horizontal(|ui| {
                let preset = SCHEDULES.iter().find(|(_, v)| *v == d.spec.schedule.trim()).map(|(l, _)| *l).unwrap_or("Custom");
                ComboBox::from_id_salt("pve_job_sched").selected_text(preset).width(200.0).show_ui(ui, |ui| {
                    for (l, v) in SCHEDULES {
                        ui.selectable_value(&mut d.spec.schedule, v.to_string(), l);
                    }
                });
                ui.add(egui::TextEdit::singleline(&mut d.spec.schedule).desired_width(140.0))
                    .on_hover_text("systemd calendar event: '21:00', 'mon..fri 21:00', 'sat 02:30', '*/4:00', 'hourly'");
            });
            ui.end_row();

            ui.label("Storage:");
            ComboBox::from_id_salt("pve_job_storage").selected_text(&d.spec.storage).width(200.0).show_ui(ui, |ui| {
                for s in backup_storages(state) {
                    ui.selectable_value(&mut d.spec.storage, s.clone(), s);
                }
            });
            ui.end_row();

            ui.label("Mode:");
            ComboBox::from_id_salt("pve_job_mode").selected_text(&d.spec.mode).show_ui(ui, |ui| {
                for (v, l) in [("snapshot", "snapshot (no downtime)"), ("suspend", "suspend"), ("stop", "stop (consistent, downtime)")] {
                    ui.selectable_value(&mut d.spec.mode, v.to_string(), l);
                }
            });
            ui.end_row();

            let pbs = is_pbs(state, &d.spec.storage);
            ui.label("Compression:");
            if pbs {
                ui.label(RichText::new("handled by Proxmox Backup Server (zstd, deduplicated)").color(crate::ui::theme::map(Color32::GRAY)));
            } else {
                ComboBox::from_id_salt("pve_job_comp").selected_text(&d.spec.compress).show_ui(ui, |ui| {
                    for (v, l) in [("zstd", "zstd (fast, good)"), ("lzo", "lzo (fastest)"), ("gzip", "gzip"), ("0", "none")] {
                        ui.selectable_value(&mut d.spec.compress, v.to_string(), l);
                    }
                });
            }
            ui.end_row();

            ui.label("Comment:");
            ui.add(egui::TextEdit::singleline(&mut d.spec.comment).desired_width(300.0));
            ui.end_row();
        });

        ui.add_space(6.0);
        ui.label(RichText::new("Guests").bold());
        ui.horizontal(|ui| {
            ui.radio_value(&mut d.spec.all, true, "All guests (including future ones)");
            ui.radio_value(&mut d.spec.all, false, "Selected guests");
        });
        if !d.spec.all {
            ScrollArea::vertical().max_height(150.0).id_salt("pve_job_guests").show(ui, |ui| {
                for vm in state.vms.iter().filter(|v| !v.is_template) {
                    let Some((_, vmid)) = parse_vm_ref(&vm.opaque_ref) else { continue };
                    let mut on = d.spec.vmids.contains(&vmid);
                    if crate::ui::theme::checkbox(ui, &mut on, format!("{} {} ({})", if vm.is_container() { "📦" } else { "💻" }, vm.name_label, vmid)).changed() {
                        if on {
                            d.spec.vmids.push(vmid);
                            d.spec.vmids.sort_unstable();
                        } else {
                            d.spec.vmids.retain(|v| *v != vmid);
                        }
                    }
                }
            });
        }

        ui.add_space(6.0);
        ui.label(RichText::new("Retention").bold());
        ui.horizontal(|ui| {
            ui.radio_value(&mut d.retention_mode, 0, "Storage default");
            ui.radio_value(&mut d.retention_mode, 1, "Keep all");
            ui.radio_value(&mut d.retention_mode, 2, "Custom");
        });
        if d.retention_mode == 2 {
            egui::Grid::new("pve_job_keep").num_columns(6).spacing([10.0, 6.0]).show(ui, |ui| {
                let r = &mut d.spec.retention;
                keep_field(ui, "Last:", &mut r.last);
                keep_field(ui, "Hourly:", &mut r.hourly);
                keep_field(ui, "Daily:", &mut r.daily);
                ui.end_row();
                keep_field(ui, "Weekly:", &mut r.weekly);
                keep_field(ui, "Monthly:", &mut r.monthly);
                keep_field(ui, "Yearly:", &mut r.yearly);
                ui.end_row();
            });
            ui.label(
                RichText::new("After each run Proxmox deletes the backups of these guests on this storage that fall outside the rule (0 = not used).")
                    .small()
                    .color(crate::ui::theme::rgb(190, 110, 0)),
            );
            if is_pbs(state, &d.spec.storage) {
                ui.label(
                    RichText::new("On Proxmox Backup Server a prune job of the datastore may also apply its own rule: the stricter one wins.")
                        .small()
                        .color(crate::ui::theme::map(Color32::GRAY)),
                );
            }
        }

        if let Some(e) = &d.error {
            ui.colored_label(crate::ui::theme::rgb(200, 40, 40), e);
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Save").bold()).clicked() {
                let mut spec = d.spec.clone();
                spec.retention = match d.retention_mode {
                    0 => Retention::default(),
                    1 => Retention { keep_all: true, ..Default::default() },
                    _ => Retention { keep_all: false, ..spec.retention.clone() },
                };
                d.error = if spec.schedule.trim().is_empty() || spec.schedule.contains(['\r', '\n']) {
                    Some("Enter a schedule.".into())
                } else if spec.storage.is_empty() {
                    Some("Choose a storage.".into())
                } else if !spec.all && spec.vmids.is_empty() {
                    Some("Select at least one guest, or all guests.".into())
                } else if d.retention_mode == 2 && spec.retention.format().is_empty() {
                    Some("Custom retention: set at least one value.".into())
                } else {
                    None
                };
                if d.error.is_none() {
                    result = Some(spec);
                    d.is_open = false;
                }
            }
            if ui.button("Cancel").clicked() {
                d.is_open = false;
            }
        });
    });
    if !open {
        d.is_open = false;
    }
    result
}
