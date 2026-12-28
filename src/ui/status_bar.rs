use crate::ui::theme::Bold as _;
use egui::{RichText, Ui};
use crate::model::{ClusterState, TaskStatus, VmPowerState};

pub fn render_status_bar(ui: &mut Ui, state: &ClusterState) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;

        // Nothing connected: only that
        if state.is_placeholder() {
            ui.label(RichText::new("🔴 Disconnected").bold().size(12.0).color(crate::ui::theme::rgb(210, 40, 40)));
            return;
        }

        // Connection Indicator
        let (conn_text, conn_color) = if state.login_refused.is_some() {
            ("🔴 Disconnected — login refused, connect again", crate::ui::theme::rgb(210, 40, 40))
        } else if state.link_lost.is_some() {
            ("🔴 Disconnected — not reachable, retrying", crate::ui::theme::rgb(210, 40, 40))
        } else if state.connected {
            if state.is_slave_redirected {
                ("⚡ Master Redirected", crate::ui::theme::rgb(200, 140, 0))
            } else {
                ("⏺ Connected", crate::ui::theme::rgb(20, 150, 50))
            }
        } else {
            ("🔴 Disconnected", crate::ui::theme::rgb(210, 40, 40))
        };

        ui.label(RichText::new(conn_text).bold().size(12.0).color(conn_color));
        ui.label(RichText::new(&state.connection_address).size(12.0).color(crate::ui::theme::rgb(80, 90, 105)));

        ui.separator();

        let host_count = state.hosts.len();
        let running_vms = state.vms.iter().filter(|v| v.power_state == VmPowerState::Running).count();
        let total_vms = state.vms.len();

        ui.label(RichText::new(format!("Hosts: {}", host_count)).size(12.0).color(crate::ui::theme::rgb(50, 60, 75)));
        ui.label(RichText::new(format!("VMs: {} running / {} total", running_vms, total_vms)).size(12.0).color(crate::ui::theme::rgb(50, 60, 75)));

        ui.separator();

        // Power commands given here: how far they are
        let name = |r: &str| state.vms.iter().find(|v| v.opaque_ref == r).map(|v| v.name_label.as_str()).unwrap_or("VM");
        let pending: Vec<_> = state.power_ops.iter().filter(|(_, o)| o.is_pending()).collect();
        let failed = state.power_ops.iter().filter(|(_, o)| !o.is_pending()).max_by_key(|(_, o)| o.changed);
        if !pending.is_empty() {
            let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.5, crate::ui::theme::pending_blink(ui));
            let text = match pending.as_slice() {
                [(r, op)] => format!("{} — {}", name(r), op.describe()),
                many => format!("{} VM power commands in progress", many.len()),
            };
            ui.label(RichText::new(text).bold().size(12.0).color(crate::ui::theme::rgb(150, 100, 0)));
            ui.separator();
        } else if let Some((r, op)) = failed {
            let full = format!("{} — {}", name(r), op.describe());
            let short: String = if full.chars().count() > 90 { full.chars().take(89).chain(['…']).collect() } else { full.clone() };
            ui.label(RichText::new(short).bold().size(12.0).color(crate::ui::theme::rgb(200, 40, 40))).on_hover_text(full);
            ui.separator();
        }

        // Active task progress
        let active_task = state.tasks.iter().find(|t| t.status == TaskStatus::Pending);
        if !state.power_ops.is_empty() {
            // the line above takes the room
        } else if let Some(task) = active_task {
            ui.label(RichText::new(format!("Task: {}", task.name_label)).bold().size(12.0).color(crate::ui::theme::rgb(30, 40, 55)));
            let progress_bar = egui::ProgressBar::new(task.progress)
                .show_percentage()
                .desired_width(120.0);
            crate::ui::theme::progress(ui, progress_bar);
            if let Some(s) = task.eta_from(crate::model::now_unix()) {
                ui.label(RichText::new(format!("(ends in {})", crate::model::human_duration(s))).size(11.5).color(crate::ui::theme::rgb(80, 90, 105)));
            }
        } else {
            ui.label(RichText::new("No active background tasks").size(12.0).color(crate::ui::theme::rgb(120, 130, 145)));
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(format!("{} v{}", crate::branding::PRODUCT_NAME, crate::branding::VERSION)).size(11.5).color(crate::ui::theme::rgb(100, 110, 125)));
            if let Some(tex) = crate::branding::mark_texture(ui.ctx()) {
                ui.add(egui::Image::new(&tex).fit_to_exact_size(egui::vec2(14.0, 14.0)));
            }
        });
    });
}
