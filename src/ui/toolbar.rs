use egui::{Color32, RichText, Rounding, Stroke, Ui};
use crate::model::{ClusterState, SelectedItem, VmPowerState};

pub struct ToolbarAction {
    pub add_server: bool,
    pub quick_connect: bool,
    pub disconnect: bool,
    pub new_vm: bool,
    pub new_storage: bool,
    pub new_pool: bool,
    pub remove_selected: bool,
    pub vm_start: bool,
    pub vm_shutdown: bool,
    pub vm_reboot: bool,
    pub vm_suspend: bool,
    pub vm_resume: bool,
    pub open_console: bool,
    pub open_properties: bool,
}

impl Default for ToolbarAction {
    fn default() -> Self {
        Self {
            add_server: false,
            quick_connect: false,
            disconnect: false,
            new_vm: false,
            new_storage: false,
            new_pool: false,
            remove_selected: false,
            vm_start: false,
            vm_shutdown: false,
            vm_reboot: false,
            vm_suspend: false,
            vm_resume: false,
            open_console: false,
            open_properties: false,
        }
    }
}

pub fn render_toolbar(
    ui: &mut Ui,
    state: &ClusterState,
    selected: &SelectedItem,
    filter_text: &mut String,
    multi: Option<&[String]>,
) -> ToolbarAction {
    let mut actions = ToolbarAction::default();
    let pve = state.is_proxmox();
    // Nothing connected: only connecting / adding a server makes sense
    let offline = state.is_placeholder();

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;

        // Connection status & primary connection buttons
        if !state.connected {
            let btn_connect = egui::Button::new(
                RichText::new("⚡ Connect Pool").size(12.0).strong().color(Color32::from_rgb(0, 102, 204)),
            )
            .fill(Color32::from_rgb(230, 242, 255))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(140, 195, 250)))
            .rounding(Rounding::same(3.0));

            if ui.add(btn_connect).on_hover_text("Connect to saved pool using permanent credentials").clicked() {
                actions.quick_connect = true;
            }
        } else {
            let btn_disconnect = egui::Button::new(
                RichText::new("🔌 Disconnect").size(12.0).color(Color32::from_rgb(180, 50, 50)),
            )
            .fill(Color32::from_rgb(253, 242, 242))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(240, 180, 180)))
            .rounding(Rounding::same(3.0));

            if ui.add(btn_disconnect).on_hover_text(format!("Disconnect active session ({})", state.connection_address)).clicked() {
                actions.disconnect = true;
            }
        }

        let btn_add_server = egui::Button::new(
            RichText::new("➕ Add / Edit Server...").size(12.0).color(Color32::from_rgb(20, 30, 45)),
        )
        .fill(Color32::from_rgb(238, 241, 246))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
        .rounding(Rounding::same(3.0));

        if ui.add(btn_add_server).on_hover_text("Manage server connection profiles and permanent credentials").clicked() {
            actions.add_server = true;
        }

        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);

        let btn_new_vm = egui::Button::new(
            RichText::new("💻 New VM").size(12.0).color(Color32::from_rgb(20, 30, 45)),
        )
        .fill(Color32::from_rgb(238, 241, 246))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
        .rounding(Rounding::same(3.0));

        if ui.add_enabled(!offline, btn_new_vm).clicked() {
            actions.new_vm = true;
        }

        let btn_new_sr = egui::Button::new(
            RichText::new("💾 New Storage").size(12.0).color(Color32::from_rgb(20, 30, 45)),
        )
        .fill(Color32::from_rgb(238, 241, 246))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
        .rounding(Rounding::same(3.0));

        if ui.add_enabled(!pve && !offline, btn_new_sr).on_disabled_hover_text(if offline { "Disconnected" } else { crate::ui::PVE_NA }).clicked() {
            actions.new_storage = true;
        }

        let btn_new_pool = egui::Button::new(
            RichText::new("🌐 New Pool").size(12.0).color(Color32::from_rgb(20, 30, 45)),
        )
        .fill(Color32::from_rgb(238, 241, 246))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
        .rounding(Rounding::same(3.0));

        if ui.add_enabled(!pve && !offline, btn_new_pool).on_disabled_hover_text(if offline { "Disconnected" } else { crate::ui::PVE_NA }).clicked() {
            actions.new_pool = true;
        }

        // Delete / Remove button for selected Pool, Host, VM or SR
        let can_remove = !pve && !offline && matches!(selected, SelectedItem::Pool(_) | SelectedItem::Host(_) | SelectedItem::Vm(_) | SelectedItem::Sr(_));
        ui.add_enabled_ui(can_remove, |ui| {
            let btn_remove = egui::Button::new(
                RichText::new("🗑 Remove").size(12.0).color(if can_remove { Color32::from_rgb(180, 35, 35) } else { Color32::GRAY }),
            )
            .fill(if can_remove { Color32::from_rgb(253, 242, 242) } else { Color32::from_rgb(240, 242, 245) })
            .stroke(Stroke::new(1.0_f32, if can_remove { Color32::from_rgb(230, 180, 180) } else { Color32::from_rgb(215, 220, 225) }))
            .rounding(Rounding::same(3.0));

            if ui.add(btn_remove).clicked() {
                actions.remove_selected = true;
            }
        });

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        // VM Power cycle buttons
        let (can_start, can_shutdown, can_reboot, can_suspend, can_resume) = if let Some(refs) = multi {
            // several VMs: an action is available when it applies to at least one of them
            let states: Vec<&VmPowerState> = state.vms.iter().filter(|v| refs.contains(&v.opaque_ref)).map(|v| &v.power_state).collect();
            let any = |f: fn(&VmPowerState) -> bool| states.iter().any(|s| f(s));
            (
                any(|s| *s == VmPowerState::Halted),
                any(|s| matches!(s, VmPowerState::Running | VmPowerState::Paused)),
                any(|s| *s == VmPowerState::Running),
                false,
                false,
            )
        } else { match selected {
            SelectedItem::Vm(ref vm_ref) => {
                if let Some(vm) = state.vms.iter().find(|v| &v.opaque_ref == vm_ref) {
                    match vm.power_state {
                        VmPowerState::Halted => (true, false, false, false, false),
                        VmPowerState::Running => (false, true, true, true, false),
                        VmPowerState::Suspended => (false, false, false, false, true),
                        VmPowerState::Paused => (false, true, true, false, true),
                    }
                } else {
                    (false, false, false, false, false)
                }
            }
            _ => (false, false, false, false, false),
        } };
        let count = multi.map(|r| format!(" ({})", r.len())).unwrap_or_default();

        ui.add_enabled_ui(can_start, |ui| {
            let btn = egui::Button::new(
                RichText::new(format!("▶ Start{}", count)).size(12.0).color(if can_start { Color32::from_rgb(0, 140, 50) } else { Color32::GRAY }),
            )
            .fill(Color32::from_rgb(238, 241, 246))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
            .rounding(Rounding::same(3.0));

            if ui.add(btn).clicked() {
                actions.vm_start = true;
            }
        });

        ui.add_enabled_ui(can_shutdown, |ui| {
            let btn = egui::Button::new(
                RichText::new(format!("⏹ Shut Down{}", count)).size(12.0).color(if can_shutdown { Color32::from_rgb(180, 30, 30) } else { Color32::GRAY }),
            )
            .fill(Color32::from_rgb(238, 241, 246))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
            .rounding(Rounding::same(3.0));

            if ui.add(btn).clicked() {
                actions.vm_shutdown = true;
            }
        });

        ui.add_enabled_ui(can_reboot, |ui| {
            let btn = egui::Button::new(
                RichText::new(format!("🔄 Reboot{}", count)).size(12.0).color(if can_reboot { Color32::from_rgb(0, 100, 180) } else { Color32::GRAY }),
            )
            .fill(Color32::from_rgb(238, 241, 246))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
            .rounding(Rounding::same(3.0));

            if ui.add(btn).clicked() {
                actions.vm_reboot = true;
            }
        });

        ui.add_enabled_ui(can_suspend, |ui| {
            let btn = egui::Button::new(
                RichText::new("⏸ Suspend").size(12.0).color(if can_suspend { Color32::from_rgb(180, 120, 0) } else { Color32::GRAY }),
            )
            .fill(Color32::from_rgb(238, 241, 246))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
            .rounding(Rounding::same(3.0));

            if ui.add(btn).clicked() {
                actions.vm_suspend = true;
            }
        });

        ui.add_enabled_ui(can_resume, |ui| {
            let btn = egui::Button::new(
                RichText::new("▶ Resume").size(12.0).color(if can_resume { Color32::from_rgb(0, 140, 50) } else { Color32::GRAY }),
            )
            .fill(Color32::from_rgb(238, 241, 246))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
            .rounding(Rounding::same(3.0));

            if ui.add(btn).clicked() {
                actions.vm_resume = true;
            }
        });

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        let btn_console = egui::Button::new(
            RichText::new("🖥 Console").size(12.0).color(Color32::from_rgb(20, 30, 45)),
        )
        .fill(Color32::from_rgb(238, 241, 246))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
        .rounding(Rounding::same(3.0));

        if ui.add_enabled(!offline, btn_console).clicked() {
            actions.open_console = true;
        }

        ui.add_space(4.0);

        // On Proxmox only guest properties (name, description, vCPU) are supported
        let can_open_prop = !offline && !matches!(selected, SelectedItem::None) && (!pve || matches!(selected, SelectedItem::Vm(_)));
        ui.add_enabled_ui(can_open_prop, |ui| {
            let btn_props = egui::Button::new(
                RichText::new("⚙ Properties").size(12.0).color(if can_open_prop { Color32::from_rgb(20, 30, 45) } else { Color32::GRAY }),
            )
            .fill(Color32::from_rgb(238, 241, 246))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(205, 212, 222)))
            .rounding(Rounding::same(3.0));

            if ui.add(btn_props).on_hover_text("Open Properties dialog for selected object").clicked() {
                actions.open_properties = true;
            }
        });

        // Right aligned filter input
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let search_edit = egui::TextEdit::singleline(filter_text)
                .hint_text("🔍 Search infrastructure...")
                .desired_width(190.0);
            ui.add(search_edit);
        });
    });

    actions
}
