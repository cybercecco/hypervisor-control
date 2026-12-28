use crate::ui::theme::Bold as _;
use egui::{RichText, ScrollArea, Ui};
use crate::model::ClusterState;

pub fn render_history_tab(ui: &mut Ui, state: &ClusterState) {
    ScrollArea::vertical().show(ui, |ui| {
        ui.heading(RichText::new("Event History & Audit Log").size(15.0).color(crate::ui::theme::rgb(25, 35, 50)));
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(8.0);

        egui::Grid::new("history_table_grid")
            .num_columns(4)
            .spacing([20.0, 8.0])
            .striped(true)
            .show(ui, |ui| {
                ui.label(RichText::new("Timestamp").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                ui.label(RichText::new("Level").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                ui.label(RichText::new("Source").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                ui.label(RichText::new("Description").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                ui.end_row();

                for event in &state.events {
                    ui.label(&event.timestamp);

                    let (lvl_icon, lvl_color) = match event.level {
                        "ERROR" => ("🔴 ERROR", crate::ui::theme::rgb(210, 45, 45)),
                        "WARN" => ("⏺ WARN", crate::ui::theme::rgb(215, 155, 10)),
                        "SUCCESS" => ("⏺ SUCCESS", crate::ui::theme::rgb(20, 160, 60)),
                        _ => ("🔵 INFO", crate::ui::theme::rgb(0, 102, 204)),
                    };
                    ui.colored_label(lvl_color, lvl_icon);
                    ui.label(&event.source);
                    ui.label(&event.description);
                    ui.end_row();
                }
            });
    });
}
