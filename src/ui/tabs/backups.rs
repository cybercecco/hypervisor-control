//! "Backups" tab: Xen Orchestra connection, backup status per VM, restore
//! points, VM restore and entry point to file-level restore.

use crate::ui::theme::Bold as _;
use crate::model::{ClusterState, SelectedItem};
use crate::xo::{BackupState, RestorePoint, XoState};
use egui::{Color32, ComboBox, Grid, RichText, ScrollArea, Ui};

/// Connection form + transient UI state of the tab.
#[derive(Default)]
pub struct BackupsTabState {
    pub address: String,
    pub username: String,
    pub password: String,
    /// Log in with an XO authentication token instead of password (+ 2FA)
    pub use_token: bool,
    pub token: String,
    /// Current 2FA code (never saved)
    pub otp: String,
    pub accept_self_signed: bool,
    pub auto_connect: bool,
    /// Pool whose XO profile is loaded in the form
    pub form_pool: String,
    /// Restore point awaiting confirmation, and the SR chosen for it
    pub restore_point: Option<RestorePoint>,
    pub restore_sr: String,
    /// Backup job editor (XO)
    pub job: crate::ui::dialogs::xo_backup_job::XoJobDialog,
    /// Job awaiting delete confirmation: (id, name, schedule ids)
    pub confirm_delete_job: Option<(String, String, Vec<String>)>,
    /// Give the restored VM new MAC addresses (XO `settings.newMacAddresses`)
    pub restore_new_macs: bool,
    pub run_job: String,
}

pub enum BackupsAction {
    None,
    Connect,
    Disconnect,
    Refresh,
    Restore { backup_id: String, sr_uuid: String, label: String, new_macs: bool },
    RunJob { job_id: String, schedule_id: String, vm_uuid: String, label: String },
    BrowseFiles(RestorePoint),
    SaveJob(crate::xo::JobSpec),
    DeleteJob { id: String, name: String, schedule_ids: Vec<String> },
}

pub fn state_color(s: &BackupState) -> Color32 {
    match s {
        BackupState::Success => crate::ui::theme::rgb(46, 170, 90),
        BackupState::Failure => crate::ui::theme::rgb(210, 50, 50),
        BackupState::Running => crate::ui::theme::rgb(40, 120, 220),
        BackupState::Interrupted => crate::ui::theme::rgb(230, 140, 20),
        BackupState::Skipped => crate::ui::theme::map(Color32::GRAY),
    }
}

pub fn fmt_ms(ms: i64) -> String {
    // Local-time formatting without extra crates: show UTC, clearly labelled.
    let secs = ms / 1000;
    let days = secs.div_euclid(86400);
    let tod = secs.rem_euclid(86400);
    // civil from days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02} {:02}:{:02} UTC", y, m, d, tod / 3600, (tod % 3600) / 60)
}

fn fmt_size(b: u64) -> String {
    crate::ui::dialogs::cross_pool_copy::format_bytes(b)
}

pub fn render_backups_tab(
    ui: &mut Ui,
    state: &ClusterState,
    selected: &SelectedItem,
    xo: &XoState,
    xo_address: &str,
    tab: &mut BackupsTabState,
) -> BackupsAction {
    let mut action = BackupsAction::None;

    if state.pool.uuid.is_empty() {
        ui.label(RichText::new("Connect a pool first: each pool has its own Xen Orchestra.").color(crate::ui::theme::map(Color32::GRAY)));
        return action;
    }
    if state.pool.backend == crate::pve::map::BACKEND {
        ui.label(RichText::new("Xen Orchestra backups are for XCP-ng pools. Proxmox backups (vzdump / Proxmox Backup Server) come in a later version.").color(crate::ui::theme::map(Color32::GRAY)));
        return action;
    }

    // --- Connection header / form
    if !xo.connected {
        ui.label(RichText::new(format!("Xen Orchestra for {}", state.pool.name_label)).bold().size(15.0));
        ui.label("Each pool (or standalone server) has its own Xen Orchestra: connect the one that backs up this pool to see backup status and restore VMs or files.");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Sign in with:");
            ui.radio_value(&mut tab.use_token, false, "Password (+ 2FA code)");
            ui.radio_value(&mut tab.use_token, true, "Authentication token");
        });
        Grid::new("xo_form").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Address (host[:port]):");
            ui.add(egui::TextEdit::singleline(&mut tab.address).hint_text("xo.example.local").desired_width(260.0));
            ui.end_row();
            if tab.use_token {
                ui.label("Token:");
                ui.add(egui::TextEdit::singleline(&mut tab.token).password(true).desired_width(260.0));
                ui.end_row();
            } else {
                ui.label("Username:");
                ui.add(egui::TextEdit::singleline(&mut tab.username).desired_width(260.0));
                ui.end_row();
                ui.label("Password:");
                ui.add(egui::TextEdit::singleline(&mut tab.password).password(true).desired_width(260.0));
                ui.end_row();
                ui.label("2FA code:");
                ui.add(egui::TextEdit::singleline(&mut tab.otp).hint_text("only if 2FA is enabled").char_limit(8).desired_width(120.0));
                ui.end_row();
            }
        });
        if tab.use_token {
            ui.label(
                RichText::new(
                    "Create the token in Xen Orchestra: your user profile > Authentication tokens (give it an expiry). \
                     A token signs in WITHOUT the 2FA code: it is stored encrypted, revoke it in XO if this PC is lost.",
                )
                .small()
                .color(crate::ui::theme::rgb(190, 110, 0)),
            );
        } else {
            ui.label(
                RichText::new(
                    "With 2FA the code is asked at every connection (it cannot connect automatically). \
                     For restores and downloads the app creates a temporary token (8 h) that is revoked on disconnect.",
                )
                .small()
                .color(crate::ui::theme::map(Color32::GRAY)),
            );
        }
        crate::ui::theme::checkbox(ui, &mut tab.accept_self_signed, "Accept a self-signed certificate (fingerprint confirmed on first connection)");
        crate::ui::theme::checkbox(ui, &mut tab.auto_connect, "Connect automatically at startup");
        ui.horizontal(|ui| {
            let ok = !tab.address.trim().is_empty()
                && if tab.use_token { !tab.token.trim().is_empty() } else { !tab.username.trim().is_empty() && !tab.password.is_empty() };
            if ui.add_enabled(ok && !xo.connecting, egui::Button::new(RichText::new("Connect and save").bold())).clicked() {
                action = BackupsAction::Connect;
            }
            if xo.connecting {
                ui.spinner();
                ui.label("connecting...");
            }
        });
        if let Some(e) = &xo.error {
            ui.label(RichText::new(e).color(crate::ui::theme::rgb(200, 40, 40)));
        }
        ui.label(RichText::new("Restoring VMs or files requires an XO user with the admin role.").small().color(crate::ui::theme::map(Color32::GRAY)));
        return action;
    }

    ui.horizontal(|ui| {
        ui.label(RichText::new("⏺").color(crate::ui::theme::rgb(46, 170, 90)));
        ui.label(RichText::new(format!("Xen Orchestra {} — {} (pool {})", xo_address, xo.user, state.pool.name_label)).bold());
        if let Some(t) = xo.last_refresh {
            ui.label(RichText::new(format!("updated {}s ago", t.elapsed().as_secs())).small().color(crate::ui::theme::map(Color32::GRAY)));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Disconnect").clicked() {
                action = BackupsAction::Disconnect;
            }
            if ui.button("⟳ Refresh").clicked() {
                action = BackupsAction::Refresh;
            }
        });
    });
    if let Some(e) = &xo.error {
        ui.label(RichText::new(e).color(crate::ui::theme::rgb(200, 40, 40)));
    }
    ui.separator();

    let vm = match selected {
        SelectedItem::Vm(r) => state.vms.iter().find(|v| &v.opaque_ref == r),
        _ => None,
    };

    // --- Pool / host view: backup jobs, then the status of every VM
    let Some(vm) = vm else {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Backup jobs ({})", xo.jobs.len())).bold());
            if ui.small_button("➕ New job...").clicked() {
                tab.job.open_new(xo);
            }
        });
        Grid::new("xo_jobs").striped(true).num_columns(6).spacing([14.0, 4.0]).show(ui, |ui| {
            for h in ["Job", "Type", "VMs", "Schedules", "Keep", ""] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for j in &xo.jobs {
                ui.label(&j.name);
                ui.label(match (j.mode.as_str(), j.has_srs) {
                    ("delta", false) => "delta backup",
                    ("full", false) => "backup",
                    ("delta", true) => "continuous replication",
                    ("full", true) => "disaster recovery",
                    _ => "other",
                });
                ui.label(j.vms.as_ref().map(|v| v.len().to_string()).unwrap_or_else(|| "smart (tags)".into()));
                ui.label(
                    j.schedules
                        .iter()
                        .map(|s| format!("{}{}", s.cron, if s.enabled { "" } else { " (off)" }))
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                ui.label(
                    j.schedules
                        .iter()
                        .filter_map(|s| j.setting(&s.id, "exportRetention").and_then(|v| v.as_u64()))
                        .map(|n| n.to_string())
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(j.editable(), egui::Button::new("Edit...").small())
                        .on_disabled_hover_text(j.edit_block_reason().unwrap_or(""))
                        .clicked()
                    {
                        tab.job.open_edit(j);
                    }
                    if ui.small_button("🗑").on_hover_text("Delete this job").clicked() {
                        tab.confirm_delete_job = Some((j.id.clone(), j.name.clone(), j.schedule_ids.clone()));
                    }
                });
                ui.end_row();
            }
        });
        if let Some((id, name, scheds)) = tab.confirm_delete_job.clone() {
            ui.horizontal(|ui| {
                ui.colored_label(crate::ui::theme::rgb(200, 40, 40), format!("Delete backup job '{}' and its schedules? Existing backups stay on the remotes.", name));
                if ui.button("Delete").clicked() {
                    action = BackupsAction::DeleteJob { id, name, schedule_ids: scheds };
                    tab.confirm_delete_job = None;
                }
                if ui.button("Cancel").clicked() {
                    tab.confirm_delete_job = None;
                }
            });
        }
        if let Some(spec) = crate::ui::dialogs::xo_backup_job::render_xo_job(ui.ctx(), &mut tab.job, state, xo) {
            action = BackupsAction::SaveJob(spec);
        }
        ui.add_space(8.0);
        ui.label(RichText::new("Last backup of each VM").bold());
        ScrollArea::vertical().show(ui, |ui| {
            Grid::new("xo_all").striped(true).num_columns(4).spacing([16.0, 4.0]).show(ui, |ui| {
                for h in ["VM", "Last backup", "Job", "Restore points"] {
                    ui.label(RichText::new(h).bold());
                }
                ui.end_row();
                let mut vms: Vec<_> = state.vms.iter().filter(|v| !v.is_template).collect();
                vms.sort_by_key(|v| v.name_label.to_lowercase());
                for v in vms {
                    ui.label(&v.name_label);
                    match xo.last_run(&v.uuid) {
                        Some(r) => {
                            ui.label(RichText::new(format!("⏺ {} {}", r.state.label(), fmt_ms(r.start_ms))).color(state_color(&r.state)))
                                .on_hover_text(&r.message);
                            ui.label(&r.job_name);
                        }
                        None => {
                            ui.label(RichText::new("no backup in the last 14 days").color(crate::ui::theme::map(Color32::GRAY)));
                            ui.label("");
                        }
                    }
                    ui.label(xo.points_by_vm.get(&v.uuid).map(|p| p.len()).unwrap_or(0).to_string());
                    ui.end_row();
                }
            });
        });
        return action;
    };

    // --- Single VM
    ui.label(RichText::new(format!("Backups of {}", vm.name_label)).bold().size(15.0));
    let runs = xo.runs_by_vm.get(&vm.uuid).cloned().unwrap_or_default();
    match runs.first() {
        Some(r) => {
            ui.label(
                RichText::new(format!("Last backup: {} — {} ({})", r.state.label(), fmt_ms(r.start_ms), r.job_name))
                    .color(state_color(&r.state))
                    .bold(),
            );
            if r.state == BackupState::Failure && !r.message.is_empty() {
                ui.label(RichText::new(format!("Error: {}", r.message)).color(crate::ui::theme::rgb(200, 40, 40)));
            }
        }
        None => {
            ui.label(RichText::new("No backup run in the last 14 days.").color(crate::ui::theme::map(Color32::GRAY)));
        }
    }

    // Run a backup now (jobs that already back up this VM)
    let mut vm_jobs: Vec<&crate::xo::Job> = xo.jobs.iter().filter(|j| runs.iter().any(|r| r.job_id == j.id) && !j.schedule_ids.is_empty()).collect();
    vm_jobs.dedup_by_key(|j| j.id.clone());
    if !vm_jobs.is_empty() {
        ui.horizontal(|ui| {
            if !vm_jobs.iter().any(|j| j.id == tab.run_job) {
                tab.run_job = vm_jobs[0].id.clone();
            }
            ComboBox::from_id_salt("xo_run_job")
                .selected_text(xo.job_name(&tab.run_job))
                .show_ui(ui, |ui| {
                    for j in &vm_jobs {
                        ui.selectable_value(&mut tab.run_job, j.id.clone(), &j.name);
                    }
                });
            if ui.button("▶ Back up now").on_hover_text("Runs the job for this VM only").clicked() {
                if let Some(j) = vm_jobs.iter().find(|j| j.id == tab.run_job) {
                    action = BackupsAction::RunJob {
                        job_id: j.id.clone(),
                        schedule_id: j.schedule_ids[0].clone(),
                        vm_uuid: vm.uuid.clone(),
                        label: vm.name_label.clone(),
                    };
                }
            }
        });
    }
    ui.add_space(6.0);

    // Recent runs
    egui::CollapsingHeader::new(format!("Recent runs ({})", runs.len())).default_open(false).show(ui, |ui| {
        Grid::new("xo_runs").striped(true).num_columns(4).spacing([16.0, 3.0]).show(ui, |ui| {
            for r in runs.iter().take(30) {
                ui.label(fmt_ms(r.start_ms));
                ui.label(RichText::new(r.state.label()).color(state_color(&r.state)));
                ui.label(&r.job_name);
                ui.label(RichText::new(&r.message).small());
                ui.end_row();
            }
        });
    });

    // Restore points
    let points = xo.points_by_vm.get(&vm.uuid).cloned().unwrap_or_default();
    ui.label(RichText::new(format!("Restore points ({})", points.len())).bold());
    ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
        Grid::new("xo_points").striped(true).num_columns(5).spacing([14.0, 4.0]).show(ui, |ui| {
            for h in ["Date", "Type", "Size", "Backup repository", ""] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for p in &points {
                ui.label(fmt_ms(p.timestamp_ms));
                ui.label(if p.mode == "delta" { "incremental" } else { "full" });
                ui.label(fmt_size(p.size));
                ui.label(xo.remote_name(&p.remote_id));
                ui.horizontal(|ui| {
                    if ui.small_button("Restore VM...").clicked() {
                        tab.restore_point = Some(p.clone());
                        tab.restore_sr = state.pool.default_sr_ref.clone();
                        tab.restore_new_macs = true;
                    }
                    let can_browse = p.mode == "delta" && !p.disks.is_empty();
                    if ui
                        .add_enabled(can_browse, egui::Button::new("Browse files...").small())
                        .on_disabled_hover_text("File-level restore needs an incremental (delta) backup")
                        .clicked()
                    {
                        action = BackupsAction::BrowseFiles(p.clone());
                    }
                });
                ui.end_row();
            }
        });
    });

    // Restore confirmation
    if let Some(p) = tab.restore_point.clone() {
        ui.separator();
        ui.label(RichText::new(format!("Restore {} of {}", fmt_ms(p.timestamp_ms), vm.name_label)).bold());
        ui.label("The backup is restored as a NEW VM; the current VM is not touched.");
        let srs: Vec<_> = state.srs.iter().filter(|s| !matches!(s.sr_type.as_str(), "iso" | "udev")).collect();
        ui.horizontal(|ui| {
            ui.label("Destination SR:");
            let cur = srs.iter().find(|s| s.opaque_ref == tab.restore_sr).map(|s| s.name_label.clone()).unwrap_or_else(|| "— select —".into());
            ComboBox::from_id_salt("xo_restore_sr").selected_text(cur).width(300.0).show_ui(ui, |ui| {
                for s in &srs {
                    ui.selectable_value(&mut tab.restore_sr, s.opaque_ref.clone(), format!("{} ({})", s.name_label, s.sr_type));
                }
            });
        });
        crate::ui::theme::checkbox(ui, &mut tab.restore_new_macs, "Generate new MAC addresses")
            .on_hover_text(
                "Recommended. With the original MACs the restored VM conflicts with the current one\n\
                 if both are started on the same network.",
            );
        if !tab.restore_new_macs {
            ui.label(
                RichText::new("Same MACs as the original: do not start both VMs on the same network.")
                    .color(crate::ui::theme::rgb(190, 110, 0)),
            );
        }
        ui.horizontal(|ui| {
            let sr_uuid = srs.iter().find(|s| s.opaque_ref == tab.restore_sr).map(|s| s.uuid.clone()).unwrap_or_default();
            if ui.add_enabled(!sr_uuid.is_empty(), egui::Button::new(RichText::new("Restore as new VM").bold())).clicked() {
                action = BackupsAction::Restore {
                    backup_id: p.id.clone(),
                    sr_uuid,
                    label: format!("{} ({})", vm.name_label, fmt_ms(p.timestamp_ms)),
                    new_macs: tab.restore_new_macs,
                };
                tab.restore_point = None;
            }
            if ui.button("Cancel").clicked() {
                tab.restore_point = None;
            }
        });
    }
    action
}

/// Backups tab on a Proxmox cluster (vzdump archives and jobs).
#[derive(Default)]
pub struct PveBackupsUi {
    pub run_storage: String,
    pub restore: Option<crate::pve::extra::Volume>,
    pub restore_storage: String,
    pub job: crate::ui::dialogs::pve_backup_job::PveJobDialog,
    /// Job awaiting delete confirmation
    pub confirm_delete: Option<String>,
    /// Backup the user wants to browse (file-level restore, PBS only)
    pub open_files: Option<crate::pve::extra::Volume>,
    /// Number of "Backup job" results in the event log when the last save /
    /// delete was sent: a newer one is shown under the jobs list.
    pub job_result_base: Option<usize>,
}

const JOB_EVENT: &str = "Backup job";

/// Storages on `node` holding `content` (shared ones everywhere).
fn pve_storages(state: &ClusterState, node: &str, content: &str) -> Vec<String> {
    let mut v: Vec<String> = state
        .srs
        .iter()
        .filter(|s| s.name_description.split(',').any(|c| c == content))
        .filter_map(|s| {
            let (n, st) = crate::pve::map::parse_sr_ref(&s.opaque_ref)?;
            n.as_deref().is_none_or(|n| n == node).then_some(st)
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

pub fn render_pve_backups(ui: &mut Ui, state: &ClusterState, selected: &SelectedItem, t: &mut PveBackupsUi) -> Option<crate::xenapi::XenCommand> {
    use crate::pve::map::{fmt_unix, parse_host_ref, parse_vm_ref};
    use crate::xenapi::XenCommand;
    let mut cmd = None;
    let x = &state.pve;
    ScrollArea::vertical().show(ui, |ui| {
        ui.heading(RichText::new("Proxmox backups (vzdump)").size(16.0));
        ui.add_space(4.0);

        // Scheduled jobs
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Backup jobs ({})", x.jobs.len())).bold());
            if ui.small_button("➕ New job...").clicked() {
                t.job.open_new(state);
            }
        });
        if x.jobs.is_empty() {
            ui.label(RichText::new("No scheduled backup jobs.").color(crate::ui::theme::map(Color32::GRAY)));
        } else {
            Grid::new("pve_jobs").num_columns(8).striped(true).spacing([14.0, 4.0]).show(ui, |ui| {
                for h in ["Job", "Schedule", "Storage", "Guests", "Mode", "Retention", "Enabled", ""] {
                    ui.label(RichText::new(h).bold());
                }
                ui.end_row();
                for j in &x.jobs {
                    ui.label(if j.comment.is_empty() { j.id.clone() } else { format!("{} ({})", j.id, j.comment) });
                    ui.label(&j.schedule);
                    ui.label(&j.storage);
                    ui.label(&j.vmids);
                    ui.label(&j.mode);
                    ui.label(crate::pve::extra::Retention::parse(&j.prune).describe());
                    ui.label(if j.enabled { "yes" } else { "no" });
                    ui.horizontal(|ui| {
                        if ui.small_button("Edit...").clicked() {
                            t.job.open_edit(j);
                        }
                        if ui.small_button("🗑").on_hover_text("Delete this job").clicked() {
                            t.confirm_delete = Some(j.id.clone());
                        }
                    });
                    ui.end_row();
                }
            });
        }
        if let Some(id) = t.confirm_delete.clone() {
            ui.horizontal(|ui| {
                ui.colored_label(crate::ui::theme::rgb(200, 40, 40), format!("Delete backup job {}? Existing backups are kept; no new ones will be made.", id));
                if ui.button("Delete").clicked() {
                    cmd = Some(XenCommand::PveBackupJobDelete { id: id.clone() });
                    t.confirm_delete = None;
                }
                if ui.button("Cancel").clicked() {
                    t.confirm_delete = None;
                }
            });
        }
        if let Some(spec) = crate::ui::dialogs::pve_backup_job::render_pve_job(ui.ctx(), &mut t.job, state) {
            cmd = Some(XenCommand::PveBackupJobSave(spec));
        }
        if matches!(cmd, Some(XenCommand::PveBackupJobSave(_)) | Some(XenCommand::PveBackupJobDelete { .. })) {
            t.job_result_base = Some(state.events.iter().filter(|e| e.source == JOB_EVENT).count());
        }
        // Outcome of the last save / delete, as Proxmox answered it
        if let Some(base) = t.job_result_base {
            let results: Vec<_> = state.events.iter().filter(|e| e.source == JOB_EVENT).collect();
            if results.len() > base {
                let e = results[0];
                let col = if e.level == "ERROR" { crate::ui::theme::rgb(200, 40, 40) } else { crate::ui::theme::rgb(30, 150, 60) };
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(col, format!("{} {}", if e.level == "ERROR" { "⚠" } else { "✔" }, e.description));
                    if ui.small_button("OK").on_hover_text("Hide this message").clicked() {
                        t.job_result_base = None;
                    }
                });
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Saving the backup job on Proxmox...");
                });
            }
        }
        ui.add_space(10.0);

        let vm = match selected {
            SelectedItem::Vm(r) => state.vms.iter().find(|v| &v.opaque_ref == r),
            _ => None,
        };
        let Some(vm) = vm else {
            // Overview per guest
            ui.label(RichText::new("Last backup per guest").bold());
            Grid::new("pve_backup_overview").num_columns(4).striped(true).spacing([14.0, 4.0]).show(ui, |ui| {
                for h in ["Guest", "Last backup task", "Result", "Archives"] {
                    ui.label(RichText::new(h).bold());
                }
                ui.end_row();
                for v in state.vms.iter().filter(|v| !v.is_template) {
                    let Some((_, vmid)) = parse_vm_ref(&v.opaque_ref) else { continue };
                    ui.label(format!("{} ({})", v.name_label, vmid));
                    match x.last_backup_of(vmid) {
                        Some(r) => {
                            ui.label(fmt_unix(r.starttime));
                            let (txt, col) = if r.running {
                                ("running".to_string(), crate::ui::theme::rgb(0, 110, 200))
                            } else if r.status == "OK" {
                                ("OK".to_string(), crate::ui::theme::rgb(30, 150, 60))
                            } else {
                                (r.status.clone(), crate::ui::theme::rgb(200, 40, 40))
                            };
                            ui.colored_label(col, txt);
                        }
                        None => {
                            ui.label("—");
                            ui.label(RichText::new("no recent task").color(crate::ui::theme::map(Color32::GRAY)));
                        }
                    }
                    ui.label(x.backups_of(vmid).len().to_string());
                    ui.end_row();
                }
            });
            ui.label(RichText::new("Recent tasks only (the cluster task log); a job covering several guests is not attributed per guest.").small().color(crate::ui::theme::map(Color32::GRAY)));
            return;
        };

        let Some((kind, vmid)) = parse_vm_ref(&vm.opaque_ref) else { return };
        let node = parse_host_ref(&vm.host_ref).unwrap_or_default().to_string();
        ui.label(RichText::new(format!("{} ({})", vm.name_label, vmid)).bold().size(14.0));
        if let Some(r) = x.last_backup_of(vmid) {
            let res = if r.running { "running".to_string() } else { r.status.clone() };
            ui.label(format!("Last backup task: {} — {}", fmt_unix(r.starttime), res));
        }
        ui.horizontal(|ui| {
            let targets = pve_storages(state, &node, "backup");
            if !targets.contains(&t.run_storage) {
                t.run_storage = targets.first().cloned().unwrap_or_default();
            }
            ui.label("Back up now to:");
            ComboBox::from_id_salt("pve_run_storage").selected_text(&t.run_storage).width(180.0).show_ui(ui, |ui| {
                for s in &targets {
                    ui.selectable_value(&mut t.run_storage, s.clone(), s);
                }
            });
            if ui.add_enabled(!t.run_storage.is_empty(), egui::Button::new("Back up now")).on_hover_text("vzdump, snapshot mode, zstd").clicked() {
                cmd = Some(XenCommand::PveBackupRun { vm_ref: vm.opaque_ref.clone(), storage: t.run_storage.clone() });
            }
        });
        ui.add_space(8.0);

        let list = x.backups_of(vmid);
        ui.label(RichText::new(format!("Backup archives ({})", list.len())).bold());
        Grid::new("pve_backups").num_columns(5).striped(true).spacing([14.0, 4.0]).show(ui, |ui| {
            for h in ["Date", "Size", "Storage", "Notes", ""] {
                ui.label(RichText::new(h).bold());
            }
            ui.end_row();
            for b in &list {
                ui.label(fmt_unix(b.ctime));
                ui.label(fmt_size(b.size));
                ui.label(&b.storage);
                ui.label(&b.notes);
                ui.horizontal(|ui| {
                    if ui.small_button("Restore...").clicked() {
                        t.restore = Some((*b).clone());
                        t.restore_storage.clear();
                    }
                    let pbs = crate::ui::dialogs::pve_backup_job::is_pbs(state, &b.storage);
                    if ui
                        .add_enabled(pbs, egui::Button::new("Files...").small())
                        .on_hover_text("Browse the backup and download single files or folders")
                        .on_disabled_hover_text("File-level restore needs a Proxmox Backup Server storage")
                        .clicked()
                    {
                        t.open_files = Some((*b).clone());
                    }
                });
                ui.end_row();
            }
        });

        if let Some(b) = t.restore.clone() {
            ui.separator();
            ui.label(RichText::new(format!("Restore {} of {}", fmt_unix(b.ctime), vm.name_label)).bold());
            ui.label("The archive is restored as a NEW guest with a new VMID and new MAC addresses; the current guest is not touched. It is not started.");
            let content = if kind == "lxc" { "rootdir" } else { "images" };
            let targets = pve_storages(state, &node, content);
            if !targets.contains(&t.restore_storage) {
                t.restore_storage = targets.first().cloned().unwrap_or_default();
            }
            ui.horizontal(|ui| {
                ui.label(format!("Target storage on {}:", node));
                ComboBox::from_id_salt("pve_restore_storage").selected_text(&t.restore_storage).width(180.0).show_ui(ui, |ui| {
                    for s in &targets {
                        ui.selectable_value(&mut t.restore_storage, s.clone(), s);
                    }
                });
            });
            ui.horizontal(|ui| {
                if ui.add_enabled(!t.restore_storage.is_empty(), egui::Button::new(RichText::new("Restore as new guest").bold())).clicked() {
                    cmd = Some(XenCommand::PveRestore { volid: b.volid.clone(), node: node.clone(), storage: t.restore_storage.clone(), kind: kind.to_string() });
                    t.restore = None;
                }
                if ui.button("Cancel").clicked() {
                    t.restore = None;
                }
            });
        }
    });
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fmt_ms() {
        assert_eq!(fmt_ms(1_794_996_930_000), "2026-11-18 10:15 UTC");
        assert_eq!(fmt_ms(0), "1970-01-01 00:00 UTC");
    }
}
