use crate::ui::theme::Bold as _;
use egui::{Color32, RichText, ScrollArea, Ui};
use crate::model::{ClusterState, TaskRecord, TaskStatus};
use std::cmp::Ordering;

#[derive(Clone, Debug, PartialEq)]
pub enum TasksAction {
    None,
    CancelTask(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SortBy {
    Name,
    Description,
    Status,
    Progress,
    Started,
    End,
}

/// Order of a task list, kept while the app runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TaskSort {
    pub by: SortBy,
    pub descending: bool,
}

impl Default for TaskSort {
    /// Newest first
    fn default() -> Self {
        TaskSort { by: SortBy::Started, descending: true }
    }
}

impl TaskSort {
    pub fn load(ui: &Ui, list: &str) -> Self {
        ui.data(|d| d.get_temp(egui::Id::new(("task_sort", list)))).unwrap_or_default()
    }

    /// Clickable column title: a click sorts by it, another one reverses the order.
    pub fn header(&mut self, ui: &mut Ui, list: &str, by: SortBy, title: &str) {
        let on = self.by == by;
        let text = if on { format!("{} {}", title, if self.descending { "⏷" } else { "⏶" }) } else { title.to_string() };
        let color = if on { crate::ui::theme::rgb(0, 90, 180) } else { crate::ui::theme::rgb(40, 50, 65) };
        let label = egui::Label::new(RichText::new(text).bold().color(color)).selectable(false).sense(egui::Sense::click());
        if ui.add(label).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            // the newest and the most advanced first, names from A
            self.descending = if on { !self.descending } else { matches!(by, SortBy::Started | SortBy::Progress) };
            self.by = by;
            ui.data_mut(|d| d.insert_temp(egui::Id::new(("task_sort", list)), *self));
        }
    }

    /// Tasks without the value (no start date, no estimate) stay last in both directions.
    pub fn apply(&self, tasks: &mut [&TaskRecord], now: i64) {
        fn known<T: Ord>(a: Option<T>, b: Option<T>, descending: bool) -> Ordering {
            match (a, b) {
                (Some(a), Some(b)) => if descending { b.cmp(&a) } else { a.cmp(&b) },
                (a, b) => b.is_some().cmp(&a.is_some()),
            }
        }
        let d = self.descending;
        let text = |s: &str| Some(s.to_lowercase()).filter(|s| !s.is_empty());
        tasks.sort_by(|a, b| {
            match self.by {
                SortBy::Name => known(text(&a.name_label), text(&b.name_label), d),
                SortBy::Description => known(text(&a.name_description), text(&b.name_description), d),
                SortBy::Status => known(Some(a.status.clone() as u8), Some(b.status.clone() as u8), d),
                SortBy::Progress => if d { b.progress.total_cmp(&a.progress) } else { a.progress.total_cmp(&b.progress) },
                SortBy::Started => known(a.created_unix(), b.created_unix(), d),
                SortBy::End => {
                    let end = |t: &TaskRecord| (t.status == TaskStatus::Pending).then(|| t.eta_from(now)).flatten();
                    known(end(a), end(b), d)
                }
            }
            // same value: a fixed order, so that rows do not jump at every refresh
            .then_with(|| a.name_label.cmp(&b.name_label))
            .then_with(|| a.opaque_ref.cmp(&b.opaque_ref))
        });
    }
}

/// Running and shown as 0%. Never on Proxmox: it does not tell the progress of its tasks.
pub fn is_idle(state: &ClusterState, task: &TaskRecord) -> bool {
    task.status == TaskStatus::Pending && task.progress < 0.01 && !state.is_proxmox()
}

/// The "hide" option, with how many tasks it leaves out.
pub fn hide_idle_checkbox(ui: &mut Ui, hide: &mut bool, idle: usize) {
    let text = if *hide && idle > 0 { format!("Hide tasks at 0% ({} hidden)", idle) } else { "Hide tasks at 0%".to_string() };
    crate::ui::theme::checkbox(ui, hide, text)
        .on_hover_text("They keep running on the server. Proxmox tasks are always listed: Proxmox does not tell their progress.");
}

/// `hide_idle`: leave out the running tasks still at 0%.
pub fn render_tasks_tab(ui: &mut Ui, state: &ClusterState, hide_idle: &mut bool) -> TasksAction {
    let mut action = TasksAction::None;

    ScrollArea::vertical().show(ui, |ui| {
        ui.heading(RichText::new("XenAPI Active & Recent Tasks").size(15.0).color(crate::ui::theme::rgb(25, 35, 50)));
        ui.add_space(4.0);
        hide_idle_checkbox(ui, hide_idle, state.tasks.iter().filter(|t| is_idle(state, t)).count());
        ui.separator();
        ui.add_space(8.0);

        egui::Grid::new("tasks_table_grid")
            .num_columns(7)
            .spacing([18.0, 8.0])
            .striped(true)
            .show(ui, |ui| {
                let mut sort = TaskSort::load(ui, "tab");
                sort.header(ui, "tab", SortBy::Name, "Task Name");
                sort.header(ui, "tab", SortBy::Description, "Description");
                sort.header(ui, "tab", SortBy::Status, "Status");
                sort.header(ui, "tab", SortBy::Progress, "Progress");
                sort.header(ui, "tab", SortBy::Started, "Started");
                sort.header(ui, "tab", SortBy::End, "Estimated end");
                ui.label(RichText::new("Action").bold().color(crate::ui::theme::rgb(40, 50, 65)));
                ui.end_row();

                let mut tasks: Vec<&TaskRecord> = state.tasks.iter().filter(|t| !*hide_idle || !is_idle(state, t)).collect();
                sort.apply(&mut tasks, crate::model::now_unix());
                for task in tasks {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_tasks() {
        let mut s = ClusterState::mock_cluster();
        let mut t = s.tasks[0].clone();
        t.status = TaskStatus::Pending;
        t.progress = 0.004;
        assert!(is_idle(&s, &t));
        t.progress = 0.02;
        assert!(!is_idle(&s, &t));
        t.progress = 0.0;
        t.status = TaskStatus::Failure;
        assert!(!is_idle(&s, &t), "a failure stays listed");
        t.status = TaskStatus::Pending;
        s.pool.backend = "proxmox".into();
        assert!(!is_idle(&s, &t));
    }

    #[test]
    fn sorting() {
        let task = |name: &str, progress, created: &str| TaskRecord { opaque_ref: name.into(), name_label: name.into(), name_description: String::new(), status: TaskStatus::Pending, progress, created: created.into(), eta_seconds: 0 };
        // ends in: b 100 s, a 900 s, C unknown
        let all = [task("b", 0.5, "900"), task("C", 0.0, ""), task("a", 0.1, "900"), task("d", 0.2, "500")];
        let order = |by, descending| {
            let mut v: Vec<&TaskRecord> = all.iter().collect();
            TaskSort { by, descending }.apply(&mut v, 1000);
            v.iter().map(|t| t.name_label.as_str()).collect::<String>()
        };
        assert_eq!((order(SortBy::Name, false), order(SortBy::Name, true)), ("abCd".into(), "dCba".into()));
        assert_eq!((order(SortBy::Progress, true), order(SortBy::Progress, false)), ("bdaC".into(), "Cadb".into()));
        // unknown values last, both ways
        assert_eq!((order(SortBy::Started, true), order(SortBy::Started, false)), ("abdC".into(), "dabC".into()));
        assert_eq!((order(SortBy::End, false), order(SortBy::End, true)), ("badC".into(), "dabC".into()));
    }
}
