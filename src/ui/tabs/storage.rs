use crate::ui::theme::Bold as _;
use egui::{Color32, RichText, ScrollArea, Stroke, Ui};
use super::networking::{event_count, is_from, OutcomeSources};
use crate::model::{ClusterState, PbdRecord, SelectedItem, SrRecord, VbdRecord, VdiRecord};

#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)]
pub enum StorageAction {
    None,
    RescanSr { sr_ref: String },
    CreateSr {
        host_ref: String,
        name: String,
        description: String,
        sr_type: String,
        server: String,
        path_or_target: String,
        size_bytes: u64,
        shared: bool,
    },
    IntroduceSr {
        uuid: String,
        name: String,
        description: String,
        sr_type: String,
        server: String,
        path_or_target: String,
        shared: bool,
    },
    EditSr {
        sr_ref: String,
        name: String,
        description: String,
        shared: bool,
    },
    ForgetSr { sr_ref: String },
    DestroySr { sr_ref: String },
    PlugPbd { pbd_ref: String },
    UnplugPbd { pbd_ref: String },
    CreatePbd {
        host_ref: String,
        sr_ref: String,
        device_config: std::collections::HashMap<String, String>,
    },
    DestroyPbd { pbd_ref: String },
    AddVbdAndVdi {
        vm_ref: String,
        sr_ref: String,
        name: String,
        size_gb: u32,
        userdevice: String,
        bootable: bool,
        mode: String,
    },
    AttachExistingVdi {
        vm_ref: String,
        vdi_ref: String,
        userdevice: String,
        bootable: bool,
        mode: String,
    },
    EditVbdAndVdi {
        vbd_ref: String,
        vdi_ref: String,
        name: String,
        new_size_gb: Option<u32>,
        bootable: bool,
        mode: String,
    },
    PlugVbd { vbd_ref: String },
    UnplugVbd { vbd_ref: String },
    DetachVbd { vbd_ref: String },
    InsertCdIso {
        vbd_ref: String,
        vdi_ref: String,
    },
    EjectCdIso { vbd_ref: String },
    CreateVdiOnSr {
        sr_ref: String,
        name: String,
        size_gb: u32,
    },
    ResizeVdi {
        vdi_ref: String,
        new_size_gb: u32,
    },
    DestroyVdi { vdi_ref: String },
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct StorageTabState {
    pub show_add_disk_dialog: bool,
    pub show_attach_existing_vdi_dialog: bool,
    pub show_edit_disk_dialog: bool,
    pub show_insert_iso_dialog: bool,
    pub show_new_sr_dialog: bool,
    pub show_attach_sr_dialog: bool,
    pub show_edit_sr_dialog: bool,
    pub show_create_vdi_dialog: bool,
    pub show_resize_vdi_dialog: bool,

    pub selected_vbd_ref: Option<String>,
    pub selected_sr_ref: Option<String>,
    pub selected_vdi_ref: Option<String>,

    // Add disk form
    pub new_disk_name: String,
    pub new_disk_size_gb: u32,
    pub new_disk_sr_ref: String,
    pub new_disk_userdevice: String,
    pub new_disk_bootable: bool,
    pub new_disk_mode: String,

    // Attach existing VDI form
    pub attach_vdi_ref: String,
    pub attach_userdevice: String,
    pub attach_bootable: bool,
    pub attach_mode: String,

    // Edit disk form
    pub edit_vbd_ref: String,
    pub edit_vdi_ref: String,
    pub edit_disk_name: String,
    pub edit_disk_size_gb: u32,
    pub edit_disk_bootable: bool,
    pub edit_disk_mode: String,

    // Insert ISO form
    pub insert_iso_vbd_ref: String,
    pub insert_iso_vdi_ref: String,

    // New SR form
    pub new_sr_type: String, // "nfs", "lvmoiscsi", "nfs_iso", "cifs_iso", "ext4", "lvm"
    pub new_sr_name: String,
    pub new_sr_desc: String,
    pub new_sr_server: String,
    pub new_sr_path: String,
    pub new_sr_shared: bool,
    pub new_sr_host_ref: String,

    // Introduce existing SR form
    pub intro_sr_type: String,
    pub intro_sr_name: String,
    pub intro_sr_desc: String,
    pub intro_sr_server: String,
    pub intro_sr_path: String,
    pub intro_sr_uuid: String,
    pub intro_sr_shared: bool,

    // Edit SR form
    pub edit_sr_ref: String,
    pub edit_sr_name: String,
    pub edit_sr_desc: String,
    pub edit_sr_shared: bool,

    // Create VDI on SR form
    pub new_vdi_name: String,
    pub new_vdi_size_gb: u32,

    // Resize VDI form
    pub resize_vdi_ref: String,
    pub resize_vdi_name: String,
    pub resize_vdi_size_gb: u32,

    pub status_message: Option<(String, bool)>,
    /// Set while a command on a disk runs: its event sources and how many of their
    /// events there were when it was sent. A newer one carries the real outcome.
    pub pending_disk: Option<(OutcomeSources, usize)>,
    /// Disk to detach, waiting for a confirmation
    pub confirm_detach_vbd: Option<String>,
    /// Disk to delete for good, waiting for a confirmation
    pub confirm_destroy_vdi: Option<String>,
    /// Storage to remove, waiting for a confirmation, and whether to erase it (else only forget it)
    pub confirm_remove_sr: Option<(String, bool)>,
}

impl Default for StorageTabState {
    fn default() -> Self {
        Self {
            show_add_disk_dialog: false,
            show_attach_existing_vdi_dialog: false,
            show_edit_disk_dialog: false,
            show_insert_iso_dialog: false,
            show_new_sr_dialog: false,
            show_attach_sr_dialog: false,
            show_edit_sr_dialog: false,
            show_create_vdi_dialog: false,
            show_resize_vdi_dialog: false,

            selected_vbd_ref: None,
            selected_sr_ref: None,
            selected_vdi_ref: None,

            new_disk_name: "Virtual Disk".into(),
            new_disk_size_gb: 50,
            new_disk_sr_ref: "".into(),
            new_disk_userdevice: "1".into(),
            new_disk_bootable: false,
            new_disk_mode: "RW".into(),

            attach_vdi_ref: "".into(),
            attach_userdevice: "1".into(),
            attach_bootable: false,
            attach_mode: "RW".into(),

            edit_vbd_ref: "".into(),
            edit_vdi_ref: "".into(),
            edit_disk_name: "".into(),
            edit_disk_size_gb: 50,
            edit_disk_bootable: false,
            edit_disk_mode: "RW".into(),

            insert_iso_vbd_ref: "".into(),
            insert_iso_vdi_ref: "".into(),

            new_sr_type: "nfs".into(),
            new_sr_name: "New Storage Repository".into(),
            new_sr_desc: "".into(),
            new_sr_server: "192.168.1.15".into(),
            new_sr_path: "/mnt/storage/vms".into(),
            new_sr_shared: true,
            new_sr_host_ref: "".into(),

            intro_sr_type: "nfs".into(),
            intro_sr_name: "Attached Storage Repository".into(),
            intro_sr_desc: "Existing storage introduced to pool".into(),
            intro_sr_server: "192.168.1.20".into(),
            intro_sr_path: "/volume1/xcp-backups".into(),
            intro_sr_uuid: "b004-0004-0004-0004".into(),
            intro_sr_shared: true,

            edit_sr_ref: "".into(),
            edit_sr_name: "".into(),
            edit_sr_desc: "".into(),
            edit_sr_shared: true,

            new_vdi_name: "Data Volume".into(),
            new_vdi_size_gb: 40,

            resize_vdi_ref: "".into(),
            resize_vdi_name: "".into(),
            resize_vdi_size_gb: 60,

            status_message: None,
            pending_disk: None,
            confirm_detach_vbd: None,
            confirm_destroy_vdi: None,
            confirm_remove_sr: None,
        }
    }
}

/// Whether new virtual disks can be created on this SR. ISO libraries and
/// removable media (`udev`: DVD drives, USB) refuse VDI.create with
/// SR_OPERATION_NOT_SUPPORTED.
pub fn sr_holds_disks(sr: &crate::model::SrRecord) -> bool {
    let t = sr.sr_type.to_ascii_lowercase();
    !(t == "iso" || t == "udev" || t.contains("iso"))
}

/// The SR to propose for a new disk: the pool default SR when it can hold
/// disks, otherwise the first SR that can.
pub fn default_disk_sr(state: &ClusterState) -> Option<String> {
    let def = &state.pool.default_sr_ref;
    state.srs.iter()
        .find(|s| &s.opaque_ref == def && sr_holds_disks(s))
        .or_else(|| state.srs.iter().find(|s| sr_holds_disks(s)))
        .map(|s| s.opaque_ref.clone())
}

pub const DISK_CREATE: OutcomeSources = ["VBD.create", "VBD.create"];
pub const DISK_PLUG: OutcomeSources = ["VBD.plug", "VBD.plug"];
pub const DISK_UNPLUG: OutcomeSources = ["VBD.unplug", "VBD.unplug"];
pub const DISK_DETACH: OutcomeSources = ["VBD.destroy", "Detach disk"];
pub const SR_FORGET: OutcomeSources = ["SR.forget", "SR.forget"];
pub const SR_DESTROY: OutcomeSources = ["SR.destroy", "SR.destroy"];
pub const DISK_DESTROY: OutcomeSources = ["VDI.destroy", "VDI.destroy"];

impl StorageTabState {
    /// A command was sent: `doing` is shown until its outcome arrives.
    pub fn wait_outcome(&mut self, state: &ClusterState, sources: OutcomeSources, doing: &str) {
        self.pending_disk = Some((sources, event_count(state, sources)));
        self.status_message = Some((doing.to_string(), false));
    }
}

/// Asks before a disk is detached.
fn confirm_detach(ctx: &egui::Context, state: &ClusterState, tab_state: &mut StorageTabState, action: &mut StorageAction) {
    let Some(vbd) = tab_state.confirm_detach_vbd.as_ref().and_then(|r| state.vbds.iter().find(|v| &v.opaque_ref == r)) else {
        tab_state.confirm_detach_vbd = None;
        return;
    };
    let vm = state.vms.iter().find(|v| v.opaque_ref == vbd.vm_ref).map(|v| v.name_label.as_str()).unwrap_or("the VM");
    let vdi = state.vdis.iter().find(|v| v.opaque_ref == vbd.vdi_ref);
    let sr = vdi.and_then(|v| state.srs.iter().find(|s| s.opaque_ref == v.sr_ref)).map(|s| s.name_label.as_str());
    let cd = vbd.vbd_type == "CD";
    let mut close = false;
    egui::Window::new("🗑 Detach Disk").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_max_width(440.0);
        let what = if cd { "CD drive" } else { "disk" };
        ui.label(RichText::new(format!("Detach {} {} from '{}'?", what, vbd.userdevice, vm)).bold());
        if let Some(v) = vdi {
            ui.label(format!("{}  ·  {}", v.name_label, sr.unwrap_or("unknown storage")));
        }
        if !cd {
            ui.label("The disk and its data stay on the storage.");
            if vbd.currently_attached {
                ui.label(RichText::new("It is in use: the VM loses this disk at once.").color(crate::ui::theme::rgb(190, 40, 40)));
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Detach").color(crate::ui::theme::rgb(180, 40, 40))).clicked() {
                *action = StorageAction::DetachVbd { vbd_ref: vbd.opaque_ref.clone() };
                close = true;
            }
            close |= ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
    });
    if close {
        tab_state.confirm_detach_vbd = None;
    }
}

/// Asks before a storage is forgotten or erased, and names the VMs with disks on it.
fn confirm_sr(ctx: &egui::Context, state: &ClusterState, tab_state: &mut StorageTabState, action: &mut StorageAction) {
    let Some((sr, destroy)) = tab_state.confirm_remove_sr.as_ref().and_then(|(r, d)| state.srs.iter().find(|s| &s.opaque_ref == r).map(|s| (s, *d))) else {
        tab_state.confirm_remove_sr = None;
        return;
    };
    let act = || {
        let sr_ref = sr.opaque_ref.clone();
        if destroy { StorageAction::DestroySr { sr_ref } } else { StorageAction::ForgetSr { sr_ref } }
    };
    if state.is_proxmox() {
        // not available there: only the usual notice
        *action = act();
        tab_state.confirm_remove_sr = None;
        return;
    }
    let disks: std::collections::HashSet<&str> = state.vdis.iter().filter(|v| v.sr_ref == sr.opaque_ref).map(|v| v.opaque_ref.as_str()).collect();
    let mut users: Vec<&str> = state.vbds.iter().filter(|b| disks.contains(b.vdi_ref.as_str()))
        .filter_map(|b| state.vms.iter().find(|v| v.opaque_ref == b.vm_ref).map(|v| v.name_label.as_str()))
        .collect();
    users.sort_unstable();
    users.dedup();
    let more = users.len().saturating_sub(6);
    users.truncate(6);
    let hosts = state.pbds.iter().filter(|p| p.sr_ref == sr.opaque_ref && p.currently_attached).count();
    let mut close = false;
    egui::Window::new(if destroy { "🗑 Destroy SR" } else { "🚪 Forget SR" }).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_max_width(440.0);
        let red = crate::ui::theme::rgb(190, 40, 40);
        if destroy {
            ui.label(RichText::new(format!("Destroy storage '{}' for good?", sr.name_label)).bold());
            ui.label(RichText::new("All the data on it is lost. This cannot be undone.").color(red));
        } else {
            ui.label(RichText::new(format!("Forget storage '{}'?", sr.name_label)).bold());
            ui.label("Its data is not erased, but the pool no longer sees it: its VMs do not start until it is attached again.");
        }
        ui.label(format!("{} disks on it", disks.len()));
        if !users.is_empty() {
            let rest = if more > 0 { format!(" and {} more", more) } else { String::new() };
            ui.label(RichText::new(format!("Used by: {}{}", users.join(", "), rest)).bold().color(red));
        }
        if hosts > 0 {
            ui.label(format!("Still connected to {} hosts: the pool refuses until you disconnect it from all of them.", hosts));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new(if destroy { "Destroy" } else { "Forget" }).color(crate::ui::theme::rgb(180, 40, 40))).clicked() {
                *action = act();
                close = true;
            }
            close |= ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
    });
    if close {
        tab_state.confirm_remove_sr = None;
    }
}

/// Asks before a disk is deleted for good. Also names the VMs that use it: XAPI deletes
/// the disk of a VM that is shut down.
fn confirm_destroy(ctx: &egui::Context, state: &ClusterState, tab_state: &mut StorageTabState, action: &mut StorageAction) {
    let Some(vdi) = tab_state.confirm_destroy_vdi.as_ref().and_then(|r| state.vdis.iter().find(|v| &v.opaque_ref == r)) else {
        tab_state.confirm_destroy_vdi = None;
        return;
    };
    let sr = state.srs.iter().find(|s| s.opaque_ref == vdi.sr_ref).map(|s| s.name_label.as_str()).unwrap_or("unknown storage");
    let mut users: Vec<&str> = state.vbds.iter().filter(|b| b.vdi_ref == vdi.opaque_ref)
        .map(|b| state.vms.iter().find(|v| v.opaque_ref == b.vm_ref).map(|v| v.name_label.as_str()).unwrap_or("another VM or snapshot"))
        .collect();
    users.sort_unstable();
    users.dedup();
    let mut close = false;
    egui::Window::new("🗑 Delete Disk").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
        ui.set_max_width(440.0);
        let red = crate::ui::theme::rgb(190, 40, 40);
        let name = if vdi.name_label.is_empty() { "(no name)" } else { &vdi.name_label };
        ui.label(RichText::new(format!("Delete disk '{}' for good?", name)).bold());
        ui.label(format!("{}  ·  {:.1} GB", sr, vdi.virtual_size_bytes as f64 / 1e9));
        ui.label(RichText::new("All its data is lost. This cannot be undone.").color(red));
        if !users.is_empty() {
            ui.label(RichText::new(format!("It belongs to: {}", users.join(", "))).bold().color(red));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new("Delete").color(crate::ui::theme::rgb(180, 40, 40))).clicked() {
                *action = StorageAction::DestroyVdi { vdi_ref: vdi.opaque_ref.clone() };
                close = true;
            }
            close |= ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
    });
    if close {
        tab_state.confirm_destroy_vdi = None;
    }
}

pub fn render_storage_tab(
    ui: &mut Ui,
    state: &ClusterState,
    selected: &SelectedItem,
    tab_state: &mut StorageTabState,
) -> StorageAction {
    let mut action = StorageAction::None;

    if let Some((sources, base)) = tab_state.pending_disk {
        let n = event_count(state, sources);
        if n > base {
            if let Some(ev) = state.events.iter().find(|e| is_from(e, sources)) {
                tab_state.status_message = Some((ev.description.clone(), ev.level == "ERROR"));
            }
            tab_state.pending_disk = None;
        } else if n < base {
            // The event log was trimmed: stop waiting rather than guess.
            tab_state.pending_disk = None;
        }
    }

    ScrollArea::both().show(ui, |ui| {
        // Status notification banner
        let mut dismiss_status = false;
        if let Some((msg, is_err)) = &tab_state.status_message {
            let bg_color = if *is_err {
                crate::ui::theme::rgb(255, 235, 235)
            } else {
                crate::ui::theme::rgb(235, 248, 238)
            };
            let text_color = if *is_err {
                crate::ui::theme::rgb(180, 20, 20)
            } else {
                crate::ui::theme::rgb(20, 140, 50)
            };

            egui::Frame::none()
                .fill(bg_color)
                .stroke(Stroke::new(1.0_f32, text_color))
                .rounding(crate::ui::theme::radius(4.0))
                .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(if *is_err { "⚠ " } else { "✔ " }).color(text_color).bold());
                        ui.label(RichText::new(msg).color(text_color).size(12.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("✖").clicked() {
                                dismiss_status = true;
                            }
                        });
                    });
                });
            ui.add_space(8.0);
        }
        if dismiss_status {
            tab_state.status_message = None;
        }

        match selected {
            SelectedItem::Vm(vm_ref) => {
                if let Some(vm) = state.vms.iter().find(|v| v.opaque_ref == *vm_ref) {
                    let act = render_vm_storage(ui, state, vm, tab_state);
                    if act != StorageAction::None {
                        action = act;
                    }
                } else {
                    ui.label("Selected VM not found.");
                }
            }
            SelectedItem::Host(host_ref) => {
                if let Some(host) = state.hosts.iter().find(|h| h.opaque_ref == *host_ref) {
                    let act = render_host_or_pool_storage(ui, state, Some(host), tab_state);
                    if act != StorageAction::None {
                        action = act;
                    }
                } else {
                    ui.label("Selected host not found.");
                }
            }
            SelectedItem::Pool(_) => {
                let act = render_host_or_pool_storage(ui, state, None, tab_state);
                if act != StorageAction::None {
                    action = act;
                }
            }
            SelectedItem::Sr(sr_ref) => {
                if let Some(sr) = state.srs.iter().find(|s| s.opaque_ref == *sr_ref) {
                    let act = render_sr_direct_storage(ui, state, sr, tab_state);
                    if act != StorageAction::None {
                        action = act;
                    }
                } else {
                    ui.label("Selected Storage Repository not found.");
                }
            }
            _ => {
                ui.label(
                    RichText::new("Select a VM, Host, Pool, or Storage Repository in the left tree to inspect and manage storage.")
                        .color(crate::ui::theme::map(Color32::GRAY))
                        .italics(),
                );
            }
        }
    });

    confirm_detach(ui.ctx(), state, tab_state, &mut action);
    confirm_destroy(ui.ctx(), state, tab_state, &mut action);
    confirm_sr(ui.ctx(), state, tab_state, &mut action);
    action
}

// -------------------------------------------------------------------------------------------------
// 1. VM Storage View: Disks and CD-ROM drives attached to Virtual Machine
// -------------------------------------------------------------------------------------------------
fn render_vm_storage(
    ui: &mut Ui,
    state: &ClusterState,
    vm: &crate::model::VmRecord,
    tab_state: &mut StorageTabState,
) -> StorageAction {
    let mut action = StorageAction::None;

    let vm_vbds: Vec<&VbdRecord> = state.vbds.iter().filter(|v| v.vm_ref == vm.opaque_ref).collect();

    // Summary header
    egui::Frame::none()
        .fill(crate::ui::theme::rgb(240, 244, 250))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 225, 238)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::same(10.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Virtual Machine Attached Storage:").bold().size(13.5).color(crate::ui::theme::rgb(20, 35, 60)));
                ui.label(RichText::new(&vm.name_label).bold().color(crate::ui::theme::rgb(0, 102, 204)).size(13.5));
                ui.separator();
                ui.label(format!("Attached Disks & Optical Drives: {}", vm_vbds.len()));

                let total_size_bytes: u64 = vm_vbds.iter().map(|vbd| {
                    state.vdis.iter().find(|vdi| vdi.opaque_ref == vbd.vdi_ref).map(|v| v.virtual_size_bytes).unwrap_or(0)
                }).sum();
                ui.separator();
                ui.label(RichText::new(format!("Total Virtual Disk Space: {:.2} GB", total_size_bytes as f64 / (1024.0 * 1024.0 * 1024.0))).bold().color(crate::ui::theme::rgb(30, 40, 60)));
            });
        });

    ui.add_space(8.0);

    // Toolbar for VM Disks
    egui::Frame::none()
        .fill(crate::ui::theme::rgb(248, 250, 253))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(220, 226, 235)))
        .rounding(crate::ui::theme::radius(3.0))
        .inner_margin(egui::Margin::symmetric(8.0, 6.0))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                // Button: Add Virtual Disk
                let btn_add = egui::Button::new(
                    RichText::new("➕ Add Virtual Disk...").size(11.5).color(crate::ui::theme::rgb(20, 30, 45)),
                )
                .fill(crate::ui::theme::rgb(238, 241, 246))
                .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                .rounding(crate::ui::theme::radius(3.0));

                if ui.add(btn_add).clicked() {
                    tab_state.show_add_disk_dialog = true;
                    tab_state.show_attach_existing_vdi_dialog = false;
                    tab_state.show_edit_disk_dialog = false;
                    tab_state.show_insert_iso_dialog = false;
                    let still_valid = state.srs.iter().any(|s| s.opaque_ref == tab_state.new_disk_sr_ref && sr_holds_disks(s));
                    if !still_valid {
                        tab_state.new_disk_sr_ref = default_disk_sr(state).unwrap_or_default();
                    }
                    tab_state.new_disk_name = format!("{}-Disk-{}", vm.name_label, vm_vbds.len());
                    tab_state.new_disk_userdevice = next_userdevice(&vm_vbds);
                }

                // Button: Attach Existing VDI
                let btn_attach = egui::Button::new(
                    RichText::new("🔗 Attach Existing VDI...").size(11.5).color(crate::ui::theme::rgb(20, 30, 45)),
                )
                .fill(crate::ui::theme::rgb(238, 241, 246))
                .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                .rounding(crate::ui::theme::radius(3.0));

                if ui.add(btn_attach).clicked() {
                    tab_state.show_attach_existing_vdi_dialog = true;
                    tab_state.show_add_disk_dialog = false;
                    tab_state.show_edit_disk_dialog = false;
                    tab_state.show_insert_iso_dialog = false;
                    tab_state.attach_userdevice = next_userdevice(&vm_vbds);
                    if let Some(vdi) = state.vdis.first() {
                        tab_state.attach_vdi_ref = vdi.opaque_ref.clone();
                    }
                }

                // Button: Edit Selected Disk
                let selected_vbd = vm_vbds.iter().find(|v| Some(&v.opaque_ref) == tab_state.selected_vbd_ref.as_ref());
                let can_edit = selected_vbd.is_some();
                let btn_edit = egui::Button::new(
                    RichText::new("✏ Edit Disk...").size(11.5).color(if can_edit { crate::ui::theme::rgb(0, 90, 180) } else { crate::ui::theme::map(Color32::GRAY) }),
                )
                .fill(crate::ui::theme::rgb(238, 241, 246))
                .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                .rounding(crate::ui::theme::radius(3.0));

                if ui.add_enabled(can_edit, btn_edit).clicked() {
                    if let Some(vbd) = selected_vbd {
                        open_edit_vbd_dialog(tab_state, state, vbd);
                    }
                }

                // Button: Plug / Activate
                let can_plug = selected_vbd.map(|v| !v.currently_attached).unwrap_or(false);
                let btn_plug = egui::Button::new(RichText::new("🔌 Activate (Plug)").size(11.5))
                    .fill(crate::ui::theme::rgb(238, 241, 246))
                    .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                    .rounding(crate::ui::theme::radius(3.0));

                if ui.add_enabled(can_plug, btn_plug).clicked() {
                    if let Some(vbd) = selected_vbd {
                        action = StorageAction::PlugVbd { vbd_ref: vbd.opaque_ref.clone() };
                    }
                }

                // Button: Unplug / Deactivate
                let can_unplug = selected_vbd.map(|v| v.currently_attached).unwrap_or(false);
                let btn_unplug = egui::Button::new(RichText::new("⏏ Deactivate (Unplug)").size(11.5))
                    .fill(crate::ui::theme::rgb(238, 241, 246))
                    .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                    .rounding(crate::ui::theme::radius(3.0));

                if ui.add_enabled(can_unplug, btn_unplug).clicked() {
                    if let Some(vbd) = selected_vbd {
                        action = StorageAction::UnplugVbd { vbd_ref: vbd.opaque_ref.clone() };
                    }
                }

                // Button: Detach / Remove
                let btn_remove = egui::Button::new(
                    RichText::new("🗑 Detach Disk").size(11.5).color(if can_edit { crate::ui::theme::rgb(180, 20, 20) } else { crate::ui::theme::map(Color32::GRAY) }),
                )
                .fill(crate::ui::theme::rgb(238, 241, 246))
                .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                .rounding(crate::ui::theme::radius(3.0));

                if ui.add_enabled(can_edit, btn_remove).clicked() {
                    if let Some(vbd) = selected_vbd {
                        tab_state.confirm_detach_vbd = Some(vbd.opaque_ref.clone());
                    }
                }
            });
        });

    ui.add_space(8.0);

    // Modal Dialog: Add New Virtual Disk
    if tab_state.show_add_disk_dialog {
        egui::Frame::none()
            .fill(crate::ui::theme::rgb(245, 248, 252))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 205, 235)))
            .rounding(crate::ui::theme::radius(5.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.heading(RichText::new("Add Virtual Disk to Virtual Machine").size(14.0).color(crate::ui::theme::rgb(20, 35, 60)));
                ui.label(RichText::new(format!("Create and attach a new virtual disk image (VDI) to VM '{}'", vm.name_label)).size(11.5).color(crate::ui::theme::rgb(85, 95, 110)));
                ui.add_space(10.0);

                egui::Grid::new("add_disk_form_grid")
                    .num_columns(2)
                    .spacing([20.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Disk Name:").bold());
                        ui.add(egui::TextEdit::singleline(&mut tab_state.new_disk_name).desired_width(220.0));
                        ui.end_row();

                        ui.label(RichText::new("Storage Repository:").bold());
                        egui::ComboBox::from_id_salt("add_disk_sr_select")
                            .selected_text(
                                state.srs.iter()
                                    .find(|s| s.opaque_ref == tab_state.new_disk_sr_ref)
                                    .map(|s| format!("{} ({})", s.name_label, s.sr_type))
                                    .unwrap_or_else(|| "Select Storage Repository...".into())
                            )
                            .show_ui(ui, |ui| {
                                for sr in state.srs.iter().filter(|s| sr_holds_disks(s)) {
                                    let label = format!("{} (Type: {}, Free: {:.1} GB)", sr.name_label, sr.sr_type, (sr.physical_size_bytes.saturating_sub(sr.physical_utilisation_bytes)) as f64 / 1e9);
                                    ui.selectable_value(&mut tab_state.new_disk_sr_ref, sr.opaque_ref.clone(), label);
                                }
                            });
                        ui.end_row();

                        ui.label(RichText::new("Disk Size (GB):").bold());
                        ui.add(egui::Slider::new(&mut tab_state.new_disk_size_gb, 5..=2000).suffix(" GB"));
                        ui.end_row();

                        ui.label(RichText::new("Device Position:").bold());
                        egui::ComboBox::from_id_salt("add_disk_userdevice_select")
                            .selected_text(format!("Position {} (xvd{})", tab_state.new_disk_userdevice, (b'a' + tab_state.new_disk_userdevice.parse::<u8>().unwrap_or(0)) as char))
                            .show_ui(ui, |ui| {
                                for i in 0..8 {
                                    let dev_str = i.to_string();
                                    let label = format!("Position {} (xvd{})", i, (b'a' + i) as char);
                                    ui.selectable_value(&mut tab_state.new_disk_userdevice, dev_str, label);
                                }
                            });
                        ui.end_row();

                        ui.label(RichText::new("Read/Write Mode:").bold());
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut tab_state.new_disk_mode, "RW".into(), "Read / Write (Standard)");
                            ui.radio_value(&mut tab_state.new_disk_mode, "RO".into(), "Read Only");
                        });
                        ui.end_row();

                        ui.label(RichText::new("Bootable Flag:").bold());
                        crate::ui::theme::checkbox(ui, &mut tab_state.new_disk_bootable, "Mark as primary bootable disk");
                        ui.end_row();
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let btn_create = egui::Button::new(RichText::new("Create and Attach Disk").bold().color(crate::ui::theme::on_primary()))
                        .fill(crate::ui::theme::primary(0, 110, 210))
                        .rounding(crate::ui::theme::radius(3.0));

                    let sr_ok = state.srs.iter().any(|s| s.opaque_ref == tab_state.new_disk_sr_ref && sr_holds_disks(s));
                    if ui.add_enabled(sr_ok, btn_create).on_disabled_hover_text("Choose a storage repository that can hold virtual disks").clicked() {
                        action = StorageAction::AddVbdAndVdi {
                            vm_ref: vm.opaque_ref.clone(),
                            sr_ref: tab_state.new_disk_sr_ref.clone(),
                            name: tab_state.new_disk_name.trim().to_string(),
                            size_gb: tab_state.new_disk_size_gb,
                            userdevice: tab_state.new_disk_userdevice.clone(),
                            bootable: tab_state.new_disk_bootable,
                            mode: tab_state.new_disk_mode.clone(),
                        };
                        tab_state.show_add_disk_dialog = false;
                    }

                    if ui.button("Cancel").clicked() {
                        tab_state.show_add_disk_dialog = false;
                    }
                });
            });
        ui.add_space(10.0);
    }

    // Modal Dialog: Attach Existing VDI
    if tab_state.show_attach_existing_vdi_dialog {
        egui::Frame::none()
            .fill(crate::ui::theme::rgb(245, 248, 252))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 205, 235)))
            .rounding(crate::ui::theme::radius(5.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.heading(RichText::new("Attach Existing Virtual Disk (VDI)").size(14.0).color(crate::ui::theme::rgb(20, 35, 60)));
                ui.label(RichText::new("Select an existing VDI image from storage repositories and attach it to this VM").size(11.5).color(crate::ui::theme::rgb(85, 95, 110)));
                ui.add_space(10.0);

                egui::Grid::new("attach_vdi_form_grid")
                    .num_columns(2)
                    .spacing([20.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Select VDI Image:").bold());
                        egui::ComboBox::from_id_salt("attach_vdi_select")
                            .selected_text(
                                state.vdis.iter()
                                    .find(|v| v.opaque_ref == tab_state.attach_vdi_ref)
                                    .map(|v| format!("{} ({:.1} GB)", v.name_label, v.virtual_size_bytes as f64 / 1e9))
                                    .unwrap_or_else(|| "Select VDI...".into())
                            )
                            .show_ui(ui, |ui| {
                                for vdi in &state.vdis {
                                    let sr_name = state.srs.iter().find(|s| s.opaque_ref == vdi.sr_ref).map(|s| s.name_label.as_str()).unwrap_or("SR");
                                    let label = format!("{} ({:.1} GB, SR: {})", vdi.name_label, vdi.virtual_size_bytes as f64 / 1e9, sr_name);
                                    ui.selectable_value(&mut tab_state.attach_vdi_ref, vdi.opaque_ref.clone(), label);
                                }
                            });
                        ui.end_row();

                        ui.label(RichText::new("Device Position:").bold());
                        egui::ComboBox::from_id_salt("attach_userdevice_select")
                            .selected_text(format!("Position {} (xvd{})", tab_state.attach_userdevice, (b'a' + tab_state.attach_userdevice.parse::<u8>().unwrap_or(0)) as char))
                            .show_ui(ui, |ui| {
                                for i in 0..8 {
                                    let dev_str = i.to_string();
                                    let label = format!("Position {} (xvd{})", i, (b'a' + i) as char);
                                    ui.selectable_value(&mut tab_state.attach_userdevice, dev_str, label);
                                }
                            });
                        ui.end_row();

                        ui.label(RichText::new("Access Mode:").bold());
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut tab_state.attach_mode, "RW".into(), "Read / Write");
                            ui.radio_value(&mut tab_state.attach_mode, "RO".into(), "Read Only");
                        });
                        ui.end_row();

                        ui.label(RichText::new("Bootable Flag:").bold());
                        crate::ui::theme::checkbox(ui, &mut tab_state.attach_bootable, "Bootable");
                        ui.end_row();
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let btn_attach = egui::Button::new(RichText::new("Attach VDI to VM").bold().color(crate::ui::theme::on_primary()))
                        .fill(crate::ui::theme::primary(0, 110, 210))
                        .rounding(crate::ui::theme::radius(3.0));

                    if ui.add(btn_attach).clicked() {
                        action = StorageAction::AttachExistingVdi {
                            vm_ref: vm.opaque_ref.clone(),
                            vdi_ref: tab_state.attach_vdi_ref.clone(),
                            userdevice: tab_state.attach_userdevice.clone(),
                            bootable: tab_state.attach_bootable,
                            mode: tab_state.attach_mode.clone(),
                        };
                        tab_state.show_attach_existing_vdi_dialog = false;
                    }

                    if ui.button("Cancel").clicked() {
                        tab_state.show_attach_existing_vdi_dialog = false;
                    }
                });
            });
        ui.add_space(10.0);
    }

    // Modal Dialog: Edit Virtual Disk Properties & Resize
    if tab_state.show_edit_disk_dialog {
        egui::Frame::none()
            .fill(crate::ui::theme::rgb(245, 248, 252))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 205, 235)))
            .rounding(crate::ui::theme::radius(5.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.heading(RichText::new("Edit Virtual Disk Properties").size(14.0).color(crate::ui::theme::rgb(20, 35, 60)));
                ui.label(RichText::new("Rename disk, expand storage capacity (VDI resize), and modify boot/access flags").size(11.5).color(crate::ui::theme::rgb(85, 95, 110)));
                ui.add_space(10.0);

                egui::Grid::new("edit_disk_form_grid")
                    .num_columns(2)
                    .spacing([20.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Disk Name:").bold());
                        ui.add(egui::TextEdit::singleline(&mut tab_state.edit_disk_name).desired_width(220.0));
                        ui.end_row();

                        ui.label(RichText::new("Disk Size (GB):").bold());
                        ui.add(egui::Slider::new(&mut tab_state.edit_disk_size_gb, 5..=4000).suffix(" GB"));
                        ui.end_row();

                        ui.label(RichText::new("Read/Write Mode:").bold());
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut tab_state.edit_disk_mode, "RW".into(), "Read / Write");
                            ui.radio_value(&mut tab_state.edit_disk_mode, "RO".into(), "Read Only");
                        });
                        ui.end_row();

                        ui.label(RichText::new("Bootable Flag:").bold());
                        crate::ui::theme::checkbox(ui, &mut tab_state.edit_disk_bootable, "Mark as primary bootable disk");
                        ui.end_row();
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let btn_save = egui::Button::new(RichText::new("Save Changes & Resize").bold().color(crate::ui::theme::on_primary()))
                        .fill(crate::ui::theme::primary(0, 110, 210))
                        .rounding(crate::ui::theme::radius(3.0));

                    if ui.add(btn_save).clicked() {
                        action = StorageAction::EditVbdAndVdi {
                            vbd_ref: tab_state.edit_vbd_ref.clone(),
                            vdi_ref: tab_state.edit_vdi_ref.clone(),
                            name: tab_state.edit_disk_name.trim().to_string(),
                            new_size_gb: Some(tab_state.edit_disk_size_gb),
                            bootable: tab_state.edit_disk_bootable,
                            mode: tab_state.edit_disk_mode.clone(),
                        };
                        tab_state.show_edit_disk_dialog = false;
                    }

                    if ui.button("Cancel").clicked() {
                        tab_state.show_edit_disk_dialog = false;
                    }
                });
            });
        ui.add_space(10.0);
    }

    // Modal Dialog: Insert ISO Image into CD-ROM Drive
    if tab_state.show_insert_iso_dialog {
        egui::Frame::none()
            .fill(crate::ui::theme::rgb(245, 248, 252))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 205, 235)))
            .rounding(crate::ui::theme::radius(5.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.heading(RichText::new("Insert ISO Media into Virtual CD/DVD Drive").size(14.0).color(crate::ui::theme::rgb(20, 35, 60)));
                ui.label(RichText::new("Select an ISO installation image from available ISO Storage Repositories").size(11.5).color(crate::ui::theme::rgb(85, 95, 110)));
                ui.add_space(10.0);

                let iso_vdis: Vec<&VdiRecord> = state.vdis.iter().filter(|v| {
                    state.srs.iter().find(|s| s.opaque_ref == v.sr_ref).map(|s| s.sr_type.contains("iso")).unwrap_or(false)
                        || v.name_label.ends_with(".iso")
                        || v.vdi_type == "system"
                }).collect();

                ui.label(RichText::new("Available ISO Images:").bold());
                egui::ComboBox::from_id_salt("insert_iso_select")
                    .selected_text(
                        state.vdis.iter()
                            .find(|v| v.opaque_ref == tab_state.insert_iso_vdi_ref)
                            .map(|v| v.name_label.clone())
                            .unwrap_or_else(|| "Select ISO Image...".into())
                    )
                    .show_ui(ui, |ui| {
                        for iso in iso_vdis {
                            let label = format!("💿 {} ({:.1} MB)", iso.name_label, iso.virtual_size_bytes as f64 / 1e6);
                            ui.selectable_value(&mut tab_state.insert_iso_vdi_ref, iso.opaque_ref.clone(), label);
                        }
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let btn_insert = egui::Button::new(RichText::new("Insert ISO Media").bold().color(crate::ui::theme::on_primary()))
                        .fill(crate::ui::theme::primary(0, 110, 210))
                        .rounding(crate::ui::theme::radius(3.0));

                    if ui.add(btn_insert).clicked() {
                        action = StorageAction::InsertCdIso {
                            vbd_ref: tab_state.insert_iso_vbd_ref.clone(),
                            vdi_ref: tab_state.insert_iso_vdi_ref.clone(),
                        };
                        tab_state.show_insert_iso_dialog = false;
                    }

                    if ui.button("Cancel").clicked() {
                        tab_state.show_insert_iso_dialog = false;
                    }
                });
            });
        ui.add_space(10.0);
    }

    // Table of VM Virtual Block Devices (Disks and CD drives)
    egui::Frame::none()
        .fill(crate::ui::theme::map(Color32::WHITE))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::same(8.0))
        .show(ui, |ui| {
            egui::Grid::new("vm_vbds_table")
                .striped(true)
                .min_col_width(70.0)
                .spacing([crate::ui::theme::column_gap(), 7.0])
                .show(ui, |ui| {
                    // Header row
                    ui.label(RichText::new("Device").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Type").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Disk / Media Name").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Size (Virtual)").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Storage Repository").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Mode").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Bootable").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Status").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Actions").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.end_row();

                    if vm_vbds.is_empty() {
                        ui.label(RichText::new("No virtual disks or CD drives attached to this VM.").italics().color(crate::ui::theme::map(Color32::GRAY)));
                        ui.end_row();
                    }

                    for vbd in &vm_vbds {
                        let is_selected = Some(&vbd.opaque_ref) == tab_state.selected_vbd_ref.as_ref();
                        let vdi_opt = state.vdis.iter().find(|v| v.opaque_ref == vbd.vdi_ref);
                        let sr_name = vdi_opt.and_then(|vdi| state.srs.iter().find(|s| s.opaque_ref == vdi.sr_ref))
                            .map(|s| s.name_label.as_str())
                            .unwrap_or(if vbd.vbd_type == "CD" && vbd.empty { "[Empty Drive]" } else { "Unknown SR" });

                        // Device
                        let dev_label = format!("{} ({})", vbd.userdevice, vbd.device);
                        if ui.selectable_label(is_selected, &dev_label).clicked() {
                            tab_state.selected_vbd_ref = Some(vbd.opaque_ref.clone());
                        }

                        // Type
                        if vbd.vbd_type == "CD" {
                            ui.label("💿 CD/DVD");
                        } else {
                            ui.label("🖴 Disk");
                        }

                        // Disk/Media Name
                        let disk_name = if let Some(vdi) = vdi_opt {
                            vdi.name_label.as_str()
                        } else if vbd.empty {
                            "<Empty CD-ROM Drive>"
                        } else {
                            "Unknown Disk"
                        };
                        ui.label(RichText::new(disk_name).bold());

                        // Size
                        if let Some(vdi) = vdi_opt {
                            if vdi.virtual_size_bytes >= 1024 * 1024 * 1024 {
                                ui.label(format!("{:.1} GB", vdi.virtual_size_bytes as f64 / 1e9));
                            } else {
                                ui.label(format!("{:.0} MB", vdi.virtual_size_bytes as f64 / 1e6));
                            }
                        } else {
                            ui.label("-");
                        }

                        // Storage Repository
                        ui.label(sr_name);

                        // Mode
                        ui.label(&vbd.mode);

                        // Bootable
                        if vbd.bootable {
                            ui.label(RichText::new("★ Bootable").color(crate::ui::theme::rgb(0, 102, 204)).bold());
                        } else {
                            ui.label(RichText::new("No").color(crate::ui::theme::map(Color32::GRAY)));
                        }

                        // Status
                        if vbd.currently_attached {
                            if vbd.vbd_type == "CD" && !vbd.empty {
                                ui.label(RichText::new("⏺ ISO Loaded").color(crate::ui::theme::rgb(0, 140, 210)).bold());
                            } else {
                                ui.label(RichText::new("⏺ Connected").color(crate::ui::theme::rgb(20, 160, 60)).bold());
                            }
                        } else {
                            ui.label(RichText::new("○ Detached").color(crate::ui::theme::map(Color32::GRAY)));
                        }

                        // Inline Row Actions
                        ui.horizontal(|ui| {
                            if vbd.vbd_type != "CD"
                                && ui.small_button("✏ Edit").clicked() {
                                    tab_state.selected_vbd_ref = Some(vbd.opaque_ref.clone());
                                    open_edit_vbd_dialog(tab_state, state, vbd);
                                }

                            if vbd.vbd_type == "CD" {
                                if vbd.empty {
                                    if ui.small_button("💿 Insert").clicked() {
                                        tab_state.insert_iso_vbd_ref = vbd.opaque_ref.clone();
                                        tab_state.show_insert_iso_dialog = true;
                                    }
                                } else if ui.small_button("⏏ Eject").clicked() {
                                    action = StorageAction::EjectCdIso { vbd_ref: vbd.opaque_ref.clone() };
                                }
                            } else {
                                if vbd.currently_attached {
                                    if ui.small_button("Unplug").clicked() {
                                        action = StorageAction::UnplugVbd { vbd_ref: vbd.opaque_ref.clone() };
                                    }
                                } else if ui.small_button("Plug").clicked() {
                                    action = StorageAction::PlugVbd { vbd_ref: vbd.opaque_ref.clone() };
                                }
                            }

                            if ui.small_button("🗑").clicked() {
                                tab_state.confirm_detach_vbd = Some(vbd.opaque_ref.clone());
                            }
                        });

                        ui.end_row();
                    }
                });
        });

    action
}

fn open_edit_vbd_dialog(tab_state: &mut StorageTabState, state: &ClusterState, vbd: &VbdRecord) {
    tab_state.edit_vbd_ref = vbd.opaque_ref.clone();
    tab_state.edit_vdi_ref = vbd.vdi_ref.clone();
    tab_state.edit_disk_bootable = vbd.bootable;
    tab_state.edit_disk_mode = vbd.mode.clone();
    if let Some(vdi) = state.vdis.iter().find(|v| v.opaque_ref == vbd.vdi_ref) {
        tab_state.edit_disk_name = vdi.name_label.clone();
        tab_state.edit_disk_size_gb = (vdi.virtual_size_bytes / (1024 * 1024 * 1024)) as u32;
    }
    tab_state.show_edit_disk_dialog = true;
    tab_state.show_add_disk_dialog = false;
    tab_state.show_attach_existing_vdi_dialog = false;
    tab_state.show_insert_iso_dialog = false;
}

fn next_userdevice(vbds: &[&VbdRecord]) -> String {
    let mut used = std::collections::HashSet::new();
    for v in vbds {
        if let Ok(num) = v.userdevice.parse::<u32>() {
            used.insert(num);
        }
    }
    for candidate in 0..16 {
        if !used.contains(&candidate) && candidate != 3 { // skip 3 which is conventional CD-ROM slot
            return candidate.to_string();
        }
    }
    "4".to_string()
}

// -------------------------------------------------------------------------------------------------
// 2. Host / Pool Storage View: Storage Repositories attached or attachable to nodes or pool
// -------------------------------------------------------------------------------------------------
fn render_host_or_pool_storage(
    ui: &mut Ui,
    state: &ClusterState,
    host_opt: Option<&crate::model::HostRecord>,
    tab_state: &mut StorageTabState,
) -> StorageAction {
    let mut action = StorageAction::None;

    let is_host = host_opt.is_some();
    let host_ref = host_opt.map(|h| h.opaque_ref.as_str()).unwrap_or("");

    // Capacity calculations
    let total_capacity: u64 = state.srs.iter().map(|s| s.physical_size_bytes).sum();
    let total_used: u64 = state.srs.iter().map(|s| s.physical_utilisation_bytes).sum();
    let total_free = total_capacity.saturating_sub(total_used);
    let pct = if total_capacity > 0 { (total_used as f64 / total_capacity as f64) * 100.0 } else { 0.0 };

    // Overview frame
    egui::Frame::none()
        .fill(crate::ui::theme::rgb(240, 244, 250))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 225, 238)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::same(10.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(h) = host_opt {
                    ui.label(RichText::new("Host Node Storage Architecture:").bold().size(13.5).color(crate::ui::theme::rgb(20, 35, 60)));
                    ui.label(RichText::new(&h.name_label).bold().color(crate::ui::theme::rgb(0, 102, 204)).size(13.5));
                } else {
                    ui.label(RichText::new("Pool Storage Repositories:").bold().size(13.5).color(crate::ui::theme::rgb(20, 35, 60)));
                    ui.label(RichText::new(&state.pool.name_label).bold().color(crate::ui::theme::rgb(0, 102, 204)).size(13.5));
                }
                ui.separator();
                ui.label(format!("Repositories: {}", state.srs.len()));
                ui.separator();
                ui.label(format!("Capacity: {:.2} TB", total_capacity as f64 / 1e12));
                ui.separator();
                ui.label(format!("Used: {:.2} TB ({:.1}%)", total_used as f64 / 1e12, pct));
                ui.separator();
                ui.label(format!("Free: {:.2} TB", total_free as f64 / 1e12));
            });
        });

    ui.add_space(8.0);

    // Toolbar for SR Operations
    egui::Frame::none()
        .fill(crate::ui::theme::rgb(248, 250, 253))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(220, 226, 235)))
        .rounding(crate::ui::theme::radius(3.0))
        .inner_margin(egui::Margin::symmetric(8.0, 6.0))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                // Button: New Storage Repository
                let btn_new_sr = egui::Button::new(
                    RichText::new("➕ New Storage Repository (SR)...").size(11.5).color(crate::ui::theme::rgb(20, 30, 45)),
                )
                .fill(crate::ui::theme::rgb(238, 241, 246))
                .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                .rounding(crate::ui::theme::radius(3.0));

                if ui.add(btn_new_sr).clicked() {
                    tab_state.show_new_sr_dialog = true;
                    tab_state.show_attach_sr_dialog = false;
                    tab_state.show_edit_sr_dialog = false;
                    tab_state.new_sr_host_ref = if is_host { host_ref.to_string() } else { state.hosts.first().map(|h| h.opaque_ref.clone()).unwrap_or_default() };
                }

                // Button: Attach Existing Storage (Introduce SR)
                let btn_attach_sr = egui::Button::new(
                    RichText::new("🔗 Attach Existing Storage (Introduce)...").size(11.5).color(crate::ui::theme::rgb(20, 30, 45)),
                )
                .fill(crate::ui::theme::rgb(238, 241, 246))
                .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                .rounding(crate::ui::theme::radius(3.0));

                if ui.add(btn_attach_sr).clicked() {
                    tab_state.show_attach_sr_dialog = true;
                    tab_state.show_new_sr_dialog = false;
                    tab_state.show_edit_sr_dialog = false;
                }

                // Check selected SR
                let selected_sr = state.srs.iter().find(|s| Some(&s.opaque_ref) == tab_state.selected_sr_ref.as_ref());
                let has_selected_sr = selected_sr.is_some();

                // Find PBD connection status for selected SR
                let selected_pbd = if let Some(sr) = selected_sr {
                    if is_host {
                        state.pbds.iter().find(|p| p.sr_ref == sr.opaque_ref && p.host_ref == host_ref)
                    } else {
                        state.pbds.iter().find(|p| p.sr_ref == sr.opaque_ref)
                    }
                } else {
                    None
                };

                let is_attached = selected_pbd.map(|p| p.currently_attached).unwrap_or(false);

                // Button: Connect / Plug PBD
                let can_plug = selected_pbd.map(|p| !p.currently_attached).unwrap_or(false);
                let btn_plug = egui::Button::new(
                    RichText::new("🔌 Connect Storage").size(11.5).color(if can_plug { crate::ui::theme::rgb(0, 130, 40) } else { crate::ui::theme::map(Color32::GRAY) }),
                )
                .fill(crate::ui::theme::rgb(238, 241, 246))
                .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                .rounding(crate::ui::theme::radius(3.0));

                if ui.add_enabled(can_plug, btn_plug).clicked() {
                    if let Some(pbd) = selected_pbd {
                        action = StorageAction::PlugPbd { pbd_ref: pbd.opaque_ref.clone() };
                    }
                }

                // Button: Disconnect / Unplug PBD
                let can_unplug = is_attached;
                let btn_unplug = egui::Button::new(
                    RichText::new("⏏ Disconnect Storage").size(11.5).color(if can_unplug { crate::ui::theme::rgb(180, 80, 0) } else { crate::ui::theme::map(Color32::GRAY) }),
                )
                .fill(crate::ui::theme::rgb(238, 241, 246))
                .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                .rounding(crate::ui::theme::radius(3.0));

                if ui.add_enabled(can_unplug, btn_unplug).clicked() {
                    if let Some(pbd) = selected_pbd {
                        action = StorageAction::UnplugPbd { pbd_ref: pbd.opaque_ref.clone() };
                    }
                }

                // Button: Rescan SR
                let btn_rescan = egui::Button::new(
                    RichText::new("🔄 Rescan SR").size(11.5).color(if has_selected_sr { crate::ui::theme::rgb(0, 90, 180) } else { crate::ui::theme::map(Color32::GRAY) }),
                )
                .fill(crate::ui::theme::rgb(238, 241, 246))
                .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                .rounding(crate::ui::theme::radius(3.0));

                if ui.add_enabled(has_selected_sr, btn_rescan).clicked() {
                    if let Some(sr) = selected_sr {
                        action = StorageAction::RescanSr { sr_ref: sr.opaque_ref.clone() };
                    }
                }

                // Button: Edit SR Properties
                let btn_edit_sr = egui::Button::new(
                    RichText::new("✏ Edit SR...").size(11.5).color(if has_selected_sr { crate::ui::theme::rgb(0, 90, 180) } else { crate::ui::theme::map(Color32::GRAY) }),
                )
                .fill(crate::ui::theme::rgb(238, 241, 246))
                .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                .rounding(crate::ui::theme::radius(3.0));

                if ui.add_enabled(has_selected_sr, btn_edit_sr).clicked() {
                    if let Some(sr) = selected_sr {
                        tab_state.edit_sr_ref = sr.opaque_ref.clone();
                        tab_state.edit_sr_name = sr.name_label.clone();
                        tab_state.edit_sr_desc = sr.name_description.clone();
                        tab_state.edit_sr_shared = sr.shared;
                        tab_state.show_edit_sr_dialog = true;
                    }
                }

                // Button: Forget SR
                let btn_forget = egui::Button::new(
                    RichText::new("🚪 Forget SR").size(11.5).color(if has_selected_sr { crate::ui::theme::rgb(140, 60, 0) } else { crate::ui::theme::map(Color32::GRAY) }),
                )
                .fill(crate::ui::theme::rgb(238, 241, 246))
                .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                .rounding(crate::ui::theme::radius(3.0));

                if ui.add_enabled(has_selected_sr, btn_forget).clicked() {
                    if let Some(sr) = selected_sr {
                        tab_state.confirm_remove_sr = Some((sr.opaque_ref.clone(), false));
                    }
                }

                // Button: Destroy SR
                let btn_destroy = egui::Button::new(
                    RichText::new("🗑 Destroy SR").size(11.5).color(if has_selected_sr { crate::ui::theme::rgb(180, 20, 20) } else { crate::ui::theme::map(Color32::GRAY) }),
                )
                .fill(crate::ui::theme::rgb(238, 241, 246))
                .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(205, 212, 222)))
                .rounding(crate::ui::theme::radius(3.0));

                if ui.add_enabled(has_selected_sr, btn_destroy).clicked() {
                    if let Some(sr) = selected_sr {
                        tab_state.confirm_remove_sr = Some((sr.opaque_ref.clone(), true));
                    }
                }
            });
        });

    ui.add_space(8.0);

    // Modal Dialog: New Storage Repository
    if tab_state.show_new_sr_dialog {
        egui::Frame::none()
            .fill(crate::ui::theme::rgb(245, 248, 252))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 205, 235)))
            .rounding(crate::ui::theme::radius(5.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.heading(RichText::new("New Storage Repository (SR)").size(14.0).color(crate::ui::theme::rgb(20, 35, 60)));
                ui.label(RichText::new("Provision and attach a new storage repository to the pool or node").size(11.5).color(crate::ui::theme::rgb(85, 95, 110)));
                ui.add_space(10.0);

                egui::Grid::new("new_sr_form_grid")
                    .num_columns(2)
                    .spacing([20.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Storage Type:").bold());
                        egui::ComboBox::from_id_salt("new_sr_type_select")
                            .selected_text(&tab_state.new_sr_type)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut tab_state.new_sr_type, "nfs".into(), "NFS VHD (Network File System)");
                                ui.selectable_value(&mut tab_state.new_sr_type, "lvmoiscsi".into(), "Software iSCSI (LVM over iSCSI)");
                                ui.selectable_value(&mut tab_state.new_sr_type, "nfs_iso".into(), "ISO Library (NFS)");
                                ui.selectable_value(&mut tab_state.new_sr_type, "cifs_iso".into(), "ISO Library (SMB/CIFS Windows Share)");
                                ui.selectable_value(&mut tab_state.new_sr_type, "ext4".into(), "Local EXT4 Journaled Storage");
                                ui.selectable_value(&mut tab_state.new_sr_type, "lvm".into(), "Local LVM Storage");
                            });
                        ui.end_row();

                        ui.label(RichText::new("Name:").bold());
                        ui.add(egui::TextEdit::singleline(&mut tab_state.new_sr_name).desired_width(220.0));
                        ui.end_row();

                        ui.label(RichText::new("Description:").bold());
                        ui.add(egui::TextEdit::singleline(&mut tab_state.new_sr_desc).desired_width(220.0));
                        ui.end_row();

                        if tab_state.new_sr_type.contains("nfs") || tab_state.new_sr_type.contains("iscsi") || tab_state.new_sr_type.contains("cifs") {
                            ui.label(RichText::new("Server IP / Hostname:").bold());
                            ui.add(egui::TextEdit::singleline(&mut tab_state.new_sr_server).desired_width(220.0));
                            ui.end_row();

                            ui.label(RichText::new(if tab_state.new_sr_type.contains("iscsi") { "Target IQN / LUN:" } else { "Share Path:" }).bold());
                            ui.add(egui::TextEdit::singleline(&mut tab_state.new_sr_path).desired_width(220.0));
                            ui.end_row();
                        } else {
                            ui.label(RichText::new("Block Device Path:").bold());
                            ui.add(egui::TextEdit::singleline(&mut tab_state.new_sr_path).desired_width(220.0));
                            ui.end_row();
                        }

                        ui.label(RichText::new("Shared Storage:").bold());
                        crate::ui::theme::checkbox(ui, &mut tab_state.new_sr_shared, "Share across all hosts in pool");
                        ui.end_row();
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let btn_create = egui::Button::new(RichText::new("Create and Connect SR").bold().color(crate::ui::theme::on_primary()))
                        .fill(crate::ui::theme::primary(0, 110, 210))
                        .rounding(crate::ui::theme::radius(3.0));

                    if ui.add(btn_create).clicked() {
                        action = StorageAction::CreateSr {
                            host_ref: tab_state.new_sr_host_ref.clone(),
                            name: tab_state.new_sr_name.trim().to_string(),
                            description: tab_state.new_sr_desc.trim().to_string(),
                            sr_type: tab_state.new_sr_type.clone(),
                            server: tab_state.new_sr_server.trim().to_string(),
                            path_or_target: tab_state.new_sr_path.trim().to_string(),
                            size_bytes: 4 * 1024 * 1024 * 1024 * 1024, // 4 TB default
                            shared: tab_state.new_sr_shared,
                        };
                        tab_state.show_new_sr_dialog = false;
                    }

                    if ui.button("Cancel").clicked() {
                        tab_state.show_new_sr_dialog = false;
                    }
                });
            });
        ui.add_space(10.0);
    }

    // Modal Dialog: Attach Existing Storage (Introduce SR)
    if tab_state.show_attach_sr_dialog {
        egui::Frame::none()
            .fill(crate::ui::theme::rgb(245, 248, 252))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 205, 235)))
            .rounding(crate::ui::theme::radius(5.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.heading(RichText::new("Attach Existing Storage Repository (Introduce SR)").size(14.0).color(crate::ui::theme::rgb(20, 35, 60)));
                ui.label(RichText::new("Re-attach an existing NFS or iSCSI storage repository without formatting or losing data").size(11.5).color(crate::ui::theme::rgb(85, 95, 110)));
                ui.add_space(10.0);

                egui::Grid::new("intro_sr_form_grid")
                    .num_columns(2)
                    .spacing([20.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Storage Type:").bold());
                        egui::ComboBox::from_id_salt("intro_sr_type_select")
                            .selected_text(&tab_state.intro_sr_type)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut tab_state.intro_sr_type, "nfs".into(), "NFS VHD");
                                ui.selectable_value(&mut tab_state.intro_sr_type, "lvmoiscsi".into(), "Software iSCSI");
                                ui.selectable_value(&mut tab_state.intro_sr_type, "nfs_iso".into(), "ISO Library (NFS)");
                                ui.selectable_value(&mut tab_state.intro_sr_type, "cifs_iso".into(), "ISO Library (SMB/CIFS)");
                            });
                        ui.end_row();

                        ui.label(RichText::new("Name Label:").bold());
                        ui.add(egui::TextEdit::singleline(&mut tab_state.intro_sr_name).desired_width(220.0));
                        ui.end_row();

                        ui.label(RichText::new("Server IP / Hostname:").bold());
                        ui.add(egui::TextEdit::singleline(&mut tab_state.intro_sr_server).desired_width(220.0));
                        ui.end_row();

                        ui.label(RichText::new("Share Path / Target:").bold());
                        ui.add(egui::TextEdit::singleline(&mut tab_state.intro_sr_path).desired_width(220.0));
                        ui.end_row();

                        ui.label(RichText::new("SR UUID (Optional):").bold());
                        ui.add(egui::TextEdit::singleline(&mut tab_state.intro_sr_uuid).desired_width(220.0));
                        ui.end_row();

                        ui.label(RichText::new("Shared Across Pool:").bold());
                        crate::ui::theme::checkbox(ui, &mut tab_state.intro_sr_shared, "Shared");
                        ui.end_row();
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let btn_intro = egui::Button::new(RichText::new("Introduce and Connect").bold().color(crate::ui::theme::on_primary()))
                        .fill(crate::ui::theme::primary(0, 110, 210))
                        .rounding(crate::ui::theme::radius(3.0));

                    if ui.add(btn_intro).clicked() {
                        action = StorageAction::IntroduceSr {
                            uuid: if tab_state.intro_sr_uuid.is_empty() { format!("sr-uuid-{}", tab_state.intro_sr_name.to_lowercase()) } else { tab_state.intro_sr_uuid.clone() },
                            name: tab_state.intro_sr_name.trim().to_string(),
                            description: tab_state.intro_sr_desc.trim().to_string(),
                            sr_type: tab_state.intro_sr_type.clone(),
                            server: tab_state.intro_sr_server.trim().to_string(),
                            path_or_target: tab_state.intro_sr_path.trim().to_string(),
                            shared: tab_state.intro_sr_shared,
                        };
                        tab_state.show_attach_sr_dialog = false;
                    }

                    if ui.button("Cancel").clicked() {
                        tab_state.show_attach_sr_dialog = false;
                    }
                });
            });
        ui.add_space(10.0);
    }

    // Modal Dialog: Edit SR Properties
    if tab_state.show_edit_sr_dialog {
        egui::Frame::none()
            .fill(crate::ui::theme::rgb(245, 248, 252))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 205, 235)))
            .rounding(crate::ui::theme::radius(5.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.heading(RichText::new("Edit Storage Repository Properties").size(14.0).color(crate::ui::theme::rgb(20, 35, 60)));
                ui.label(RichText::new("Modify SR display name, description, and shared state").size(11.5).color(crate::ui::theme::rgb(85, 95, 110)));
                ui.add_space(10.0);

                egui::Grid::new("edit_sr_form_grid")
                    .num_columns(2)
                    .spacing([20.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Name Label:").bold());
                        ui.add(egui::TextEdit::singleline(&mut tab_state.edit_sr_name).desired_width(220.0));
                        ui.end_row();

                        ui.label(RichText::new("Description:").bold());
                        ui.add(egui::TextEdit::singleline(&mut tab_state.edit_sr_desc).desired_width(220.0));
                        ui.end_row();

                        ui.label(RichText::new("Shared Flag:").bold());
                        crate::ui::theme::checkbox(ui, &mut tab_state.edit_sr_shared, "Shared across all pool hosts");
                        ui.end_row();
                    });

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let btn_save = egui::Button::new(RichText::new("Save Properties").bold().color(crate::ui::theme::on_primary()))
                        .fill(crate::ui::theme::primary(0, 110, 210))
                        .rounding(crate::ui::theme::radius(3.0));

                    if ui.add(btn_save).clicked() {
                        action = StorageAction::EditSr {
                            sr_ref: tab_state.edit_sr_ref.clone(),
                            name: tab_state.edit_sr_name.trim().to_string(),
                            description: tab_state.edit_sr_desc.trim().to_string(),
                            shared: tab_state.edit_sr_shared,
                        };
                        tab_state.show_edit_sr_dialog = false;
                    }

                    if ui.button("Cancel").clicked() {
                        tab_state.show_edit_sr_dialog = false;
                    }
                });
            });
        ui.add_space(10.0);
    }

    // Interactive Table of Storage Repositories
    egui::Frame::none()
        .fill(crate::ui::theme::map(Color32::WHITE))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::same(8.0))
        .show(ui, |ui| {
            egui::Grid::new("host_pool_srs_table")
                .striped(true)
                .min_col_width(75.0)
                .spacing([crate::ui::theme::column_gap(), 7.0])
                .show(ui, |ui| {
                    // Header row
                    ui.label(RichText::new("SR Name").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Type").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Total Size").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Used Space").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Free Space").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Utilisation").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Shared").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Connection State").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.label(RichText::new("Actions").bold().color(crate::ui::theme::rgb(30, 45, 65)));
                    ui.end_row();

                    for sr in &state.srs {
                        let is_selected = Some(&sr.opaque_ref) == tab_state.selected_sr_ref.as_ref();

                        // Determine PBD status for this host/pool
                        let matching_pbds: Vec<&PbdRecord> = state.pbds.iter().filter(|p| p.sr_ref == sr.opaque_ref).collect();
                        let attached_count = matching_pbds.iter().filter(|p| p.currently_attached).count();
                        let _total_pbds = matching_pbds.len();

                        let is_host_attached = if is_host {
                            matching_pbds.iter().any(|p| p.host_ref == host_ref && p.currently_attached)
                        } else {
                            attached_count > 0 && attached_count == state.hosts.len()
                        };

                        // SR Name
                        if ui.selectable_label(is_selected, &sr.name_label).clicked() {
                            tab_state.selected_sr_ref = Some(sr.opaque_ref.clone());
                        }

                        // Type
                        ui.label(&sr.sr_type);

                        // Total
                        ui.label(format!("{:.1} GB", sr.physical_size_bytes as f64 / 1e9));

                        // Used
                        ui.label(format!("{:.1} GB", sr.physical_utilisation_bytes as f64 / 1e9));

                        // Free
                        let free = sr.physical_size_bytes.saturating_sub(sr.physical_utilisation_bytes);
                        ui.label(format!("{:.1} GB", free as f64 / 1e9));

                        // Utilisation %
                        let pct = if sr.physical_size_bytes > 0 {
                            (sr.physical_utilisation_bytes as f64 / sr.physical_size_bytes as f64) * 100.0
                        } else {
                            0.0
                        };
                        ui.label(format!("{:.1}%", pct));

                        // Shared
                        if sr.shared {
                            ui.label(RichText::new("Pool Shared").color(crate::ui::theme::rgb(0, 102, 204)).bold());
                        } else {
                            ui.label("Local");
                        }

                        // Connection State
                        if is_host {
                            if is_host_attached {
                                ui.label(RichText::new("⏺ Connected").color(crate::ui::theme::rgb(20, 160, 60)).bold());
                            } else {
                                ui.label(RichText::new("○ Detached / Connectable").color(crate::ui::theme::rgb(200, 120, 0)).bold());
                            }
                        } else {
                            if attached_count == state.hosts.len() {
                                ui.label(RichText::new("⏺ Attached (All Hosts)").color(crate::ui::theme::rgb(20, 160, 60)).bold());
                            } else if attached_count > 0 {
                                ui.label(RichText::new(format!("◑ Attached ({}/{})", attached_count, state.hosts.len())).color(crate::ui::theme::rgb(0, 120, 200)));
                            } else {
                                ui.label(RichText::new("○ Unplugged / Detached").color(crate::ui::theme::rgb(180, 80, 0)));
                            }
                        }

                        // Actions
                        ui.horizontal(|ui| {
                            let pbd_opt = if is_host {
                                matching_pbds.iter().find(|p| p.host_ref == host_ref)
                            } else {
                                matching_pbds.first()
                            };

                            if let Some(pbd) = pbd_opt {
                                if pbd.currently_attached {
                                    if ui.small_button("⏏ Unplug").clicked() {
                                        action = StorageAction::UnplugPbd { pbd_ref: pbd.opaque_ref.clone() };
                                    }
                                } else if ui.small_button("🔌 Plug").clicked() {
                                    action = StorageAction::PlugPbd { pbd_ref: pbd.opaque_ref.clone() };
                                }
                            }

                            if ui.small_button("🔄").clicked() {
                                action = StorageAction::RescanSr { sr_ref: sr.opaque_ref.clone() };
                            }

                            if ui.small_button("✏").clicked() {
                                tab_state.edit_sr_ref = sr.opaque_ref.clone();
                                tab_state.edit_sr_name = sr.name_label.clone();
                                tab_state.edit_sr_desc = sr.name_description.clone();
                                tab_state.edit_sr_shared = sr.shared;
                                tab_state.show_edit_sr_dialog = true;
                            }
                        });

                        ui.end_row();
                    }
                });
        });

    ui.add_space(10.0);

    // Selected SR Details & Resident Virtual Disks (VDIs)
    if let Some(sr) = state.srs.iter().find(|s| Some(&s.opaque_ref) == tab_state.selected_sr_ref.as_ref()) {
        render_sr_vdis_panel(ui, state, sr, tab_state, &mut action);
    }

    action
}

// -------------------------------------------------------------------------------------------------
// 3. Direct Storage Repository View (when an SR is clicked in the left navigation tree)
// -------------------------------------------------------------------------------------------------
fn render_sr_direct_storage(
    ui: &mut Ui,
    state: &ClusterState,
    sr: &SrRecord,
    tab_state: &mut StorageTabState,
) -> StorageAction {
    let mut action = StorageAction::None;

    // Header Frame
    egui::Frame::none()
        .fill(crate::ui::theme::rgb(240, 244, 250))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 225, 238)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::same(10.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Storage Repository:").bold().size(13.5).color(crate::ui::theme::rgb(20, 35, 60)));
                ui.label(RichText::new(&sr.name_label).bold().color(crate::ui::theme::rgb(0, 102, 204)).size(13.5));
                ui.separator();
                ui.label(format!("Type: {}", sr.sr_type));
                ui.separator();
                ui.label(format!("Location: {}", sr.location));
                ui.separator();
                if sr.shared {
                    ui.label(RichText::new("Pool Shared").bold().color(crate::ui::theme::rgb(0, 102, 204)));
                } else {
                    ui.label("Local");
                }
            });
        });

    ui.add_space(8.0);

    // Toolbar for SR direct
    egui::Frame::none()
        .fill(crate::ui::theme::rgb(248, 250, 253))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(220, 226, 235)))
        .rounding(crate::ui::theme::radius(3.0))
        .inner_margin(egui::Margin::symmetric(8.0, 6.0))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button(RichText::new("🔄 Rescan Storage Repository").size(11.5)).clicked() {
                    action = StorageAction::RescanSr { sr_ref: sr.opaque_ref.clone() };
                }

                if ui.button(RichText::new("➕ Create Virtual Disk on SR...").size(11.5)).clicked() {
                    tab_state.show_create_vdi_dialog = true;
                }

                if ui.button(RichText::new("✏ Edit SR Properties...").size(11.5)).clicked() {
                    tab_state.edit_sr_ref = sr.opaque_ref.clone();
                    tab_state.edit_sr_name = sr.name_label.clone();
                    tab_state.edit_sr_desc = sr.name_description.clone();
                    tab_state.edit_sr_shared = sr.shared;
                    tab_state.show_edit_sr_dialog = true;
                }

                if ui.button(RichText::new("🚪 Forget SR").size(11.5).color(crate::ui::theme::rgb(140, 60, 0))).clicked() {
                    tab_state.confirm_remove_sr = Some((sr.opaque_ref.clone(), false));
                }

                if ui.button(RichText::new("🗑 Destroy SR").size(11.5).color(crate::ui::theme::rgb(180, 20, 20))).clicked() {
                    tab_state.confirm_remove_sr = Some((sr.opaque_ref.clone(), true));
                }
            });
        });

    ui.add_space(8.0);

    // Host Connection Matrix (PBDs)
    egui::Frame::none()
        .fill(crate::ui::theme::map(Color32::WHITE))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::same(10.0))
        .show(ui, |ui| {
            ui.label(RichText::new("Host Node Attachments (PBDs)").bold().color(crate::ui::theme::rgb(30, 45, 65)));
            ui.add_space(6.0);

            let matching_pbds: Vec<&PbdRecord> = state.pbds.iter().filter(|p| p.sr_ref == sr.opaque_ref).collect();

            egui::Grid::new("sr_pbds_matrix")
                .striped(true)
                .spacing([14.0, 6.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Host Node").bold());
                    ui.label(RichText::new("Attachment Status").bold());
                    ui.label(RichText::new("Device Target").bold());
                    ui.label(RichText::new("Control").bold());
                    ui.end_row();

                    for host in &state.hosts {
                        let pbd_opt = matching_pbds.iter().find(|p| p.host_ref == host.opaque_ref);
                        ui.label(&host.name_label);

                        if let Some(pbd) = pbd_opt {
                            if pbd.currently_attached {
                                ui.label(RichText::new("⏺ Connected & Active").color(crate::ui::theme::rgb(20, 160, 60)).bold());
                            } else {
                                ui.label(RichText::new("○ Unplugged / Detached").color(crate::ui::theme::rgb(180, 80, 0)).bold());
                            }

                            let target_str = pbd.device_config.get("target")
                                .or_else(|| pbd.device_config.get("server"))
                                .or_else(|| pbd.device_config.get("device"))
                                .map(|s| s.as_str())
                                .unwrap_or("-");
                            ui.label(target_str);

                            if pbd.currently_attached {
                                if ui.small_button("Disconnect (Unplug)").clicked() {
                                    action = StorageAction::UnplugPbd { pbd_ref: pbd.opaque_ref.clone() };
                                }
                            } else if ui.small_button("Connect (Plug)").clicked() {
                                action = StorageAction::PlugPbd { pbd_ref: pbd.opaque_ref.clone() };
                            }
                        } else {
                            ui.label(RichText::new("Not Configured").color(crate::ui::theme::map(Color32::GRAY)));
                            ui.label("-");
                            if ui.small_button("Attach to Host").clicked() {
                                let mut cfg = std::collections::HashMap::new();
                                cfg.insert("location".into(), sr.location.clone());
                                action = StorageAction::CreatePbd {
                                    host_ref: host.opaque_ref.clone(),
                                    sr_ref: sr.opaque_ref.clone(),
                                    device_config: cfg,
                                };
                            }
                        }
                        ui.end_row();
                    }
                });
        });

    ui.add_space(10.0);

    // Resident VDIs
    render_sr_vdis_panel(ui, state, sr, tab_state, &mut action);

    action
}

// -------------------------------------------------------------------------------------------------
// Helper: Resident Virtual Disks (VDIs) panel inside an SR
// -------------------------------------------------------------------------------------------------
fn render_sr_vdis_panel(
    ui: &mut Ui,
    state: &ClusterState,
    sr: &SrRecord,
    tab_state: &mut StorageTabState,
    action: &mut StorageAction,
) {
    let sr_vdis: Vec<&VdiRecord> = state.vdis.iter().filter(|v| v.sr_ref == sr.opaque_ref).collect();

    // Utilization bar
    egui::Frame::none()
        .fill(crate::ui::theme::map(Color32::WHITE))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::same(10.0))
        .show(ui, |ui| {
            let used = sr.physical_utilisation_bytes;
            let total = sr.physical_size_bytes;
            let free = total.saturating_sub(used);
            let pct = if total > 0 { (used as f64 / total as f64) * 100.0 } else { 0.0 };

            ui.label(RichText::new(format!("Storage Repository: {} - Space Allocation", sr.name_label)).bold().color(crate::ui::theme::rgb(30, 40, 55)));
            ui.add_space(4.0);

            let progress = egui::ProgressBar::new((pct / 100.0) as f32)
                .show_percentage()
                .text(format!("{:.1} GB used of {:.1} GB ({:.1}% allocated)", used as f64 / 1e9, total as f64 / 1e9, pct));
            crate::ui::theme::progress(ui, progress);

            ui.add_space(4.0);
            ui.label(RichText::new(format!("Free Available Space: {:.2} GB | Total Capacity: {:.2} GB", free as f64 / 1e9, total as f64 / 1e9)).size(11.5).color(crate::ui::theme::rgb(80, 90, 105)));
        });

    ui.add_space(8.0);

    // Modal Dialog: Create VDI on SR
    if tab_state.show_create_vdi_dialog {
        egui::Frame::none()
            .fill(crate::ui::theme::rgb(245, 248, 252))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 205, 235)))
            .rounding(crate::ui::theme::radius(5.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.heading(RichText::new(format!("Create Virtual Disk on SR '{}'", sr.name_label)).size(14.0).color(crate::ui::theme::rgb(20, 35, 60)));
                ui.add_space(8.0);

                egui::Grid::new("create_vdi_form_grid")
                    .num_columns(2)
                    .spacing([20.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Disk Name:").bold());
                        ui.add(egui::TextEdit::singleline(&mut tab_state.new_vdi_name));
                        ui.end_row();

                        ui.label(RichText::new("Virtual Size (GB):").bold());
                        ui.add(egui::Slider::new(&mut tab_state.new_vdi_size_gb, 5..=2000).suffix(" GB"));
                        ui.end_row();
                    });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let btn_create = egui::Button::new(RichText::new("Create Disk").bold().color(crate::ui::theme::on_primary()))
                        .fill(crate::ui::theme::primary(0, 110, 210));
                    if ui.add(btn_create).clicked() {
                        *action = StorageAction::CreateVdiOnSr {
                            sr_ref: sr.opaque_ref.clone(),
                            name: tab_state.new_vdi_name.trim().to_string(),
                            size_gb: tab_state.new_vdi_size_gb,
                        };
                        tab_state.show_create_vdi_dialog = false;
                    }

                    if ui.button("Cancel").clicked() {
                        tab_state.show_create_vdi_dialog = false;
                    }
                });
            });
        ui.add_space(8.0);
    }

    // Modal Dialog: Resize VDI
    if tab_state.show_resize_vdi_dialog {
        egui::Frame::none()
            .fill(crate::ui::theme::rgb(245, 248, 252))
            .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(180, 205, 235)))
            .rounding(crate::ui::theme::radius(5.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.heading(RichText::new(format!("Resize Virtual Disk '{}'", tab_state.resize_vdi_name)).size(14.0).color(crate::ui::theme::rgb(20, 35, 60)));
                ui.label(RichText::new("Expand virtual disk capacity via VDI.resize").size(11.5).color(crate::ui::theme::rgb(85, 95, 110)));
                ui.add_space(8.0);

                egui::Grid::new("resize_vdi_form_grid")
                    .num_columns(2)
                    .spacing([20.0, 10.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("New Size (GB):").bold());
                        ui.add(egui::Slider::new(&mut tab_state.resize_vdi_size_gb, 10..=4000).suffix(" GB"));
                        ui.end_row();
                    });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    let btn_resize = egui::Button::new(RichText::new("Resize Virtual Disk").bold().color(crate::ui::theme::on_primary()))
                        .fill(crate::ui::theme::primary(0, 110, 210));
                    if ui.add(btn_resize).clicked() {
                        *action = StorageAction::ResizeVdi {
                            vdi_ref: tab_state.resize_vdi_ref.clone(),
                            new_size_gb: tab_state.resize_vdi_size_gb,
                        };
                        tab_state.show_resize_vdi_dialog = false;
                    }

                    if ui.button("Cancel").clicked() {
                        tab_state.show_resize_vdi_dialog = false;
                    }
                });
            });
        ui.add_space(8.0);
    }

    // Resident Virtual Disks (VDIs) table
    egui::Frame::none()
        .fill(crate::ui::theme::map(Color32::WHITE))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 222, 230)))
        .rounding(crate::ui::theme::radius(4.0))
        .inner_margin(egui::Margin::same(8.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Resident Virtual Disks (VDIs) on {}: {}", sr.name_label, sr_vdis.len())).bold().color(crate::ui::theme::rgb(30, 45, 65)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("➕ Add Disk to SR...").clicked() {
                        tab_state.show_create_vdi_dialog = true;
                    }
                });
            });
            ui.add_space(6.0);

            egui::Grid::new("sr_resident_vdis_table")
                .striped(true)
                .min_col_width(70.0)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Disk Name").bold());
                    ui.label(RichText::new("Type").bold());
                    ui.label(RichText::new("Virtual Size").bold());
                    ui.label(RichText::new("Physical Utilisation").bold());
                    ui.label(RichText::new("Attached To VM").bold());
                    ui.label(RichText::new("Actions").bold());
                    ui.end_row();

                    if sr_vdis.is_empty() {
                        ui.label(RichText::new("No virtual disks in this repository.").italics().color(crate::ui::theme::map(Color32::GRAY)));
                        ui.end_row();
                    }

                    for vdi in sr_vdis {
                        // Find if attached to any VM
                        let attached_vbd = state.vbds.iter().find(|v| v.vdi_ref == vdi.opaque_ref);
                        let attached_vm_name = attached_vbd.and_then(|vbd| state.vms.iter().find(|vm| vm.opaque_ref == vbd.vm_ref))
                            .map(|vm| vm.name_label.as_str())
                            .unwrap_or(if vdi.vdi_type == "system" { "Media Library" } else { "Unattached" });

                        ui.label(RichText::new(&vdi.name_label).bold());
                        ui.label(&vdi.vdi_type);

                        if vdi.virtual_size_bytes >= 1e9 as u64 {
                            ui.label(format!("{:.1} GB", vdi.virtual_size_bytes as f64 / 1e9));
                        } else {
                            ui.label(format!("{:.0} MB", vdi.virtual_size_bytes as f64 / 1e6));
                        }

                        if vdi.physical_utilisation_bytes >= 1e9 as u64 {
                            ui.label(format!("{:.1} GB", vdi.physical_utilisation_bytes as f64 / 1e9));
                        } else {
                            ui.label(format!("{:.0} MB", vdi.physical_utilisation_bytes as f64 / 1e6));
                        }

                        if attached_vm_name == "Unattached" {
                            ui.label(RichText::new("Unattached").color(crate::ui::theme::rgb(0, 102, 204)));
                        } else {
                            ui.label(RichText::new(attached_vm_name).bold());
                        }

                        ui.horizontal(|ui| {
                            if ui.small_button("Resize").clicked() {
                                tab_state.resize_vdi_ref = vdi.opaque_ref.clone();
                                tab_state.resize_vdi_name = vdi.name_label.clone();
                                tab_state.resize_vdi_size_gb = ((vdi.virtual_size_bytes / (1024 * 1024 * 1024)) + 10) as u32;
                                tab_state.show_resize_vdi_dialog = true;
                            }

                            if ui.small_button("🗑").clicked() {
                                if state.is_proxmox() {
                                    // not available there: only the usual notice
                                    *action = StorageAction::DestroyVdi { vdi_ref: vdi.opaque_ref.clone() };
                                } else {
                                    tab_state.confirm_destroy_vdi = Some(vdi.opaque_ref.clone());
                                }
                            }
                        });

                        ui.end_row();
                    }
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sr(t: &str) -> crate::model::SrRecord {
        crate::model::SrRecord {
            opaque_ref: format!("OpaqueRef:{}", t),
            uuid: String::new(),
            name_label: t.into(),
            name_description: String::new(),
            tags: vec![],
            sr_type: t.into(),
            physical_size_bytes: 0,
            physical_utilisation_bytes: 0,
            shared: false,
            location: String::new(),
        }
    }

    #[test]
    fn only_disk_srs_take_new_disks() {
        for t in ["lvm", "ext", "nfs", "lvmoiscsi", "lvmohba", "xfs", "zfs", "smb"] {
            assert!(sr_holds_disks(&sr(t)), "{t}");
        }
        for t in ["iso", "udev", "ISO"] {
            assert!(!sr_holds_disks(&sr(t)), "{t}");
        }
    }

    #[test]
    fn detaching_asks_first_and_shows_the_real_outcome() {
        fn walk(s: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match s {
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0)),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut state = ClusterState::mock_cluster();
        let vbd = state.vbds[0].clone();
        let sel = std::cell::RefCell::new(SelectedItem::Vm(vbd.vm_ref.clone()));
        let mut tab = StorageTabState::default();
        let ctx = egui::Context::default();
        let run = |state: &ClusterState, tab: &mut StorageTabState, events: Vec<egui::Event>| {
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 800.0))), events, focused: true, ..Default::default() };
            let mut action = StorageAction::None;
            let out = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| action = render_storage_tab(ui, state, &sel.borrow(), tab));
            });
            let mut t = Vec::new();
            out.shapes.iter().for_each(|c| walk(&c.shape, &mut t));
            (t, action)
        };
        let click = |state: &ClusterState, tab: &mut StorageTabState, text: &str| {
            run(state, tab, vec![]);
            let t = run(state, tab, vec![]).0;
            let pos = t.iter().find(|x| x.0 == text).unwrap_or_else(|| panic!("no {text}")).1;
            let b = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            [egui::Event::PointerMoved(pos), b(true), b(false)].into_iter().map(|e| run(state, tab, vec![e]).1).find(|a| *a != StorageAction::None)
        };
        assert_eq!(click(&state, &mut tab, "🗑"), None, "the bin only asks");
        assert_eq!(click(&state, &mut tab, "Cancel"), None);
        assert!(tab.confirm_detach_vbd.is_none());
        click(&state, &mut tab, "🗑");
        let asked = tab.confirm_detach_vbd.clone().unwrap();
        assert_eq!(click(&state, &mut tab, "Detach"), Some(StorageAction::DetachVbd { vbd_ref: asked }));

        // Deleting a disk from its storage asks too, and names the VM that uses it
        let vdi = state.vdis.iter().find(|v| v.opaque_ref == vbd.vdi_ref).unwrap().clone();
        let vm = state.vms.iter().find(|v| v.opaque_ref == vbd.vm_ref).unwrap().name_label.clone();
        *sel.borrow_mut() = SelectedItem::Sr(vdi.sr_ref.clone());
        assert_eq!(click(&state, &mut tab, "🗑"), None, "the bin only asks");
        assert!(tab.confirm_destroy_vdi.is_some());
        tab.confirm_destroy_vdi = Some(vdi.opaque_ref.clone());
        run(&state, &mut tab, vec![]);
        assert!(run(&state, &mut tab, vec![]).0.iter().any(|t| t.0 == format!("It belongs to: {vm}")));
        assert_eq!(click(&state, &mut tab, "Cancel"), None);
        assert!(tab.confirm_destroy_vdi.is_none());
        tab.confirm_destroy_vdi = Some(vdi.opaque_ref.clone());
        assert_eq!(click(&state, &mut tab, "Delete"), Some(StorageAction::DestroyVdi { vdi_ref: vdi.opaque_ref.clone() }));

        // Forget and destroy a storage ask too
        for (button, yes, destroy) in [("🚪 Forget SR", "Forget", false), ("🗑 Destroy SR", "Destroy", true)] {
            assert_eq!(click(&state, &mut tab, button), None, "{button} only asks");
            assert_eq!(tab.confirm_remove_sr, Some((vdi.sr_ref.clone(), destroy)));
            assert_eq!(click(&state, &mut tab, "Cancel"), None);
            assert!(tab.confirm_remove_sr.is_none());
            click(&state, &mut tab, button);
            let sr_ref = vdi.sr_ref.clone();
            let want = if destroy { StorageAction::DestroySr { sr_ref } } else { StorageAction::ForgetSr { sr_ref } };
            assert_eq!(click(&state, &mut tab, yes), Some(want));
        }

        // XCP-ng and Proxmox name the outcome differently
        for source in ["VBD.destroy", "Detach disk"] {
            tab.wait_outcome(&state, DISK_DETACH, "Detaching the disk...");
            run(&state, &mut tab, vec![]);
            assert_eq!(tab.status_message, Some(("Detaching the disk...".into(), false)));
            state.push_event("now", "ERROR", source, "Disk not detached: x".into());
            run(&state, &mut tab, vec![]);
            assert_eq!(tab.status_message, Some(("Disk not detached: x".into(), true)));
        }
    }
}
