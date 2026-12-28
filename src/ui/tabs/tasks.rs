use crate::ui::theme::Bold as _;
use egui::{Color32, RichText, ScrollArea, Ui};
use crate::model::{ClusterState, TaskStatus};

#[derive(Clone, Debug, PartialEq)]
pub enum TasksAction {
    None,
    CancelTask(String),
}

pub fn render_tasks_tab(ui: &mut Ui, state: &ClusterState) -> TasksAction {
    let mut action = TasksAction::None;

    ScrollArea::vertical().show(ui, |ui| {
        ui.heading(RichText::new("XenAPI Active & Recent Tasks").size(15.0).color(crate::ui::theme::rgb(25, 35, 50)));
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(8.0);

        egui::Grid::new("tasks_table_grid")
            .num_columns(7)
            .spacing([18.0, 8.0])
            .striped(true)
            .show(ui, |ui| {
                ui.label(RichText::new("Task Name").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                ui.label(RichText::new("Description").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                ui.label(RichText::new("Status").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                ui.label(RichText::new("Progress").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                ui.label(RichText::new("Started").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                ui.label(RichText::new("Estimated end").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                ui.label(RichText::new("Action").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                ui.end_row();

                for task in &state.tasks {
                    ui.label(&task.name_label);
                    ui.label(&task.name_description);

                    let (status_text, status_color) = match task.status {
                        TaskStatus::Success => ("Success", crate::ui::theme::rgb(20, 160, 60)),
                        TaskStatus::Failure => ("Failure", crate::ui::theme::rgb(210, 45, 45)),
                        TaskStatus::Pending => ("Running", crate::ui::theme::rgb(0, 102, 204)),
                        TaskStatus::Cancelled => ("Cancelled", crate::ui::theme::map(Color32::GRAY)),
                    };
                    ui.colored_label(status_color, status_text);

                    let pb = egui::ProgressBar::new(task.progress)
                        .show_percentage()
                        .desired_width(110.0);
                    crate::ui::theme::progress(ui, pb);

                    let now = crate::model::now_unix();
                    match task.created_unix() {
                        Some(t) if now >= t => ui.label(format!("{} ago", crate::model::human_duration((now - t) as u64))).on_hover_text(&task.created),
                        _ => ui.label(&task.created),
                    };
                    if task.status == TaskStatus::Pending {
                        // Estimated from elapsed time and progress, like Xen Orchestra
                        match task.eta_from(now) {
                            Some(s) => ui.label(format!("in {}", crate::model::human_duration(s))),
                            None => ui.label(RichText::new("—").color(crate::ui::theme::map(Color32::GRAY))),
                        };
                        if ui.button("❌ Cancel").clicked() {
                            action = TasksAction::CancelTask(task.opaque_ref.clone());
                        }
                    } else {
                        ui.label("-");
                        ui.label("-");
                    }
                    ui.end_row();
                }
            });
    });

    action
}
