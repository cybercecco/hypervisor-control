//! Confirmation dialog for copying a VM into another connected pool,
//! plus the progress window of running transfers.

use crate::ui::theme::Bold as _;
use crate::model::{ClusterState, VmPowerState};
use crate::xenapi::transfer::{Phase, SharedTransfer};
use egui::{Color32, ComboBox, ProgressBar, RichText, Window};

#[derive(Default)]
pub struct CrossCopyDialog {
    pub is_open: bool,
    pub src_slot: u64,
    pub dst_slot: u64,
    pub vm_ref: String,
    pub vm_name: String,
    pub sr_ref: String,
    /// None = keep the network chosen by the import
    pub network_ref: Option<String>,
    pub new_macs: bool,
    /// Local folder for the temporary XVA
    pub staging_dir: String,
    /// Move with storage live migration instead of copying
    pub live_move: bool,
}

pub struct CrossCopyConfirm {
    pub src_slot: u64,
    pub dst_slot: u64,
    pub vm_ref: String,
    pub vm_name: String,
    pub sr_ref: String,
    pub network_ref: Option<String>,
    pub new_macs: bool,
    pub estimated_bytes: u64,
    pub staging_dir: std::path::PathBuf,
    pub live_move: bool,
}

pub fn format_bytes(b: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    format!("{:.1} {}", v, U[i])
}

/// SRs a VM can be imported into (no ISO libraries / removable media).
pub fn import_targets(state: &ClusterState) -> Vec<&crate::model::SrRecord> {
    state
        .srs
        .iter()
        .filter(|s| !matches!(s.sr_type.as_str(), "iso" | "udev"))
        .collect()
}

/// Space used by the VM's disks: a good estimate of the XVA size.
pub fn estimate_vm_bytes(state: &ClusterState, vm_ref: &str) -> u64 {
    state
        .vbds
        .iter()
        .filter(|b| b.vm_ref == vm_ref && b.vbd_type == "Disk")
        .filter_map(|b| state.vdis.iter().find(|v| v.opaque_ref == b.vdi_ref))
        .map(|v| v.physical_utilisation_bytes.max(1))
        .sum()
}

impl CrossCopyDialog {
    pub fn open(&mut self, src_slot: u64, dst_slot: u64, vm_ref: String, vm_name: String, dst: &ClusterState) {
        self.is_open = true;
        self.src_slot = src_slot;
        self.dst_slot = dst_slot;
        self.vm_ref = vm_ref;
        self.vm_name = vm_name;
        let targets = import_targets(dst);
        self.sr_ref = targets
            .iter()
            .find(|s| s.opaque_ref == dst.pool.default_sr_ref)
            .or_else(|| targets.first())
            .map(|s| s.opaque_ref.clone())
            .unwrap_or_default();
        self.network_ref = None;
        self.new_macs = true;
        self.live_move = false;
        if self.staging_dir.is_empty() {
            self.staging_dir = crate::xenapi::transfer::staging_dir().display().to_string();
        }
    }
}

pub fn render_cross_copy_dialog(
    ctx: &egui::Context,
    dialog: &mut CrossCopyDialog,
    src: Option<&ClusterState>,
    dst: Option<&ClusterState>,
) -> Option<CrossCopyConfirm> {
    if !dialog.is_open {
        return None;
    }
    let (Some(src), Some(dst)) = (src, dst) else {
        dialog.is_open = false;
        return None;
    };
    let mut result = None;
    let mut open = true;
    let vm = src.vms.iter().find(|v| v.opaque_ref == dialog.vm_ref);
    let estimate = estimate_vm_bytes(src, &dialog.vm_ref);

    Window::new("📑 Copy VM to another pool")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(520.0)
        .show(ctx, |ui| {
            ui.label(RichText::new(&dialog.vm_name).bold().size(15.0));
            ui.label(format!("From pool:  {}", src.pool.name_label));
            ui.label(format!("To pool:      {}", dst.pool.name_label));
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                ui.label("Mode:");
                ui.radio_value(&mut dialog.live_move, false, "Copy (export / import)");
                ui.radio_value(&mut dialog.live_move, true, "Move (live migration)");
            });
            if dialog.live_move {
                ui.label(
                    RichText::new(
                        "The VM and its disks MOVE to the destination pool and disappear from the source pool. \
                         A running VM keeps running during the move. No local temporary file is used.",
                    )
                    .color(crate::ui::theme::rgb(200, 60, 30)),
                );
            }
            if let Some(vm) = vm.filter(|_| !dialog.live_move) {
                if vm.power_state != VmPowerState::Halted {
                    ui.label(
                        RichText::new(
                            "The VM is running: a temporary snapshot is exported (crash-consistent copy).\n\
                             The snapshot is deleted at the end. For an application-consistent copy shut the VM down first.",
                        )
                        .color(crate::ui::theme::rgb(190, 120, 0)),
                    );
                }
            }
            ui.label(format!("Estimated data: {}", format_bytes(estimate)));
            ui.add_enabled_ui(!dialog.live_move, |ui| ui.horizontal(|ui| {
                ui.label("Temporary folder:");
                ui.add(egui::TextEdit::singleline(&mut dialog.staging_dir).desired_width(330.0));
            }));
            let staging = std::path::PathBuf::from(dialog.staging_dir.trim());
            let _ = std::fs::create_dir_all(&staging);
            let free = crate::xenapi::transfer::free_space(&staging);
            let need = estimate + estimate / 20;
            let space_ok = dialog.live_move || match free {
                Some(f) => {
                    let col = if f >= need { crate::ui::theme::rgb(30, 150, 60) } else { crate::ui::theme::rgb(200, 40, 40) };
                    ui.label(RichText::new(format!("Free space there: {} (needed ≈ {})", format_bytes(f), format_bytes(need))).color(col));
                    f >= need
                }
                None => {
                    ui.label(RichText::new("Folder not found or not writable.").color(crate::ui::theme::rgb(200, 40, 40)));
                    false
                }
            };
            ui.separator();

            let targets = import_targets(dst);
            ui.horizontal(|ui| {
                ui.label("Destination SR:");
                let current = targets
                    .iter()
                    .find(|s| s.opaque_ref == dialog.sr_ref)
                    .map(|s| sr_label(s))
                    .unwrap_or_else(|| "— select —".into());
                ComboBox::from_id_salt("xcopy_sr").selected_text(current).width(330.0).show_ui(ui, |ui| {
                    for s in &targets {
                        ui.selectable_value(&mut dialog.sr_ref, s.opaque_ref.clone(), sr_label(s));
                    }
                });
            });
            if let Some(sr) = targets.iter().find(|s| s.opaque_ref == dialog.sr_ref) {
                let free = sr.physical_size_bytes.saturating_sub(sr.physical_utilisation_bytes);
                if free < estimate {
                    ui.label(RichText::new("⚠ The destination SR may not have enough free space.").color(crate::ui::theme::rgb(200, 60, 30)));
                }
            }

            ui.horizontal(|ui| {
                ui.label("Network:");
                let current = match &dialog.network_ref {
                    None => "Keep as imported".to_string(),
                    Some(n) => dst.networks.iter().find(|x| &x.opaque_ref == n).map(|x| x.name_label.clone()).unwrap_or_default(),
                };
                ComboBox::from_id_salt("xcopy_net").selected_text(current).width(330.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut dialog.network_ref, None, "Keep as imported");
                    for n in &dst.networks {
                        ui.selectable_value(&mut dialog.network_ref, Some(n.opaque_ref.clone()), &n.name_label);
                    }
                });
            });
            ui.add_enabled(!dialog.live_move, egui::Checkbox::new(&mut dialog.new_macs, "Generate new MAC addresses"))
                .on_hover_text("Recommended: avoids duplicate MACs if source and copy run on the same network.");
            ui.separator();

            let ready = space_ok && src.connected && dst.connected && !src.api_url.is_empty() && !dst.api_url.is_empty() && !dialog.sr_ref.is_empty();
            if !ready {
                ui.label(
                    RichText::new("Both pools must be connected (demo data cannot be copied) and the temporary folder needs enough free space.")
                        .color(crate::ui::theme::rgb(200, 60, 30)),
                );
            }
            ui.horizontal(|ui| {
                let label = if dialog.live_move { "Move VM" } else { "Copy VM" };
                if ui.add_enabled(ready, egui::Button::new(RichText::new(label).bold())).clicked() {
                    result = Some(CrossCopyConfirm {
                        src_slot: dialog.src_slot,
                        dst_slot: dialog.dst_slot,
                        vm_ref: dialog.vm_ref.clone(),
                        vm_name: dialog.vm_name.clone(),
                        sr_ref: dialog.sr_ref.clone(),
                        network_ref: dialog.network_ref.clone(),
                        new_macs: dialog.new_macs,
                        estimated_bytes: estimate,
                        staging_dir: staging.clone(),
                        live_move: dialog.live_move,
                    });
                    dialog.is_open = false;
                }
                if ui.button("Cancel").clicked() {
                    dialog.is_open = false;
                }
            });
        });
    if !open {
        dialog.is_open = false;
    }
    result
}

fn sr_label(s: &crate::model::SrRecord) -> String {
    let free = s.physical_size_bytes.saturating_sub(s.physical_utilisation_bytes);
    format!("{} ({}, {} free)", s.name_label, s.sr_type, format_bytes(free))
}

/// Progress window. Returns indices of transfers the user dismissed.
pub fn render_transfers_window(ctx: &egui::Context, transfers: &[SharedTransfer]) -> Vec<usize> {
    let mut dismissed = Vec::new();
    if transfers.is_empty() {
        return dismissed;
    }
    Window::new("🚚 Cross-pool copies")
        .collapsible(true)
        .resizable(true)
        .default_width(460.0)
        .anchor(egui::Align2::RIGHT_BOTTOM, [-12.0, -36.0])
        .show(ctx, |ui| {
            for (i, t) in transfers.iter().enumerate() {
                let Ok(mut s) = t.lock() else { continue };
                ui.label(RichText::new(format!("{}  ({} -> {})", s.vm_name, s.src_pool, s.dst_pool)).bold());
                let elapsed = s.started.elapsed().as_secs();
                let col = match s.phase {
                    Phase::Done => crate::ui::theme::rgb(30, 150, 60),
                    Phase::Failed => crate::ui::theme::rgb(200, 40, 40),
                    Phase::Cancelled => crate::ui::theme::map(Color32::GRAY),
                    _ => crate::ui::theme::rgb(0, 100, 190),
                };
                ui.label(RichText::new(format!("{}  ·  {}m{:02}s", s.phase.label(), elapsed / 60, elapsed % 60)).color(col));
                if s.phase == Phase::Migrating {
                    crate::ui::theme::progress(ui, ProgressBar::new(s.fraction()).show_percentage().desired_width(420.0));
                } else if matches!(s.phase, Phase::Export | Phase::Import) {
                    crate::ui::theme::progress(
                        ui,
                        ProgressBar::new(s.fraction())
                            .text(format!("{} / {}", format_bytes(s.bytes_done), format_bytes(s.bytes_total)))
                            .desired_width(420.0),
                    );
                } else if !s.phase.is_finished() {
                    crate::ui::theme::progress(ui, ProgressBar::new(0.0).animate(true).desired_width(420.0));
                }
                if !s.message.is_empty() {
                    ui.label(RichText::new(&s.message).small());
                }
                for w in &s.warnings {
                    ui.label(RichText::new(format!("⚠ {}", w)).small().color(crate::ui::theme::rgb(190, 120, 0)));
                }
                ui.horizontal(|ui| {
                    if s.phase.is_finished() {
                        if ui.small_button("Dismiss").clicked() {
                            dismissed.push(i);
                        }
                    } else if !s.cancel_requested && ui.small_button("Cancel").clicked() {
                        s.cancel_requested = true;
                    }
                });
                ui.separator();
            }
        });
    dismissed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_bytes() {
        assert_eq!(format_bytes(512), "512.0 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(10 * 1024 * 1024 * 1024), "10.0 GB");
    }

    #[test]
    fn test_open_picks_default_sr() {
        let dst = ClusterState::mock_cluster();
        let mut d = CrossCopyDialog::default();
        d.open(1, 2, "OpaqueRef:vm_1".into(), "vm".into(), &dst);
        assert!(d.is_open && d.new_macs);
        assert!(!d.sr_ref.is_empty());
        assert!(import_targets(&dst).iter().all(|s| s.sr_type != "iso"));
    }
}
