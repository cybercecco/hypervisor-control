//! Xen Orchestra backup job editor (XCP-ng pools): VMs, remotes, schedules, retention.

use crate::ui::theme::Bold as _;
use crate::model::ClusterState;
use crate::xo::{Job, JobSpec, ScheduleSpec, XoState};
use egui::{Color32, ComboBox, RichText, ScrollArea, Window};

#[derive(Default)]
pub struct XoJobDialog {
    pub is_open: bool,
    pub spec: JobSpec,
    error: Option<String>,
}

const CRONS: [(&str, &str); 6] = [
    ("Every day at 01:00", "0 1 * * *"),
    ("Monday to Friday at 21:00", "0 21 * * 1-5"),
    ("Every Saturday at 02:30", "30 2 * * 6"),
    ("Every Sunday at 03:00", "0 3 * * 0"),
    ("Every 6 hours", "0 */6 * * *"),
    ("Every hour", "0 * * * *"),
];

/// Five cron fields with only cron characters.
pub fn valid_cron(c: &str) -> bool {
    let f: Vec<&str> = c.split_whitespace().collect();
    f.len() == 5 && f.iter().all(|x| x.chars().all(|ch| ch.is_ascii_digit() || matches!(ch, '*' | '/' | ',' | '-')))
}

fn new_schedule() -> ScheduleSpec {
    ScheduleSpec {
        id: None,
        name: "nightly".into(),
        cron: "0 1 * * *".into(),
        enabled: true,
        timezone: crate::xo::local_timezone(),
        export_retention: 7,
        snapshot_retention: 0,
        full_interval: 0,
    }
}

impl XoJobDialog {
    pub fn open_new(&mut self, xo: &XoState) {
        self.spec = JobSpec {
            id: None,
            name: String::new(),
            mode: "delta".into(),
            compression: "zstd".into(),
            vms: Vec::new(),
            remotes: xo.remotes.iter().filter(|r| r.enabled).take(1).map(|r| r.id.clone()).collect(),
            schedules: vec![new_schedule()],
            report_when: "failure".into(),
            concurrency: 0,
            base_settings: serde_json::json!({}),
            old_schedules: Vec::new(),
            keep_vms: None,
            keep_srs: None,
        };
        self.error = None;
        self.is_open = true;
    }

    pub fn open_edit(&mut self, job: &Job) {
        let num = |k: &str, n: &str| job.setting(k, n).and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let keep_key = if job.remotes.is_empty() && job.has_srs { "copyRetention" } else { "exportRetention" };
        self.spec = JobSpec {
            id: Some(job.id.clone()),
            name: job.name.clone(),
            mode: job.mode.clone(),
            compression: job.compression.clone(),
            vms: job.vms.clone().unwrap_or_default(),
            remotes: job.remotes.clone(),
            schedules: job
                .schedules
                .iter()
                .map(|s| ScheduleSpec {
                    id: Some(s.id.clone()),
                    name: s.name.clone(),
                    cron: s.cron.clone(),
                    enabled: s.enabled,
                    timezone: if s.timezone.is_empty() { crate::xo::local_timezone() } else { s.timezone.clone() },
                    export_retention: num(&s.id, keep_key).max(1),
                    snapshot_retention: num(&s.id, "snapshotRetention"),
                    full_interval: num(&s.id, "fullInterval"),
                })
                .collect(),
            report_when: job.setting("", "reportWhen").and_then(|v| v.as_str()).unwrap_or("failure").to_string(),
            concurrency: num("", "concurrency"),
            base_settings: job.settings.clone(),
            old_schedules: job.schedule_ids.clone(),
            keep_vms: job.vms.is_none().then(|| job.vms_raw.clone()),
            keep_srs: job.has_srs.then(|| job.srs_raw.clone()),
        };
        self.error = None;
        self.is_open = true;
    }
}

pub fn render_xo_job(ctx: &egui::Context, d: &mut XoJobDialog, state: &ClusterState, xo: &XoState) -> Option<JobSpec> {
    if !d.is_open {
        return None;
    }
    let mut result = None;
    let mut open = true;
    let title = if d.spec.id.is_some() { format!("📅 Backup job '{}'", d.spec.name) } else { "📅 New Xen Orchestra backup job".to_string() };
    Window::new(title).open(&mut open).collapsible(false).default_width(640.0).default_height(560.0).show(ctx, |ui| {
        ScrollArea::vertical().max_height(560.0).show(ui, |ui| {
            egui::Grid::new("xo_job_grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label("Name:");
                ui.add(egui::TextEdit::singleline(&mut d.spec.name).desired_width(300.0));
                ui.end_row();
                ui.label("Type:");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut d.spec.mode, "delta".to_string(), "Delta backup (incremental)");
                    ui.radio_value(&mut d.spec.mode, "full".to_string(), "Backup (full every run)");
                });
                ui.end_row();
                if d.spec.mode == "full" {
                    ui.label("Compression:");
                    let cur = match d.spec.compression.as_str() {
                        "zstd" => "zstd",
                        "native" => "gzip (native)",
                        _ => "none",
                    };
                    ComboBox::from_id_salt("xo_job_comp").selected_text(cur).show_ui(ui, |ui| {
                        ui.selectable_value(&mut d.spec.compression, "zstd".to_string(), "zstd");
                        ui.selectable_value(&mut d.spec.compression, "native".to_string(), "gzip (native)");
                        ui.selectable_value(&mut d.spec.compression, String::new(), "none");
                    });
                    ui.end_row();
                }
                ui.label("Report:");
                ComboBox::from_id_salt("xo_job_report").selected_text(&d.spec.report_when).show_ui(ui, |ui| {
                    for (v, l) in [("failure", "on failure"), ("always", "always"), ("never", "never")] {
                        ui.selectable_value(&mut d.spec.report_when, v.to_string(), l);
                    }
                });
                ui.end_row();
                ui.label("Concurrency:");
                ui.add(egui::DragValue::new(&mut d.spec.concurrency).range(0..=32)).on_hover_text("VMs backed up in parallel (0 = Xen Orchestra default)");
                ui.end_row();
            });

            ui.add_space(6.0);
            ui.label(RichText::new("VMs").bold());
            if d.spec.keep_vms.is_some() {
                ui.label(RichText::new("Smart mode: VMs are chosen by pool / tags in Xen Orchestra. The selection is kept unchanged.").color(crate::ui::theme::map(Color32::GRAY)));
            } else {
            ScrollArea::vertical().max_height(130.0).id_salt("xo_job_vms").show(ui, |ui| {
                let mut vms: Vec<_> = state.vms.iter().filter(|v| !v.is_template).collect();
                vms.sort_by_key(|v| v.name_label.to_lowercase());
                for v in vms {
                    let mut on = d.spec.vms.contains(&v.uuid);
                    if crate::ui::theme::checkbox(ui, &mut on, &v.name_label).changed() {
                        if on {
                            d.spec.vms.push(v.uuid.clone());
                        } else {
                            d.spec.vms.retain(|u| u != &v.uuid);
                        }
                    }
                }
            });
            }
            if d.spec.keep_srs.is_some() {
                ui.label(RichText::new("Replication job: the target SRs are kept unchanged; 'Keep' is the number of replicas.").color(crate::ui::theme::map(Color32::GRAY)));
            }

            ui.add_space(6.0);
            ui.label(RichText::new("Remotes (backup repositories)").bold());
            for r in &xo.remotes {
                let mut on = d.spec.remotes.contains(&r.id);
                let label = if r.enabled { r.name.clone() } else { format!("{} (disabled)", r.name) };
                if crate::ui::theme::checkbox(ui, &mut on, label).changed() {
                    if on {
                        d.spec.remotes.push(r.id.clone());
                    } else {
                        d.spec.remotes.retain(|x| x != &r.id);
                    }
                }
            }

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Schedules and retention").bold());
                if ui.small_button("➕ Add schedule").clicked() {
                    d.spec.schedules.push(new_schedule());
                }
            });
            let delta = d.spec.mode == "delta";
            let mut remove: Option<usize> = None;
            for (i, s) in d.spec.schedules.iter_mut().enumerate() {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    egui::Grid::new(("xo_sched", i)).num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                        ui.label("Name:");
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(&mut s.name).desired_width(160.0));
                            crate::ui::theme::checkbox(ui, &mut s.enabled, "Enabled");
                            if ui.small_button("🗑").on_hover_text("Remove this schedule").clicked() {
                                remove = Some(i);
                            }
                        });
                        ui.end_row();
                        ui.label("When:");
                        ui.horizontal(|ui| {
                            let preset = CRONS.iter().find(|(_, c)| *c == s.cron.trim()).map(|(l, _)| *l).unwrap_or("Custom");
                            ComboBox::from_id_salt(("xo_cron", i)).selected_text(preset).width(200.0).show_ui(ui, |ui| {
                                for (l, c) in CRONS {
                                    ui.selectable_value(&mut s.cron, c.to_string(), l);
                                }
                            });
                            ui.add(egui::TextEdit::singleline(&mut s.cron).desired_width(120.0)).on_hover_text("cron: minute hour day-of-month month day-of-week");
                        });
                        ui.end_row();
                        ui.label("Time zone:");
                        ui.add(egui::TextEdit::singleline(&mut s.timezone).desired_width(160.0));
                        ui.end_row();
                        ui.label("Keep on remote:");
                        ui.add(egui::DragValue::new(&mut s.export_retention).range(1..=9999).suffix(" backups"));
                        ui.end_row();
                        ui.label("Rolling snapshots:");
                        ui.add(egui::DragValue::new(&mut s.snapshot_retention).range(0..=999)).on_hover_text("Snapshots kept on the VM's own SR (0 = none)");
                        ui.end_row();
                        if delta {
                            ui.label("Full every:");
                            ui.add(egui::DragValue::new(&mut s.full_interval).range(0..=999).suffix(" runs")).on_hover_text("Force a full backup every N runs (0 = Xen Orchestra default)");
                            ui.end_row();
                        }
                    });
                });
            }
            if let Some(i) = remove {
                d.spec.schedules.remove(i);
            }
            ui.label(
                RichText::new("After each run Xen Orchestra deletes the oldest backups of each VM beyond 'Keep on remote'.")
                    .small()
                    .color(crate::ui::theme::rgb(190, 110, 0)),
            );

            if let Some(e) = &d.error {
                ui.colored_label(crate::ui::theme::rgb(200, 40, 40), e);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Save").bold()).clicked() {
                    let s = &d.spec;
                    d.error = if s.name.trim().is_empty() {
                        Some("Enter a name.".into())
                    } else if s.vms.is_empty() && s.keep_vms.is_none() {
                        Some("Select at least one VM.".into())
                    } else if s.remotes.is_empty() && s.keep_srs.is_none() {
                        Some("Select at least one remote.".into())
                    } else if s.schedules.is_empty() {
                        Some("Add at least one schedule.".into())
                    } else if let Some(bad) = s.schedules.iter().find(|x| !valid_cron(&x.cron)) {
                        Some(format!("Schedule '{}': the cron expression needs 5 fields (e.g. 0 1 * * *).", bad.name))
                    } else if s.schedules.iter().any(|x| x.timezone.trim().is_empty()) {
                        Some("Every schedule needs a time zone (e.g. Europe/Rome).".into())
                    } else {
                        None
                    };
                    if d.error.is_none() {
                        result = Some(d.spec.clone());
                        d.is_open = false;
                    }
                }
                if ui.button("Cancel").clicked() {
                    d.is_open = false;
                }
            });
        });
    });
    if !open {
        d.is_open = false;
    }
    result
}

#[cfg(test)]
mod tests {
    #[test]
    fn cron_check() {
        assert!(super::valid_cron("0 1 * * *"));
        assert!(super::valid_cron("*/15 8-18 * * 1-5"));
        assert!(!super::valid_cron("0 1 * *"));
        assert!(!super::valid_cron("0 1 * * mon; rm"));
    }
}
