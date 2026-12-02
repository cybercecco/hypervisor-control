use egui::{Color32, RichText, ScrollArea, Ui};
use crate::model::ClusterState;

pub fn render_history_tab(ui: &mut Ui, state: &ClusterState) {
    ScrollArea::vertical().show(ui, |ui| {
        ui.heading(RichText::new("Event History & Audit Log").size(15.0).color(Color32::from_rgb(25, 35, 50)));
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(8.0);

        egui::Grid::new("history_table_grid")
            .num_columns(4)
            .spacing([20.0, 8.0])
            .striped(true)
            .show(ui, |ui| {
                ui.label(RichText::new("Timestamp").strong().color(Color32::from_rgb(40, 50, 65)));
                ui.label(RichText::new("Level").strong().color(Color32::from_rgb(40, 50, 65)));
                ui.label(RichText::new("Source").strong().color(Color32::from_rgb(40, 50, 65)));
                ui.label(RichText::new("Description").strong().color(Color32::from_rgb(40, 50, 65)));
                ui.end_row();

                for event in &state.events {
                    ui.label(&event.timestamp);

                    let (lvl_icon, lvl_color) = match event.level {
                        "ERROR" => ("🔴 ERROR", Color32::from_rgb(210, 45, 45)),
                        "WARN" => ("⏺ WARN", Color32::from_rgb(215, 155, 10)),
                        "SUCCESS" => ("⏺ SUCCESS", Color32::from_rgb(20, 160, 60)),
                        _ => ("🔵 INFO", Color32::from_rgb(0, 102, 204)),
                    };
                    ui.colored_label(lvl_color, lvl_icon);
                    ui.label(&event.source);
                    ui.label(&event.description);
                    ui.end_row();
                }
            });
    });
}
