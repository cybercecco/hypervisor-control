use crate::ui::theme::Bold as _;
use egui::{Color32, RichText, Rounding, Stroke, Ui};
use crate::model::{ClusterState, SelectedItem, VmPowerState};

pub struct ToolbarAction {
    pub add_server: bool,
    pub quick_connect: bool,
    pub disconnect: bool,
    pub new_vm: bool,
    pub new_storage: bool,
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
    multi: Option<&[String]>,
) -> ToolbarAction {
    let mut actions = ToolbarAction::default();
    let pve = state.is_proxmox();
    // Nothing connected: only connecting / adding a server makes sense
    let offline = state.is_offline();

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        if !crate::ui::theme::is_legacy() {
            ui.spacing_mut().button_padding = egui::vec2(9.0, 4.0);
        }

        // Connection status & primary connection buttons
        if !state.connected {
            let btn_connect = egui::Button::new(
                RichText::new("⚡ Connect Pool").size(13.0).bold().color(crate::ui::theme::rgb(0, 102, 204)),
            )
            .fill(tint(crate::ui::theme::rgb(230, 242, 255), btn_fill()))
            .stroke(Stroke::new(1.0_f32, tint(crate::ui::theme::rgb(140, 195, 250), btn_stroke())))
            .rounding(btn_rounding());

            if ui.add(btn_connect).on_hover_text("Connect to saved pool using permanent credentials").clicked() {
                actions.quick_connect = true;
            }
        } else {
            let btn_disconnect = egui::Button::new(
                RichText::new("🔌 Disconnect").size(13.0).color(crate::ui::theme::rgb(180, 50, 50)),
            )
            .fill(tint(crate::ui::theme::rgb(253, 242, 242), btn_fill()))
            .stroke(Stroke::new(1.0_f32, tint(crate::ui::theme::rgb(240, 180, 180), btn_stroke())))
            .rounding(btn_rounding());

            if ui.add(btn_disconnect).on_hover_text(format!("Disconnect active session ({})", state.connection_address)).clicked() {
                actions.disconnect = true;
            }
        }

        let btn_add_server = egui::Button::new(
            RichText::new("➕ Add / Edit Server...").size(13.0).color(crate::ui::theme::rgb(20, 30, 45)),
        )
        .fill(btn_fill())
        .stroke(Stroke::new(1.0_f32, btn_stroke()))
        .rounding(btn_rounding());

        if ui.add(btn_add_server).on_hover_text("Manage server connection profiles and permanent credentials").clicked() {
            actions.add_server = true;
        }

        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);

        let btn_new_vm = egui::Button::new(
            RichText::new("💻 New VM").size(13.0).color(crate::ui::theme::rgb(20, 30, 45)),
        )
        .fill(btn_fill())
        .stroke(Stroke::new(1.0_f32, btn_stroke()))
        .rounding(btn_rounding());

        if ui.add_enabled(!offline, btn_new_vm).clicked() {
            actions.new_vm = true;
        }

        let btn_new_sr = egui::Button::new(
            RichText::new("💾 New Storage").size(13.0).color(crate::ui::theme::rgb(20, 30, 45)),
        )
        .fill(btn_fill())
        .stroke(Stroke::new(1.0_f32, btn_stroke()))
        .rounding(btn_rounding());

        if ui.add_enabled(!pve && !offline, btn_new_sr).on_disabled_hover_text(if offline { "Disconnected" } else { crate::ui::PVE_NA }).clicked() {
            actions.new_storage = true;
        }

        // Delete / Remove button for selected Pool, Host, VM or SR
        let can_remove = !pve && !offline && matches!(selected, SelectedItem::Pool(_) | SelectedItem::Host(_) | SelectedItem::Vm(_) | SelectedItem::Sr(_));
        let btn_remove = egui::Button::new(
            RichText::new("🗑 Remove").size(13.0).color(if can_remove { crate::ui::theme::rgb(180, 35, 35) } else { disabled_text() }),
        )
        .fill(if can_remove { tint(crate::ui::theme::rgb(253, 242, 242), btn_fill()) } else { btn_fill() })
        .stroke(Stroke::new(1.0_f32, if can_remove { tint(crate::ui::theme::rgb(230, 180, 180), btn_stroke()) } else { btn_stroke() }))
        .rounding(btn_rounding());

        if ui.add_enabled(can_remove, btn_remove).clicked() {
            actions.remove_selected = true;
        }

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        // VM Power cycle buttons
        let (can_start, can_shutdown, can_reboot, can_suspend, can_resume) = if let Some(refs) = multi {
            // several VMs: an action is available when it applies to at least one of them
            let states: Vec<&VmPowerState> = state.vms.iter().filter(|v| refs.contains(&v.opaque_ref) && state.power_pending(&v.opaque_ref).is_none()).map(|v| &v.power_state).collect();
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
                        // a command is in progress: wait for its result (Force is in the VM menu)
                        _ if state.power_pending(vm_ref).is_some() => (false, false, false, false, false),
                        VmPowerState::Halted => (true, false, false, false, false),
                        VmPowerState::Running => (false, true, true, true, false),
                        VmPowerState::Suspended => (false, false, false, false, true),
                        VmPowerState::Paused => (false, true, true, false, true),
                    }
                } else {
                    (false, false, false, false, false)
                }
            }
            // a physical host: asks first, then empties it and shuts it down
            SelectedItem::Host(h) => {
                let known = !offline && state.hosts.iter().any(|x| &x.opaque_ref == h);
                (false, known, known, false, false)
            }
            _ => (false, false, false, false, false),
        } };
        let count = multi.map(|r| format!(" ({})", r.len())).unwrap_or_default();

        let btn = egui::Button::new(
            RichText::new(format!("▶ Start{}", count)).size(13.0).color(if can_start { crate::ui::theme::rgb(0, 140, 50) } else { disabled_text() }),
        )
        .fill(btn_fill())
        .stroke(Stroke::new(1.0_f32, btn_stroke()))
        .rounding(btn_rounding());

        if ui.add_enabled(can_start, btn).clicked() {
            actions.vm_start = true;
        }

        let btn = egui::Button::new(
            RichText::new(format!("⏹ Shut Down{}", count)).size(13.0).color(if can_shutdown { crate::ui::theme::rgb(180, 30, 30) } else { disabled_text() }),
        )
        .fill(btn_fill())
        .stroke(Stroke::new(1.0_f32, btn_stroke()))
        .rounding(btn_rounding());

        if ui.add_enabled(can_shutdown, btn).clicked() {
            actions.vm_shutdown = true;
        }

        let btn = egui::Button::new(
            RichText::new(format!("🔄 Reboot{}", count)).size(13.0).color(if can_reboot { crate::ui::theme::rgb(0, 100, 180) } else { disabled_text() }),
        )
        .fill(btn_fill())
        .stroke(Stroke::new(1.0_f32, btn_stroke()))
        .rounding(btn_rounding());

        if ui.add_enabled(can_reboot, btn).clicked() {
            actions.vm_reboot = true;
        }

        let btn = egui::Button::new(
            RichText::new("⏸ Suspend").size(13.0).color(if can_suspend { crate::ui::theme::rgb(180, 120, 0) } else { disabled_text() }),
        )
        .fill(btn_fill())
        .stroke(Stroke::new(1.0_f32, btn_stroke()))
        .rounding(btn_rounding());

        if ui.add_enabled(can_suspend, btn).clicked() {
            actions.vm_suspend = true;
        }

        let btn = egui::Button::new(
            RichText::new("▶ Resume").size(13.0).color(if can_resume { crate::ui::theme::rgb(0, 140, 50) } else { disabled_text() }),
        )
        .fill(btn_fill())
        .stroke(Stroke::new(1.0_f32, btn_stroke()))
        .rounding(btn_rounding());

        if ui.add_enabled(can_resume, btn).clicked() {
            actions.vm_resume = true;
        }

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        let btn_console = egui::Button::new(
            RichText::new("🖥 Console").size(13.0).color(crate::ui::theme::rgb(20, 30, 45)),
        )
        .fill(btn_fill())
        .stroke(Stroke::new(1.0_f32, btn_stroke()))
        .rounding(btn_rounding());

        if ui.add_enabled(!offline, btn_console).clicked() {
            actions.open_console = true;
        }

        ui.add_space(4.0);

        // On Proxmox only guest properties (name, description, vCPU) are supported
        let can_open_prop = !offline && !matches!(selected, SelectedItem::None) && (!pve || matches!(selected, SelectedItem::Vm(_)));
        let btn_props = egui::Button::new(
            RichText::new("⚙ Properties").size(13.0).color(if can_open_prop { crate::ui::theme::rgb(20, 30, 45) } else { disabled_text() }),
        )
        .fill(btn_fill())
        .stroke(Stroke::new(1.0_f32, btn_stroke()))
        .rounding(btn_rounding());

        if ui.add_enabled(can_open_prop, btn_props).on_hover_text("Open Properties dialog for selected object").clicked() {
            actions.open_properties = true;
        }
    });

    actions
}

// Toolbar buttons. Legacy: in its dark theme the mirrored light colours left them the
// same shade as the bar, with no visible border and very dim disabled labels.
fn btn_fill() -> Color32 {
    use crate::ui::theme;
    match (theme::is_legacy(), theme::is_dark()) {
        (false, _) => theme::tokens().surface,
        (true, true) => Color32::from_rgb(56, 66, 84),
        (true, false) => Color32::from_rgb(238, 241, 246),
    }
}
fn btn_stroke() -> Color32 {
    use crate::ui::theme;
    match (theme::is_legacy(), theme::is_dark()) {
        (false, _) => theme::tokens().border,
        (true, true) => Color32::from_rgb(98, 112, 136),
        (true, false) => Color32::from_rgb(205, 212, 222),
    }
}
fn disabled_text() -> Color32 {
    use crate::ui::theme;
    match (theme::is_legacy(), theme::is_dark()) {
        (false, _) => theme::tokens().muted,
        (true, true) => Color32::from_rgb(160, 168, 182),
        (true, false) => Color32::GRAY,
    }
}
fn btn_rounding() -> Rounding {
    if crate::ui::theme::is_legacy() { Rounding::same(3.0) } else { Rounding::same(14.0) }
}
/// Connecting, disconnecting and removing have a tint of their own only in Legacy.
fn tint(legacy: Color32, others: Color32) -> Color32 {
    if crate::ui::theme::is_legacy() { legacy } else { others }
}
