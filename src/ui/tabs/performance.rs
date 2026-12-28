
use crate::ui::theme::Bold as _;
use std::collections::HashMap;
use egui::{Color32, RichText, ScrollArea, Stroke, Ui, Vec2};
use crate::ui::theme::rgb;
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

    pub fn long_label(&self) -> &'static str {
        match self {
            TimeRange::Last10Minutes => "Last 10 minutes",
            TimeRange::Last1Hour => "Last hour",
            TimeRange::Last2Hours => "Last 2 hours",
            TimeRange::Last24Hours => "Last 24 hours",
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
    pub show_load: bool,
    /// Split chosen per chart title
    pub split: HashMap<&'static str, Split>,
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
            show_load: true,
            split: HashMap::new(),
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


const MIB: f32 = 1024.0 * 1024.0;

/// What the tab shows: one VM, one host, or the whole pool (all its hosts).
enum Target {
    Vm { key: String, uuid: String, addr: String, name: String, kind: &'static str, vcpus: u32 },
    Host { key: String, uuid: String, addr: String, name: String, cpus: u32 },
    Pool { hosts: Vec<(String, String, String, u32)>, name: String },
}

/// Value kind of a chart: how the axis and the tooltip print numbers.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Unit {
    Percent,
    Bytes,
    BytesPerSec,
    Plain,
}

struct Series {
    label: String,
    color: Color32,
    dashed: bool,
    values: Vec<f32>,
}

struct Chart {
    title: &'static str,
    /// Right of the title: what the line is (e.g. "Average of 96 CPUs")
    note: String,
    unit: Unit,
    /// Fixed top of the axis (CPU 100 %, memory total); None = from the data
    top: Option<f32>,
    series: Vec<Series>,
    /// Ways this chart can be split (first = total); empty or one = no choice
    splits: Vec<(Split, &'static str)>,
}

/// How a chart shows aggregated entities.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Split {
    /// One line per metric (sum or average)
    #[default]
    Total,
    /// One line per CPU core, network interface or disk
    Parts,
    /// Pool: one line per host
    Hosts,
}

const PALETTE: [(u8, u8, u8); 10] = [
    (132, 110, 255),
    (56, 156, 255),
    (255, 152, 48),
    (40, 190, 120),
    (230, 80, 160),
    (0, 180, 190),
    (220, 190, 30),
    (220, 60, 60),
    (130, 200, 60),
    (90, 110, 230),
];

fn palette(i: usize) -> Color32 {
    let (r, g, b) = PALETTE[i % PALETTE.len()];
    Color32::from_rgb(r, g, b)
}

/// Entity names of the parts "<kind>:<name>" in the rows, CPU cores in numeric order.
fn part_names(rows: &[RrdPoint], kinds: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for p in rows {
        for (k, _) in &p.parts {
            if let Some((kind, name)) = k.split_once(':') {
                if kinds.contains(&kind) && !names.iter().any(|n| n == name) {
                    names.push(name.to_string());
                }
            }
        }
    }
    names.sort_by(|a, b| match (a.parse::<u32>(), b.parse::<u32>()) {
        (Ok(x), Ok(y)) => x.cmp(&y),
        _ => a.cmp(b),
    });
    names
}

/// Render the performance tab (XCP-ng RRD or Proxmox rrddata). Returns the
/// requests for the worker that are due (one per host for a pool).
pub fn render_performance_tab(
    ui: &mut Ui,
    state: &ClusterState,
    selected: &SelectedItem,
    perf_state: &mut PerformanceTabState,
) -> Vec<XenCommand> {
    let now_secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let range_secs = perf_state.selected_range.duration_seconds();
    let interval = rrd::interval_for_range(range_secs);

    let master_addr = state.hosts.iter().find(|h| h.is_master).or(state.hosts.first()).map(|h| h.address.clone()).unwrap_or_default();
    let target = match selected {
        SelectedItem::Vm(r) => state.vms.iter().find(|vm| &vm.opaque_ref == r).map(|v| {
            let addr = state.hosts.iter().find(|h| h.opaque_ref == v.host_ref).map(|h| h.address.clone()).unwrap_or_else(|| master_addr.clone());
            Target::Vm {
                key: format!("vm_{}", v.uuid),
                uuid: v.uuid.clone(),
                addr,
                name: v.name_label.clone(),
                kind: if v.is_container() { "Container" } else { "Virtual Machine" },
                vcpus: v.vcpus,
            }
        }),
        SelectedItem::Host(r) => state.hosts.iter().find(|h| &h.opaque_ref == r).map(|h| Target::Host {
            key: format!("host_{}", h.uuid),
            uuid: h.uuid.clone(),
            addr: h.address.clone(),
            name: h.name_label.clone(),
            cpus: h.cpu_count,
        }),
        SelectedItem::Pool(_) | SelectedItem::None if !state.hosts.is_empty() => Some(Target::Pool {
            hosts: state.hosts.iter().map(|h| (format!("host_{}", h.uuid), h.uuid.clone(), h.address.clone(), h.cpu_count)).collect(),
            name: state.pool.name_label.clone(),
        }),
        _ => None,
    };
    let Some(target) = target else {
        ui.add_space(12.0);
        ui.label("Select the pool, a host or a virtual machine to see its performance.");
        return Vec::new();
    };

    let poll = match perf_state.refresh_secs {
        0 if interval >= 3600 => POLL_SECS_SLOW,
        0 => POLL_SECS,
        n => n,
    };
    // (key, uuid, address, is_host) of every series this view needs
    let wanted: Vec<(String, String, String, bool)> = match &target {
        Target::Vm { key, uuid, addr, .. } => vec![(key.clone(), uuid.clone(), addr.clone(), false)],
        Target::Host { key, uuid, addr, .. } => vec![(key.clone(), uuid.clone(), addr.clone(), true)],
        Target::Pool { hosts, .. } => hosts.iter().map(|(k, u, a, _)| (k.clone(), u.clone(), a.clone(), true)).collect(),
    };
    let mut requests = Vec::new();
    for (key, uuid, addr, is_host) in &wanted {
        let skey = format!("{}@{}", key, interval);
        let in_flight = perf_state.pending.get(&skey).map(|t| t.elapsed().as_secs() < 30).unwrap_or(false);
        let due = perf_state.last_ok.get(&skey).map(|t| t.elapsed().as_secs() >= poll).unwrap_or(true);
        if !in_flight && due && (perf_state.auto_refresh || !perf_state.series_map.contains_key(&skey)) && !addr.is_empty() && !uuid.is_empty() {
            perf_state.pending.insert(skey, std::time::Instant::now());
            requests.push(XenCommand::RrdFetch {
                key: key.clone(),
                host_address: addr.clone(),
                uuid: uuid.clone(),
                is_host: *is_host,
                start: now_secs.saturating_sub(range_secs + 30),
                interval,
            });
        }
    }
    if perf_state.auto_refresh {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
    }

    let get = |key: &str| perf_state.series_map.get(&format!("{}@{}", key, interval)).cloned().unwrap_or_default();
    // Pool: rows of each host (name, rows), for the per-host split
    let mut host_rows: Vec<(String, Vec<RrdPoint>)> = Vec::new();
    let (series, title, kind, cpus): (Vec<RrdPoint>, String, &str, u32) = match &target {
        Target::Vm { key, name, kind, vcpus, .. } => (get(key), name.clone(), *kind, *vcpus),
        Target::Host { key, name, cpus, .. } => (get(key), name.clone(), "Host", *cpus),
        Target::Pool { hosts, name } => {
            let per_host: Vec<(Vec<RrdPoint>, u32)> = hosts.iter().map(|(k, _, _, c)| (get(k), *c)).collect();
            host_rows = state.hosts.iter().zip(&per_host).map(|(h, (rows, _))| (h.name_label.clone(), rows.clone())).collect();
            let total_cpus = hosts.iter().map(|h| h.3).sum();
            (aggregate_pool(&per_host), name.clone(), "Pool", total_cpus)
        }
    };
    let is_vm = matches!(target, Target::Vm { .. });
    let powered_off = matches!(selected, SelectedItem::Vm(r) if state.vms.iter().any(|v| &v.opaque_ref == r && v.power_state != VmPowerState::Running));

    ScrollArea::vertical().show(ui, |ui| {
        // ---- header: target, time span, graphs, refresh
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("📊 {}", title)).bold().size(17.0).color(rgb(25, 35, 50)));
            ui.label(RichText::new(kind).size(12.0).color(rgb(110, 120, 135)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                egui::ComboBox::from_id_salt("perf_range")
                    .selected_text(RichText::new(perf_state.selected_range.long_label()).bold())
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for r in [TimeRange::Last10Minutes, TimeRange::Last1Hour, TimeRange::Last2Hours, TimeRange::Last24Hours] {
                            ui.selectable_value(&mut perf_state.selected_range, r, r.long_label());
                        }
                    });
                ui.add_space(8.0);
                if perf_state.auto_refresh {
                    ui.colored_label(rgb(0, 160, 40), format!("⏺ live, every {}s", poll));
                } else {
                    ui.colored_label(rgb(200, 120, 0), "⏸ paused");
                }
            });
        });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Graphs:").color(rgb(90, 100, 115)));
            crate::ui::theme::checkbox(ui, &mut perf_state.show_cpu, "CPU");
            crate::ui::theme::checkbox(ui, &mut perf_state.show_memory, "Memory");
            crate::ui::theme::checkbox(ui, &mut perf_state.show_network, "Network");
            crate::ui::theme::checkbox(ui, &mut perf_state.show_disk, "Disk");
            if !is_vm {
                crate::ui::theme::checkbox(ui, &mut perf_state.show_load, "Load");
            }
            ui.separator();
            crate::ui::theme::checkbox(ui, &mut perf_state.auto_refresh, "Auto-refresh");
            ui.add_enabled_ui(perf_state.auto_refresh, |ui| {
                let label = |n: u64| match n {
                    0 => format!("Auto ({}s)", poll),
                    n if n < 60 => format!("{}s", n),
                    n => format!("{} min", n / 60),
                };
                egui::ComboBox::from_id_salt("perf_refresh_secs").selected_text(label(perf_state.refresh_secs)).width(90.0).show_ui(ui, |ui| {
                    for n in REFRESH_CHOICES {
                        ui.selectable_value(&mut perf_state.refresh_secs, n, label(n));
                    }
                });
            });
            ui.label(RichText::new(format!("{} samples, {} s apart", series.len(), interval)).size(11.0).color(rgb(120, 130, 140)));
        });
        ui.add_space(8.0);
        if let Some(e) = &perf_state.error {
            ui.colored_label(rgb(200, 40, 40), format!("Metrics request failed: {}", e));
        }
        if series.is_empty() {
            let msg = if powered_off { "The VM is not running: no metrics." } else { "Waiting for metrics from the server..." };
            ui.colored_label(rgb(200, 100, 0), msg);
            return;
        }

        let ts: Vec<u64> = series.iter().map(|p| p.t).collect();
        let col = |f: fn(&RrdPoint) -> f32| series.iter().map(f).collect::<Vec<f32>>();
        let purple = Color32::from_rgb(132, 110, 255);
        let blue = Color32::from_rgb(56, 156, 255);
        let orange = Color32::from_rgb(255, 152, 48);
        let green = Color32::from_rgb(40, 190, 120);
        let is_pool = matches!(target, Target::Pool { .. });
        // value of `f` for each host at the pool timestamps
        let per_host = |f: &dyn Fn(&RrdPoint) -> f32| -> Vec<(String, Vec<f32>)> {
            host_rows.iter().map(|(n, rows)| (n.clone(), ts.iter().map(|t| rows.iter().find(|p| p.t == *t).map(f).unwrap_or(f32::NAN)).collect())).collect()
        };
        let part = |key: String| series.iter().map(|p| p.part(&key)).collect::<Vec<f32>>();
        // a host disk part is an SR uuid prefix: show the SR name
        let disk_label = |name: &str| -> String {
            if is_vm {
                name.to_string()
            } else {
                state.srs.iter().find(|s| !name.is_empty() && s.uuid.starts_with(name)).map(|s| s.name_label.clone()).unwrap_or_else(|| name.to_string())
            }
        };
        let splits_for = |parts: Option<&'static str>| -> Vec<(Split, &'static str)> {
            let mut v = vec![(Split::Total, "Total")];
            if let Some(l) = parts {
                v.push((Split::Parts, l));
            }
            if is_pool {
                v.push((Split::Hosts, "Per host"));
            }
            v
        };
        let chosen = |title: &'static str, splits: &[(Split, &'static str)]| -> Split {
            let s = perf_state.split.get(title).copied().unwrap_or_default();
            if splits.iter().any(|(x, _)| *x == s) { s } else { Split::Total }
        };
        let one = |label: &str, color: Color32, dashed: bool, values: Vec<f32>| Series { label: label.to_string(), color, dashed, values };
        let mut charts: Vec<Chart> = Vec::new();
        if perf_state.show_cpu {
            let n = series.iter().rev().map(|p| p.cpus).find(|c| *c > 0).unwrap_or(cpus);
            let note = match (n, is_vm) {
                (0, _) => "Average".to_string(),
                (n, true) => format!("Average of {} vCPU{}", n, if n == 1 { "" } else { "s" }),
                (n, false) => format!("Average of {} CPUs", n),
            };
            let cores = part_names(&series, &["cpu"]);
            let splits = splits_for((!cores.is_empty()).then_some("Per core"));
            let series_v = match chosen("CPU usage", &splits) {
                Split::Parts => cores.iter().enumerate().map(|(i, c)| one(&format!("CPU {}", c), palette(i), false, part(format!("cpu:{}", c)))).collect(),
                Split::Hosts => per_host(&|p| p.cpu_pct).into_iter().enumerate().map(|(i, (n, v))| one(&n, palette(i), false, v)).collect(),
                Split::Total => vec![one("CPU", purple, false, col(|p| p.cpu_pct))],
            };
            charts.push(Chart { title: "CPU usage", note, unit: Unit::Percent, top: Some(100.0), series: series_v, splits });
        }
        if perf_state.show_memory {
            let total = series.iter().rev().map(|p| p.mem_total_bytes).find(|x| x.is_finite() && *x > 0.0);
            let splits = splits_for(None);
            let (series_v, top) = match chosen("RAM usage", &splits) {
                Split::Hosts => (per_host(&|p| p.mem_used_bytes).into_iter().enumerate().map(|(i, (n, v))| one(&n, palette(i), false, v)).collect(), None),
                _ => (vec![one("Used", purple, false, col(|p| p.mem_used_bytes)), one("Total", rgb(150, 158, 172), true, col(|p| p.mem_total_bytes))], total),
            };
            charts.push(Chart {
                title: "RAM usage",
                note: if is_pool { "Total of all hosts".into() } else { "Used / available".into() },
                unit: Unit::Bytes,
                top,
                series: series_v,
                splits,
            });
        }
        if perf_state.show_network {
            let nics = part_names(&series, &["rx", "tx"]);
            let splits = splits_for((!nics.is_empty()).then_some("Per interface"));
            let nic_label = |n: &str| if is_vm { format!("NIC {}", n) } else { n.to_string() };
            let series_v = match chosen("Network throughput", &splits) {
                Split::Parts => nics
                    .iter()
                    .enumerate()
                    .flat_map(|(i, n)| {
                        [
                            one(&format!("{} in", nic_label(n)), palette(i), false, part(format!("rx:{}", n)).iter().map(|v| v * MIB).collect()),
                            one(&format!("{} out", nic_label(n)), palette(i), true, part(format!("tx:{}", n)).iter().map(|v| v * MIB).collect()),
                        ]
                    })
                    .collect(),
                Split::Hosts => {
                    let rx = per_host(&|p| p.net_rx_mb * MIB);
                    let tx = per_host(&|p| p.net_tx_mb * MIB);
                    rx.into_iter().zip(tx).enumerate().flat_map(|(i, ((n, r), (_, t)))| [one(&format!("{} in", n), palette(i), false, r), one(&format!("{} out", n), palette(i), true, t)]).collect()
                }
                Split::Total => vec![one("Received", blue, false, col(|p| p.net_rx_mb * MIB)), one("Sent", orange, true, col(|p| p.net_tx_mb * MIB))],
            };
            charts.push(Chart {
                title: "Network throughput",
                note: if is_pool { "Total".into() } else { "All interfaces".into() },
                unit: Unit::BytesPerSec,
                top: None,
                series: series_v,
                splits,
            });
        }
        if perf_state.show_disk {
            let disks = part_names(&series, &["read", "write"]);
            let splits = splits_for((!disks.is_empty()).then_some(if is_vm { "Per disk" } else { "Per storage" }));
            let series_v = match chosen("Disk throughput", &splits) {
                Split::Parts => disks
                    .iter()
                    .enumerate()
                    .flat_map(|(i, d)| {
                        [
                            one(&format!("{} read", disk_label(d)), palette(i), false, part(format!("read:{}", d)).iter().map(|v| v * MIB).collect()),
                            one(&format!("{} write", disk_label(d)), palette(i), true, part(format!("write:{}", d)).iter().map(|v| v * MIB).collect()),
                        ]
                    })
                    .collect(),
                Split::Hosts => {
                    let r = per_host(&|p| p.disk_read_mb * MIB);
                    let w = per_host(&|p| p.disk_write_mb * MIB);
                    r.into_iter().zip(w).enumerate().flat_map(|(i, ((n, a), (_, b)))| [one(&format!("{} read", n), palette(i), false, a), one(&format!("{} write", n), palette(i), true, b)]).collect()
                }
                Split::Total => vec![one("Read", green, false, col(|p| p.disk_read_mb * MIB)), one("Write", orange, true, col(|p| p.disk_write_mb * MIB))],
            };
            charts.push(Chart {
                title: "Disk throughput",
                note: if is_vm { "All virtual disks".into() } else { "Storage I/O".into() },
                unit: Unit::BytesPerSec,
                top: None,
                series: series_v,
                splits,
            });
        }
        if perf_state.show_load && !is_vm {
            let splits = splits_for(None);
            let series_v = match chosen("Load average", &splits) {
                Split::Hosts => per_host(&|p| p.load).into_iter().enumerate().map(|(i, (n, v))| one(&n, palette(i), false, v)).collect(),
                _ => vec![one("Load", purple, false, col(|p| p.load))],
            };
            charts.push(Chart {
                title: "Load average",
                note: if is_pool { "Average of the hosts".into() } else { "1 minute".into() },
                unit: Unit::Plain,
                top: None,
                series: series_v,
                splits,
            });
        }
        // A chart without any value (e.g. disk of a Proxmox node) is left out
        charts.retain(|c| c.series.iter().any(|s| s.values.iter().any(|v| v.is_finite())));

        let end = ts.last().copied().unwrap_or(now_secs);
        let offset = local_offset_secs(end as i64);
        let gap = 12.0;
        // leave room for the scroll bar
        let full = ui.available_width() - 14.0;
        let cols = if full >= 900.0 { 2 } else { 1 };
        let w = ((full - gap * (cols as f32 - 1.0)) / cols as f32).floor();
        let subtitle = perf_state.selected_range.long_label();
        for row in charts.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for c in row {
                    ui.allocate_ui_with_layout(Vec2::new(w, 290.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                        render_card(ui, c, subtitle, &ts, range_secs, end, offset, w, &mut perf_state.split)
                    });
                }
            });
            ui.add_space(gap);
        }
    });
    requests
}

/// Pool totals from the rows of each host (rows, CPUs of that host), joined
/// on the timestamps every host has: CPU weighted by CPU count, memory,
/// network and disk summed, load averaged.
fn aggregate_pool(per_host: &[(Vec<RrdPoint>, u32)]) -> Vec<RrdPoint> {
    let hosts: Vec<&(Vec<RrdPoint>, u32)> = per_host.iter().filter(|(rows, _)| !rows.is_empty()).collect();
    if hosts.is_empty() {
        return Vec::new();
    }
    let mut times: Vec<u64> = hosts[0].0.iter().map(|p| p.t).collect();
    for (rows, _) in &hosts[1..] {
        let set: std::collections::HashSet<u64> = rows.iter().map(|p| p.t).collect();
        times.retain(|t| set.contains(t));
    }
    times.sort_unstable();
    times.dedup();
    let sum = |vals: &[f32]| if vals.iter().all(|v| v.is_nan()) { f32::NAN } else { vals.iter().filter(|v| v.is_finite()).sum() };
    times
        .into_iter()
        .map(|t| {
            let rows: Vec<(&RrdPoint, u32)> = hosts.iter().filter_map(|(r, c)| r.iter().find(|p| p.t == t).map(|p| (p, (*c).max(p.cpus).max(1)))).collect();
            let pick = |f: fn(&RrdPoint) -> f32| rows.iter().map(|(p, _)| f(p)).collect::<Vec<f32>>();
            let (wsum, wn) = rows.iter().filter(|(p, _)| p.cpu_pct.is_finite()).fold((0.0f32, 0u32), |(s, n), (p, c)| (s + p.cpu_pct * *c as f32, n + c));
            let loads: Vec<f32> = rows.iter().map(|(p, _)| p.load).filter(|l| l.is_finite()).collect();
            RrdPoint {
                t,
                cpu_pct: if wn > 0 { wsum / wn as f32 } else { f32::NAN },
                mem_used_bytes: sum(&pick(|p| p.mem_used_bytes)),
                mem_total_bytes: sum(&pick(|p| p.mem_total_bytes)),
                net_mb: sum(&pick(|p| p.net_mb)),
                disk_mb: sum(&pick(|p| p.disk_mb)),
                net_rx_mb: sum(&pick(|p| p.net_rx_mb)),
                net_tx_mb: sum(&pick(|p| p.net_tx_mb)),
                disk_read_mb: sum(&pick(|p| p.disk_read_mb)),
                disk_write_mb: sum(&pick(|p| p.disk_write_mb)),
                load: if loads.is_empty() { f32::NAN } else { loads.iter().sum::<f32>() / loads.len() as f32 },
                cpus: wn,
                // per-entity parts are per host: the pool splits by host instead
                parts: Vec::new(),
            }
        })
        .collect()
}

/// Round axis top and step for values up to `max` (1, 2, 2.5, 5 x 10^n), 4-6 steps.
fn nice_axis(max: f32, unit: Unit) -> (f32, f32) {
    let max = if max.is_finite() && max > 0.0 { max } else { 1.0 };
    // byte axes step in powers of 1024 so labels read 1 GiB, 512 MiB, ...
    let base = if matches!(unit, Unit::Bytes | Unit::BytesPerSec) {
        let mut b = 1.0_f32;
        while max / b >= 1024.0 {
            b *= 1024.0;
        }
        b
    } else {
        1.0
    };
    let m = max / base;
    let raw = m / 5.0;
    let mag = 10f32.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|k| k * mag).find(|s| *s >= raw).unwrap_or(10.0 * mag);
    let top = (m / step).ceil().max(1.0) * step;
    (top * base, step * base)
}

fn fmt_value(v: f32, unit: Unit) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    match unit {
        Unit::Percent => format!("{:.0}%", v),
        Unit::Plain => format!("{:.2}", v),
        Unit::Bytes | Unit::BytesPerSec => {
            let units = ["B", "KiB", "MiB", "GiB", "TiB"];
            let mut x = v.abs();
            let mut i = 0;
            while x >= 1024.0 && i < units.len() - 1 {
                x /= 1024.0;
                i += 1;
            }
            let num = if x >= 100.0 || x == x.floor() { format!("{:.0}", x) } else { format!("{:.1}", x) };
            format!("{} {}{}", num, units[i], if unit == Unit::BytesPerSec { "/s" } else { "" })
        }
    }
}

/// Seconds east of UTC of the local time zone at `t`.
fn local_offset_secs(t: i64) -> i64 {
    #[cfg(unix)]
    {
        let tt = t as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers are to valid, owned stack values
        if unsafe { libc::localtime_r(&tt, &mut tm) }.is_null() {
            return 0;
        }
        tm.tm_gmtoff as i64
    }
    #[cfg(windows)]
    {
        let _ = t;
        use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        let mut tzi: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: tzi is a valid, owned out-parameter
        let r = unsafe { GetTimeZoneInformation(&mut tzi) };
        let extra = if r == 2 { tzi.DaylightBias } else { tzi.StandardBias };
        -((tzi.Bias + extra) as i64) * 60
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = t;
        0
    }
}

fn clock(t: u64, offset: i64, with_secs: bool) -> String {
    let s = (t as i64 + offset).rem_euclid(86400);
    if with_secs {
        format!("{:02}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 3600, (s / 60) % 60)
    }
}


/// Time grid step (seconds) for a window of `span` seconds: about 6-10 labels.
fn time_step(span: u64) -> u64 {
    [30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 10800, 21600].into_iter().find(|s| span.max(1) / s <= 10).unwrap_or(43200)
}

#[allow(clippy::too_many_arguments)]
fn render_card(ui: &mut Ui, c: &Chart, subtitle: &str, ts: &[u64], range_secs: u64, end: u64, offset: i64, width: f32, split: &mut HashMap<&'static str, Split>) {
    use egui_plot::{GridMark, Legend, Line, LineStyle, Plot, PlotPoints, VLine};
    egui::Frame::default()
        .fill(rgb(255, 255, 255))
        .stroke(Stroke::new(1.0_f32, rgb(218, 225, 234)))
        .rounding(crate::ui::theme::radius(8.0))
        .inner_margin(egui::Margin::symmetric(16.0, 12.0))
        .show(ui, |ui| {
            ui.set_width(width - 34.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(c.title).bold().size(15.0).color(rgb(25, 35, 50)));
                    ui.label(RichText::new(subtitle).size(12.0).color(rgb(120, 130, 145)));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    if c.splits.len() > 1 {
                        let cur = split.get(c.title).copied().unwrap_or_default();
                        let cur = if c.splits.iter().any(|(s, _)| *s == cur) { cur } else { Split::Total };
                        let shown = c.splits.iter().find(|(s, _)| *s == cur).map(|(_, l)| *l).unwrap_or("Total");
                        egui::ComboBox::from_id_salt(("perf_split", c.title))
                            .selected_text(RichText::new(shown).color(rgb(0, 102, 204)))
                            .width(120.0)
                            .show_ui(ui, |ui| {
                                for (s, l) in &c.splits {
                                    if ui.selectable_label(cur == *s, *l).clicked() {
                                        split.insert(c.title, *s);
                                    }
                                }
                            })
                            .response
                            .on_hover_text("Total, or one line per entity");
                    }
                    ui.label(RichText::new(&c.note).size(12.0).color(rgb(110, 120, 135)));
                });
            });
            ui.add_space(4.0);

            let start = end.saturating_sub(range_secs);
            let data_max = c.series.iter().flat_map(|s| s.values.iter()).copied().filter(|v| v.is_finite()).fold(0.0_f32, f32::max);
            let (top, ystep) = nice_axis(c.top.unwrap_or(data_max * 1.1).max(data_max), c.unit);
            let (unit, tstep) = (c.unit, time_step(range_secs) as f64);
            let mut hovered: Option<usize> = None;
            // Many lines (per core): no legend over the plot, the hover lists them
            let mut plot = Plot::new(("perf", c.title));
            if c.series.len() <= 8 {
                plot = plot.legend(Legend::default().position(egui_plot::Corner::LeftTop));
            }
            let resp = plot
                .height(210.0)
                .allow_zoom(false)
                .allow_drag(false)
                .allow_scroll(false)
                .allow_boxed_zoom(false)
                .allow_double_click_reset(false)
                .show_x(false)
                .show_y(false)
                .include_x(start as f64)
                .include_x(end as f64)
                .include_y(0.0)
                .include_y(top as f64)
                .set_margin_fraction(Vec2::new(0.0, 0.02))
                .x_grid_spacer(move |g| {
                    let first = (g.bounds.0 / tstep).ceil() * tstep;
                    (0..).map(|i| first + i as f64 * tstep).take_while(|t| *t <= g.bounds.1).map(|value| GridMark { value, step_size: tstep }).collect()
                })
                .y_grid_spacer(move |g| {
                    let step = ystep as f64;
                    (0..).map(|i| i as f64 * step).take_while(|v| *v <= g.bounds.1 + step * 0.01).map(|value| GridMark { value, step_size: step }).collect()
                })
                .custom_x_axes(vec![egui_plot::AxisHints::new_x()
                    .formatter(move |m, _| clock(m.value.max(0.0) as u64, offset, false))
                    // "11:42" is narrow: allow a label every ~32 points (XO shows one per minute)
                    .label_spacing(30.0..=36.0)])
                .y_axis_formatter(move |m, _| fmt_value(m.value as f32, unit))
                .y_axis_min_width(48.0)
                .show(ui, |pui| {
                    for s in &c.series {
                        // a missing value (NaN) breaks the line; pieces share the name (one legend entry)
                        let mut seg: Vec<[f64; 2]> = Vec::new();
                        let mut pieces: Vec<Vec<[f64; 2]>> = Vec::new();
                        for (t, v) in ts.iter().zip(&s.values) {
                            if v.is_finite() && *t >= start {
                                seg.push([*t as f64, *v as f64]);
                            } else if !seg.is_empty() {
                                pieces.push(std::mem::take(&mut seg));
                            }
                        }
                        if !seg.is_empty() {
                            pieces.push(seg);
                        }
                        for piece in pieces {
                            let mut line = Line::new(PlotPoints::from(piece)).name(&s.label).color(s.color).width(if s.dashed { 1.6_f32 } else { 2.0_f32 });
                            if s.dashed {
                                line = line.style(LineStyle::dashed_dense());
                            }
                            pui.line(line);
                        }
                    }
                    if let Some(p) = pui.pointer_coordinate() {
                        let near = ts.iter().enumerate().filter(|(_, t)| **t >= start).min_by(|(_, a), (_, b)| (**a as f64 - p.x).abs().total_cmp(&(**b as f64 - p.x).abs()));
                        if let Some((i, t)) = near {
                            pui.vline(VLine::new(*t as f64).color(rgb(140, 150, 170)).width(1.0_f32));
                            hovered = Some(i);
                        }
                    }
                });
            if let (Some(i), true) = (hovered, resp.response.hovered()) {
                resp.response.on_hover_ui_at_pointer(|ui| {
                    ui.label(RichText::new(clock(ts[i], offset, true)).bold());
                    // highest first; with many lines only the top 12
                    let mut rows: Vec<&Series> = c.series.iter().collect();
                    if rows.len() > 8 {
                        rows.sort_by(|a, b| b.values[i].total_cmp(&a.values[i]));
                    }
                    for s in rows.iter().take(12) {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(if s.dashed { "--" } else { "⏺" }).color(s.color));
                            ui.label(format!("{}: {}", s.label, fmt_value(s.values[i], c.unit)));
                        });
                    }
                    if c.series.len() > 12 {
                        ui.label(RichText::new(format!("… and {} more", c.series.len() - 12)).small().color(rgb(120, 130, 145)));
                    }
                });
            }
        });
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
        let p = RrdPoint { cpu_pct: 1.0, ..RrdPoint::empty(1) };
        st.apply_rrd("vm_x", 5, &Ok(vec![p.clone(), p.clone()]));
        st.apply_rrd("vm_x", 5, &Ok(vec![p]));
        assert_eq!(st.series_map["vm_x@5"].len(), 1);
        assert!(st.pending.is_empty());
        st.apply_rrd("vm_x", 5, &Err("boom".into()));
        assert_eq!(st.error.as_deref(), Some("boom"));
    }

    #[test]
    fn axes_are_round() {
        assert_eq!(nice_axis(100.0, Unit::Percent), (100.0, 20.0));
        assert_eq!(nice_axis(0.916, Unit::Plain), (1.0, 0.2));
        let (top, step) = nice_axis(372.5 * 1024.0 * 1024.0 * 1024.0, Unit::Bytes);
        assert_eq!(fmt_value(step, Unit::Bytes), "100 GiB");
        assert_eq!(fmt_value(top, Unit::Bytes), "400 GiB");
        assert_eq!(fmt_value(76.3 * 1048576.0, Unit::BytesPerSec), "76.3 MiB/s");
        assert_eq!(fmt_value(f32::NAN, Unit::Percent), "—");
        assert_eq!(nice_axis(0.0, Unit::Percent).0, 1.0);
    }

    #[test]
    fn time_labels_fall_on_round_minutes() {
        assert_eq!(time_step(600), 60);
        assert_eq!(time_step(3600), 600);
        assert_eq!(time_step(86400), 10800);
        assert_eq!(clock(3661, 0, true), "01:01:01");
        assert_eq!(clock(0, 3600, false), "01:00");
    }

    #[test]
    fn pool_rows_add_up_and_weight_cpu() {
        let row = |t, cpu, mem, rx, cpus| RrdPoint { cpu_pct: cpu, mem_used_bytes: mem, mem_total_bytes: 100.0, net_rx_mb: rx, load: 1.0, cpus, ..RrdPoint::empty(t) };
        let a = vec![row(5, 10.0, 10.0, 1.0, 4), row(10, 20.0, 10.0, 1.0, 4)];
        let b = vec![row(10, 80.0, 30.0, 2.0, 12), row(15, 50.0, 30.0, 2.0, 12)];
        let p = aggregate_pool(&[(a, 4), (b, 12), (vec![], 8)]);
        assert_eq!(p.len(), 1, "only the timestamps every host has");
        assert_eq!(p[0].t, 10);
        assert!((p[0].cpu_pct - (20.0 * 4.0 + 80.0 * 12.0) / 16.0).abs() < 1e-3);
        assert_eq!((p[0].mem_used_bytes, p[0].mem_total_bytes, p[0].net_rx_mb, p[0].load, p[0].cpus), (40.0, 200.0, 3.0, 1.0, 16));
        assert!(p[0].disk_read_mb.is_nan());
    }
}
