use crate::ui::theme::Bold as _;
use egui::{Color32, Margin, RichText, ScrollArea, Stroke, Ui};
use crate::model::{ClusterState, SelectedItem, SnapshotRecord, SnapshotType, VmRecord};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotViewMode {
    TreeTimeline,
    Table,
}

#[derive(Debug, Clone)]
pub struct SnapshotsTabState {
    pub selected_snapshot_ref: Option<String>,
    pub filter_vm_ref: Option<String>,
    pub view_mode: SnapshotViewMode,
    // Take Snapshot Dialog
    pub show_take_dialog: bool,
    pub new_snap_name: String,
    pub new_snap_desc: String,
    pub new_snap_with_memory: bool,
    pub new_snap_quiesce: bool,
    // Revert Dialog
    pub show_revert_dialog: bool,
    pub revert_backup_first: bool,
    // Delete Dialog
    pub show_delete_dialog: bool,
    // Clone as New VM Dialog
    pub show_clone_dialog: bool,
    pub clone_new_name: String,
    // Save as Template Dialog
    pub show_template_dialog: bool,
    pub template_name: String,
    // Edit Properties Dialog
    pub show_edit_dialog: bool,
    pub edit_name: String,
    pub edit_desc: String,
    // Feedback Banner
    pub status_message: Option<(String, bool)>, // (message, is_error)
}

impl Default for SnapshotsTabState {
    fn default() -> Self {
        Self {
            selected_snapshot_ref: None,
            filter_vm_ref: None,
            view_mode: SnapshotViewMode::TreeTimeline,
            show_take_dialog: false,
            new_snap_name: String::new(),
            new_snap_desc: String::new(),
            new_snap_with_memory: false,
            new_snap_quiesce: true,
            show_revert_dialog: false,
            revert_backup_first: true,
            show_delete_dialog: false,
            show_clone_dialog: false,
            clone_new_name: String::new(),
            show_template_dialog: false,
            template_name: String::new(),
            show_edit_dialog: false,
            edit_name: String::new(),
            edit_desc: String::new(),
            status_message: None,
        }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum SnapshotsAction {
    None,
    TakeSnapshot {
        vm_ref: String,
        name: String,
        description: String,
        with_memory: bool,
        quiesce: bool,
    },
    RevertSnapshot {
        vm_ref: String,
        snapshot_ref: String,
        take_backup_first: bool,
    },
    DeleteSnapshot {
        snapshot_ref: String,
    },
    NewVmFromSnapshot {
        snapshot_ref: String,
        new_vm_name: String,
    },
    SaveAsTemplate {
        snapshot_ref: String,
        template_name: String,
    },
    EditSnapshot {
        snapshot_ref: String,
        new_name: String,
        new_description: String,
    },
}

pub fn render_snapshots_tab(
    ui: &mut Ui,
    state: &ClusterState,
    selected: &SelectedItem,
    tab_state: &mut SnapshotsTabState,
) -> SnapshotsAction {
    let mut action = SnapshotsAction::None;

    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        // Notification banner
        if let Some((msg, is_err)) = &tab_state.status_message {
            let (bg, stroke, text_color, icon) = if *is_err {
                (crate::ui::theme::rgb(253, 237, 237), crate::ui::theme::rgb(239, 83, 80), crate::ui::theme::rgb(198, 40, 40), "⚠")
            } else {
                (crate::ui::theme::rgb(237, 247, 237), crate::ui::theme::rgb(76, 175, 80), crate::ui::theme::rgb(46, 125, 50), "✔")
            };

            egui::Frame::none()
                .fill(bg)
                .stroke(Stroke::new(1.0_f32, stroke))
                .rounding(crate::ui::theme::radius(4.0))
                .inner_margin(Margin::symmetric(10.0, 6.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon).bold().color(text_color));
                        ui.label(RichText::new(msg).color(text_color));
                    });
                });
            ui.add_space(6.0);
        }

        match selected {
            SelectedItem::Vm(vm_ref) => {
                if let Some(vm) = state.vms.iter().find(|v| &v.opaque_ref == vm_ref) {
                    action = render_vm_snapshots(ui, state, vm, tab_state);
                } else {
                    ui.colored_label(crate::ui::theme::rgb(180, 50, 50), "Selected Virtual Machine was not found in cluster inventory.");
                }
            }
            SelectedItem::Host(host_ref) => {
                if let Some(host) = state.hosts.iter().find(|h| &h.opaque_ref == host_ref) {
                    action = render_host_snapshots(ui, state, host, tab_state);
                }
            }
            SelectedItem::Pool(_) | SelectedItem::None => {
                action = render_pool_snapshots(ui, state, tab_state);
            }
            _ => {
                ui.vertical_centered(|ui| {
                    ui.add_space(30.0);
                    ui.label(RichText::new("📷 Snapshot Management").size(16.0).bold().color(crate::ui::theme::rgb(70, 80, 95)));
                    ui.add_space(6.0);
                    ui.label("Select a Virtual Machine from the left navigation tree to view, take, revert, or manage its snapshots.");
                });
            }
        }
    });

    // Render Modal Dialogs if opened
    if tab_state.show_take_dialog {
        if let Some(act) = render_take_snapshot_dialog(ui.ctx(), state, selected, tab_state) {
            action = act;
        }
    }

    if tab_state.show_revert_dialog {
        if let Some(act) = render_revert_dialog(ui.ctx(), state, selected, tab_state) {
            action = act;
        }
    }

    if tab_state.show_delete_dialog {
        if let Some(act) = render_delete_dialog(ui.ctx(), state, tab_state) {
            action = act;
        }
    }

    if tab_state.show_clone_dialog {
        if let Some(act) = render_clone_dialog(ui.ctx(), state, tab_state) {
            action = act;
        }
    }

    if tab_state.show_template_dialog {
        if let Some(act) = render_template_dialog(ui.ctx(), state, tab_state) {
            action = act;
        }
    }

    if tab_state.show_edit_dialog {
        if let Some(act) = render_edit_dialog(ui.ctx(), state, tab_state) {
            action = act;
        }
    }

    action
}

// -----------------------------------------------------------------------------
// VM Snapshots View
// -----------------------------------------------------------------------------

fn render_vm_snapshots(
    ui: &mut Ui,
    state: &ClusterState,
    vm: &VmRecord,
    tab_state: &mut SnapshotsTabState,
) -> SnapshotsAction {
    let mut action = SnapshotsAction::None;

    // Collect snapshots for this VM
    let vm_snapshots: Vec<&SnapshotRecord> = state.snapshots.iter().filter(|s| s.vm_ref == vm.opaque_ref).collect();
    let total_snap_bytes: u64 = vm_snapshots.iter().map(|s| s.size_bytes).sum();
    let active_snap = vm_snapshots.iter().find(|s| s.is_current).copied();

    // 1. Header Card (XenCenter Classic Styling)
    egui::Frame::default()
        .fill(crate::ui::theme::rgb(245, 248, 252))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 225, 238)))
        .rounding(crate::ui::theme::radius(6.0))
        .inner_margin(Margin::same(12.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("📷").size(24.0));
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.heading(RichText::new(format!("Snapshots for '{}'", vm.name_label)).size(16.0).color(crate::ui::theme::rgb(20, 30, 45)));
                        ui.label(RichText::new(format!("({})", vm.power_state.as_str())).color(if vm.power_state == crate::model::VmPowerState::Running { crate::ui::theme::rgb(0, 150, 40) } else { crate::ui::theme::rgb(120, 130, 140) }));
                    });
                    ui.label(RichText::new(&vm.name_description).size(11.0).color(crate::ui::theme::rgb(90, 100, 110)));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(format!("Total Snapshots: {}", vm_snapshots.len())).bold().size(12.0));
                        ui.label(RichText::new(format!("Snapshot Disk Usage: {}", format_bytes(total_snap_bytes))).size(11.0).color(crate::ui::theme::rgb(90, 100, 110)));
                        if let Some(curr) = active_snap {
                            ui.label(RichText::new(format!("Branch point: '{}'", curr.name_label)).size(11.0).color(crate::ui::theme::rgb(0, 102, 204)));
                        } else {
                            ui.label(RichText::new("Branch point: Working state (Now)").size(11.0).color(crate::ui::theme::rgb(40, 140, 60)));
                        }
                    });
                });
            });
        });

    ui.add_space(8.0);

    // 2. Action Toolbar
    let has_selection = tab_state.selected_snapshot_ref.is_some() && vm_snapshots.iter().any(|s| Some(&s.opaque_ref) == tab_state.selected_snapshot_ref.as_ref());

    ui.horizontal(|ui| {
        // Take Snapshot Button
        let take_btn = egui::Button::new(RichText::new("📸 Take Snapshot...").bold().color(crate::ui::theme::on_primary()))
            .fill(crate::ui::theme::primary(0, 102, 204))
            .rounding(crate::ui::theme::radius(4.0));
        if ui.add(take_btn).clicked() {
            tab_state.show_take_dialog = true;
            let now = chrono_like_now();
            tab_state.new_snap_name = format!("{} - Snapshot {}", vm.name_label, now);
            tab_state.new_snap_desc = String::new();
            tab_state.new_snap_with_memory = vm.power_state == crate::model::VmPowerState::Running;
            tab_state.new_snap_quiesce = true;
        }

        ui.separator();

        // Revert Button
        ui.add_enabled_ui(has_selection, |ui| {
            if ui.button(RichText::new("🔄 Revert to Snapshot...").color(if has_selection { crate::ui::theme::rgb(20, 30, 40) } else { crate::ui::theme::rgb(160, 170, 180) })).clicked() {
                tab_state.show_revert_dialog = true;
                tab_state.revert_backup_first = true;
            }
        });

        // Delete Button
        ui.add_enabled_ui(has_selection, |ui| {
            if ui.button(RichText::new("🗑 Delete Snapshot...").color(if has_selection { crate::ui::theme::rgb(180, 40, 40) } else { crate::ui::theme::rgb(160, 170, 180) })).clicked() {
                tab_state.show_delete_dialog = true;
            }
        });

        ui.separator();

        // Clone as new VM Button
        ui.add_enabled_ui(has_selection, |ui| {
            if ui.button(RichText::new("📋 New VM from Snapshot...").color(if has_selection { crate::ui::theme::rgb(20, 30, 40) } else { crate::ui::theme::rgb(160, 170, 180) })).clicked() {
                if let Some(snap_ref) = &tab_state.selected_snapshot_ref {
                    if let Some(s) = vm_snapshots.iter().find(|s| &s.opaque_ref == snap_ref) {
                        tab_state.clone_new_name = format!("{} (from {})", vm.name_label, s.name_label);
                        tab_state.show_clone_dialog = true;
                    }
                }
            }
        });

        // Save as Template Button (XCP-ng: VM.clone of the snapshot)
        if !state.is_proxmox() {
        ui.add_enabled_ui(has_selection, |ui| {
            if ui.button(RichText::new("💾 Save as Template...").color(if has_selection { crate::ui::theme::rgb(20, 30, 40) } else { crate::ui::theme::rgb(160, 170, 180) })).clicked() {
                if let Some(snap_ref) = &tab_state.selected_snapshot_ref {
                    if let Some(s) = vm_snapshots.iter().find(|s| &s.opaque_ref == snap_ref) {
                        tab_state.template_name = format!("Template - {}", s.name_label);
                        tab_state.show_template_dialog = true;
                    }
                }
            }
        });
        }

        // Edit Properties Button
        ui.add_enabled_ui(has_selection, |ui| {
            if ui.button(RichText::new("✏ Properties...").color(if has_selection { crate::ui::theme::rgb(20, 30, 40) } else { crate::ui::theme::rgb(160, 170, 180) })).clicked() {
                if let Some(snap_ref) = &tab_state.selected_snapshot_ref {
                    if let Some(s) = vm_snapshots.iter().find(|s| &s.opaque_ref == snap_ref) {
                        tab_state.edit_name = s.name_label.clone();
                        tab_state.edit_desc = s.name_description.clone();
                        tab_state.show_edit_dialog = true;
                    }
                }
            }
        });

        if crate::ui::theme::is_legacy() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| view_mode_selector(ui, tab_state));
        }
    });
    if !crate::ui::theme::is_legacy() {
        // on a row of its own: next to the buttons it covers them in a normal window
        ui.horizontal(|ui| view_mode_selector(ui, tab_state));
    }

    ui.add_space(8.0);
    ui.separator();
    ui.add_space(8.0);

    // 3. Main Snapshot Display
    if vm_snapshots.is_empty() {
        egui::Frame::default()
            .fill(crate::ui::theme::rgb(250, 251, 254))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(220, 225, 235)))
            .rounding(crate::ui::theme::radius(6.0))
            .inner_margin(Margin::same(24.0))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("No snapshots have been created for this Virtual Machine.").size(14.0).color(crate::ui::theme::rgb(100, 110, 125)));
                    ui.add_space(8.0);
                    ui.label("Taking snapshots allows you to capture the state and disk data of a VM at a specific point in time, enabling rollbacks, testing, and template creation.");
                    ui.add_space(14.0);
                    if ui.add(egui::Button::new(RichText::new("📸 Take First Snapshot Now").bold().color(crate::ui::theme::on_primary()))
                        .fill(crate::ui::theme::primary(0, 102, 204)))
                        .clicked()
                    {
                        tab_state.show_take_dialog = true;
                        let now = chrono_like_now();
                        tab_state.new_snap_name = format!("{} - Baseline Snapshot {}", vm.name_label, now);
                        tab_state.new_snap_desc = "Initial system snapshot".into();
                        tab_state.new_snap_with_memory = vm.power_state == crate::model::VmPowerState::Running;
                        tab_state.new_snap_quiesce = true;
                    }
                });
            });
    } else {
        // Split layout: Snapshot visualizer on top/left, Inspector card on bottom/right
        match tab_state.view_mode {
            SnapshotViewMode::TreeTimeline => {
                render_tree_timeline_view(ui, vm, &vm_snapshots, tab_state);
            }
            SnapshotViewMode::Table => {
                render_table_view(ui, &vm_snapshots, tab_state);
            }
        }

        ui.add_space(12.0);

        // 4. Selected Snapshot Details Inspector
        if let Some(snap_ref) = &tab_state.selected_snapshot_ref {
            if let Some(s) = vm_snapshots.iter().find(|s| &s.opaque_ref == snap_ref) {
                render_snapshot_inspector(ui, vm, s, tab_state, &mut action);
            }
        }
    }

    action
}

/// Tree or table.
fn view_mode_selector(ui: &mut Ui, tab_state: &mut SnapshotsTabState) {
    let is_table = tab_state.view_mode == SnapshotViewMode::Table;
    let is_tree = tab_state.view_mode == SnapshotViewMode::TreeTimeline;

    if ui.selectable_label(is_table, "📋 Table View").clicked() {
        tab_state.view_mode = SnapshotViewMode::Table;
    }
    if ui.selectable_label(is_tree, "🌲 Tree & Timeline").clicked() {
        tab_state.view_mode = SnapshotViewMode::TreeTimeline;
    }
}

// -----------------------------------------------------------------------------
// Interactive Tree & Timeline View
// -----------------------------------------------------------------------------

fn render_tree_timeline_view(
    ui: &mut Ui,
    vm: &VmRecord,
    snapshots: &[&SnapshotRecord],
    tab_state: &mut SnapshotsTabState,
) {
    egui::Frame::default()
        .fill(crate::ui::theme::rgb(252, 253, 255))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(220, 228, 238)))
        .rounding(crate::ui::theme::radius(6.0))
        .inner_margin(Margin::same(14.0))
        .show(ui, |ui| {
            ui.label(RichText::new("Timeline Hierarchy").bold().size(13.0).color(crate::ui::theme::rgb(40, 50, 65)));
            ui.add_space(8.0);

            // Root Node: VM Creation / Base
            ui.horizontal(|ui| {
                ui.label(RichText::new("  💻 Base VM Creation").bold().color(crate::ui::theme::rgb(80, 90, 105)));
                ui.label(RichText::new(format!("({})", vm.name_label)).color(crate::ui::theme::rgb(120, 130, 140)).size(11.0));
            });

            ui.label(RichText::new("  |").color(crate::ui::theme::rgb(180, 190, 205)));

            // Snapshots in chronological branch order
            let count = snapshots.len();
            for (idx, snap) in snapshots.iter().enumerate() {
                let is_selected = Some(&snap.opaque_ref) == tab_state.selected_snapshot_ref.as_ref();
                let is_last = idx == count - 1;
                let branch_char = if is_last { "  `-- " } else { "  |-- " };

                ui.horizontal(|ui| {
                    ui.label(RichText::new(branch_char).color(crate::ui::theme::rgb(180, 190, 205)));

                    // Snapshot Card Node
                    let node_bg = if is_selected {
                        crate::ui::theme::rgb(215, 235, 255)
                    } else if snap.is_current {
                        crate::ui::theme::rgb(235, 248, 238)
                    } else {
                        crate::ui::theme::rgb(245, 247, 250)
                    };

                    let node_stroke = if is_selected {
                        Stroke::new(1.5_f32, crate::ui::theme::rgb(0, 102, 204))
                    } else if snap.is_current {
                        Stroke::new(1.0_f32, crate::ui::theme::rgb(76, 175, 80))
                    } else {
                        Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230))
                    };

                    let node_res = egui::Frame::none()
                        .fill(node_bg)
                        .stroke(node_stroke)
                        .rounding(crate::ui::theme::radius(5.0))
                        .inner_margin(Margin::symmetric(10.0, 6.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let type_icon = match snap.snapshot_type {
                                    SnapshotType::DiskOnly => "📸",
                                    SnapshotType::DiskAndMemory => "💾⚡",
                                };
                                ui.label(RichText::new(type_icon).size(14.0));
                                ui.label(RichText::new(&snap.name_label).bold().size(12.0).color(if is_selected { crate::ui::theme::rgb(0, 80, 170) } else { crate::ui::theme::rgb(25, 35, 45) }));

                                if snap.snapshot_type == SnapshotType::DiskAndMemory {
                                    ui.label(RichText::new("[Checkpoint with RAM]").size(10.0).color(crate::ui::theme::rgb(120, 50, 180)).bold());
                                }

                                ui.label(RichText::new(format!("• {}", snap.snapshot_time)).size(11.0).color(crate::ui::theme::rgb(100, 110, 120)));
                                ui.label(RichText::new(format!("• {}", format_bytes(snap.size_bytes))).size(11.0).color(crate::ui::theme::rgb(60, 130, 80)));

                                if snap.is_current {
                                    ui.label(RichText::new("★ Active Branch").size(10.0).bold().color(crate::ui::theme::rgb(46, 125, 50)));
                                }
                            });
                        });

                    if node_res.response.interact(egui::Sense::click()).clicked() {
                        tab_state.selected_snapshot_ref = Some(snap.opaque_ref.clone());
                    }
                });

                if !is_last {
                    ui.label(RichText::new("  |").color(crate::ui::theme::rgb(180, 190, 205)));
                }
            }

            // Current State Leaf Node (Now)
            ui.label(RichText::new("  |").color(crate::ui::theme::rgb(180, 190, 205)));
            ui.horizontal(|ui| {
                ui.label(RichText::new("  `-- ").color(crate::ui::theme::rgb(180, 190, 205)));
                egui::Frame::none()
                    .fill(crate::ui::theme::rgb(240, 249, 244))
                    .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(140, 210, 160)))
                    .rounding(crate::ui::theme::radius(5.0))
                    .inner_margin(Margin::symmetric(10.0, 5.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("▶").color(crate::ui::theme::rgb(40, 160, 60)).size(13.0));
                            ui.label(RichText::new("Current State (Now)").bold().size(12.0).color(crate::ui::theme::rgb(25, 120, 50)));
                            ui.label(RichText::new("• Working copy running with current changes").size(11.0).color(crate::ui::theme::rgb(80, 120, 90)));
                        });
                    });
            });
        });
}

// -----------------------------------------------------------------------------
// Tabular Snapshot View
// -----------------------------------------------------------------------------

fn render_table_view(
    ui: &mut Ui,
    snapshots: &[&SnapshotRecord],
    tab_state: &mut SnapshotsTabState,
) {
    egui::Frame::default()
        .fill(crate::ui::theme::map(Color32::WHITE))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 225, 235)))
        .rounding(crate::ui::theme::radius(6.0))
        .inner_margin(Margin::same(8.0))
        .show(ui, |ui| {
            // Table Header
            ui.horizontal(|ui| {
                ui.label(RichText::new("Snapshot Name").bold().size(12.0));
                ui.separator();
                ui.label(RichText::new("Type").bold().size(12.0));
                ui.separator();
                ui.label(RichText::new("Timestamp").bold().size(12.0));
                ui.separator();
                ui.label(RichText::new("Size").bold().size(12.0));
                ui.separator();
                ui.label(RichText::new("Description").bold().size(12.0));
            });

            ui.separator();

            // Table Rows
            for (idx, snap) in snapshots.iter().enumerate() {
                let is_selected = Some(&snap.opaque_ref) == tab_state.selected_snapshot_ref.as_ref();
                let bg_color = if is_selected {
                    crate::ui::theme::rgb(204, 232, 255)
                } else if idx % 2 == 1 {
                    crate::ui::theme::rgb(248, 250, 253)
                } else {
                    crate::ui::theme::map(Color32::WHITE)
                };

                let row_frame = egui::Frame::none()
                    .fill(bg_color)
                    .rounding(crate::ui::theme::radius(4.0))
                    .inner_margin(Margin::symmetric(6.0, 4.0));

                let resp = row_frame.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let icon = if snap.snapshot_type == SnapshotType::DiskAndMemory { "💾⚡" } else { "📸" };
                        ui.label(format!("{} {}", icon, snap.name_label));
                        ui.separator();
                        ui.label(snap.snapshot_type.as_str());
                        ui.separator();
                        ui.label(&snap.snapshot_time);
                        ui.separator();
                        ui.label(format_bytes(snap.size_bytes));
                        ui.separator();
                        ui.label(&snap.name_description);
                    });
                });

                if resp.response.interact(egui::Sense::click()).clicked() {
                    tab_state.selected_snapshot_ref = Some(snap.opaque_ref.clone());
                }
            }
        });
}

// -----------------------------------------------------------------------------
// Selected Snapshot Details Inspector Panel
// -----------------------------------------------------------------------------

fn render_snapshot_inspector(
    ui: &mut Ui,
    vm: &VmRecord,
    snap: &SnapshotRecord,
    tab_state: &mut SnapshotsTabState,
    _action: &mut SnapshotsAction,
) {
    egui::Frame::default()
        .fill(crate::ui::theme::rgb(250, 251, 254))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 218, 232)))
        .rounding(crate::ui::theme::radius(6.0))
        .inner_margin(Margin::same(12.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(RichText::new(format!("Properties: {}", snap.name_label)).size(14.0).color(crate::ui::theme::rgb(20, 40, 60)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("🗑 Delete").clicked() {
                        tab_state.show_delete_dialog = true;
                    }
                    if crate::pve::map::parse_vm_ref(&vm.opaque_ref).is_none() && ui.button("💾 Save as Template").clicked() {
                        tab_state.template_name = format!("Template - {}", snap.name_label);
                        tab_state.show_template_dialog = true;
                    }
                    if ui.button("📋 New VM from Snapshot").clicked() {
                        tab_state.clone_new_name = format!("{} (from {})", vm.name_label, snap.name_label);
                        tab_state.show_clone_dialog = true;
                    }
                    if ui.add(egui::Button::new(RichText::new("🔄 Revert to this Snapshot").bold().color(crate::ui::theme::on_primary()))
                        .fill(crate::ui::theme::primary(0, 102, 204)))
                        .clicked()
                    {
                        tab_state.show_revert_dialog = true;
                        tab_state.revert_backup_first = true;
                    }
                });
            });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            egui::Grid::new("snap_details_grid")
                .num_columns(2)
                .spacing([24.0, 6.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Snapshot Name:").bold());
                    ui.horizontal(|ui| {
                        ui.label(&snap.name_label);
                        if ui.button("✏ Edit").clicked() {
                            tab_state.edit_name = snap.name_label.clone();
                            tab_state.edit_desc = snap.name_description.clone();
                            tab_state.show_edit_dialog = true;
                        }
                    });
                    ui.end_row();

                    ui.label(RichText::new("Description:").bold());
                    ui.label(if snap.name_description.is_empty() { "No description entered." } else { &snap.name_description });
                    ui.end_row();

                    ui.label(RichText::new("Snapshot Type:").bold());
                    ui.horizontal(|ui| {
                        ui.label(snap.snapshot_type.as_str());
                        if snap.snapshot_type == SnapshotType::DiskAndMemory {
                            ui.colored_label(crate::ui::theme::rgb(120, 50, 180), "(Memory/RAM state preserved - can resume immediately)");
                        }
                    });
                    ui.end_row();

                    ui.label(RichText::new("Created On:").bold());
                    ui.label(&snap.snapshot_time);
                    ui.end_row();

                    ui.label(RichText::new("Disk Virtual Size:").bold());
                    ui.label(format_bytes(snap.size_bytes));
                    ui.end_row();

                    ui.label(RichText::new("UUID:").bold());
                    ui.label(RichText::new(&snap.uuid).monospace().size(11.0).color(crate::ui::theme::rgb(100, 110, 120)));
                    ui.end_row();

                    ui.label(RichText::new("Reference:").bold());
                    ui.label(RichText::new(&snap.opaque_ref).monospace().size(11.0).color(crate::ui::theme::rgb(100, 110, 120)));
                    ui.end_row();
                });
        });
}

// -----------------------------------------------------------------------------
// Host & Pool Snapshots Overview
// -----------------------------------------------------------------------------

fn render_host_snapshots(
    ui: &mut Ui,
    state: &ClusterState,
    host: &crate::model::HostRecord,
    tab_state: &mut SnapshotsTabState,
) -> SnapshotsAction {
    let host_vms: Vec<&VmRecord> = state.vms.iter().filter(|v| v.host_ref == host.opaque_ref).collect();
    let host_vm_refs: Vec<String> = host_vms.iter().map(|v| v.opaque_ref.clone()).collect();
    let host_snapshots: Vec<&SnapshotRecord> = state.snapshots.iter().filter(|s| host_vm_refs.contains(&s.vm_ref)).collect();

    render_aggregate_snapshots_view(ui, state, &format!("Host '{}'", host.name_label), &host_vms, &host_snapshots, tab_state)
}

fn render_pool_snapshots(
    ui: &mut Ui,
    state: &ClusterState,
    tab_state: &mut SnapshotsTabState,
) -> SnapshotsAction {
    let all_vms: Vec<&VmRecord> = state.vms.iter().collect();
    let all_snapshots: Vec<&SnapshotRecord> = state.snapshots.iter().collect();

    render_aggregate_snapshots_view(ui, state, &format!("Pool '{}'", state.pool.name_label), &all_vms, &all_snapshots, tab_state)
}

fn render_aggregate_snapshots_view(
    ui: &mut Ui,
    _state: &ClusterState,
    scope_name: &str,
    vms: &[&VmRecord],
    snapshots: &[&SnapshotRecord],
    tab_state: &mut SnapshotsTabState,
) -> SnapshotsAction {
    let action = SnapshotsAction::None;
    let total_bytes: u64 = snapshots.iter().map(|s| s.size_bytes).sum();

    egui::Frame::default()
        .fill(crate::ui::theme::rgb(245, 248, 252))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 225, 238)))
        .rounding(crate::ui::theme::radius(6.0))
        .inner_margin(Margin::same(12.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("📷").size(24.0));
                ui.vertical(|ui| {
                    ui.heading(RichText::new(format!("Cluster Snapshots Overview - {}", scope_name)).size(16.0).color(crate::ui::theme::rgb(20, 30, 45)));
                    ui.label(RichText::new("Manage and inspect all virtual machine snapshots and checkpoints across the cluster.").size(11.0).color(crate::ui::theme::rgb(90, 100, 110)));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new(format!("Total Snapshots: {}", snapshots.len())).bold().size(12.0));
                        ui.label(RichText::new(format!("Total Disk Space: {}", format_bytes(total_bytes))).size(11.0).color(crate::ui::theme::rgb(90, 100, 110)));
                    });
                });
            });
        });

    ui.add_space(8.0);

    // VM Filter Bar
    ui.horizontal(|ui| {
        ui.label(RichText::new("Filter by Virtual Machine:").bold());
        let current_filter = tab_state.filter_vm_ref.clone();
        let all_selected = current_filter.is_none();

        if ui.selectable_label(all_selected, "All Virtual Machines").clicked() {
            tab_state.filter_vm_ref = None;
        }

        for vm in vms {
            let is_sel = current_filter.as_ref() == Some(&vm.opaque_ref);
            let snap_count = snapshots.iter().filter(|s| s.vm_ref == vm.opaque_ref).count();
            if snap_count > 0 {
                let label = format!("{} ({})", vm.name_label, snap_count);
                if ui.selectable_label(is_sel, label).clicked() {
                    tab_state.filter_vm_ref = Some(vm.opaque_ref.clone());
                }
            }
        }
    });

    ui.add_space(8.0);
    ui.separator();
    ui.add_space(8.0);

    // Filtered snapshots table
    let filtered_snapshots: Vec<&SnapshotRecord> = if let Some(v_ref) = &tab_state.filter_vm_ref {
        snapshots.iter().filter(|s| &s.vm_ref == v_ref).copied().collect()
    } else {
        snapshots.iter().copied().collect()
    };

    if filtered_snapshots.is_empty() {
        ui.label("No snapshots match the current filter.");
    } else {
        render_table_view(ui, &filtered_snapshots, tab_state);
    }

    action
}

// -----------------------------------------------------------------------------
// Modal Dialogs
// -----------------------------------------------------------------------------

fn render_take_snapshot_dialog(
    ctx: &egui::Context,
    _state: &ClusterState,
    selected: &SelectedItem,
    tab_state: &mut SnapshotsTabState,
) -> Option<SnapshotsAction> {
    let mut action = None;
    let vm_ref = match selected {
        SelectedItem::Vm(r) => r.clone(),
        _ => return None,
    };

    egui::Window::new("📸 Take Snapshot")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .default_width(450.0)
        .show(ctx, |ui| {
            ui.label(RichText::new("Specify a name and description for the new snapshot:").color(crate::ui::theme::rgb(60, 70, 80)));
            ui.add_space(8.0);

            ui.label(RichText::new("Snapshot Name:").bold());
            ui.text_edit_singleline(&mut tab_state.new_snap_name);
            ui.add_space(6.0);

            ui.label(RichText::new("Description:").bold());
            ui.add(egui::TextEdit::multiline(&mut tab_state.new_snap_desc).desired_rows(3).desired_width(f32::INFINITY));
            ui.add_space(8.0);

            ui.group(|ui| {
                crate::ui::theme::checkbox(ui, &mut tab_state.new_snap_with_memory, "Save memory state (Checkpoint)");
                ui.label(RichText::new("Includes active RAM state so the VM can be resumed exactly as running.").size(10.0).color(crate::ui::theme::rgb(110, 120, 130)));

                ui.add_space(4.0);
                crate::ui::theme::checkbox(ui, &mut tab_state.new_snap_quiesce, "Quiesce filesystem with XenServer VM Tools");
                ui.label(RichText::new("Ensures disk caches are flushed to prevent filesystem inconsistency.").size(10.0).color(crate::ui::theme::rgb(110, 120, 130)));
            });

            ui.add_space(14.0);
            ui.separator();
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        tab_state.show_take_dialog = false;
                    }

                    let can_take = !tab_state.new_snap_name.trim().is_empty();
                    ui.add_enabled_ui(can_take, |ui| {
                        if ui.add(egui::Button::new(RichText::new("📸 Take Snapshot").bold().color(crate::ui::theme::on_primary()))
                            .fill(crate::ui::theme::primary(0, 102, 204)))
                            .clicked()
                        {
                            action = Some(SnapshotsAction::TakeSnapshot {
                                vm_ref,
                                name: tab_state.new_snap_name.trim().to_string(),
                                description: tab_state.new_snap_desc.trim().to_string(),
                                with_memory: tab_state.new_snap_with_memory,
                                quiesce: tab_state.new_snap_quiesce,
                            });
                            tab_state.show_take_dialog = false;
                        }
                    });
                });
            });
        });

    action
}

fn render_revert_dialog(
    ctx: &egui::Context,
    state: &ClusterState,
    selected: &SelectedItem,
    tab_state: &mut SnapshotsTabState,
) -> Option<SnapshotsAction> {
    let mut action = None;
    let vm_ref = match selected {
        SelectedItem::Vm(r) => r.clone(),
        _ => return None,
    };

    let snap_ref = match &tab_state.selected_snapshot_ref {
        Some(r) => r.clone(),
        None => return None,
    };

    let snap_name = state.snapshots.iter().find(|s| s.opaque_ref == snap_ref).map(|s| s.name_label.as_str()).unwrap_or("Selected snapshot");

    egui::Window::new("🔄 Revert to Snapshot")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .default_width(420.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(format!("Are you sure you want to revert to '{}'?", snap_name)).bold().size(13.0));
            ui.add_space(6.0);
            ui.label(RichText::new("Reverting will discard all disk changes and modifications made since this snapshot was taken.").color(crate::ui::theme::rgb(180, 40, 40)));
            ui.add_space(10.0);

            crate::ui::theme::checkbox(ui, &mut tab_state.revert_backup_first, "Take a snapshot of current state before reverting");
            ui.label(RichText::new("Recommended: preserves any recent data so you can undo the revert if needed.").size(10.0).color(crate::ui::theme::rgb(90, 100, 110)));

            ui.add_space(14.0);
            ui.separator();
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        tab_state.show_revert_dialog = false;
                    }

                    if ui.add(egui::Button::new(RichText::new("🔄 Revert VM").bold().color(crate::ui::theme::on_danger()))
                        .fill(crate::ui::theme::danger(200, 50, 50)))
                        .clicked()
                    {
                        action = Some(SnapshotsAction::RevertSnapshot {
                            vm_ref,
                            snapshot_ref: snap_ref,
                            take_backup_first: tab_state.revert_backup_first,
                        });
                        tab_state.show_revert_dialog = false;
                    }
                });
            });
        });

    action
}

fn render_delete_dialog(
    ctx: &egui::Context,
    state: &ClusterState,
    tab_state: &mut SnapshotsTabState,
) -> Option<SnapshotsAction> {
    let mut action = None;
    let snap_ref = match &tab_state.selected_snapshot_ref {
        Some(r) => r.clone(),
        None => return None,
    };

    let snap_name = state.snapshots.iter().find(|s| s.opaque_ref == snap_ref).map(|s| s.name_label.as_str()).unwrap_or("Selected snapshot");

    egui::Window::new("🗑 Confirm Delete Snapshot")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .default_width(400.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(format!("Are you sure you want to delete snapshot '{}'?", snap_name)).bold().size(13.0));
            ui.add_space(6.0);
            ui.label("The snapshot disk data will be merged into base storage and deleted permanently. This operation cannot be undone.");

            ui.add_space(14.0);
            ui.separator();
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        tab_state.show_delete_dialog = false;
                    }

                    if ui.add(egui::Button::new(RichText::new("🗑 Delete").bold().color(crate::ui::theme::on_danger()))
                        .fill(crate::ui::theme::danger(180, 40, 40)))
                        .clicked()
                    {
                        action = Some(SnapshotsAction::DeleteSnapshot {
                            snapshot_ref: snap_ref,
                        });
                        tab_state.show_delete_dialog = false;
                        tab_state.selected_snapshot_ref = None;
                    }
                });
            });
        });

    action
}

fn render_clone_dialog(
    ctx: &egui::Context,
    _state: &ClusterState,
    tab_state: &mut SnapshotsTabState,
) -> Option<SnapshotsAction> {
    let mut action = None;
    let snap_ref = match &tab_state.selected_snapshot_ref {
        Some(r) => r.clone(),
        None => return None,
    };

    egui::Window::new("📋 New VM from Snapshot")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .default_width(400.0)
        .show(ctx, |ui| {
            ui.label("Create a new independent Virtual Machine cloned from this snapshot:");
            ui.add_space(8.0);

            ui.label(RichText::new("New VM Name:").bold());
            ui.text_edit_singleline(&mut tab_state.clone_new_name);

            ui.add_space(14.0);
            ui.separator();
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        tab_state.show_clone_dialog = false;
                    }

                    let can_create = !tab_state.clone_new_name.trim().is_empty();
                    ui.add_enabled_ui(can_create, |ui| {
                        if ui.add(egui::Button::new(RichText::new("Create VM").bold().color(crate::ui::theme::on_primary()))
                            .fill(crate::ui::theme::primary(0, 102, 204)))
                            .clicked()
                        {
                            action = Some(SnapshotsAction::NewVmFromSnapshot {
                                snapshot_ref: snap_ref,
                                new_vm_name: tab_state.clone_new_name.trim().to_string(),
                            });
                            tab_state.show_clone_dialog = false;
                        }
                    });
                });
            });
        });

    action
}

fn render_template_dialog(
    ctx: &egui::Context,
    _state: &ClusterState,
    tab_state: &mut SnapshotsTabState,
) -> Option<SnapshotsAction> {
    let mut action = None;
    let snap_ref = match &tab_state.selected_snapshot_ref {
        Some(r) => r.clone(),
        None => return None,
    };

    egui::Window::new("💾 Save Snapshot as Template")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .default_width(400.0)
        .show(ctx, |ui| {
            ui.label("Convert this snapshot into a reusable VM template for new deployments:");
            ui.add_space(8.0);

            ui.label(RichText::new("Template Name:").bold());
            ui.text_edit_singleline(&mut tab_state.template_name);

            ui.add_space(14.0);
            ui.separator();
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        tab_state.show_template_dialog = false;
                    }

                    let can_save = !tab_state.template_name.trim().is_empty();
                    ui.add_enabled_ui(can_save, |ui| {
                        if ui.add(egui::Button::new(RichText::new("Save Template").bold().color(crate::ui::theme::on_primary()))
                            .fill(crate::ui::theme::primary(0, 102, 204)))
                            .clicked()
                        {
                            action = Some(SnapshotsAction::SaveAsTemplate {
                                snapshot_ref: snap_ref,
                                template_name: tab_state.template_name.trim().to_string(),
                            });
                            tab_state.show_template_dialog = false;
                        }
                    });
                });
            });
        });

    action
}

fn render_edit_dialog(
    ctx: &egui::Context,
    _state: &ClusterState,
    tab_state: &mut SnapshotsTabState,
) -> Option<SnapshotsAction> {
    let mut action = None;
    let snap_ref = match &tab_state.selected_snapshot_ref {
        Some(r) => r.clone(),
        None => return None,
    };

    egui::Window::new("✏ Edit Snapshot Properties")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .default_width(420.0)
        .show(ctx, |ui| {
            ui.label(RichText::new("Snapshot Name:").bold());
            ui.text_edit_singleline(&mut tab_state.edit_name);
            ui.add_space(6.0);

            ui.label(RichText::new("Description:").bold());
            ui.add(egui::TextEdit::multiline(&mut tab_state.edit_desc).desired_rows(3).desired_width(f32::INFINITY));

            ui.add_space(14.0);
            ui.separator();
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Cancel").clicked() {
                        tab_state.show_edit_dialog = false;
                    }

                    let can_save = !tab_state.edit_name.trim().is_empty();
                    ui.add_enabled_ui(can_save, |ui| {
                        if ui.add(egui::Button::new(RichText::new("Save").bold().color(crate::ui::theme::on_primary()))
                            .fill(crate::ui::theme::primary(0, 102, 204)))
                            .clicked()
                        {
                            action = Some(SnapshotsAction::EditSnapshot {
                                snapshot_ref: snap_ref,
                                new_name: tab_state.edit_name.trim().to_string(),
                                new_description: tab_state.edit_desc.trim().to_string(),
                            });
                            tab_state.show_edit_dialog = false;
                        }
                    });
                });
            });
        });

    action
}

// -----------------------------------------------------------------------------
// Helpers & Formatting
// -----------------------------------------------------------------------------

fn format_bytes(bytes: u64) -> String {
    const GIB: u64 = 1024 * 1024 * 1024;
    const MIB: u64 = 1024 * 1024;
    const KIB: u64 = 1024;

    if bytes >= GIB {
        format!("{:.1} GB", bytes as f64 / GIB as f64)
    } else if bytes >= MIB {
        format!("{:.1} MB", bytes as f64 / MIB as f64)
    } else if bytes >= KIB {
        format!("{:.1} KB", bytes as f64 / KIB as f64)
    } else {
        format!("{} B", bytes)
    }
}

fn chrono_like_now() -> String {
    let now = std::time::SystemTime::now();
    let duration = now.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let total_secs = duration.as_secs();

    let days = total_secs / 86400;
    let rem_secs = total_secs % 86400;
    let hours = rem_secs / 3600;
    let mins = (rem_secs % 3600) / 60;
    let secs = rem_secs % 60;

    // Approximate Year/Month/Day
    let mut year = 1970 + (days / 365);
    let mut day_of_year = days % 365;
    let leap_years = (year - 1968) / 4;
    if day_of_year >= leap_years {
        day_of_year -= leap_years;
    } else {
        year -= 1;
        day_of_year += 365;
    }
    let month = (day_of_year / 30).clamp(1, 12);
    let day = (day_of_year % 30) + 1;

    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", year, month, day, hours, mins, secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_snapshots_tab_state_defaults() {
        let state = SnapshotsTabState::default();
        assert_eq!(state.view_mode, SnapshotViewMode::TreeTimeline);
        assert!(!state.show_take_dialog);
        assert!(!state.show_revert_dialog);
        assert!(!state.show_delete_dialog);
        assert!(state.selected_snapshot_ref.is_none());
    }

    #[test]
    fn test_format_bytes() {
        assert_eq!(format_bytes(1073741824), "1.0 GB");
        assert_eq!(format_bytes(104857600), "100.0 MB");
        assert_eq!(format_bytes(1024), "1.0 KB");
    }
}
