use crate::ui::theme::Bold as _;
use egui::{RichText, Ui};
use super::tabs::tasks::{hide_idle_checkbox, is_idle, SortBy, TaskSort};
use crate::model::{ClusterState, TaskRecord, TaskStatus, VmPowerState};

/// Running tasks, without those still at 0% when `hide_idle`.
fn active_tasks(state: &ClusterState, hide_idle: bool) -> impl Iterator<Item = &TaskRecord> {
    state.tasks.iter().filter(move |t| t.status == TaskStatus::Pending && !(hide_idle && is_idle(state, t)))
}

pub fn task_list_id() -> egui::Id {
    egui::Id::new("status_bar_task_list")
}

/// Running tasks of every connected pool, with their progress.
fn task_list(ui: &mut Ui, pools: &[&ClusterState], hide_idle: &mut bool) {
    ui.set_min_width(440.0);
    let grey = crate::ui::theme::rgb(80, 90, 105);
    let idle: usize = pools.iter().map(|p| p.tasks.iter().filter(|t| is_idle(p, t)).count()).sum();
    let total: usize = pools.iter().map(|p| active_tasks(p, false).count()).sum();
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("Active tasks: {}", total)).bold().size(13.0));
        ui.add_space(12.0);
        hide_idle_checkbox(ui, hide_idle, idle);
    });
    let hide = *hide_idle;
    ui.separator();
    if total == 0 {
        ui.label(RichText::new("No active background tasks").size(12.0).color(grey));
        return;
    }
    let mut sort = TaskSort::load(ui, "bar");
    ui.horizontal(|ui| {
        ui.label(RichText::new("Sort by:").size(12.0).color(grey));
        for (by, title) in [(SortBy::Name, "Name"), (SortBy::Started, "Started"), (SortBy::End, "Estimated end"), (SortBy::Progress, "Progress")] {
            sort.header(ui, "bar", by, title);
        }
    });
    ui.add_space(4.0);
    let now = crate::model::now_unix();
    egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
        for pool in pools.iter().filter(|p| active_tasks(p, hide).next().is_some()) {
            if pools.len() > 1 {
                ui.add_space(2.0);
                ui.label(RichText::new(&pool.pool.name_label).bold().size(12.0).color(crate::ui::theme::rgb(0, 90, 180)));
            }
            let mut tasks: Vec<&TaskRecord> = active_tasks(pool, hide).collect();
            sort.apply(&mut tasks, now);
            for task in tasks {
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(egui::vec2(270.0, 30.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(270.0);
                        ui.add(egui::Label::new(RichText::new(&task.name_label).size(12.0)).truncate());
                        let mut about: Vec<String> = Vec::new();
                        if !task.name_description.is_empty() {
                            about.push(task.name_description.clone());
                        }
                        if let Some(t) = task.created_unix().filter(|t| now >= *t) {
                            about.push(format!("started {} ago", crate::model::human_duration((now - t) as u64)));
                        }
                        if let Some(s) = task.eta_from(now) {
                            about.push(format!("ends in {}", crate::model::human_duration(s)));
                        }
                        ui.add(egui::Label::new(RichText::new(about.join(" · ")).size(11.0).color(grey)).truncate());
                    });
                    crate::ui::theme::progress(ui, egui::ProgressBar::new(task.progress).show_percentage().desired_width(140.0));
                });
                ui.add_space(4.0);
            }
        }
    });
}

/// `others`: the connected pools that are not shown in the detail tabs.
/// `hide_idle`: leave out the running tasks still at 0%.
pub fn render_status_bar(ui: &mut Ui, state: &ClusterState, others: &[&ClusterState], hide_idle: &mut bool) {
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

        // Active task progress; a click lists the tasks of every pool
        let mut pools = vec![state];
        pools.extend(others.iter().copied().filter(|p| !p.is_placeholder()));
        let mut tasks = pools.iter().flat_map(|p| active_tasks(p, *hide_idle));
        let first = tasks.next();
        let more = tasks.count();
        let hidden = if *hide_idle { pools.iter().map(|p| p.tasks.iter().filter(|t| is_idle(p, t)).count()).sum() } else { 0 };
        let area = ui.scope(|ui| {
            if let Some(task) = first {
                if !state.power_ops.is_empty() {
                    // the line above takes the room
                    ui.label(RichText::new(format!("Tasks: {}", more + 1)).bold().size(12.0).color(crate::ui::theme::rgb(30, 40, 55)));
                } else {
                    ui.label(RichText::new(format!("Task: {}", task.name_label)).bold().size(12.0).color(crate::ui::theme::rgb(30, 40, 55)));
                    let progress_bar = egui::ProgressBar::new(task.progress)
                        .show_percentage()
                        .desired_width(120.0);
                    crate::ui::theme::progress(ui, progress_bar);
                    if let Some(s) = task.eta_from(crate::model::now_unix()) {
                        ui.label(RichText::new(format!("(ends in {})", crate::model::human_duration(s))).size(11.5).color(crate::ui::theme::rgb(80, 90, 105)));
                    }
                    if more > 0 {
                        ui.label(RichText::new(format!("+{}", more)).bold().size(12.0).color(crate::ui::theme::rgb(0, 90, 180)));
                    }
                }
            } else if state.power_ops.is_empty() {
                let text = if hidden > 0 { format!("Tasks at 0%: {} hidden", hidden) } else { "No active background tasks".to_string() };
                ui.label(RichText::new(text).size(12.0).color(crate::ui::theme::rgb(120, 130, 145)));
            }
            ui.label(RichText::new("⏶").size(11.0).color(crate::ui::theme::rgb(80, 90, 105)));
        });
        // added after the labels, so it gets the click instead of them
        let resp = ui.interact(area.response.rect.expand2(egui::vec2(4.0, 5.0)), ui.id().with("tasks"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            ui.memory_mut(|m| m.toggle_popup(task_list_id()));
        }
        egui::popup_above_or_below_widget(ui, task_list_id(), &resp, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClickOutside, |ui| task_list(ui, &pools, hide_idle));

        // not over the tasks, with a large text or a narrow window
        if ui.available_width() < 270.0 {
            return;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(format!("{} v{}", crate::branding::PRODUCT_NAME, crate::branding::VERSION)).size(11.5).color(crate::ui::theme::rgb(100, 110, 125)));
            if let Some(tex) = crate::branding::mark_texture(ui.ctx()) {
                ui.add(egui::Image::new(&tex).fit_to_exact_size(egui::vec2(14.0, 14.0)));
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos + t.galley.size() / 2.0)),
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
            _ => {}
        }
    }

    #[test]
    fn a_click_lists_the_tasks_of_every_pool() {
        let mut a = ClusterState::mock_cluster();
        let task = |name: &str, status| TaskRecord { opaque_ref: name.into(), name_label: name.into(), name_description: String::new(), status, progress: 0.4, created: String::new(), eta_seconds: 0 };
        a.tasks = vec![task("export-a", TaskStatus::Pending), task("import-a", TaskStatus::Pending), task("old-a", TaskStatus::Success)];
        a.power_ops.clear();
        let mut b = ClusterState::mock_cluster();
        b.pool.name_label = "Second pool".into();
        b.tasks = vec![task("copy-b", TaskStatus::Pending)];
        a.tasks.push(TaskRecord { progress: 0.0, ..task("idle-a", TaskStatus::Pending) });
        let hide = std::cell::RefCell::new(false);
        let ctx = egui::Context::default();
        let frame = |events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1300.0, 700.0))), events, focused: true, ..Default::default() };
            let out = ctx.run(input, |ctx| {
                egui::TopBottomPanel::bottom("bar").show(ctx, |ui| render_status_bar(ui, &a, &[&b], &mut hide.borrow_mut()));
            });
            let mut t = Vec::new();
            out.shapes.iter().for_each(|c| texts(&c.shape, &mut t));
            t
        };
        frame(vec![]);
        let closed = frame(vec![]);
        assert!(closed.iter().any(|t| t.0 == "+3") && !closed.iter().any(|t| t.0 == "copy-b"));
        let pos = closed.iter().find(|t| t.0 == "Task: export-a").unwrap().1;
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for ev in [egui::Event::PointerMoved(pos), button(true), button(false)] {
            frame(vec![ev]);
        }
        frame(vec![]);
        let open = frame(vec![]);
        for name in ["Active tasks: 4", "idle-a", "export-a", "import-a", "Second pool", "copy-b"] {
            assert!(open.iter().any(|t| t.0 == name), "{name}");
        }
        assert!(!open.iter().any(|t| t.0 == "old-a"), "finished tasks are not listed");
        // a click on "Name" sorts and leaves the list open, another one reverses it
        let y = |t: &[(String, egui::Pos2)], name: &str| t.iter().filter(|x| x.0 == name).map(|x| x.1.y).fold(f32::MAX, f32::min);
        for (title, a_first) in [("Name", true), ("Name ⏶", false)] {
            let pos = frame(vec![]).iter().find(|t| t.0 == title).unwrap().1;
            let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            for ev in [egui::Event::PointerMoved(pos), button(true), button(false)] {
                frame(vec![ev]);
            }
            let t = frame(vec![]);
            assert_eq!(y(&t, "export-a") < y(&t, "import-a"), a_first, "{title}");
        }
        // the option leaves out the tasks at 0%, in the bar too
        let pos = frame(vec![]).iter().find(|t| t.0 == "Hide tasks at 0%").unwrap().1;
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for ev in [egui::Event::PointerMoved(pos), button(true), button(false)] {
            frame(vec![ev]);
        }
        let t = frame(vec![]);
        assert!(*hide.borrow() && t.iter().any(|t| t.0 == "+2") && t.iter().any(|t| t.0 == "Hide tasks at 0% (1 hidden)"));
        assert!(!t.iter().any(|t| t.0 == "idle-a"));
    }
}
