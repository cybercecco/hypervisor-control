//! Pool High Availability dialog: enable / disable HA, heartbeat SR,
//! host failures to tolerate and per-VM restart priority, order and start delay.

use crate::ui::theme::Bold as _;
use crate::model::{ClusterState, VmPowerState};
use crate::xenapi::ha::HaVmSetting;
use egui::{Color32, ComboBox, DragValue, Grid, RichText, ScrollArea, Window};

#[derive(Debug, Clone, PartialEq)]
pub struct HaVmRow {
    pub vm_ref: String,
    pub name: String,
    pub running: bool,
    pub priority: String,
    pub order: i64,
    pub start_delay: i64,
}

#[derive(Default)]
pub struct HaDialog {
    pub is_open: bool,
    /// Pool the dialog was opened for (closed if the active pool changes)
    pub pool_ref: String,
    pub heartbeat_sr: String,
    pub failures_to_tolerate: i64,
    pub rows: Vec<HaVmRow>,
    original_rows: Vec<HaVmRow>,
    original_failures: i64,
    /// Result of pool.ha_compute_(hypothetical_)max_host_failures_to_tolerate
    pub max_failures: Option<Result<i64, String>>,
    pub computing: bool,
    /// Number of the last compute request (older replies are ignored)
    pub compute_seq: u64,
    confirm_disable: bool,
}

pub enum HaAction {
    None,
    ComputeMax { config: Vec<(String, String)>, seq: u64 },
    Enable {
        pool_ref: String,
        heartbeat_sr: String,
        failures_to_tolerate: i64,
        vm_settings: Vec<HaVmSetting>,
    },
    Disable,
    Save {
        pool_ref: String,
        failures_to_tolerate: Option<i64>,
        vm_settings: Vec<HaVmSetting>,
    },
}

pub const PRIORITIES: [(&str, &str); 3] = [
    ("restart", "Restart"),
    ("best-effort", "Restart if possible"),
    ("", "Do not restart"),
];

pub fn priority_label(p: &str) -> &'static str {
    PRIORITIES.iter().find(|(k, _)| *k == p).map(|(_, l)| *l).unwrap_or("Do not restart")
}

/// SRs usable for the HA heartbeat / statefile: shared, block or file based, not ISO.
pub fn heartbeat_candidates(state: &ClusterState) -> Vec<&crate::model::SrRecord> {
    state
        .srs
        .iter()
        .filter(|s| s.shared && !matches!(s.sr_type.as_str(), "iso" | "udev" | "tmpfs"))
        .collect()
}

/// Names of the SRs holding the current HA statefiles.
pub fn statefile_srs(state: &ClusterState) -> Vec<String> {
    state
        .pool
        .ha_statefiles
        .iter()
        .filter_map(|vdi| state.vdis.iter().find(|v| &v.opaque_ref == vdi))
        .filter_map(|vdi| state.srs.iter().find(|s| s.opaque_ref == vdi.sr_ref))
        .map(|s| s.name_label.clone())
        .collect()
}

impl HaDialog {
    /// Load the current HA configuration of the active pool. Returns the
    /// compute request to send so the dialog can show the real maximum.
    pub fn open_for(&mut self, state: &ClusterState) -> HaAction {
        self.is_open = true;
        self.confirm_disable = false;
        self.pool_ref = state.pool.opaque_ref.clone();
        self.rows = state
            .vms
            .iter()
            .filter(|v| !v.is_template)
            .map(|v| HaVmRow {
                vm_ref: v.opaque_ref.clone(),
                name: v.name_label.clone(),
                running: v.power_state == VmPowerState::Running,
                priority: v.ha_restart_priority.clone(),
                order: v.ha_order,
                start_delay: v.ha_start_delay,
            })
            .collect();
        self.rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        self.original_rows = self.rows.clone();
        let max_by_hosts = state.hosts.len().saturating_sub(1) as i64;
        self.failures_to_tolerate = if state.pool.ha_enabled { state.pool.ha_host_failures_to_tolerate } else { 1 }.clamp(0, max_by_hosts);
        self.original_failures = self.failures_to_tolerate;
        self.heartbeat_sr = heartbeat_candidates(state)
            .first()
            .map(|s| s.opaque_ref.clone())
            .unwrap_or_default();
        self.max_failures = None;
        if state.is_demo || !state.connected {
            self.computing = false;
            return HaAction::None;
        }
        self.request_compute()
    }

    fn priority_config(&self) -> Vec<(String, String)> {
        self.rows.iter().map(|r| (r.vm_ref.clone(), r.priority.clone())).collect()
    }

    fn request_compute(&mut self) -> HaAction {
        self.computing = true;
        self.compute_seq += 1;
        HaAction::ComputeMax { config: self.priority_config(), seq: self.compute_seq }
    }

    /// Reply to compute request `seq`; replies to superseded requests are dropped.
    pub fn set_max_failures(&mut self, seq: u64, r: Result<i64, String>) {
        if seq != self.compute_seq {
            return;
        }
        self.computing = false;
        self.max_failures = Some(r);
    }

    fn changed_settings(&self) -> Vec<HaVmSetting> {
        self.rows
            .iter()
            .filter(|r| !self.original_rows.contains(r))
            .map(to_setting)
            .collect()
    }
}

fn to_setting(r: &HaVmRow) -> HaVmSetting {
    HaVmSetting {
        vm_ref: r.vm_ref.clone(),
        priority: r.priority.clone(),
        order: r.order,
        start_delay: r.start_delay,
    }
}

pub fn render_ha_dialog(ctx: &egui::Context, dialog: &mut HaDialog, state: &ClusterState) -> HaAction {
    let mut action = HaAction::None;
    if !dialog.is_open {
        return action;
    }
    if state.pool.opaque_ref != dialog.pool_ref {
        dialog.is_open = false;
        return action;
    }

    let enabled = state.pool.ha_enabled;
    let can_act = state.connected && !state.is_demo;
    let mut open = true;

    Window::new(format!("🛡 High Availability — {}", state.pool.name_label))
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_width(720.0)
        .default_height(560.0)
        .show(ctx, |ui| {
            // --- Status
            ui.horizontal(|ui| {
                let (txt, col) = if enabled {
                    ("⏺ HA ENABLED", crate::ui::theme::rgb(30, 150, 60))
                } else {
                    ("○ HA DISABLED", crate::ui::theme::rgb(120, 120, 130))
                };
                ui.label(RichText::new(txt).bold().size(14.0).color(col));
                if enabled {
                    let srs = statefile_srs(state);
                    ui.label(format!(
                        "Heartbeat SR: {}   |   Configured failures to tolerate: {}   |   Plan exists for: {}",
                        if srs.is_empty() { "-".to_string() } else { srs.join(", ") },
                        state.pool.ha_host_failures_to_tolerate,
                        state.pool.ha_plan_exists_for
                    ));
                }
            });
            if enabled && state.pool.ha_overcommitted {
                ui.label(
                    RichText::new("⚠ The pool is OVERCOMMITTED: protected VMs cannot all be restarted if hosts fail.")
                        .color(crate::ui::theme::rgb(200, 60, 30))
                        .bold(),
                );
            }
            if state.is_demo {
                ui.label(RichText::new("Demo data: connect to a real pool to change HA.").italics().color(crate::ui::theme::map(Color32::GRAY)));
            } else if !state.connected {
                ui.label(RichText::new("Pool not connected.").italics().color(crate::ui::theme::rgb(200, 60, 30)));
            }
            ui.separator();

            // --- Heartbeat SR (only when enabling)
            if !enabled {
                let candidates = heartbeat_candidates(state);
                ui.horizontal(|ui| {
                    ui.label("Heartbeat SR:");
                    let current = candidates
                        .iter()
                        .find(|s| s.opaque_ref == dialog.heartbeat_sr)
                        .map(|s| format!("{} ({})", s.name_label, s.sr_type))
                        .unwrap_or_else(|| "— select a shared SR —".into());
                    ComboBox::from_id_salt("ha_hb_sr").selected_text(current).width(320.0).show_ui(ui, |ui| {
                        for s in &candidates {
                            ui.selectable_value(&mut dialog.heartbeat_sr, s.opaque_ref.clone(), format!("{} ({})", s.name_label, s.sr_type));
                        }
                    });
                });
                if candidates.is_empty() {
                    ui.label(
                        RichText::new("No shared storage found: HA needs a shared SR (NFS, iSCSI, HBA...) reachable by every host.")
                            .color(crate::ui::theme::rgb(200, 60, 30)),
                    );
                }
            }

            // --- Failures to tolerate
            ui.horizontal(|ui| {
                ui.label("Host failures to tolerate:");
                ui.add(DragValue::new(&mut dialog.failures_to_tolerate).range(0..=state.hosts.len().saturating_sub(1).max(0) as i64));
                match &dialog.max_failures {
                    _ if dialog.computing => {
                        ui.spinner();
                        ui.label("computing maximum...");
                    }
                    Some(Ok(max)) => {
                        let col = if dialog.failures_to_tolerate > *max { crate::ui::theme::rgb(200, 60, 30) } else { crate::ui::theme::rgb(30, 150, 60) };
                        ui.label(RichText::new(format!("maximum with these settings: {}", max)).color(col));
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(format!("cannot compute maximum: {}", e)).color(crate::ui::theme::map(Color32::GRAY)));
                    }
                    None => {}
                }
                if ui.add_enabled(can_act, egui::Button::new("Recompute")).clicked() {
                    action = dialog.request_compute();
                }
            });
            if let Some(Ok(max)) = &dialog.max_failures {
                if dialog.failures_to_tolerate > *max {
                    ui.label(
                        RichText::new("⚠ More failures than the pool can absorb: reduce the value or protect fewer VMs.")
                            .color(crate::ui::theme::rgb(200, 60, 30)),
                    );
                }
            }
            ui.separator();

            // --- VM protection table
            ui.label(RichText::new("VM protection").bold());
            let mut priorities_changed = false;
            ScrollArea::vertical().max_height(300.0).auto_shrink([false, true]).show(ui, |ui| {
                Grid::new("ha_vm_grid").striped(true).num_columns(5).spacing([14.0, 4.0]).show(ui, |ui| {
                    ui.label(RichText::new("VM").bold());
                    ui.label(RichText::new("State").bold());
                    ui.label(RichText::new("Restart priority").bold());
                    ui.label(RichText::new("Start order").bold());
                    ui.label(RichText::new("Delay (s)").bold());
                    ui.end_row();
                    for row in dialog.rows.iter_mut() {
                        ui.label(&row.name);
                        ui.label(if row.running { "Running" } else { "Halted" });
                        let before = row.priority.clone();
                        ComboBox::from_id_salt(("ha_prio", &row.vm_ref))
                            .selected_text(priority_label(&row.priority))
                            .width(150.0)
                            .show_ui(ui, |ui| {
                                for (k, l) in PRIORITIES {
                                    ui.selectable_value(&mut row.priority, k.to_string(), l);
                                }
                            });
                        if row.priority != before {
                            priorities_changed = true;
                        }
                        ui.add(DragValue::new(&mut row.order).range(0..=999));
                        ui.add(DragValue::new(&mut row.start_delay).range(0..=3600));
                        ui.end_row();
                    }
                });
            });
            if priorities_changed && can_act {
                action = dialog.request_compute();
            }
            ui.separator();

            // --- Buttons
            ui.horizontal(|ui| {
                if !enabled {
                    let ok = can_act && !dialog.heartbeat_sr.is_empty();
                    if ui
                        .add_enabled(ok, egui::Button::new(RichText::new("🛡 Enable HA").bold()))
                        .on_hover_text("Applies the VM priorities, arms the heartbeat on every host (can take a few minutes).")
                        .clicked()
                    {
                        let mut ntol = dialog.failures_to_tolerate.clamp(0, state.hosts.len().saturating_sub(1) as i64);
                        if let Some(Ok(max)) = &dialog.max_failures {
                            ntol = ntol.min(*max.max(&0));
                        }
                        action = HaAction::Enable {
                            pool_ref: state.pool.opaque_ref.clone(),
                            heartbeat_sr: dialog.heartbeat_sr.clone(),
                            failures_to_tolerate: ntol,
                            // Only what the user changed or protected: fewer calls before enable_ha
                            vm_settings: dialog
                                .rows
                                .iter()
                                .filter(|r| !dialog.original_rows.contains(r) || !r.priority.is_empty())
                                .map(to_setting)
                                .collect(),
                        };
                        dialog.is_open = false;
                    }
                } else {
                    let changes = dialog.changed_settings();
                    let failures_changed = dialog.failures_to_tolerate != dialog.original_failures;
                    if ui
                        .add_enabled(can_act && (!changes.is_empty() || failures_changed), egui::Button::new("💾 Save changes"))
                        .clicked()
                    {
                        action = HaAction::Save {
                            pool_ref: state.pool.opaque_ref.clone(),
                            failures_to_tolerate: failures_changed.then_some(dialog.failures_to_tolerate),
                            vm_settings: changes,
                        };
                        dialog.is_open = false;
                    }
                    ui.add_space(20.0);
                    if !dialog.confirm_disable {
                        if ui
                            .add_enabled(can_act, egui::Button::new(RichText::new("Disable HA").color(crate::ui::theme::rgb(200, 30, 30))))
                            .clicked()
                        {
                            dialog.confirm_disable = true;
                        }
                    } else {
                        ui.label(RichText::new("VMs will no longer restart automatically if a host fails.").color(crate::ui::theme::rgb(200, 30, 30)));
                        if ui.button(RichText::new("Confirm disable").bold().color(crate::ui::theme::rgb(200, 30, 30))).clicked() {
                            action = HaAction::Disable;
                            dialog.is_open = false;
                        }
                        if ui.button("Keep enabled").clicked() {
                            dialog.confirm_disable = false;
                        }
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Close").clicked() {
                        dialog.is_open = false;
                    }
                });
            });
        });

    if !open {
        dialog.is_open = false;
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_open_loads_vms_and_requests_compute() {
        let state = ClusterState::mock_cluster();
        let mut d = HaDialog::default();
        let act = d.open_for(&state);
        assert!(d.is_open);
        assert_eq!(d.rows.len(), state.vms.iter().filter(|v| !v.is_template).count());
        // Demo data: nothing is sent to a server
        assert!(matches!(act, HaAction::None));
        let mut live = state.clone();
        live.is_demo = false;
        let seq = match d.open_for(&live) {
            HaAction::ComputeMax { seq, .. } => seq,
            _ => panic!("expected a compute request"),
        };
        d.set_max_failures(seq - 1, Ok(9));
        assert!(d.max_failures.is_none(), "stale reply must be ignored");
        d.set_max_failures(seq, Ok(1));
        assert_eq!(d.max_failures, Some(Ok(1)));
        assert!(d.changed_settings().is_empty());
        d.rows[0].priority = "restart".into();
        assert_eq!(d.changed_settings().len(), 1);
    }

    #[test]
    fn test_priority_labels() {
        assert_eq!(priority_label("restart"), "Restart");
        assert_eq!(priority_label(""), "Do not restart");
        assert_eq!(priority_label("weird"), "Do not restart");
    }
}
