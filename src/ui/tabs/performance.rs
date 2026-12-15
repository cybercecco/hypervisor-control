
use std::collections::HashMap;
use egui::{Color32, FontId, Pos2, Rect, RichText, Rounding, ScrollArea, Stroke, Ui, Vec2};
use crate::model::{ClusterState, SelectedItem, VmPowerState};
use crate::xenapi::rrd::{self, RrdPoint};
use crate::xenapi::XenCommand;

/// Seconds between two RRD requests while the tab is visible (fast windows).
/// Refresh periods offered in the Performance tab (0 = automatic).
/// RRD samples are 5 s apart at best, so faster refresh adds nothing.
const REFRESH_CHOICES: [u64; 6] = [0, 5, 10, 30, 60, 300];
const POLL_SECS: u64 = 10;
/// The 1-hour archive only changes once an hour: poll the 24 h window less often.
const POLL_SECS_SLOW: u64 = 60;

/// Time range selection for the performance charts
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeRange {
    Last10Minutes,
    Last1Hour,
    Last2Hours,
    Last24Hours,
}

impl TimeRange {
    pub fn duration_seconds(&self) -> u64 {
        match self {
            TimeRange::Last10Minutes => 600,
            TimeRange::Last1Hour => 3600,
            TimeRange::Last2Hours => 7200,
            TimeRange::Last24Hours => 86400,
        }
    }

    pub fn short_label(&self) -> &'static str {
        match self {
            TimeRange::Last10Minutes => "10 Min",
            TimeRange::Last1Hour => "1 Hour",
            TimeRange::Last2Hours => "2 Hours",
            TimeRange::Last24Hours => "24 Hours",
        }
    }
}

/// State for the Performance tab
#[derive(Debug, Clone)]
pub struct PerformanceTabState {
    pub selected_range: TimeRange,
    /// RRD rows per "<target>@<interval>", replaced on every answer.
    pub series_map: HashMap<String, Vec<RrdPoint>>,
    /// Last request per series key (also guards against overlapping requests)
    pending: HashMap<String, std::time::Instant>,
    last_ok: HashMap<String, std::time::Instant>,
    pub error: Option<String>,
    pub show_cpu: bool,
    pub show_memory: bool,
    pub show_network: bool,
    pub show_disk: bool,
    pub auto_refresh: bool,
    /// Refresh period in seconds; 0 = automatic (by time span)
    pub refresh_secs: u64,
}

impl Default for PerformanceTabState {
    fn default() -> Self {
        Self {
            selected_range: TimeRange::Last10Minutes,
            series_map: HashMap::new(),
            pending: HashMap::new(),
            last_ok: HashMap::new(),
            error: None,
            show_cpu: true,
            show_memory: true,
            show_network: true,
            show_disk: true,
            auto_refresh: true,
            refresh_secs: 0,
        }
    }
}

impl PerformanceTabState {
    /// Store the answer of an `RrdFetch`.
    pub fn apply_rrd(&mut self, key: &str, interval: u64, points: &Result<Vec<RrdPoint>, String>) {
        let skey = format!("{}@{}", key, interval);
        self.pending.remove(&skey);
        match points {
            Ok(p) => {
                self.series_map.insert(skey.clone(), p.clone());
                self.last_ok.insert(skey, std::time::Instant::now());
                self.error = None;
            }
            Err(e) => {
                // wait a full poll period before retrying
                self.last_ok.insert(skey, std::time::Instant::now());
                self.error = Some(e.clone());
            }
        }
    }
}

/// Render the performance tab from the host's RRD. Returns a request for the worker when due.
pub fn render_performance_tab(
    ui: &mut Ui,
    state: &ClusterState,
    selected: &SelectedItem,
    perf_state: &mut PerformanceTabState,
) -> Option<XenCommand> {
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let range_secs = perf_state.selected_range.duration_seconds();
    let interval = rrd::interval_for_range(range_secs);

    // Target: (key, name, kind, uuid, is_host, host serving the RRD, memory total fallback)
    let master_addr = state.hosts.iter().find(|h| h.is_master).or(state.hosts.first()).map(|h| h.address.clone()).unwrap_or_default();
    let target: Option<(String, String, &str, String, bool, String)> = match selected {
        SelectedItem::Vm(r) => state.vms.iter().find(|vm| &vm.opaque_ref == r).map(|v| {
            let addr = state.hosts.iter().find(|h| h.opaque_ref == v.host_ref).map(|h| h.address.clone()).unwrap_or_else(|| master_addr.clone());
            (format!("vm_{}", v.uuid), v.name_label.clone(), if v.is_container() { "Container" } else { "Virtual Machine" }, v.uuid.clone(), false, addr)
        }),
        SelectedItem::Host(r) => state.hosts.iter().find(|h| &h.opaque_ref == r).map(|h| {
            (format!("host_{}", h.uuid), h.name_label.clone(), "Physical Host", h.uuid.clone(), true, h.address.clone())
        }),
        _ => None,
    };

    let Some((key, name, kind, uuid, is_host, addr)) = target else {
        ui.add_space(12.0);
        ui.label("Select a host or a virtual machine to see its performance.");
        return None;
    };

    let skey = format!("{}@{}", key, interval);
    let poll = match perf_state.refresh_secs {
        0 if interval >= 3600 => POLL_SECS_SLOW,
        0 => POLL_SECS,
        n => n,
    };
    let in_flight = perf_state.pending.get(&skey).map(|t| t.elapsed().as_secs() < 30).unwrap_or(false);
    let due = perf_state.last_ok.get(&skey).map(|t| t.elapsed().as_secs() >= poll).unwrap_or(true);
    let mut request = None;
    if !in_flight && (due && (perf_state.auto_refresh || !perf_state.series_map.contains_key(&skey))) && !addr.is_empty() && !uuid.is_empty() {
        perf_state.pending.insert(skey.clone(), std::time::Instant::now());
        // last_ok is only advanced by an answer; failures retry after the 30 s guard
        request = Some(XenCommand::RrdFetch {
            key: key.clone(),
            host_address: addr,
            uuid,
            is_host,
            start: now_secs.saturating_sub(range_secs + 30),
            interval,
        });
    }
    if perf_state.auto_refresh {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
    }

    let powered_off = matches!(selected, SelectedItem::Vm(r) if state.vms.iter().any(|v| &v.opaque_ref == r && v.power_state != VmPowerState::Running));
    let series: Vec<RrdPoint> = perf_state.series_map.get(&skey).cloned().unwrap_or_default();

    ScrollArea::vertical().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.heading(RichText::new("📊 Performance").size(16.0).color(crate::ui::theme::rgb(0, 102, 204)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if perf_state.auto_refresh {
                    ui.colored_label(crate::ui::theme::rgb(0, 160, 40), format!("⏺ LIVE (RRD, every {}s)", poll));
                } else {
                    ui.colored_label(crate::ui::theme::rgb(200, 120, 0), "⏸ PAUSED");
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Target: {} ({})", name, kind)).strong().size(13.0));
            ui.separator();
            ui.label(RichText::new(format!("Samples: {} (step {}s)", series.len(), interval)).color(crate::ui::theme::rgb(90, 100, 110)).size(11.0));
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.label(RichText::new("Time Span:").strong());
            for r in [TimeRange::Last10Minutes, TimeRange::Last1Hour, TimeRange::Last2Hours, TimeRange::Last24Hours] {
                let is_selected = perf_state.selected_range == r;
                let bg = if is_selected { crate::ui::theme::rgb(0, 102, 204) } else { crate::ui::theme::rgb(230, 235, 242) };
                let fg = if is_selected { crate::ui::theme::map(Color32::WHITE) } else { crate::ui::theme::rgb(40, 50, 60) };
                let btn = egui::Button::new(RichText::new(r.short_label()).strong().color(fg)).fill(bg).rounding(Rounding::same(4.0));
                if ui.add(btn).clicked() {
                    perf_state.selected_range = r;
                }
            }
            ui.add_space(16.0);
            ui.separator();
            ui.add_space(16.0);
            ui.label(RichText::new("Graphs:").strong());
            ui.checkbox(&mut perf_state.show_cpu, "CPU");
            ui.checkbox(&mut perf_state.show_memory, "Memory");
            ui.checkbox(&mut perf_state.show_network, "Network");
            ui.checkbox(&mut perf_state.show_disk, "Disk");
            ui.checkbox(&mut perf_state.auto_refresh, "Auto-refresh");
            ui.add_enabled_ui(perf_state.auto_refresh, |ui| {
                let label = |n: u64| match n {
                    0 => format!("Auto ({}s)", poll),
                    n if n < 60 => format!("{}s", n),
                    n => format!("{} min", n / 60),
                };
                egui::ComboBox::from_id_salt("perf_refresh_secs")
                    .selected_text(label(perf_state.refresh_secs))
                    .width(90.0)
                    .show_ui(ui, |ui| {
                        for n in REFRESH_CHOICES {
                            ui.selectable_value(&mut perf_state.refresh_secs, n, label(n));
                        }
                    })
                    .response
                    .on_hover_text("How often the graphs ask the host for new samples");
            });
        });
        ui.add_space(8.0);

        if let Some(e) = &perf_state.error {
            ui.colored_label(crate::ui::theme::rgb(200, 40, 40), format!("RRD request failed: {}", e));
        }
        if series.is_empty() {
            let msg = if powered_off { "VM is not running: no metrics." } else { "Waiting for metrics from the server..." };
            ui.colored_label(crate::ui::theme::rgb(200, 100, 0), msg);
            return;
        }

        let end = series.last().map(|p| p.t).unwrap_or(now_secs);
        let ts: Vec<u64> = series.iter().map(|p| p.t).collect();
        const GB: f32 = 1024.0 * 1024.0 * 1024.0;
        if perf_state.show_cpu {
            let v: Vec<f32> = series.iter().map(|p| p.cpu_pct).collect();
            render_chart(ui, "CPU Utilization (%)", "%", 100.0, crate::ui::theme::rgb(0, 160, 240), &ts, &v, range_secs, end);
            ui.add_space(14.0);
        }
        if perf_state.show_memory {
            let v: Vec<f32> = series.iter().map(|p| p.mem_used_bytes / GB).collect();
            let total = series.iter().map(|p| p.mem_total_bytes / GB).fold(0.0_f32, f32::max).max(1.0);
            render_chart(ui, "Memory Used (GB)", " GB", total, crate::ui::theme::rgb(180, 110, 240), &ts, &v, range_secs, end);
            ui.add_space(14.0);
        }
        if perf_state.show_network {
            let v: Vec<f32> = series.iter().map(|p| p.net_mb).collect();
            render_chart(ui, "Network Throughput (MB/s) [RX + TX]", " MB/s", auto_top(&v), crate::ui::theme::rgb(40, 200, 120), &ts, &v, range_secs, end);
            ui.add_space(14.0);
        }
        if perf_state.show_disk {
            let v: Vec<f32> = series.iter().map(|p| p.disk_mb).collect();
            render_chart(ui, "Disk I/O Throughput (MB/s) [Read + Write]", " MB/s", auto_top(&v), crate::ui::theme::rgb(240, 160, 40), &ts, &v, range_secs, end);
            ui.add_space(14.0);
        }
    });
    request
}

fn auto_top(v: &[f32]) -> f32 {
    let m = v.iter().copied().filter(|x| x.is_finite()).fold(0.0_f32, f32::max);
    (m * 1.25).max(1.0)
}

#[allow(clippy::too_many_arguments)]
fn render_chart(
    ui: &mut Ui,
    title: &str,
    unit: &str,
    max_val: f32,
    color: Color32,
    ts: &[u64],
    vals: &[f32],
    range_secs: u64,
    end: u64,
) {
    // Charts are dark in both themes
    let _keep_colors = crate::ui::theme::keep();
    let finite: Vec<f32> = vals.iter().copied().filter(|v| v.is_finite()).collect();
    let (cur, min, max, avg) = if finite.is_empty() {
        (0.0, 0.0, 0.0, 0.0)
    } else {
        (
            vals.iter().rev().copied().find(|v| v.is_finite()).unwrap_or(0.0),
            finite.iter().copied().fold(f32::INFINITY, f32::min),
            finite.iter().copied().fold(f32::NEG_INFINITY, f32::max),
            finite.iter().sum::<f32>() / finite.len() as f32,
        )
    };

    egui::Frame::default()
        .fill(crate::ui::theme::rgb(248, 250, 252))
        .stroke(Stroke::new(1.0_f32, crate::ui::theme::rgb(215, 225, 235)))
        .rounding(Rounding::same(6.0))
        .inner_margin(egui::Margin::same(10.0))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).strong().size(13.0).color(crate::ui::theme::rgb(25, 35, 45)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    stat_badge(ui, "Current", format!("{:.1}{}", cur, unit), crate::ui::theme::rgb(0, 102, 204));
                    stat_badge(ui, "Peak", format!("{:.1}{}", max, unit), crate::ui::theme::rgb(200, 40, 40));
                    stat_badge(ui, "Avg", format!("{:.1}{}", avg, unit), crate::ui::theme::rgb(60, 70, 80));
                    stat_badge(ui, "Min", format!("{:.1}{}", min, unit), crate::ui::theme::rgb(90, 100, 110));
                });
            });
            ui.add_space(6.0);

            let width = ui.available_width().max(300.0);
            let height = 135.0;
            let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), egui::Sense::hover());
            let painter = ui.painter_at(rect);

            painter.rect_filled(rect, 4.0, crate::ui::theme::rgb(20, 22, 28));
            painter.rect_stroke(rect, 4.0, Stroke::new(1.0_f32, crate::ui::theme::rgb(45, 50, 62)));

            let plot = Rect::from_min_max(
                Pos2::new(rect.min.x + 6.0, rect.min.y + 8.0),
                Pos2::new(rect.max.x - 8.0, rect.max.y - 18.0),
            );

            for i in 0..=4 {
                let y = plot.max.y - plot.height() * (i as f32 / 4.0);
                painter.line_segment([Pos2::new(plot.min.x, y), Pos2::new(plot.max.x, y)], Stroke::new(0.5_f32, crate::ui::theme::rgb(38, 43, 54)));
                if i > 0 {
                    painter.text(
                        Pos2::new(plot.min.x + 2.0, y - 1.0),
                        egui::Align2::LEFT_BOTTOM,
                        format!("{:.0}{}", max_val * (i as f32 / 4.0), unit),
                        FontId::monospace(9.0),
                        crate::ui::theme::rgb(110, 120, 135),
                    );
                }
            }
            for i in 0..=4 {
                let x = plot.min.x + plot.width() * (i as f32 / 4.0);
                painter.line_segment([Pos2::new(x, plot.min.y), Pos2::new(x, plot.max.y)], Stroke::new(0.5_f32, crate::ui::theme::rgb(35, 40, 50)));
                let off = range_secs - (range_secs / 4) * i as u64;
                let (anchor, label) = if off == 0 { (egui::Align2::RIGHT_TOP, "now".to_string()) } else { (egui::Align2::CENTER_TOP, time_offset(off)) };
                painter.text(Pos2::new(x, plot.max.y + 3.0), anchor, label, FontId::monospace(9.0), crate::ui::theme::rgb(95, 105, 120));
            }

            let start = end.saturating_sub(range_secs);
            let screen: Vec<Option<Pos2>> = ts
                .iter()
                .zip(vals)
                .map(|(t, v)| {
                    if !v.is_finite() || *t < start {
                        return None;
                    }
                    let nx = ((*t - start) as f32 / range_secs as f32).clamp(0.0, 1.0);
                    let ny = (v / max_val).clamp(0.0, 1.0);
                    Some(Pos2::new(plot.min.x + nx * plot.width(), plot.max.y - ny * plot.height()))
                })
                .collect();

            // One line; a gap in the data (NaN) splits it
            let mut seg: Vec<Pos2> = Vec::new();
            for p in screen.iter().chain(std::iter::once(&None)) {
                match p {
                    Some(p) => seg.push(*p),
                    None => {
                        if seg.len() >= 2 {
                            painter.add(egui::Shape::line(std::mem::take(&mut seg), Stroke::new(1.8_f32, color)));
                        } else {
                            seg.clear();
                        }
                    }
                }
            }
            if let Some(last) = screen.iter().rev().flatten().next() {
                painter.circle_filled(*last, 3.5, color);
            }

            if let Some(hp) = response.hover_pos() {
                if rect.contains(hp) {
                    painter.line_segment([Pos2::new(hp.x, plot.min.y), Pos2::new(hp.x, plot.max.y)], Stroke::new(1.0_f32, crate::ui::theme::rgb(200, 220, 255)));
                    let closest = screen
                        .iter()
                        .enumerate()
                        .filter_map(|(i, p)| p.map(|p| (i, p)))
                        .min_by(|(_, a), (_, b)| (a.x - hp.x).abs().total_cmp(&(b.x - hp.x).abs()));
                    if let Some((i, pt)) = closest {
                        painter.circle_filled(pt, 4.0, crate::ui::theme::map(Color32::WHITE));
                        let ago = end.saturating_sub(ts[i]);
                        let text = format!("{:.1}{}\n{}", vals[i], unit, if ago < 60 { format!("-{}s", ago) } else { time_offset(ago) });
                        let tip = Rect::from_center_size(
                            Pos2::new(hp.x.clamp(rect.min.x + 50.0, rect.max.x - 50.0), (pt.y - 24.0).clamp(rect.min.y + 20.0, rect.max.y - 20.0)),
                            Vec2::new(90.0, 32.0),
                        );
                        painter.rect_filled(tip, 4.0, crate::ui::theme::rgb(15, 18, 25));
                        painter.rect_stroke(tip, 4.0, Stroke::new(1.0_f32, color));
                        painter.text(tip.center(), egui::Align2::CENTER_CENTER, text, FontId::proportional(10.0), crate::ui::theme::map(Color32::WHITE));
                    }
                }
            }
        });
}

fn stat_badge(ui: &mut Ui, label: &str, val: String, color: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.label(RichText::new(format!("{}:", label)).size(11.0).color(crate::ui::theme::rgb(120, 130, 140)));
        ui.label(RichText::new(val).strong().size(11.0).color(color));
    });
}

fn time_offset(secs: u64) -> String {
    if secs >= 3600 {
        format!("-{}h", secs / 3600)
    } else if secs >= 60 {
        format!("-{}m", secs / 60)
    } else {
        format!("-{}s", secs)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn test_time_range_durations() {
        assert_eq!(TimeRange::Last10Minutes.duration_seconds(), 600);
        assert_eq!(TimeRange::Last24Hours.duration_seconds(), 86400);
    }

    #[test]
    fn test_apply_rrd_replaces_series_and_clears_pending() {
        let mut st = PerformanceTabState::default();
        st.pending.insert("vm_x@5".into(), std::time::Instant::now());
        let p = RrdPoint { t: 1, cpu_pct: 1.0, mem_used_bytes: 0.0, mem_total_bytes: 0.0, net_mb: 0.0, disk_mb: 0.0 };
        st.apply_rrd("vm_x", 5, &Ok(vec![p, p]));
        st.apply_rrd("vm_x", 5, &Ok(vec![p]));
        assert_eq!(st.series_map["vm_x@5"].len(), 1);
        assert!(st.pending.is_empty());
        st.apply_rrd("vm_x", 5, &Err("boom".into()));
        assert_eq!(st.error.as_deref(), Some("boom"));
    }

    #[test]
    fn test_auto_top_ignores_nan() {
        assert_eq!(auto_top(&[f32::NAN, 4.0]), 5.0);
        assert_eq!(auto_top(&[f32::NAN]), 1.0);
    }
}
